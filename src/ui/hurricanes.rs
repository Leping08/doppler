//! Hurricanes on the map: a mark for each time in the forecast, the storms to go to, the card for the one selected, and
//! what the layer has to say for itself.

use super::*;
use crate::hurricanes::{Ahead, Coast, Hurricane, News, Strength};
use crate::recovery::now_ms;

/// Half the width of the mark where a storm is now, and of one where it's going.
const NOW: f32 = 13.0;
const LATER: f32 = 8.5;
const LETTER: TextStyle = TextStyle::new(11.0, 750.0);
const TIME: TextStyle = TextStyle::new(11.0, 600.0).features("\"tnum\"");
const DARK: u32 = 0x10151d;

const LIST_W: f32 = 268.0;
const ROW_H: f32 = 26.0;
const KEY_H: f32 = 18.0;
const LIST_PAD: f32 = 6.0;

fn color(strength: Strength) -> Color {
    rgb(strength.color())
}

fn around([x, y]: [f32; 2], r: f32) -> [f32; 4] {
    [x - r, y - r, x + r, y + r]
}

/// The storm with a mark at a point on the map.
pub fn hurricane_at(s: &State, [x, y]: [f32; 2]) -> Option<&Hurricane> {
    let away = |p: geo::Point, reach: f32| {
        let at = s.camera.project(p, s.size);
        Some((at[0] - x).hypot(at[1] - y)).filter(|away| *away < reach)
    };
    let nearest = |h: &Hurricane| h.ahead().iter().filter_map(|p| away(p.at, reach(LATER + 3.0))).chain(away(h.at, reach(NOW + 3.0))).min_by(f32::total_cmp);
    s.shown_hurricanes().iter().filter_map(|h| Some((h, nearest(h)?))).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(h, _)| h)
}

/// The storm whose cone a place on the ground is in.
pub fn cone_at(s: &State, ground: geo::Point) -> Option<&Hurricane> {
    s.shown_hurricanes().iter().find(|h| h.forecast.as_ref().is_some_and(|f| within(&f.cone, ground)))
}

/// Whether a ring goes around a point.
fn within(ring: &[geo::Point], p: geo::Point) -> bool {
    let edges = ring.iter().zip(ring.iter().cycle().skip(1));
    edges.filter(|(a, b)| (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x).count() % 2 == 1
}

fn still(e: El, key: String, [x, y]: [f32; 2]) -> El {
    e.key(key).absolute(x.round(), y.round()).frame_motion(Anim::INSTANT).transition(Transition::none())
}

/// Puts each storm's marks on the map, with its name and the times ahead where there's room, and marks them as `taken`.
pub fn marks(s: &State, taken: &mut Vec<[f32; 4]>) -> El {
    let t = s.theme;
    let mut layer = el().key("hurricanes").absolute(0.0, 0.0).w_full().h_full().inert();
    let on_map = |at: [f32; 2]| overlap(around(at, 0.0), [-20.0, -20.0, s.size[0] + 20.0, s.size[1] + 20.0]);
    let project = |p: geo::Point| s.camera.project(p, s.size);
    // Where each storm is now comes before where any is going.
    let now: Vec<[f32; 2]> = s.shown_hurricanes().iter().map(|h| project(h.at)).collect();
    let mut discs: Vec<[f32; 4]> = now.iter().map(|at| around(*at, NOW)).collect();
    let mut later: Vec<(&Hurricane, &Ahead, [f32; 2])> = Vec::new();
    for h in s.shown_hurricanes() {
        for p in h.ahead() {
            let at = project(p.at);
            // Marks may touch, but not hide each other.
            if on_map(at) && !discs.iter().any(|d| overlap(around(at, LATER - 1.0), *d)) {
                discs.push(around(at, LATER));
                later.push((h, p, at));
            }
        }
    }
    for (h, p, at) in &later {
        layer = layer.child(still(disc(t, Strength::of(p.wind), p.tropical), format!("hurricane-{}-{}", h.id, p.ms), at.map(|v| v - LATER - 1.5)));
    }
    // Words go beside a track rather than on it.
    let mut lines: Vec<[[f32; 2]; 2]> = Vec::new();
    for h in s.shown_hurricanes() {
        let track: Vec<[f32; 2]> = std::iter::once(h.at).chain(h.ahead().iter().map(|p| p.at)).map(project).collect();
        lines.extend(track.windows(2).map(|w| [w[0], w[1]]));
    }
    let corner = corner(s, NOTES_W);
    let trouble = |place: [f32; 4]| lines.iter().filter(|line| crosses(**line, place)).count() + 4 * overlap(place, corner) as usize;
    taken.extend(discs.iter().filter(|d| overlap(**d, [0.0, 0.0, s.size[0], s.size[1]])));
    for (h, at) in s.shown_hurricanes().iter().zip(now).filter(|(_, at)| on_map(*at)) {
        let mark = canvas(whirl(t, h)).size(4.0 * NOW, 4.0 * NOW);
        let letter = row()
            .absolute(0.0, 0.0)
            .size(4.0 * NOW, 4.0 * NOW)
            .items_center()
            .justify_center()
            .children(h.is_tropical().then(|| text(h.strength().letter()).font(TextStyle { size: 13.0, ..LETTER }).color(Color::srgb(DARK))));
        layer = layer.child(still(
            el().size(4.0 * NOW, 4.0 * NOW).child(mark).child(letter).label(h.title()),
            format!("hurricane-{}", h.id),
            at.map(|v| v - 2.0 * NOW),
        ));
        if let Some(place) = beside(at, NOW + 5.0, h.name.chars().count() as f32 * 7.6, taken, &trouble) {
            layer = layer.child(still(
                text(h.name.clone()).font(TextStyle::new(13.5, 700.0)).color(t.ink()).text_stroke(2.4, t.name_halo()),
                format!("hurricane-name-{}", h.id),
                [place[0], place[1]],
            ));
        }
    }
    for (h, p, at) in later {
        // The one that's chosen says more.
        let chosen = s.hurricanes.selected.as_ref() == Some(&h.id);
        let words = when(p.ms) + &if chosen { format!(" \u{b7} {}", s.units.rough_wind(p.wind)) } else { String::new() };
        if let Some(place) = beside(at, LATER + 4.0, words.chars().count() as f32 * 5.9, taken, &trouble) {
            let words = text(words).font(TIME).color(t.ink()).text_stroke(2.2, t.name_halo());
            layer = layer.child(still(words, format!("hurricane-time-{}-{}", h.id, p.ms), [place[0], place[1]]));
        }
    }
    layer
}

/// Such as "Thu 8 AM", on the user's own clock.
fn when(ms: i64) -> String {
    jiff::Timestamp::from_millisecond(ms).unwrap_or_default().to_zoned(jiff::tz::TimeZone::system()).strftime("%a %-I %p").to_string()
}

/// A free place for words this wide next to a mark, which it then takes. The one with the least trouble is best.
fn beside([x, y]: [f32; 2], clear: f32, w: f32, taken: &mut Vec<[f32; 4]>, trouble: &impl Fn([f32; 4]) -> usize) -> Option<[f32; 4]> {
    const HALF: f32 = 8.0;
    let line = |left: f32, middle: f32| [left, middle - HALF, left + w, middle + HALF];
    let places = [line(x + clear, y), line(x - clear - w, y), line(x - w / 2.0, y + clear + HALF - 2.0), line(x - w / 2.0, y - clear - HALF + 2.0)];
    let free = places.into_iter().filter(|p| !taken.iter().any(|t| overlap(*p, *t)));
    let place = free.min_by_key(|p| trouble(*p))?;
    taken.push(place);
    Some(place)
}

/// Whether any of a line is in a box.
fn crosses([a, b]: [[f32; 2]; 2], r: [f32; 4]) -> bool {
    let (mut from, mut to) = (0.0_f32, 1.0_f32);
    for i in 0..2 {
        let along = b[i] - a[i];
        let (near, far) = ((r[i] - a[i]) / along, (r[i + 2] - a[i]) / along);
        if along.abs() < 0.01 {
            if a[i] < r[i] || a[i] > r[i + 2] {
                return false;
            }
        } else {
            (from, to) = (from.max(near.min(far)), to.min(near.max(far)));
        }
    }
    from <= to
}

/// A mark where a storm is going. It's hollow once the storm is no longer tropical, when it has no category.
fn disc(t: Theme, strength: Strength, tropical: bool) -> El {
    let size = 2.0 * (LATER + 1.5);
    let rim = row().size(size, size).radius(size / 2.0).items_center().justify_center().fill(t.name_halo().alpha(1.0));
    let fill = row().size(2.0 * LATER, 2.0 * LATER).radius(LATER).items_center().justify_center().fill(color(strength));
    rim.child(match tropical {
        true => fill.child(text(strength.letter()).font(LETTER).color(Color::srgb(DARK))),
        false => fill.child(el().size(9.0, 9.0).radius(4.5).fill(t.name_halo().alpha(1.0))),
    })
}

/// The mark where a storm is now: a disc with two arms, which turn the way storms do north of the equator.
fn whirl(t: Theme, h: &Hurricane) -> Shape {
    let c = 2.0 * NOW;
    let round = |r: f32| format!("M{c} {}A{r} {r} 0 1 1 {c} {}A{r} {r} 0 1 1 {c} {}Z", c - r, c + r, c - r);
    let (halo, fill) = (t.name_halo().alpha(1.0), color(h.strength()));
    let r = NOW - 3.0;
    let arms = format!(
        "M{} {c}Q{} {} {} {}M{} {c}Q{} {} {} {}",
        c + r,
        c + r,
        c - r * 1.35,
        c + r * 0.1,
        c - r * 1.75,
        c - r,
        c - r,
        c + r * 1.35,
        c - r * 0.1,
        c + r * 1.75
    );
    let shape = Shape::new().stroke_svg(&arms, 6.4, LineCap::Round, halo).fill_svg(&round(r + 1.8), halo);
    let shape = shape.stroke_svg(&arms, 3.4, LineCap::Round, fill).fill_svg(&round(r), fill);
    if h.is_tropical() { shape } else { shape.fill_svg(&round(r * 0.55), halo) }
}

// ---- the list

/// The corner that the list of storms and the other notes are in, if they're this wide.
fn corner(s: &State, w: f32) -> [f32; 4] {
    let tall = notes_h(s);
    [0.0, above_dock(s, tall) - 6.0, if tall > 0.0 { w } else { 0.0 }, s.size[1]]
}

/// The storms there are, each a way to go to it, with what the marks mean. And how tall that is.
pub fn list(s: &State) -> Option<(El, f32)> {
    let storms = s.shown_hurricanes();
    if storms.is_empty() {
        return None;
    }
    let t = s.theme;
    let most = if s.window[1] < 700.0 { 4 } else { 8 };
    let more = storms.len().saturating_sub(most);
    let mut list = col().key("hurricane-list").role("group").label("Tropical storms").w(LIST_W).py(LIST_PAD).px(LIST_PAD);
    list = list.children(storms.iter().take(most).map(|h| storm_row(s, h)));
    let soft = |words: String| row().h(KEY_H).px(8.0).gap(6.0).items_center().child(text(words).font(card::sized(TICK)).color(t.soft()));
    let mut keys: Vec<El> = (more > 0).then(|| soft(format!("And {more} more on the map"))).into_iter().collect();
    let hollow = storms.iter().any(|h| !h.is_tropical() || h.ahead().iter().any(|p| !p.tropical));
    keys.push(soft("D depression \u{b7} S storm \u{b7} 1\u{2013}5 hurricane".to_owned()));
    keys.extend(hollow.then(|| soft("Hollow: no longer tropical".to_owned())));
    let mut coasts: Vec<Coast> = storms.iter().filter_map(|h| h.forecast.as_ref()).flat_map(|f| f.alerts()).collect();
    coasts.sort();
    coasts.dedup();
    let across = if phone::is_on() { 1 } else { 2 };
    keys.extend(
        coasts.chunks(across).map(|pair| pair.iter().fold(row().h(KEY_H).px(8.0).gap(10.0).items_center(), |keys, coast| keys.child(coast_key(t, *coast)))),
    );
    let h = 2.0 * LIST_PAD + storms.len().min(most) as f32 * ROW_H + keys.len() as f32 * KEY_H;
    Some((solid(glass(t, list.h(h).children(keys))), h + 6.0))
}

fn coast_key(t: Theme, coast: Coast) -> El {
    let line = el().size(12.0, if coast.is_watch() { 6.0 } else { 3.5 }).radius(1.75).fill(rgb(coast.color()));
    row().gap(5.0).items_center().child(line).child(text(coast.name()).font(card::sized(TICK)).color(t.soft()))
}

fn storm_row(s: &State, h: &Hurricane) -> El {
    let t = s.theme;
    let (id, open) = (h.id.clone(), s.hurricanes.selected.as_ref() == Some(&h.id));
    let old = h.is_late(now_ms());
    let strength = || h.category().map_or_else(|| format!("{}, {}", h.kind.short_name(), s.units.rough_wind(h.wind)), |c| format!("Category {c}"));
    let aside = if old { format!("From {}", clock(h.issued_ms)) } else { strength() };
    row()
        .key(format!("hurricane-row-{}", h.id))
        .role("button")
        .label(format!("Go to {}, {aside}", h.title()))
        .w_full()
        .h(ROW_H)
        .px(8.0)
        .gap(8.0)
        .items_center()
        .radius(7.0)
        .fill(t.tint(if open { 0.09 } else { 0.0 }))
        .hover(t.tint(0.05))
        .focusable(true)
        .on_press(move |s: &mut State| s.go_to_hurricane(&id))
        .child(dot(9.0, color(h.strength())))
        .child(text(h.name.clone()).font(sized(STRONG)).color(t.ink()).grow(1.0).shrink().min_w(0.0).truncate())
        .child(text(aside).font(sized(SMALL)).color(if old { t.amber() } else { t.soft() }))
}

// ---- the card

/// The card's place: near the storm, over as little of its track as can be.
fn card_place(s: &State, h: &Hurricane, [x, y]: [f32; 2], [w, tall]: [f32; 2]) -> [f32; 2] {
    const CLEAR: f32 = 26.0;
    let ([highest, lowest], furthest) = (card::heights(s, tall), card::furthest(s, w));
    let mut own: Vec<[f32; 2]> = std::iter::once(h.at).chain(h.ahead().iter().map(|p| p.at)).map(|p| s.camera.project(p, s.size)).collect();
    // Its name is beside it, on one side or the other.
    own.extend([[x + NOW + 40.0, y], [x - NOW - 40.0, y]]);
    let cone: Vec<[f32; 2]> = h.forecast.iter().flat_map(|f| f.cone.iter().step_by(12)).map(|p| s.camera.project(*p, s.size)).collect();
    // The longest note is the clouds'.
    let corner = corner(s, 450.0);
    let (middle, centre) = (x - w / 2.0, y - tall / 2.0);
    let sides = [[middle, y + CLEAR], [middle, y - CLEAR - tall], [x + CLEAR, centre], [x - CLEAR - w, centre]];
    let corners = [[x + CLEAR, y + CLEAR], [x - CLEAR - w, y + CLEAR], [x + CLEAR, y - CLEAR - tall], [x - CLEAR - w, y - CLEAR - tall]];
    let edges = [[14.0, highest], [furthest - 14.0, highest], [furthest - 14.0, lowest]];
    let places = sides.into_iter().chain(corners).chain(edges).map(|[left, top]| [left.clamp(0.0, furthest).round(), top.clamp(highest, lowest).round()]);
    let hidden = |[left, top]: [f32; 2]| {
        let card = [left - 12.0, top - 12.0, left + w + 12.0, top + tall + 12.0];
        let count = |points: &[[f32; 2]]| points.iter().filter(|p| overlap(card, around(**p, 1.0))).count();
        (count(&own) + 3 * overlap(card, corner) as usize, count(&cone))
    };
    places.min_by_key(|&place| hidden(place)).unwrap_or_default()
}

/// What the newest advisory says of the selected storm.
pub fn card(s: &State) -> El {
    let w = card::wide(290.0);
    let (t, layer) = (s.theme, el().key("hurricane-card").inert());
    let Some(h) = s.selected_hurricane() else { return layer };
    // Beside the storm, or whatever of its track is in view.
    let spots = std::iter::once(h.at).chain(h.ahead().iter().map(|p| p.at)).map(|p| s.camera.project(p, s.size));
    let Some(at) = spots.into_iter().find(|at| card::on_map(s, *at)) else { return layer };
    let lines = about(s, h, now_ms());
    let place = card_place(s, h, at, [w, card::height(lines.len())]);
    card::put(t, layer, place, w, card::words(t, h.title(), lines))
}

/// The card's lines, and whether each stands out.
fn about(s: &State, h: &Hurricane, now_ms: i64) -> Vec<(String, bool)> {
    const STILL_MPS: f64 = 0.5;
    let winds = format!("winds {}", s.units.rough_wind(h.wind));
    let strength = match h.category() {
        Some(category) => format!("Category {category}, {winds}"),
        None if !h.is_tropical() => format!("No longer tropical, {winds}"),
        None => winds.replacen('w', "W", 1),
    };
    let mut lines = vec![(strength, true)];
    let movement = match h.motion {
        Some((_, speed)) if speed < STILL_MPS => "Hardly moving".to_owned(),
        Some((bearing, speed)) => format!("Moving {} at {}", geo::compass(bearing), s.units.wind(speed)),
        None => "Movement not given".to_owned(),
    };
    let pressure = h.pressure.map_or_else(|| "Pressure not given".to_owned(), |mb| format!("Pressure {mb:.0} mb"));
    lines.push((format!("{movement} \u{b7} {pressure}"), false));
    let alerts = h.forecast.as_ref().map(|f| f.alerts()).unwrap_or_default();
    lines.extend([false, true].into_iter().filter_map(|watch| Some((on_coasts(&alerts, watch)?, !watch))));
    let ago = ago((now_ms - h.issued_ms).max(0) / 1000);
    lines.push((format!("Advisory {}, {}, {ago}", h.advisory, clock(h.issued_ms)), false));
    lines.push(if h.is_late(now_ms) {
        (format!("Old: the next was due {}", clock(h.next_ms())), true)
    } else {
        (format!("Next due {}", clock(h.next_ms())), false)
    });
    match &h.forecast {
        None => lines.push(("Its forecast track isn\u{2019}t available".to_owned(), true)),
        Some(f) if f.advisory != h.advisory => lines.push((format!("The track is from advisory {}, {}", f.advisory, clock(f.issued_ms)), true)),
        Some(_) => {}
    }
    if h.forecast.as_ref().is_some_and(|f| !f.cone.is_empty()) {
        lines.push(("The cone is only where its centre may go.".to_owned(), false));
        lines.push(("Wind, rain and surge reach well outside it.".to_owned(), false));
    }
    lines
}

/// Such as "Hurricane and tropical storm warnings", for the coasts under either.
fn on_coasts(alerts: &[Coast], watch: bool) -> Option<String> {
    let kind = if watch { "watch" } else { "warning" };
    let names: Vec<&str> = alerts.iter().filter(|a| a.is_watch() == watch).map(|a| a.name()).collect();
    match names[..] {
        [] => None,
        [one] => Some(format!("{one} on a coast")),
        _ => Some(format!("Hurricane and tropical storm {kind}{}", if watch { "es" } else { "s" })),
    }
}

// ---- the note

/// What the layer has to say, apart from the storms themselves, and whether it's a warning.
pub fn note(s: &State) -> Option<(String, bool)> {
    note_words(s.hurricane_news()?, s.hurricanes.unread, s.forecast.on)
}

fn note_words(news: News, unread: usize, ahead: bool) -> Option<(String, bool)> {
    Some(match news {
        News::Loading => ("Loading tropical storms".to_owned(), false),
        News::Unavailable => ("Tropical storms unavailable. Trying again.".to_owned(), true),
        News::Quiet { since: None } => ("No tropical storms now".to_owned(), false),
        // This must not pass for "none now".
        News::Quiet { since: Some(ms) } => (format!("Tropical storms not checked since {}", clock(ms)), true),
        News::Active { since: Some(ms) } => (format!("Tropical storms not updated since {}", clock(ms)), true),
        News::Active { .. } if unread > 0 => (format!("{unread} tropical storm{} couldn\u{2019}t be read", if unread > 1 { "s" } else { "" }), true),
        News::Active { .. } if ahead => ("Storm tracks are the Hurricane Center\u{2019}s, not the model\u{2019}s".to_owned(), false),
        News::Active { .. } => return None,
    })
}

// ---- scenes

pub fn scene(s: &mut State) {
    s.show_two_hurricanes();
    s.size = [1280.0, 820.0];
    s.hurricanes.selected = Some("al142024".into());
    s.camera = geo::Camera::around(geo::Point::from_lat_lon(26.0, -81.5), 1_050_000.0, s.size);
}

/// With the whole country in view, over whatever else is on show.
pub fn scene_wide(s: &mut State) {
    s.show_two_hurricanes();
    s.select_hurricane("al142024".into());
    (s.national, s.camera) = (true, geo::Camera::around(geo::Point::from_lat_lon(31.0, -94.0), 1_900_000.0, [1280.0, 820.0]));
}

/// As a press in the list leaves the map, in whatever window this is.
pub fn scene_chosen(s: &mut State, id: &str) {
    if s.size[0] == 0.0 {
        s.size = [1280.0, 820.0];
    }
    s.go_to_hurricane(id);
    s.camera = s.bound_for();
    s.moving.stop();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn staged(show: impl FnOnce(&mut State)) -> State {
        let mut s = State::new();
        s.size = [1280.0, 820.0];
        show(&mut s);
        s
    }

    fn lines(s: &State, id: &str, now_ms: i64) -> Vec<String> {
        about(s, s.shown_hurricanes().iter().find(|h| h.id == id).unwrap(), now_ms).into_iter().map(|l| l.0).collect()
    }

    #[test]
    fn the_card_says_what_the_cone_is_and_how_old_the_advisory() {
        let s = staged(State::show_two_hurricanes);
        let milton = lines(&s, "al142024", now_ms());
        assert_eq!(milton[0], "Category 5, winds 145 kt");
        assert_eq!(milton[1], "Moving E at 8 kt \u{b7} Pressure 914 mb");
        assert_eq!(milton[2..4], ["Hurricane and tropical storm warnings", "Hurricane and tropical storm watches"]);
        assert!(milton[4].starts_with("Advisory 12, ") && milton[4].ends_with("30 min ago"), "{}", milton[4]);
        assert!(milton[5].starts_with("Next due "), "{}", milton[5]);
        assert_eq!(milton[6], "The cone is only where its centre may go.");
        let old = lines(&s, "al142024", now_ms() + 9 * 3_600_000);
        assert!(old[4].ends_with("hr ago") && old[5].starts_with("Old: the next was due "), "{old:?}");
    }

    #[test]
    fn the_card_words_the_odd_ones_plainly() {
        let s = staged(State::show_odd_hurricanes);
        assert_eq!(lines(&s, "al132023", now_ms())[0], "No longer tropical, winds 65 kt");
        assert_eq!(lines(&s, "ep192026", now_ms())[0], "Winds 30 kt");
    }

    #[test]
    fn no_storms_and_no_word_of_them_read_differently() {
        let note = |news| note_words(news, 0, false).unwrap();
        assert_eq!(note(News::Quiet { since: None }), ("No tropical storms now".to_owned(), false));
        for lost in [News::Unavailable, News::Quiet { since: Some(0) }, News::Active { since: Some(0) }] {
            let (words, doubtful) = note(lost);
            assert!(doubtful && !words.starts_with("No "), "{words}");
        }
        assert_eq!(note_words(News::Active { since: None }, 0, false), None);
        assert!(note_words(News::Active { since: None }, 2, false).unwrap().1);
        assert!(note_words(News::Active { since: None }, 0, true).unwrap().0.contains("not the model"));
    }

    #[test]
    fn a_line_crosses_a_box_only_where_it_goes_through() {
        let r = [10.0, 10.0, 20.0, 20.0];
        assert!(crosses([[0.0, 0.0], [30.0, 30.0]], r) && crosses([[0.0, 15.0], [30.0, 15.0]], r) && crosses([[15.0, 12.0], [15.0, 13.0]], r));
        assert!(!crosses([[0.0, 0.0], [9.0, 9.0]], r) && !crosses([[0.0, 5.0], [30.0, 5.0]], r) && !crosses([[0.0, 25.0], [25.0, 50.0]], r));
    }

    #[test]
    fn a_click_on_a_mark_or_in_a_cone_finds_its_storm() {
        let s = staged(scene);
        let milton = &s.shown_hurricanes()[0];
        for at in std::iter::once(milton.at).chain(milton.ahead().iter().map(|p| p.at)) {
            assert_eq!(hurricane_at(&s, s.camera.project(at, s.size)).map(|h| h.id.as_str()), Some("al142024"));
            assert_eq!(cone_at(&s, at).map(|h| h.id.as_str()), Some("al142024"));
        }
        for (lat, lon) in [(35.0, -97.0), (21.8, -95.0), (40.0, -75.0)] {
            assert!(cone_at(&s, geo::Point::from_lat_lon(lat, lon)).is_none(), "{lat},{lon}");
        }
    }
}
