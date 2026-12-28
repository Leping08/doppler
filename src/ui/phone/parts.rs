//! What the phone's controls are put together from: buttons a finger can hit, what the view
//! shows and where it's from, and the small print on the map.

use super::*;

// ---- pictures on buttons

pub const RADAR: &str = "M12 21A9 9 0 1 1 21 12M12 16.6A4.6 4.6 0 1 1 16.6 12M12 12L18.6 5.4";
pub const CLOUD: &str = "M7 18.5H17A4 4 0 0 0 17.6 10.6A6 6 0 0 0 6.2 9.8A4.4 4.4 0 0 0 7 18.5Z";
pub const DROP: &str = "M12 3.5C12 3.5 6 10.2 6 14.8A6 6 0 0 0 18 14.8C18 10.2 12 3.5 12 3.5Z";
pub const AHEAD: &str = "M19.4 9.4A8 8 0 1 0 19.8 13.6M19.8 4.8V9.6H15M12 7.8V12.2L15 14.4";
pub const LAYERS: &str = "M12 4L21 9L12 14L3 9ZM3.6 13.6L12 18.3L20.4 13.6";
pub const HERE: &str =
    "M12 5.5A6.5 6.5 0 1 1 12 18.5A6.5 6.5 0 1 1 12 5.5ZM12 2V5.5M12 18.5V22M2 12H5.5M18.5 12H22M12 11.4A0.6 0.6 0 1 1 12 12.6A0.6 0.6 0 1 1 12 11.4Z";
pub const MORE: &str = "M5 7H19M5 12H19M5 17H19";
pub const CLOSE: &str = "M7 7L17 17M17 7L7 17";
pub const BACK: &str = "M14.5 5.5L8 12L14.5 18.5";
pub const ONWARD: &str = "M9.5 5.5L16 12L9.5 18.5";
pub const UP: &str = "M6 14.5L12 8.5L18 14.5";
pub const DOWN: &str = "M6 9.5L12 15.5L18 9.5";

pub fn icon(path: &'static str, color: Color) -> El {
    canvas(Shape::new().stroke_svg(path, 1.8, LineCap::Round, color)).size(24.0, 24.0)
}

/// The four things the map can show, one at a time.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Showing {
    Radar,
    Satellite,
    Rainfall,
    Forecast,
}

impl Showing {
    pub const ALL: [Self; 4] = [Self::Radar, Self::Satellite, Self::Rainfall, Self::Forecast];

    pub fn now(s: &State) -> Self {
        if s.forecast.on {
            Self::Forecast
        } else if s.rainfall.shown.is_some() {
            Self::Rainfall
        } else if s.is_satellite_view() {
            Self::Satellite
        } else {
            Self::Radar
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Radar => "Radar",
            Self::Satellite => "Satellite",
            Self::Rainfall => "Rainfall",
            Self::Forecast => "Forecast",
        }
    }

    pub fn picture(self) -> &'static str {
        match self {
            Self::Radar => RADAR,
            Self::Satellite => CLOUD,
            Self::Rainfall => DROP,
            Self::Forecast => AHEAD,
        }
    }

    pub fn show(self, s: &mut State) {
        s.close_menu();
        if Self::now(s) == self {
            return;
        }
        match self {
            Self::Radar => s.show_radar(),
            Self::Satellite => s.show_satellite(),
            Self::Rainfall => s.show_last_rainfall(),
            Self::Forecast => s.show_forecast(),
        }
    }

    /// Its tab's colour and that of what's on it. Forecasts are violet wherever they're named, as on the Mac.
    pub fn colors(self, t: Theme, on: bool) -> (Color, Color) {
        match self {
            _ if !on => (t.tint(0.0), t.soft()),
            Self::Forecast => (t.forecast(), Color::srgb(0xffffff)),
            _ => (t.tint(0.14), t.ink()),
        }
    }
}

// ---- buttons

pub const SIDE: f32 = 54.0;

/// Something to press, at least as large as a fingertip. The caller says how wide it is and what's in it.
pub fn touch(key: impl Into<String>, spoken: impl Into<String>) -> El {
    row().key(key.into()).role("button").label(spoken.into()).min_h(TOUCH).min_w(TOUCH).items_center().justify_center().focusable(true)
}

/// A button at the side of the map, with its name under its picture.
pub fn side(t: Theme, key: &'static str, name: &'static str, spoken: &'static str, picture: El) -> El {
    let named = text(name).font(bar_font(11.0, 600.0)).color(t.ink());
    let inside = col().items_center().child(picture).child(named);
    glass(t, touch(key, spoken).size(SIDE, SIDE).press(t.tint(0.1)).child(inside)).radius(16.0)
}

/// How many are on, for a corner of a button.
pub fn badge(count: usize) -> Option<El> {
    if count == 0 {
        return None;
    }
    let number = text(count.to_string()).font(TextStyle::new(11.0, 650.0)).color(Color::srgb(0xffffff));
    Some(row().h(18.0).min_w(18.0).px(5.0).items_center().justify_center().radius(9.0).fill(Color::srgb(menus::BADGE)).child(number))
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

/// What the view shows now, which opens the choice of others.
pub fn shows(s: &State) -> El {
    let (t, open) = (s.theme, s.is_open(Open::Fields));
    let name = shown_name(s);
    touch("shows", format!("Showing {name}. Choose something else"))
        .pl(12.0)
        .pr(4.0)
        .gap(2.0)
        .radius(12.0)
        .fill(t.tint(if open { 0.16 } else { 0.08 }))
        .press(t.tint(0.1))
        .on_press(|s: &mut State| toggle(s, Open::Fields))
        .child(text(name).font(bar_font(14.0, 600.0)).color(t.ink()).shrink().min_w(0.0).truncate())
        .child(icon(UP, t.soft()))
}

pub fn shown_name(s: &State) -> String {
    match Showing::now(s) {
        Showing::Forecast => s.forecast.field().short_name().to_owned(),
        Showing::Rainfall => format!("{} hours", s.rainfall.shown.map_or(24, Period::hours)),
        Showing::Satellite => s.layers.clouds.name().to_owned(),
        Showing::Radar => s.shown_product().name().to_owned(),
    }
}

/// One of a few to choose from.
pub fn chip(t: Theme, shown: impl Into<String>, spoken: &'static str, on: bool) -> El {
    touch(spoken, spoken)
        .role("radio")
        .checked(on)
        .min_h(44.0)
        .px(12.0)
        .radius(11.0)
        .fill(if on { t.chosen() } else { t.tint(0.0) })
        .press(t.tint(0.08))
        .child(text(shown.into()).font(bar_font(14.0, if on { 620.0 } else { 520.0 })).color(if on { t.ink() } else { t.soft() }))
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
