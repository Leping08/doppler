//! What the phone's controls are put together from: buttons a finger can hit, where the picture is
//! from, and the small print on the map.

use super::super::icons::{DOWN, icon};
use super::super::top_bar::Showing;
use super::*;

// ---- buttons

/// Something to press, at least as large as a fingertip. The caller says how wide it is and what's in it.
pub fn touch(key: impl Into<String>, spoken: impl Into<String>) -> El {
    row().key(key.into()).role("button").label(spoken.into()).min_h(TOUCH).min_w(TOUCH).items_center().justify_center().focusable(true)
}

/// Where the picture is from: the radar, or the model and its run. A press chooses another.
pub fn whence(s: &State) -> Option<El> {
    if s.forecast.on {
        return Some(model_pill(s));
    }
    top_bar::names_radar(s).then(|| radar_pill(s))
}

fn model_pill(s: &State) -> El {
    let (t, name) = (s.theme, s.forecast.model().name());
    let (run, late) = forecast::source(s, Side::Left, &jiff::Zoned::now()).unwrap_or(("Finding the newest run".to_owned(), false));
    let title = text(format!("{name} forecast")).font(bar_font(14.5, 620.0)).color(t.forecast_ink());
    let words = two_lines(title, run, if late { t.amber() } else { t.soft() });
    pill(t, "model", format!("{name} forecast. Choose the model and the run"), words).on_press(|s: &mut State| toggle(s, Open::Models))
}

fn radar_pill(s: &State) -> El {
    let t = s.theme;
    let (color, status) = match (s.shown_link(), s.age()) {
        (Link::Connecting, None) => (t.soft(), "Connecting".to_owned()),
        (Link::Connecting, _) => (t.amber(), "Reconnecting".to_owned()),
        (Link::Offline, _) => (t.amber(), if s.is_online() { "No signal" } else { "Offline" }.to_owned()),
        (Link::Live, Some(age)) => (if s.is_live() { t.live() } else { t.amber() }, format!("Scan {}", ago(age))),
        (Link::Live, None) => (t.amber(), "No echoes yet".to_owned()),
    };
    let name = if s.national { "All radars" } else { s.site.name };
    let status_words = row().gap(5.0).items_center().child(dot(6.0, color)).child(text(status.clone()).font(bar_font(12.0, 480.0)).color(t.soft()).truncate());
    let words = col().shrink().min_w(0.0).child(text(name).font(bar_font(14.5, 620.0)).color(t.ink()).truncate()).child(status_words);
    pill(t, "site", format!("{name}. {status}. Choose another radar"), words).on_press(|s: &mut State, tx: &mut Tx| {
        (s.list_open, s.selected) = (false, None);
        s.open_picker(tx);
    })
}

fn pill(t: Theme, key: &'static str, spoken: String, words: El) -> El {
    let button = touch(key, spoken).pl(14.0).pr(8.0).gap(4.0).press(t.tint(0.09)).child(words).child(icon(DOWN, t.soft()));
    glass(t, button).radius(TOUCH / 2.0).shrink().min_w(0.0)
}

pub fn two_lines(first: El, second: String, color: Color) -> El {
    col().shrink().min_w(0.0).child(first.truncate()).child(text(second).font(bar_font(12.0, 480.0)).color(color).truncate())
}

// ---- small print on the map

/// Whose map this is, over the controls at the bottom. It takes a second line rather than leave anyone out.
pub fn credits(s: &State) -> El {
    let clear = if is_sideways(s) { glass_now().pads[3] } else { 0.0 };
    let place = col().key("credits-place").absolute(clear, 0.0).w(s.window[0] - clear).h(s.window[1] - bottom_h(s) - 2.0).justify_end();
    place.child(streets::credit_words(s))
}

/// Where the notes begin, and how far up from the bottom. Photos have two lines of credits.
fn notes_from(s: &State) -> [f32; 2] {
    let left = if is_sideways(s) { tabs::RAIL_W + glass_now().pads[3] } else { 0.0 };
    [EDGE + left, bottom_h(s) + if s.credits() == (true, true) { 34.0 } else { 20.0 }]
}

/// What the notes hide of the map, about.
pub fn notes_room(s: &State) -> Option<[f32; 4]> {
    let own = if matches!(Showing::now(s), Showing::Satellite | Showing::Rainfall) { 36.0 } else { 0.0 };
    let tall = super::super::notes(s).iter().take(2).map(|note| note.1).sum::<f32>() + own;
    let ([left, up], h) = (notes_from(s), s.window[1]);
    (tall > 0.0).then_some([left, h - up - tall, left + 270.0, h - up])
}

/// What each layer has to say for itself, over the credits.
pub fn notes(s: &State) -> El {
    let layers = super::super::notes(s).into_iter().take(2).map(|note| note.0);
    let notes = own_note(s).into_iter().chain(layers);
    let [left, up] = notes_from(s);
    col()
        .key("layer-notes")
        .absolute(left, 0.0)
        .w((s.window[0] - left - EDGE).min(note_w()))
        .h((s.window[1] - up).max(0.0))
        .justify_end()
        .items_start()
        .gap(6.0)
        .inert()
        .children(notes)
}

/// What there's to know of the view itself.
fn own_note(s: &State) -> Option<El> {
    let (words, trouble) = match Showing::now(s) {
        Showing::Radar => return None,
        Showing::Forecast => Some(forecast::time_or_trouble(s, &jiff::Zoned::now())).filter(|(_, trouble)| *trouble)?,
        Showing::Satellite => satellite::about(s),
        Showing::Rainfall => {
            let (words, color) = rainfall::covering(s, s.rainfall.shown?, s.rainfall.total());
            let unit = if s.units.rain(1.0).ends_with("mm") { "millimetres" } else { "inches" };
            (format!("{words}, in {unit}"), color == s.theme.amber())
        }
    };
    Some(note(s.theme, words, trouble))
}

fn note(t: Theme, words: String, trouble: bool) -> El {
    let words = text(words).font(bar_font(12.5, 500.0)).color(if trouble { t.amber() } else { t.ink() }).shrink().min_w(0.0).wrap();
    glass(t, row().role("status").px(12.0).py(6.0).max_w(note_w()).child(words)).radius(13.0).inert()
}
