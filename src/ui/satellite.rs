//! What the satellite clouds on show are, or why there are none, the key to their colours, the choice of picture, and
//! the bar of the satellite's own view.

use rune::{Drag, Phase};

use super::*;
use crate::layers::CLOUD_SOLIDITY;
use crate::satellite::kind::Kind;
use crate::satellite::{Dark, Origin, Status};

const KEY_W: f32 = 176.0;
pub const KEY_H: f32 = 38.0;

/// The words, and whether they tell of trouble.
pub fn note(s: &State) -> Option<(String, bool)> {
    let status = s.satellite_status()?;
    let trouble = !matches!(status, Status::Shown { dark: Dark::None | Dark::Some, .. } | Status::Loading);
    Some((words(s.layers.clouds, status, s.layers.radar && s.shown_ms().is_some()), trouble))
}

/// `scanned` says whether there's a radar scan to set the clouds against.
fn words(kind: Kind, status: Status, scanned: bool) -> String {
    let (name, plain) = match kind {
        Kind::Infrared => ("Infrared clouds", "infrared clouds"),
        Kind::WaterVapor => ("Water vapor", "water vapor"),
        Kind::StormTops => ("Storm tops", "storm tops"),
        Kind::TrueColor => ("True color", "true color"),
        Kind::Visible => ("Visible clouds", "visible clouds"),
    };
    match status {
        Status::Shown { dark: Dark::All, .. } if !kind.has_night() => "Too dark for visible clouds. Choose Infrared in Layers.".to_owned(),
        Status::Shown { ms, behind_ms, partial, dark, origin, between } => {
            let gap = behind_ms.map(|gap| (gap.abs() + 30_000) / 60_000).unwrap_or_default();
            let when = match behind_ms {
                None => String::new(),
                Some(_) if !scanned => format!(", {gap} min ago"),
                Some(behind) => format!(", {gap} min {} the radar", if behind > 0 { "before" } else { "after" }),
            };
            // By night it's another picture, and is called what it is.
            let name = if kind.has_night() && dark == Dark::All { "Infrared clouds" } else { name };
            // No one took a picture of clouds on their way between two, so they have no time of their own.
            let first = if between { format!("{name}, estimated between pictures") } else { format!("{name} from {}{when}", clock(ms)) };
            std::iter::once(first).chain(remarks(kind, partial, dark, origin).map(str::to_owned)).collect::<Vec<_>>().join(" \u{b7} ")
        }
        Status::Loading => format!("Loading {plain}"),
        Status::Offline => format!("No {plain} while offline"),
        Status::Failing => format!("{name} unavailable. Trying again."),
        Status::Beyond => format!("No {plain} for this area"),
        Status::NoneThen => format!("No {plain} from around this time"),
        Status::Held => format!("Press play to load the past hour of {plain}"),
    }
}

/// What to know about a picture besides its name and time.
fn remarks(kind: Kind, partial: bool, dark: Dark, origin: Origin) -> impl Iterator<Item = &'static str> {
    let night = kind.has_night() && dark == Dark::All;
    let all = [
        (night, if kind == Kind::TrueColor { "Too dark for true color" } else { "Too dark for storm tops" }),
        (dark == Dark::Some && kind.has_night(), "Infrared where it's dark"),
        (dark == Dark::Some && !kind.has_night(), "Too dark where striped"),
        (partial, "Not all of this view"),
        (origin == Origin::NowCoast, if kind == Kind::TrueColor && !night { "Backup source, without color" } else { "Backup source, less sharp" }),
    ];
    all.into_iter().filter(|remark| remark.0).map(|remark| remark.1)
}

/// The bar of the satellite's view: the clouds' hour, then which picture they are, what its colours mean and what to know
/// about it.
pub fn dock(s: &State) -> El {
    let (words, trouble) = about(s);
    let words =
        text(words).key("about-clouds").font(SMALL).color(if trouble { s.theme.amber() } else { s.theme.soft() }).wrap().shrink().min_w(0.0).role("status");
    dock::bar(s, "Satellite clouds", taken(s), menus::shows(s), row().gap(20.0).items_center().children(scale(s)).child(words))
}

/// When the picture on show was taken, and how long ago.
fn taken(s: &State) -> Option<El> {
    /// The satellites' slowest pictures can be a little past 20 minutes old when the next comes.
    const OLD_SECONDS: i64 = 30 * 60;
    let Some(Status::Shown { ms, .. }) = s.satellite_status() else { return None };
    let age = (crate::recovery::now_ms() - ms).max(0) / 1000;
    let color = if s.is_at_newest() && age < OLD_SECONDS { s.theme.soft() } else { s.theme.amber() };
    Some(dock::time_button(s, ms, ago(age), color))
}

/// The words for a bar that already has the picture's name and time, and whether they tell of trouble.
pub fn about(s: &State) -> (String, bool) {
    let kind = s.layers.clouds;
    match s.satellite_status() {
        Some(Status::Shown { .. }) if !s.is_online() => ("Offline. These are the last that came.".to_owned(), true),
        Some(Status::Shown { .. }) if s.are_clouds_failing() => ("Newer pictures unavailable. Trying again.".to_owned(), true),
        Some(Status::Shown { dark: Dark::All, .. }) if !kind.has_night() => ("Too dark for visible clouds. Infrared shows them at night.".to_owned(), true),
        Some(Status::Shown { partial, dark, origin, between, .. }) => {
            let remarks =
                between.then_some("Estimated between pictures").into_iter().chain(remarks(kind, partial, dark, origin)).collect::<Vec<_>>().join(" \u{b7} ");
            (if remarks.is_empty() { meaning(kind).to_owned() } else { remarks }, dark == Dark::All)
        }
        _ => note(s).unwrap_or_default(),
    }
}

pub fn meaning(kind: Kind) -> &'static str {
    match kind {
        Kind::Infrared => "Temperature of cloud tops, not rain",
        Kind::WaterVapor => "Moisture a few miles up",
        Kind::StormTops => "The coldest cloud tops in color, not rain",
        Kind::TrueColor => "Clouds in sunlight, as seen from space",
        Kind::Visible => "Clouds in sunlight, in black and white",
    }
}

/// The key's colour for a measurement. It thins as the clouds do, so that it still looks as they do on the map.
pub fn shade(s: &State, value: f32) -> Color {
    let [r, g, b, a] = s.layers.clouds.key_color(s.theme, value);
    rgb([r, g, b]).alpha(a as f32 / 255.0 * s.layers.cloud_opacity())
}

/// The key on a surface of its own.
pub fn key(s: &State) -> Option<El> {
    let place = row().key("satellite-key").label(meaning(s.layers.clouds)).h(KEY_H).px(13.0).items_center().child(scale(s)?);
    Some(glass(s.theme, place).radius(13.0))
}

/// What the colours mean, with a mark at the pointer's. Visible clouds look like clouds.
pub fn scale(s: &State) -> Option<El> {
    const STEPS: usize = 88;
    let t = s.theme;
    let kind = s.layers.clouds;
    let (from, to) = kind.key()?;
    if !matches!(s.satellite_status(), Some(Status::Shown { .. })) {
        return None;
    }
    let mut bar = row().key("bar").absolute(0.0, 5.0).w(KEY_W).h(8.0).clip_rounded(4.0);
    for i in 0..STEPS {
        bar = bar.child(el().w(KEY_W / STEPS as f32).h(8.0).fill(shade(s, from + (to - from) * (i as f32 + 0.5) / STEPS as f32)));
    }
    let mut scale = el().w(KEY_W).h(KEY_H - 8.0).child(bar);
    for (at, mark) in kind.marks(s.units) {
        let x = (at - from) / (to - from) * KEY_W;
        scale = scale.child(
            row()
                .key(mark.clone())
                .absolute(x - 30.0, 16.0)
                .w(60.0)
                .justify_center()
                .child(text(mark).font(TextStyle { size: sized(TICK).size.min(12.0), ..TICK }).color(t.soft())),
        );
    }
    if let Some(along) = s.cloud_at_pointer().and_then(|code| kind.along_key(code)) {
        let marker = el().w(3.0).h(14.0).radius(1.5).fill(t.ink()).outline(1.5, 0.0, t.surface());
        scale = scale.child(marker.key("cloud-marker").absolute(along * KEY_W - 1.5, 2.0).frame_motion(Anim::INSTANT));
    }
    Some(scale)
}

/// What sets how solid the clouds are, for every kind of them: this tall, with a line and a knob on it.
pub fn slider(s: &State, tall: f32, line: f32, knob: f32) -> El {
    const STEP: f32 = 0.05;
    let (t, share) = (s.theme, s.layers.cloud_share());
    let part = |share: f32, shade: f32| el().grow(share).h(line).radius(line / 2.0).fill(t.tint(shade)).inert();
    let grip = el().size(knob, knob).radius(knob / 2.0).fill(t.ink()).inert();
    let (least, most) = (*CLOUD_SOLIDITY.start() as f64, *CLOUD_SOLIDITY.end() as f64);
    row()
        .key("cloud-solidity")
        .role("slider")
        .label("How solid the clouds are")
        .range_value(s.layers.cloud_solidity as f64, least, most)
        .h(tall)
        .items_center()
        .focusable(true)
        .frame_motion(Anim::INSTANT)
        .on_step(|s: &mut State, by, _| s.layers.set_cloud_share(s.layers.cloud_share() + by as f32 * STEP))
        // A finger going up or down on it scrolls the list it's in.
        .touch_drag_axis(true)
        .on_drag(move |s: &mut State, d, tx| {
            tx.instant();
            drag(s, d, knob);
        })
        .child(part(share, 0.42))
        .child(grip)
        .child(part(1.0 - share, 0.14))
}

fn drag(s: &mut State, d: &mut Drag, knob: f32) {
    if d.phase == Phase::Down {
        d.data = s.layers.cloud_solidity as f32;
    }
    // Until a finger moves or lifts, it may be about to scroll.
    let undecided = d.phase == Phase::Down && d.touch();
    s.clouds_held = d.phase != Phase::Up && !undecided;
    if d.escaped() {
        s.layers.cloud_solidity = d.data as u8;
    } else if !undecided && !d.cancelled() {
        s.layers.set_cloud_share((d.x - knob / 2.0) / (d.w - knob));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(behind: Option<i64>, partial: bool, dark: Dark, origin: Origin) -> Status {
        Status::Shown { ms: 0, behind_ms: behind.map(|m| m * 60_000), partial, dark, origin, between: false }
    }

    #[test]
    fn clouds_between_two_pictures_never_pass_for_one() {
        let between = Status::Shown { ms: 0, behind_ms: Some(6 * 60_000), partial: false, dark: Dark::Some, origin: Origin::Files, between: true };
        assert_eq!(words(Kind::TrueColor, between, true), "True color, estimated between pictures \u{b7} Infrared where it's dark");
        assert!(!words(Kind::Infrared, between, true).contains(&clock(0)));
    }

    #[test]
    fn a_gap_between_the_clouds_and_the_radar_is_put_into_words() {
        let words = |behind, partial, scanned| words(Kind::Infrared, shown(behind, partial, Dark::None, Origin::Files), scanned);
        assert!(!words(None, false, true).contains("min"));
        assert!(words(Some(12), false, true).ends_with(", 12 min before the radar"));
        assert!(words(Some(-5), false, true).ends_with(", 5 min after the radar"));
        assert!(words(Some(12), true, false).ends_with(", 12 min ago \u{b7} Not all of this view"));
    }

    #[test]
    fn night_and_a_backup_picture_are_said_plainly() {
        let words = |dark, origin| words(Kind::Visible, shown(None, false, dark, origin), true);
        assert_eq!(words(Dark::All, Origin::Files), "Too dark for visible clouds. Choose Infrared in Layers.");
        assert!(words(Dark::Some, Origin::Files).ends_with("Too dark where striped"));
        assert!(words(Dark::None, Origin::NowCoast).ends_with("less sharp"));
        assert_eq!(Kind::Visible.next(), Kind::Infrared, "as the note promises");
    }

    #[test]
    fn a_picture_that_turns_to_infrared_at_night_says_so() {
        for (kind, plain) in [(Kind::TrueColor, "true color"), (Kind::StormTops, "storm tops")] {
            let words = |dark, origin| words(kind, shown(None, false, dark, origin), true);
            let night = words(Dark::All, Origin::Files);
            assert!(night.starts_with("Infrared clouds from") && night.ends_with(&format!("Too dark for {plain}")), "{night}");
            assert!(words(Dark::Some, Origin::Files).ends_with("Infrared where it's dark"));
            assert!(!words(Dark::None, Origin::Files).contains("nfrared"));
        }
        assert!(words(Kind::TrueColor, shown(None, false, Dark::None, Origin::NowCoast), true).ends_with("without color"));
    }

    #[test]
    fn every_picture_and_every_trouble_says_which_picture_it_means() {
        for kind in Kind::ALL {
            for status in [Status::Loading, Status::Offline, Status::Failing, Status::Beyond, Status::NoneThen, shown(None, false, Dark::None, Origin::Files)] {
                let words = words(kind, status, true).to_lowercase();
                assert!(words.contains(&kind.name().to_lowercase()), "{words}");
                assert!(!words.contains("clear"), "{words}");
            }
        }
    }
}
