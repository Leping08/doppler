//! The names on the map: towns, and the order in which everything else that's written there takes its room.

use std::ops::Range;

use super::*;

/// How many towns are named at most.
const MOST: usize = 42;

/// Every name on the map, each only where it clears the ones before it. `taken` is the room they have, which the marks that matter
/// most take first.
pub fn labels(s: &State, side: Side) -> El {
    let mut taken: Vec<[f32; 4]> = Vec::with_capacity(MOST);
    let mut layer = over_map("labels").children(hovered_site(s, &mut taken));
    keep_clear(s, &mut taken);
    layer = layer.children(path_labels(s, &mut taken));
    let pins = taken.len();
    layer = layer
        .child(places::pins(s, &mut taken))
        .child(forecast::marks::centers(s, side, &mut taken))
        .child(sun::marks(s, &mut taken))
        .child(hurricanes::marks(s, &mut taken))
        .child(cells::names(s, &mut taken))
        .child(fires::names(s, &mut taken));
    let (plots, station_card) = stations::plots(s, &mut taken);
    layer = layer.child(plots);
    let detail = s.detailed_ground();
    let has_numbers = detail.streets_cover && s.camera.zoom >= streets::NUMBERS_FROM;
    layer = layer.child(if has_numbers { streets::numbers(s, &detail, &mut taken) } else { names::shields(s, &mut taken) });
    let alerts: Vec<&Warning> = s.warnings.list.iter().filter(|w| w.kind.is_urgent() && is_in_sight(s, w)).collect();
    let marks = pins..taken.len();
    let (towns, squares) = towns(s, marks, &alerts, &mut taken);
    let lines = storm_lines(s, &alerts);
    layer = layer
        .children(towns)
        .child(streets::areas(s, &detail, &mut taken))
        .child(names::counties(s, &mut taken, &lines))
        .child(streets::names(s, &detail, &mut taken, &lines))
        // Last, so that no name gives way to a number.
        .child(forecast::marks::lines(s, side, &mut taken))
        .child(forecast::marks::values(s, side, &mut taken))
        // Only by the pointer itself, not its mirror in the other half.
        .children(station_card.filter(|_| s.mirrored(side).is_none()));
    // Towns lie under the marks that pushed their names aside.
    over_map("names").child(over_map("towns").children(squares)).child(layer)
}

fn label(t: Theme, key: String, name: &str, size: f32, color: Color, [x, y]: [f32; 2]) -> El {
    let name = text(name.to_owned()).key(key).font(TextStyle::new(size, 550.0).tracking(0.1)).color(color).text_stroke(1.6, t.name_halo());
    pinned(name.absolute(x.round(), y.round()))
}

/// The radar under the pointer.
fn hovered_site(s: &State, taken: &mut Vec<[f32; 4]>) -> Option<El> {
    let (t, site) = (s.theme, s.hovered_site?);
    let [x, y] = s.camera.project(site.at, s.size);
    let name = format!("{}  {}{}", site.id, site.name, if site.is_airport() { " airport radar" } else { "" });
    taken.push([x, y - 10.0, x + 20.0 + name.len() as f32 * 7.0, y + 10.0]);
    Some(label(t, "hovered-site".into(), &name, 12.5, t.ink(), [x + 11.0, y - 8.5]))
}

/// Takes the room that no name may have.
fn keep_clear(s: &State, taken: &mut Vec<[f32; 4]>) {
    // Names keep out from behind the top bar, where only pieces of them would show.
    taken.extend(covered(s));
    // Names keep off the ends of a measurement or cross-section, and the spot radars are listed for.
    let ends = s.measured().or(s.section_ends()).into_iter().flat_map(|(from, to)| [from, to]);
    let spot = s.nearby_card().map(|nearby| nearby.ground).or(s.soundings.on.as_ref().and_then(|on| on.at));
    for end in ends.chain(s.couplet().into_iter().flatten()).chain(spot) {
        let [x, y] = s.camera.project(end, s.size);
        taken.push([x - 9.0, y - 9.0, x + 9.0, y + 9.0]);
    }
}

/// Times along the selected storm's path, which hold their place before any town.
fn path_labels(s: &State, taken: &mut Vec<[f32; 4]>) -> Vec<El> {
    let t = s.theme;
    let write = |(time, [x, y]): (jiff::Timestamp, [f32; 2])| {
        let color = if time < jiff::Timestamp::now() { t.soft() } else { t.ink() };
        let clock = time.to_zoned(jiff::tz::TimeZone::system()).strftime("%-I:%M").to_string();
        taken.push([x - 18.0, y - 9.0, x + 18.0, y + 9.0]);
        label(t, format!("path-{}", time.as_second()), &clock, 12.5, color, [x - clock.len() as f32 * 3.3, y - 8.5])
    };
    path_times(s).into_iter().map(write).collect()
}

/// Towns' names, largest first, and a square for each town whose name had to step aside for one of the `marks`.
fn towns(s: &State, marks: Range<usize>, alerts: &[&Warning], taken: &mut Vec<[f32; 4]>) -> (Vec<El>, Vec<El>) {
    let t = s.theme;
    let (mut names, mut squares) = (Vec::new(), Vec::new());
    // However many marks there are, towns get their share.
    let most = marks.end + MOST;
    // Smaller towns earn a name as the map gets closer.
    let least = (2.6e6 / ((s.camera.zoom - 12.6) * 1.9).exp2()) as u32;
    for (i, place) in PLACES.iter().enumerate().take_while(|(_, p)| p.population >= least) {
        let [x, y] = s.camera.project(place.at, s.size);
        if x < -80.0 || y < -20.0 || x > s.size[0] + 80.0 || y > s.size[1] + 20.0 {
            continue;
        }
        let (size, half, room) = name_room(place, [x, y]);
        // A name is all that says where a town is, so it never crosses into a warning or out of one.
        let sides = |y: f32| {
            let at = s.camera.unproject([x, y], s.size);
            alerts.iter().map(move |w| w.contains(at))
        };
        let Some(down) = dodge(room, marks.clone(), taken, |down| sides(y).eq(sides(y + down))) else { continue };
        if down != 0.0 {
            // It has left the town, so a square shows where that is: dots are stations and radars.
            let square = el().size(4.0, 4.0).fill(t.ink().alpha(0.76)).outline(1.0, 0.0, t.name_halo());
            squares.push(square.key(format!("town-{i}")).absolute((x - 2.0).round(), (y - 2.0).round()).frame_motion(Anim::INSTANT));
        }
        taken.push([room[0], room[1] + down, room[2], room[3] + down]);
        let color = if place.population >= 200_000 { t.ink().alpha(0.94) } else { t.ink().alpha(0.76) };
        names.push(label(t, format!("place-{i}"), place.name, size, color, [x - half, y + down - size * 0.68]));
        if taken.len() >= most {
            break;
        }
    }
    (names, squares)
}

/// How far down to move a town's name to clear the marks in its way: a little, or not at all.
fn dodge(room: [f32; 4], marks: Range<usize>, taken: &[[f32; 4]], stays: impl Fn(f32) -> bool) -> Option<f32> {
    const FAR: f32 = 30.0;
    let free = |down: f32| is_free([room[0], room[1] + down, room[2], room[3] + down], taken);
    if free(0.0) {
        return Some(0.0);
    }
    // Another town keeps its place, or names would pile up around every city.
    if taken[marks.end..].iter().any(|t| overlap(room, *t)) {
        return None;
    }
    let ways = taken[marks].iter().filter(|t| overlap(room, **t)).flat_map(|t| [t[1] - room[3] - 0.5, t[3] - room[1] + 0.5]);
    ways.filter(|down| down.abs() <= FAR && free(*down) && stays(*down)).min_by(|a, b| a.abs().total_cmp(&b.abs()))
}

/// Whether any of a warning's shape may be on the map.
pub fn is_in_sight(s: &State, w: &Warning) -> bool {
    let on_screen = |p| s.camera.project(p, s.size);
    w.bounds().is_some_and(|(lo, hi)| {
        let ([x0, y0], [x1, y1]) = (on_screen(lo), on_screen(hi));
        overlap([x0, y0, x1, y1], [0.0, 0.0, s.size[0], s.size[1]])
    })
}

/// The lines on the map that say most, as pairs of points on the screen: the edges of warnings, the
/// selected storm's path, and storm cells' forecasts.
fn storm_lines(s: &State, alerts: &[&Warning]) -> Vec<[[f32; 2]; 2]> {
    let mut paths: Vec<Vec<geo::Point>> = Vec::new();
    for ring in alerts.iter().flat_map(|w| &w.rings) {
        paths.push(ring.iter().chain(ring.first()).copied().collect());
    }
    if let Some((w, track)) = selected_path(s) {
        paths.push(track.marks(w.expires, s.camera.scale()).into_iter().map(|time| track::middle(&track.at(time))).collect());
    }
    paths.extend(s.shown_cells().iter().map(|c| std::iter::once(c.at).chain(c.ahead.iter().copied()).collect()));
    let on_screen = |path: Vec<geo::Point>| path.into_iter().map(|p| s.camera.project(p, s.size)).collect::<Vec<_>>();
    paths.into_iter().map(on_screen).flat_map(|p| p.windows(2).map(|w| [w[0], w[1]]).collect::<Vec<_>>()).collect()
}

/// The size of a town's name, half its width, and the room it keeps to itself.
pub fn name_room(place: &geo::Place, [x, y]: [f32; 2]) -> (f32, f32, [f32; 4]) {
    let size = match place.population {
        1_000_000.. => 13.0,
        200_000.. => 12.0,
        _ => 11.0,
    };
    let half = place.name.chars().count() as f32 * size * 0.29;
    (size, half, [x - half - 16.0, y - size - 5.0, x + half + 16.0, y + size + 5.0])
}

/// The selected storm's path, which a forecast hides.
fn selected_path(s: &State) -> Option<(&Warning, &track::Track)> {
    let w = s.selected_warning().filter(|_| !s.forecast.on)?;
    Some((w, w.track.as_ref()?))
}

/// Where to write the time beside each mark on the selected storm's path, as many as have room.
fn path_times(s: &State) -> Vec<(jiff::Timestamp, [f32; 2])> {
    const ROOM: f32 = 40.0;
    const BESIDE: f64 = 26.0;
    let Some((w, track)) = selected_path(s) else { return Vec::new() };
    let [dx, dy] = track.direction();
    // A line of storms runs through its mark, so its time goes ahead of that.
    let ahead = if track.points.len() > 1 { 14.0 } else { 0.0 };
    let mut out: Vec<(jiff::Timestamp, [f32; 2])> = Vec::new();
    for time in track.marks(w.expires, s.camera.scale()) {
        let [x, y] = s.camera.project(track::middle(&track.at(time)), s.size);
        let at = [x + (dx * ahead - dy * BESIDE) as f32, y + (dy * ahead + dx * BESIDE) as f32];
        if out.last().is_none_or(|(_, last)| (last[0] - at[0]).hypot(last[1] - at[1]) > ROOM) {
            out.push((time, at));
        }
    }
    out
}

pub fn overlap(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1]
}

/// Whether nothing already on the map is in the way of `room`.
pub fn is_free(room: [f32; 4], taken: &[[f32; 4]]) -> bool {
    !taken.iter().any(|other| overlap(room, *other))
}

/// Whether one of the `lines` on the map runs through `room`.
pub fn is_crossed(room: [f32; 4], lines: &[[[f32; 2]; 2]]) -> bool {
    lines.iter().any(|line| section::clip(*line, room).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_town_steps_aside_for_a_mark_but_not_for_another_town() {
        let (room, stay) = ([0.0, 0.0, 80.0, 30.0], |_: f32| true);
        let mark = [40.0, 20.0, 60.0, 60.0];
        assert_eq!(dodge(room, 0..0, &[], stay), Some(0.0));
        assert_eq!(dodge(room, 0..1, &[mark], stay), Some(-10.5));
        // The nearer way is blocked, so it goes under.
        assert_eq!(dodge(room, 0..2, &[mark, [0.0, -8.0, 80.0, -4.0]], stay), None, "60 points down is too far to be the same place");
        assert_eq!(dodge(room, 0..2, &[[40.0, 9.0, 60.0, 29.0], [0.0, -8.0, 80.0, -4.0]], stay), Some(29.5));
        assert_eq!(dodge(room, 0..1, &[mark], |down| down > 0.0), None, "it would cross a warning\u{2019}s edge");
        assert_eq!(dodge(room, 0..0, &[mark], stay), None, "that's a town's room");
    }
}
