//! Wildfires' names on the map, the card for the one selected, and what the layer has to say for itself.

use super::*;
use crate::fires::{Fire, Outlines, Size, Trouble};
use crate::recovery::now_ms;

const DAY_MS: i64 = 24 * 60 * 60_000;
/// How far a mark reaches on the screen.
const MARK: f32 = 12.0;

/// The fire whose mark is at a point on the map.
pub fn fire_at(s: &State, [x, y]: [f32; 2]) -> Option<&Fire> {
    let away = |fire: &Fire| {
        let at = s.camera.project(fire.at, s.size);
        (at[0] - x).hypot(at[1] - y)
    };
    marked(s).map(|fire| (fire, away(fire))).filter(|(_, away)| *away < super::reach(MARK)).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(fire, _)| fire)
}

/// The fire that burned the ground at a point on the map.
pub fn burned_at(s: &State, at: geo::Point) -> Option<&Fire> {
    if !s.layers.fires {
        return None;
    }
    let burned = s.fires.burned.iter().find(|burned| burned.contains(at))?;
    s.fires.list.iter().find(|fire| fire.id == burned.id)
}

/// The fires with a mark, whether or not it's in view.
fn marked(s: &State) -> impl Iterator<Item = &Fire> {
    let shown = if s.layers.fires { s.fires.marked(s.camera) } else { &[] };
    // One selected keeps its mark however far out the map goes.
    let selected = s.selected_fire().filter(|fire| shown.iter().all(|other| other.id != fire.id));
    shown.iter().chain(selected)
}

/// Writes each fire's name beside its mark where there's room, once the map is close, and marks both as `taken`.
pub fn names(s: &State, taken: &mut Vec<[f32; 4]>) -> El {
    /// How much closer than its mark a fire's name needs the map to be.
    const CLOSER: f64 = 0.8;
    const NEAREST_COUNTRY: f64 = 14.2;
    let t = s.theme;
    let mut layer = el().key("fires").absolute(0.0, 0.0).w_full().h_full().inert();
    let on_map = |[x, y]: [f32; 2]| card::on_map(s, [x, y]);
    let shown: Vec<(&Fire, [f32; 2])> = marked(s).map(|fire| (fire, s.camera.project(fire.at, s.size))).filter(|(_, at)| on_map(*at)).collect();
    taken.extend(shown.iter().map(|(_, [x, y])| [x - MARK, y - MARK, x + MARK, y + MARK]));
    for (fire, [x, y]) in shown {
        let selected = s.fires.selected.as_ref() == Some(&fire.id);
        if !selected && s.camera.zoom < (fire.least_zoom() + CLOSER).max(NEAREST_COUNTRY) {
            continue;
        }
        let w = fire.name.chars().count() as f32 * 6.4 + 4.0;
        let sides = [x + MARK, x - MARK - w].map(|left| [left, y - 8.0, left + w, y + 8.0]);
        let Some(place) = sides.into_iter().find(|side| !taken.iter().any(|t| overlap(*side, *t))) else { continue };
        taken.push(place);
        let name = text(fire.name.clone())
            .label(format!("Wildfire {}", fire.name))
            .key(format!("fire-{}", fire.id))
            .font(NAMES)
            .color(t.fire())
            .text_stroke(2.0, t.name_halo());
        let name = name.absolute((place[0] + 2.0).round(), (y - 8.0).round());
        layer = layer.child(name.frame_motion(Anim::INSTANT).transition(Transition::none()));
    }
    layer
}

/// What's reported of the selected fire, clear of its mark.
pub fn card(s: &State) -> El {
    let w = card::wide(310.0);
    let (t, layer) = (s.theme, el().key("fire-card").inert());
    let Some(fire) = s.selected_fire() else { return layer };
    let lines = about(s, fire, now_ms());
    let size = [w, card::height(lines.len())];
    let at = s.camera.project(fire.at, s.size);
    let place = if card::on_map(s, at) {
        beside(s, at, size)
    } else if s.fires.burned_by(fire).is_some_and(|burned| in_view(s, burned.bounds)) {
        // Close up, only some of the ground it burned may be in view.
        [(card::furthest(s, w) / 2.0).round(), card::heights(s, size[1])[0]]
    } else {
        return layer;
    };
    let heading = if fire.name.ends_with("Complex") || fire.name.ends_with("Fire") { fire.name.clone() } else { format!("{} Fire", fire.name) };
    card::put(t, layer, place, w, card::words(t, heading, lines))
}

fn in_view(s: &State, corners: [geo::Point; 2]) -> bool {
    let [[left, top], [right, bottom]] = corners.map(|corner| s.camera.project(corner, s.size));
    overlap([left, top, right, bottom], [0.0, 0.0, s.size[0], s.size[1]])
}

/// Below a mark if there's room, else above it or to a side.
fn beside(s: &State, [x, y]: [f32; 2], [w, h]: [f32; 2]) -> [f32; 2] {
    const CLEAR: f32 = 20.0;
    let ([highest, lowest], furthest) = (card::heights(s, h), card::furthest(s, w));
    let places = [[x - w / 2.0, y + CLEAR], [x - w / 2.0, y - CLEAR - h], [x + CLEAR, y - h / 2.0], [x - CLEAR - w, y - h / 2.0]];
    let places = places.map(|[left, top]| [left.clamp(0.0, furthest).round(), top.clamp(highest, lowest).round()]);
    let clear = |[left, top]: &[f32; 2]| !overlap([*left, *top, left + w, top + h], [x - MARK, y - MARK, x + MARK, y + MARK]);
    // On a phone there may be no room clear of the mark, which then shows best at the card's edge.
    let aside = |[left, top]: [f32; 2]| ((left + w / 2.0 - x) / w).abs().max(((top + h / 2.0 - y) / h).abs());
    places.into_iter().find(clear).or_else(|| places.into_iter().filter(|_| phone::is_on()).max_by(|a, b| aside(*a).total_cmp(&aside(*b)))).unwrap_or(places[0])
}

/// The card's lines, and whether each stands out.
fn about(s: &State, fire: &Fire, now_ms: i64) -> Vec<(String, bool)> {
    let size = match fire.size {
        Size::Unknown => "Size not reported".to_owned(),
        Size::WhenFound(acres) => format!("{} when found", s.units.area(acres)),
        Size::Now(acres) => s.units.area(acres),
    };
    let contained = fire.contained.map_or("containment not reported".to_owned(), |percent| format!("{percent:.0}% contained"));
    let mut lines = vec![(format!("{size}, {contained}"), true)];
    lines.extend((!fire.place.is_empty()).then(|| (fire.place.clone(), false)));
    lines.extend(fire.found_ms.map(|ms| (format!("Started {}", day(ms, now_ms)), false)));
    // Two days without a word is long for a fire that's growing.
    lines.push(match fire.report_ms {
        Some(ms) => (format!("Last report {}", day(ms, now_ms)), now_ms - ms > 2 * DAY_MS),
        None => ("No report since it was found".to_owned(), false),
    });
    lines.push(match (s.fires.burned_by(fire), s.fires.outlines) {
        (Some(burned), _) => (burned.ms.map_or("Burned area shown, with no date".to_owned(), |ms| format!("Burned area mapped {}", day(ms, now_ms))), false),
        (None, Outlines::Here) => ("No map of its burned area".to_owned(), false),
        (None, Outlines::Loading) => ("Loading its burned area".to_owned(), false),
        (None, Outlines::Failed) => ("Its burned area couldn\u{2019}t be loaded".to_owned(), true),
    });
    lines.push(("From the National Interagency Fire Center".to_owned(), false));
    lines.push(("Local officials decide evacuations. Check with them".to_owned(), true));
    lines
}

/// A day, and how long ago that was: "Dec 24, 2 days ago".
fn day(ms: i64, now_ms: i64) -> String {
    let zoned = |ms| jiff::Timestamp::from_millisecond(ms).unwrap_or_default().to_zoned(jiff::tz::TimeZone::system());
    let (then, now) = (zoned(ms), zoned(now_ms));
    let date = then.strftime(if then.year() == now.year() { "%b %-d" } else { "%b %-d, %Y" }).to_string();
    match (now.date() - then.date()).get_days() {
        ..=0 => format!("today at {}", then.strftime("%-I:%M %p")),
        1 => format!("yesterday at {}", then.strftime("%-I:%M %p")),
        days => format!("{date}, {days} days ago"),
    }
}

/// Says when there are no fires, or none are known, or some wait for the map to come closer. Whether it's a warning comes with it.
pub fn note(s: &State, now_ms: i64) -> Option<(String, bool)> {
    if !s.layers.fires {
        return None;
    }
    let now = jiff::Timestamp::from_millisecond(now_ms).unwrap_or_default().to_zoned(jiff::tz::TimeZone::system());
    let clock = |ms| crate::units::clock(jiff::Timestamp::from_millisecond(ms).unwrap_or_default(), &now);
    match s.fires.trouble(now_ms) {
        Some(Trouble::Loading) => return Some(("Loading wildfires".to_owned(), false)),
        Some(Trouble::Unavailable) => return Some(("Wildfires unavailable. Trying again.".to_owned(), true)),
        Some(Trouble::OldSince(ms)) => return Some((format!("Wildfires as of {}. Trying again.", clock(ms)), true)),
        None => {}
    }
    if s.fires.list.is_empty() {
        return Some(("No current US wildfires reported".to_owned(), false));
    }
    if s.fires.outlines == Outlines::Failed {
        return Some(("Wildfires\u{2019} burned areas unavailable. Trying again.".to_owned(), true));
    }
    if s.forecast.on {
        return Some(("Wildfires are those burning now".to_owned(), false));
    }
    let shown = s.fires.marked(s.camera).len();
    let hidden = s.fires.list[shown..].iter().filter(|fire| card::on_map(s, s.camera.project(fire.at, s.size))).count();
    match hidden {
        0 => None,
        1 => Some(("1 more wildfire here. Zoom in to see it".to_owned(), false)),
        _ => Some((format!("{hidden} more wildfires here. Zoom in to see them"), false)),
    }
}

// ---- states for headless snapshots

/// Made-up fires in Colorado, with the card open on the largest.
pub fn scene(s: &mut State) {
    s.fires.stage();
    s.layers.fires = true;
    s.fires.selected = s.fires.list.first().map(|fire| fire.id.clone());
    s.size = [1280.0, 820.0];
    s.site = geo::site("KPUX").expect("KPUX is embedded");
    s.camera = geo::Camera::around(geo::Point::from_lat_lon(38.42, -105.3), 75_000.0, s.size);
    s.warnings.stage(Vec::new());
}

/// The same under the example forecast's smoke.
pub fn scene_smoke(s: &mut State) {
    forecast::scene_smoke(s, crate::forecast::field::Field::Smoke);
    s.fires.stage();
    s.layers.fires = true;
}

pub fn scene_national(s: &mut State) {
    s.fires.stage();
    s.layers.fires = true;
    (s.national, s.camera) = (true, geo::country(s.size));
}

/// The service hasn't answered for hours, or never has.
pub fn scene_lost(s: &mut State, minutes_ago: Option<i64>) {
    scene(s);
    s.fires.stage_lost(minutes_ago);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_says_who_decides_evacuations_and_how_old_its_report_is() {
        let mut s = State::new();
        scene(&mut s);
        let words = |s: &State, name: &str| -> Vec<(String, bool)> { about(s, s.fires.list.iter().find(|fire| fire.name == name).unwrap(), now_ms()) };
        let ridge = words(&s, "Example Ridge");
        assert_eq!(ridge[0], ("48,210 acres, 35% contained".to_owned(), true));
        assert_eq!(ridge[1].0, "Fremont County, CO");
        assert!(ridge[2].0.starts_with("Started ") && ridge[2].0.ends_with(", 9 days ago"), "{ridge:?}");
        for fire in s.fires.list.iter() {
            assert!(about(&s, fire, now_ms()).last().unwrap().0.starts_with("Local officials decide evacuations"));
        }
        assert_eq!(words(&s, "Placeholder")[0].0, "3 acres when found, containment not reported");
        let old = about(&s, &s.fires.list[0], now_ms() + 5 * DAY_MS);
        assert!(old[3].0.starts_with("Last report ") && old[3].0.ends_with(" days ago") && old[3].1, "{old:?}");
        s.units = scenes::METRIC;
        assert_eq!(words(&s, "Example Ridge")[0].0, "19,510 hectares, 35% contained");
    }

    #[test]
    fn no_fires_and_no_word_of_them_read_differently() {
        let mut s = State::new();
        assert_eq!(note(&s, now_ms()), None, "it's off");
        s.layers.fires = true;
        assert_eq!(note(&s, now_ms()), Some(("Loading wildfires".to_owned(), false)));
        s.fires.stage_none();
        assert_eq!(note(&s, now_ms()), Some(("No current US wildfires reported".to_owned(), false)));
        for lost in [None, Some(90)] {
            s.fires.stage_lost(lost);
            let (words, doubtful) = note(&s, now_ms()).unwrap();
            assert!(doubtful && words.ends_with("Trying again.") && !words.starts_with("No "), "{words}");
        }
    }

    #[test]
    fn a_click_on_a_fire_opens_its_card_and_one_on_nothing_closes_it() {
        let mut s = State::new();
        scene(&mut s);
        let gulch = s.fires.list[1].clone();
        let at = s.camera.project(gulch.at, s.size);
        assert_eq!(fire_at(&s, at).map(|fire| &fire.id), Some(&gulch.id));
        // On the ground it burned, clear of the mark.
        assert_eq!(burned_at(&s, geo::Point::from_lat_lon(38.02, -104.88)).map(|fire| &fire.id), Some(&gulch.id));
        s.layers.fires = false;
        assert!(fire_at(&s, at).is_none() && burned_at(&s, gulch.at).is_none() && s.selected_fire().is_none());
    }

    #[test]
    fn the_whole_country_shows_only_large_fires_and_says_so() {
        let mut s = State::new();
        s.size = [1280.0, 820.0];
        scene_national(&mut s);
        assert!(marked(&s).all(|fire| fire.size.acres() >= Some(1000.0)) && marked(&s).count() == 3);
        assert_eq!(note(&s, now_ms()).unwrap().0, "3 more wildfires here. Zoom in to see them");
        s.fires.selected = Some(s.fires.list[5].id.clone());
        assert_eq!(marked(&s).count(), 4, "one that's selected stays");
    }
}
