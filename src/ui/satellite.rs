//! What the satellite clouds on show are, or why there are none, the key to their colours, and the
//! choice of picture.

use super::*;
use crate::satellite::kind::Kind;
use crate::satellite::{Dark, Origin, Status};

const KEY_W: f32 = 176.0;
pub const KEY_H: f32 = 38.0;

/// The words, and whether they tell of trouble.
pub fn note(s: &State) -> Option<(String, bool)> {
    let status = s.satellite_status()?;
    let trouble = !matches!(status, Status::Shown { dark: Dark::None | Dark::Some, .. } | Status::Loading);
    Some((words(s.layers.clouds, status, s.shown_ms().is_some()), trouble))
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
        Status::Shown { dark: Dark::All, .. } if !kind.has_night() => "Too dark for visible clouds. Press E for infrared.".to_owned(),
        Status::Shown { ms, behind_ms, partial, dark, origin } => {
            let gap = behind_ms.map(|gap| (gap.abs() + 30_000) / 60_000).unwrap_or_default();
            let when = match behind_ms {
                None => String::new(),
                Some(_) if !scanned => format!(", {gap} min ago"),
                Some(behind) => format!(", {gap} min {} the radar", if behind > 0 { "before" } else { "after" }),
            };
            // By night it's another picture, and is called what it is.
            let night = kind.has_night() && dark == Dark::All;
            let mut words = format!("{} from {}{when}", if night { "Infrared clouds" } else { name }, clock(ms));
            for (is, more) in [
                (night, if kind == Kind::TrueColor { "Too dark for true color" } else { "Too dark for storm tops" }),
                (dark == Dark::Some && kind.has_night(), "Infrared where it's dark"),
                (dark == Dark::Some && !kind.has_night(), "Too dark where striped"),
                (partial, "Not all of this view"),
                (origin == Origin::NowCoast, if kind == Kind::TrueColor && !night { "Backup source, without color" } else { "Backup source, less sharp" }),
            ] {
                if is {
                    words += &format!(" \u{b7} {more}");
                }
            }
            words
        }
        Status::Loading => format!("Loading {plain}"),
        Status::Offline => format!("No {plain} while offline"),
        Status::Failing => format!("{name} unavailable. Trying again."),
        Status::Beyond => format!("No {plain} for this area"),
        Status::NoneThen => format!("No {plain} from around this time"),
    }
}

/// What the colours mean, with a mark at the pointer's. Visible clouds look like clouds.
pub fn key(s: &State) -> Option<El> {
    const STEPS: usize = 88;
    let t = s.theme;
    let kind = s.layers.clouds;
    let (from, to) = kind.key()?;
    if !matches!(s.satellite_status(), Some(Status::Shown { .. })) {
        return None;
    }
    let mut bar = row().key("bar").absolute(0.0, 5.0).w(KEY_W).h(8.0).clip_rounded(4.0);
    for i in 0..STEPS {
        let [r, g, b, a] = kind.key_color(t, from + (to - from) * (i as f32 + 0.5) / STEPS as f32);
        bar = bar.child(el().w(KEY_W / STEPS as f32).h(8.0).fill(rgb([r, g, b]).alpha(a as f32 / 255.0)));
    }
    let title = if kind == Kind::WaterVapor { "Moisture a few miles up" } else { "Temperature of cloud tops" };
    let mut scale = el().w(KEY_W).h(KEY_H - 8.0).child(bar);
    for (at, mark) in kind.marks(s.units) {
        let x = (at - from) / (to - from) * KEY_W;
        scale = scale.child(row().key(mark.clone()).absolute(x - 30.0, 16.0).w(60.0).justify_center().child(text(mark).font(TICK).color(t.soft())));
    }
    if let Some(along) = s.cloud_at_pointer().and_then(|code| kind.along_key(code)) {
        let marker = el().w(3.0).h(14.0).radius(1.5).fill(t.ink()).outline(1.5, 0.0, t.surface());
        scale = scale.child(marker.key("cloud-marker").absolute(along * KEY_W - 1.5, 2.0).frame_motion(Anim::INSTANT));
    }
    let place = row().key("satellite-key").label(title).h(KEY_H).px(13.0).items_center().child(scale);
    Some(glass(t, place).radius(13.0))
}

/// The kinds of picture, to choose one from: those that work day and night, then those that need the sun.
pub fn kinds(s: &State) -> El {
    let t = s.theme;
    let mut group = col().key("cloud-kinds").role("radiogroup").label("Cloud picture").w_full().padding(2.5).gap(1.0).radius(8.0).fill(t.tint(0.05));
    for by_day in [false, true] {
        let some = Kind::ALL.into_iter().filter(|k| k.needs_sun() == by_day);
        group = group.child(some.fold(row().w_full(), |line, kind| line.child(choice(s, kind))));
    }
    let key = Command::NextClouds.key().unwrap_or_default().to_uppercase();
    row().w_full().px(10.0).pb(6.0).gap(9.0).items_center().child(group.shrink()).child(text(key).font(SMALL).color(t.soft()))
}

fn choice(s: &State, kind: Kind) -> El {
    let (t, on) = (s.theme, s.layers.clouds == kind);
    row()
        .key(kind.name())
        .role("radio")
        .label(kind.name())
        .checked(on)
        .h(23.0)
        .grow(1.0)
        .justify_center()
        .items_center()
        .radius(6.0)
        .fill(if on { t.chosen() } else { t.tint(0.0) })
        .hover(t.tint(if on { 0.0 } else { 0.04 }))
        .focusable(true)
        .on_press(move |s: &mut State| s.show_clouds(kind))
        .child(text(kind.name()).font(CONTROL).color(if on { t.ink() } else { t.soft() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(behind: Option<i64>, partial: bool, dark: Dark, origin: Origin) -> Status {
        Status::Shown { ms: 0, behind_ms: behind.map(|m| m * 60_000), partial, dark, origin }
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
        assert_eq!(words(Dark::All, Origin::Files), "Too dark for visible clouds. Press E for infrared.");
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
