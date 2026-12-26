//! The rainfall card: which period, what time it covers, its colours and the amount at the pointer.

use super::*;
use crate::rainfall::{BANDS, MM_PER_INCH, Reading, Total, View, band, example};

const W: f32 = 560.0;
pub const H: f32 = 96.0;
const PAD: f32 = 10.0;
const BAND_W: f32 = 24.0;
const CAVEAT: &str = "Estimates, weaker in mountains and far from radars. Snow counts as the water in it.";
const ELSEWHERE: &str = "Totals aren\u{2019}t available here, only in the lower 48 states and nearby.";

/// It sits over the dock at the left, where the warnings list leaves room for it.
pub fn card(s: &State, period: Period) -> El {
    let t = s.theme;
    let total = s.rainfall.total();
    let (words, color) = covering(s, period, total);
    let head = row()
        .w_full()
        .h(26.0)
        .gap(10.0)
        .items_center()
        .child(periods(t, period))
        .child(text(words).font(CLOCK).color(color))
        .child(spacer())
        .child(amount(s, total))
        .child(close(t));
    let view = total.map(|total| {
        let corner = |at: [f32; 2]| s.camera.unproject(at, s.size);
        total.between(corner([0.0; 2]), corner(s.size))
    });
    let (note, color) = note(s, total, view);
    let key = row().w_full().h(30.0).gap(12.0).items_center().child(scale(s, total)).child(text(note).font(SMALL).color(color).shrink().truncate());
    let last = if view == Some(View::NoData) { ELSEWHERE } else { CAVEAT };
    let content = col().role("group").label(period.name()).w(W).h(H).px(PAD).pt(7.0).gap(5.0).child(head).child(key).child(text(last).font(SMALL).color(t.soft()));
    let top = (s.window[1] - dock_h(s) - MARGIN - 2.0 - 8.0 - H).max(52.0);
    let card = solid(glass(t, content)).key("rainfall-card").on_wheel(|_: &mut State, _, _| true);
    el().key("rainfall-place").absolute(MARGIN, top).frame_motion(Anim::INSTANT).child(card)
}

/// Such as "24 hours to 8:00 AM".
fn span(period: Period, end_ms: i64, now: &jiff::Zoned) -> String {
    format!("{} hours to {}", period.hours(), clock_at(end_ms, now))
}

/// The time the total covers, or why there is none.
fn covering(s: &State, period: Period, total: Option<&Total>) -> (String, Color) {
    let t = s.theme;
    match (total, s.rainfall.link) {
        (Some(total), _) if s.rainfall.is_late() => {
            let age = (crate::recovery::now_ms() - total.end_ms) / 1000;
            (format!("{}, {}", span(period, total.end_ms, &jiff::Zoned::now()), ago(age)), t.amber())
        }
        (Some(total), _) => (span(period, total.end_ms, &jiff::Zoned::now()), t.ink()),
        (None, Link::Connecting) => (format!("Loading {} hours of rainfall", period.hours()), t.soft()),
        (None, Link::Offline) if !s.online() => ("Rainfall unavailable: offline".to_owned(), t.amber()),
        (None, Link::Offline) => ("Rainfall unavailable. Trying again.".to_owned(), t.amber()),
        (None, Link::Live) => ("No totals published in the past day".to_owned(), t.amber()),
    }
}

/// Beside the scale: that there's nothing to see, or else what the total was made from.
fn note(s: &State, total: Option<&Total>, view: Option<View>) -> (&'static str, Color) {
    let t = s.theme;
    let Some(total) = total else { return ("", t.soft()) };
    match (view, total.source) {
        (Some(View::Dry), _) => ("No rain in view", t.ink()),
        (Some(View::PartlyDry), _) => ("No rain where there are totals", t.ink()),
        (Some(View::NoData), _) => ("No totals here", t.amber()),
        (_, Source::Gauges) => ("From radar and rain gauges", t.soft()),
        (_, Source::FewGauges) => ("Early: fewer rain gauges", t.amber()),
        (_, Source::Radar) => ("Radar only, no rain gauges", t.amber()),
    }
}

/// What fell at the pointer.
fn amount(s: &State, total: Option<&Total>) -> El {
    let t = s.theme;
    let Some(total) = total else { return el() };
    let words = match s.pointer.map(|at| total.at(s.camera.unproject(at, s.size))) {
        None => return text("Point at the map").font(SMALL).color(t.soft()),
        Some(Reading::NoData) => "No data here".to_owned(),
        Some(Reading::Dry) => "No rain".to_owned(),
        Some(Reading::Rain(mm)) => s.units.rain(mm),
    };
    text(words).role("status").font(VALUE).color(t.ink())
}

fn periods(t: Theme, shown: Period) -> El {
    let mut group = row().key("periods").role("radiogroup").label("Rainfall period").padding(2.5).radius(8.0).fill(t.tint(0.05));
    for period in Period::ALL {
        let on = period == shown;
        group = group.child(
            row()
                .key(period.name())
                .role("radio")
                .label(period.name())
                .checked(on)
                .h(21.0)
                .px(8.0)
                .items_center()
                .radius(6.0)
                .fill(if on { t.chosen() } else { t.tint(0.0) })
                .hover(t.tint(if on { 0.0 } else { 0.04 }))
                .focusable(true)
                .on_press(move |s: &mut State| s.show_rainfall(period))
                .child(text(format!("{} hr", period.hours())).font(CONTROL).color(if on { t.ink() } else { t.soft() })),
        );
    }
    group
}

fn close(t: Theme) -> El {
    let cross = Shape::new().stroke(vec![[1.5, 1.5], [7.5, 7.5]], 1.4, t.soft()).stroke(vec![[7.5, 1.5], [1.5, 7.5]], 1.4, t.soft());
    row()
        .key("rainfall-close")
        .role("button")
        .label("Back to the radar")
        .help("Back to the radar")
        .size(22.0, 22.0)
        .items_center()
        .justify_center()
        .radius(6.5)
        .hover(t.tint(0.07))
        .focusable(true)
        .on_press(State::hide_rainfall)
        .child(canvas(cross).size(9.0, 9.0))
}

/// Each band's colour and where it starts, with a mark at the pointer's.
fn scale(s: &State, total: Option<&Total>) -> El {
    let unit = s.units.rain(MM_PER_INCH).split(' ').next_back().unwrap_or_default().to_owned();
    let depths: Vec<_> = BANDS.iter().map(|(inches, color)| (s.units.rain(inches * MM_PER_INCH), *color)).collect();
    let marked = s.pointer.zip(total).and_then(|(at, total)| match total.at(s.camera.unproject(at, s.size)) {
        // Less than the first band is at its start.
        Reading::Rain(mm) => Some(band(mm).unwrap_or(0)),
        _ => None,
    });
    bands(s.theme, &depths, unit, marked)
}

/// Depths in words and the colour from each to the next. `marked` is the band at the pointer.
pub fn bands(t: Theme, depths: &[(String, [u8; 4])], unit: String, marked: Option<usize>) -> El {
    let width = BAND_W * depths.len() as f32;
    let mut bar = row().key("bands").absolute(0.0, 4.0).w(width).h(9.0).clip_rounded(4.0);
    let unit = row().key("unit").absolute(width + 6.0, 1.5).child(text(unit).font(SMALL).color(t.soft()));
    let mut scale = el().key("rainfall-scale").inert().w(width + 26.0).h(30.0).child(unit);
    for (i, (depth, [r, g, b, a])) in depths.iter().enumerate() {
        bar = bar.child(el().w(BAND_W).h(9.0).fill(rgb([*r, *g, *b]).alpha(*a as f32 / 255.0)));
        scale = scale.child(row().key(format!("depth-{i}")).absolute(i as f32 * BAND_W, 16.0).child(text(short(depth)).font(TICK).color(t.soft())));
    }
    scale = scale.child(bar);
    if let Some(i) = marked {
        let marker = el().w(3.0).h(17.0).radius(1.5).fill(t.ink()).outline(1.5, 0.0, t.surface());
        scale = scale.child(marker.key("depth").absolute((i as f32 + 0.5) * BAND_W - 1.5, 0.0).frame_motion(Anim::INSTANT));
    }
    scale
}

/// A depth without its unit or idle zeros: "0.5" from "0.50 in".
fn short(depth: &str) -> String {
    let number = depth.split(' ').next().unwrap_or_default();
    if number.contains('.') { number.trim_end_matches('0').trim_end_matches('.').to_owned() } else { number.to_owned() }
}

/// The loop is the radar's. A total comes once an hour, so there's nothing to play.
pub fn instead_of_timeline(t: Theme) -> El {
    let words = "Radar hidden while rainfall is on. Choose a product to bring it back.";
    row().key("timeline").w_full().h(28.0).px(8.0).items_center().child(text(words).font(SMALL).color(t.soft()))
}

/// A made-up storm ashore near the radar, whose total ended so many hours ago.
pub fn scene(s: &mut State, source: Source, hours_ago: i64) {
    const HOUR: i64 = 3600 * 1000;
    s.site = geo::site("KJAX").expect("KJAX is embedded");
    let end = (crate::recovery::now_ms() / HOUR - hours_ago) * HOUR;
    let camera = geo::Camera::around(s.site.at, 210_000.0, [1280.0, 820.0]);
    s.show_example_rainfall(example(Period::ThreeDays, source, s.site.at, end), camera);
    (s.warnings, s.warnings_link) = (std::sync::Arc::new(crate::alerts::examples()), Link::Live);
    s.pointer = Some([640.0, 330.0]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_total_says_when_it_ends_and_the_day_unless_that_is_today() {
        let now: jiff::Zoned = "2026-12-26T09:20[America/New_York]".parse().unwrap();
        let end = |time: &str| time.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        assert_eq!(span(Period::Day, end("2026-12-26T13:00:00Z"), &now), "24 hours to 8:00 AM");
        assert_eq!(span(Period::ThreeDays, end("2026-12-26T03:00:00Z"), &now), "72 hours to Fri 10:00 PM");
    }

    #[test]
    fn no_state_of_the_feed_reads_like_another() {
        let mut s = State::new();
        s.rainfall.shown = Some(Period::Day);
        let said = [Link::Connecting, Link::Offline, Link::Live].map(|link| {
            s.rainfall.link = link;
            covering(&s, Period::Day, None).0
        });
        assert!(said[0].contains("Loading") && said[1].contains("unavailable") && said[2].contains("No totals"));
        scene(&mut s, Source::Radar, 9);
        let (words, _) = covering(&s, Period::ThreeDays, s.rainfall.total());
        assert!(words.ends_with("9 hr ago") || words.ends_with("10 hr ago"), "{words}");
        assert!(note(&s, s.rainfall.total(), Some(View::Rain)).0.contains("no rain gauges"));
    }

    #[test]
    fn depths_on_the_scale_are_short() {
        assert_eq!(["0.50 in", "0.01 in", "1.0 in", "10 in", "102 mm"].map(short), ["0.5", "0.01", "1", "10", "102"]);
    }
}
