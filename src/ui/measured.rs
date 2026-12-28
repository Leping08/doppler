//! What was measured on the map, each on a card beside its marks: a distance, and what the rotation meter found.

use super::*;
use crate::rotation::{NEAREST_M, REACH_M, Reading, Report};

/// How far apart the measured points are, beside the second one and clear of the line.
pub fn distance_card(s: &State) -> El {
    const CLEAR: f32 = 14.0;
    let [w, h] = [220.0, 44.0].map(|side: f32| side * grown());
    let (t, layer) = (s.theme, el().key("measured").inert());
    let Some((from, to)) = s.measured() else { return layer };
    let ([_, from_y], [x, y]) = (s.camera.project(from, s.size), s.camera.project(to, s.size));
    let (metres, bearing) = geo::distance_bearing(from, to);
    if metres < 1.0 || !card::on_map(s, [x, y]) {
        return layer;
    }
    let mut detail = format!("{} {:.0}\u{b0}", geo::compass(bearing), bearing.round() % 360.0);
    if let Some(up) = dock::beam_m(s, to) {
        detail += &format!(" \u{b7} Beam {}", s.units.height(up));
    }
    let top = if y >= from_y { y + CLEAR } else { y - CLEAR - h };
    let [highest, lowest] = card::heights(s, h);
    let place = [(x - w / 2.0).clamp(0.0, card::furthest(s, w)), top.clamp(highest, lowest)];
    let words = col()
        .role("status")
        .h(h)
        .px(12.0)
        .items_center()
        .justify_center()
        .child(text(s.units.distance(metres)).font(sized(VALUE)).color(t.ink()))
        .child(text(detail).font(sized(SMALL)).color(t.soft()));
    card::put(t, layer, place, w, words)
}

/// What the rotation meter found, clear of its marks.
pub fn rotation_card(s: &State) -> El {
    const CLEAR: f32 = 20.0;
    let w = 250.0 * grown();
    let (t, layer) = (s.theme, el().key("rotation").inert());
    let Some((at, report)) = s.rotation_report() else { return layer };
    let [x, y] = s.camera.project(at, s.size);
    if !card::on_map(s, [x, y]) {
        return layer;
    }
    let (title, lines) = rotation_words(s, &report);
    let h = card::height(lines.len());
    let marks = s.couplet().map_or([y, y], |ends| ends.map(|end| s.camera.project(end, s.size)[1]));
    let (above, below) = (marks[0].min(marks[1]) - CLEAR - h, marks[0].max(marks[1]) + CLEAR);
    let [highest, lowest] = card::heights(s, h);
    let top = if below <= lowest || above < highest { below.min(lowest) } else { above };
    let left = (x - w / 2.0).clamp(0.0, card::furthest(s, w));
    card::put(t, layer, [left, top], w, card::words(t, title, lines))
}

/// The card's title, then its lines and whether each stands out.
fn rotation_words(s: &State, report: &Report) -> (String, Vec<(String, bool)>) {
    let none = |title: &str, why: String| (title.to_owned(), vec![(why, false)]);
    let couplet = match report.reading {
        Reading::Couplet(couplet) => couplet,
        Reading::Nothing => return none("No clear rotation here", format!("Nothing stands out within {}", s.units.distance(REACH_M))),
        Reading::TooFewEchoes => return none("No clear rotation here", "Too little echo to tell".to_owned()),
        Reading::TooClose => return none("Too close to the radar to tell", format!("Part of this area is within {} of it", s.units.distance(NEAREST_M))),
        Reading::Unfinished => return none("No full scan here yet", "Rotation can\u{2019}t be measured".to_owned()),
    };
    let sense = if couplet.cyclonic { "Cyclonic" } else { "Anticyclonic" };
    let up = s.sweep_height_m(couplet.middle().ground_m).map(|m| s.units.height(m));
    let mut lines = vec![(format!("{sense} \u{b7} Peaks {} apart", apart(s, couplet.apart_m, couplet.row_m)), false)];
    lines.extend(up.map(|up| (format!("Beam {up} above the radar"), false)));
    let correlation = report.correlation.map(|cc| format!(" \u{b7} Correlation {}", Product::Correlation.format(cc, s.units)));
    lines.push((format!("Scanned {}{}", clock(couplet.ms), correlation.unwrap_or_default()), false));
    if report.low_correlation {
        lines.push(("Low correlation here".to_owned(), true));
    }
    if couplet.unfolded {
        lines.push(("Less certain: velocities were dealiased".to_owned(), false));
    }
    lines.push(("An estimate from radar".to_owned(), false));
    (format!("Rotational velocity {}", s.units.wind(couplet.speed as f64)), lines)
}

/// A distance between gates, no finer than the rows are wide.
fn apart(s: &State, metres: f64, row_m: f64) -> String {
    const QUARTER_MILE: f64 = 402.336;
    if row_m < QUARTER_MILE { s.units.distance(metres) } else { format!("about {}", s.units.half_mile_distance(metres)) }
}
