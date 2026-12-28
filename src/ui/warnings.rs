//! The warnings and watches in force: the button that counts them, and the list.

use super::*;
use crate::panel;

/// The button for the list, which counts what's in it. `None` when there's nothing to say, unless it's wanted to put the list away.
pub fn button(s: &State) -> Option<El> {
    let (t, listed) = (s.theme, s.listed());
    let (counts, words) = panel::button(&listed, s.forecast.on).or_else(|| s.list_open.then(|| (Vec::new(), "Warnings".to_owned())))?;
    let mut button = row()
        .key("warnings")
        .role("button")
        .h(34.0)
        .px(13.0)
        .gap(9.0)
        .items_center()
        .hover(t.tint(0.05))
        .press(t.tint(0.09))
        .focusable(true)
        .on_press(|s: &mut State| s.list_open = !s.list_open);
    let doubtful = !s.warnings.is_whole() && !s.warnings.is_loading();
    for (kind, count) in counts {
        button = button.child(row().gap(5.0).items_center().child(mark(t, kind)).child(text(count.to_string()).font(STRONG).color(t.ink())));
    }
    if !words.is_empty() {
        button = button.child(text(words).font(BODY).color(if doubtful { t.amber() } else { t.soft() }));
    }
    Some(glass(t, button.label(panel::button_spoken(&listed, s.forecast.on))).radius(17.0))
}

/// A dot for a warning, and a ring for a watch. `None` stands for every other kind at once, so its dot has no kind's colour.
pub fn mark(t: Theme, kind: Option<Kind>) -> El {
    let color = kind.map_or(t.soft(), |kind| rgb(t.warning(kind)));
    if kind.is_some_and(Kind::is_watch) { el().size(8.0, 8.0).radius(4.0).border(2.0, color) } else { dot(7.0, color) }
}

/// The list, at the right: the alerts at the user's places, those that stand out, and then the rest.
pub fn panel(s: &State) -> El {
    let (t, listed, watched) = (s.theme, s.listed(), s.watched());
    let parts = panel::sections(listed.alerts.iter().copied(), &watched);
    let trust = panel::trust_note(&listed, &jiff::Zoned::now()).map(|(words, doubtful)| note(words, if doubtful { t.amber() } else { t.soft() }));
    let ahead = s.forecast.on.then(|| note("This list is as of now. The forecast doesn\u{2019}t include warnings.".to_owned(), t.ink()));
    let left_out = panel::left_out_note(&listed, !watched.is_empty()).map(|words| note(words, t.soft()));
    let personal = !parts.yours.is_empty() || listed.unchecked.is_some();
    let list = col()
        .key("list")
        .w_full()
        .shrink()
        .min_h(0.0)
        .padding(6.0)
        .gap(1.0)
        .scroll(ScrollSpec::default())
        .children(trust)
        .children(ahead)
        .children(personal.then(|| heading(t, "Your places")))
        .children(parts.yours.iter().map(|yours| warning_row(s, yours.warning, Some(yours))))
        .children(listed.unchecked.clone().map(|words| note(words, t.amber())))
        .children((personal && !parts.urgent.is_empty()).then(|| heading(t, "Elsewhere")))
        .children(parts.urgent.iter().map(|warning| warning_row(s, warning, None)))
        .children(watches(s, &parts.watches, &watched))
        .children(other_warnings(s, "On land", &parts.land))
        .children(other_warnings(s, "At sea", &parts.sea))
        .children(left_out);
    let panel = solid(glass(t, col().child(list))).key("warning-panel").w(PANEL_W).max_h(side_h(s)).clip_rounded(13.0);
    el().key("warning-place").absolute((s.window[0] - PANEL_W - MARGIN).max(0.0), 52.0).frame_motion(Anim::INSTANT).child(panel)
}

fn note(words: String, color: Color) -> El {
    text(words).font(BODY).color(color).wrap().w_full().padding(11.0)
}

fn is_open(s: &State, w: &Warning) -> bool {
    s.selected.as_ref() == Some(&w.key)
}

/// The watches away from the user's places, under a line that shows or hides them.
fn watches(s: &State, watches: &[&Warning], watched: &[Place]) -> Vec<El> {
    if watches.is_empty() {
        return Vec::new();
    }
    let open = s.elsewhere_open || watches.iter().any(|w| is_open(s, w));
    let name = panel::watches_heading(watches, watched);
    let fold = fold(s.theme, "watches", None, name, open).on_press(move |s: &mut State| s.show_elsewhere(!open));
    let shown = watches.iter().filter(|_| open).map(|warning| warning_row(s, warning, None));
    std::iter::once(fold).chain(shown).collect()
}

/// Every group of the other warnings on land or at sea, under its heading.
fn other_warnings(s: &State, name: &'static str, groups: &[panel::Group]) -> Vec<El> {
    if groups.is_empty() {
        return Vec::new();
    }
    let groups = groups.iter().flat_map(|group| group_rows(s, group));
    std::iter::once(heading(s.theme, name)).chain(groups).collect()
}

/// The warnings of one name, which a long group keeps under a line that shows or hides them.
fn group_rows(s: &State, group: &panel::Group) -> Vec<El> {
    let open = !group.is_long() || s.open_groups.iter().any(|event| event == group.event) || group.warnings.iter().any(|w| is_open(s, w));
    let fold = group.is_long().then(|| {
        let (event, color) = (group.event.to_owned(), rgb(s.theme.warning(group.warnings[0].kind)));
        fold(s.theme, group.event, Some(color), panel::group_heading(group), open).on_press(move |s: &mut State| s.show_group(&event, !open))
    });
    let shown = group.warnings.iter().filter(|_| open).map(|warning| warning_row(s, warning, None));
    fold.into_iter().chain(shown).collect()
}

/// When the storm comes near each of the user's places, in words.
pub fn arrival_lines(s: &State, w: &Warning) -> Vec<String> {
    let (now, zone) = (jiff::Timestamp::now(), jiff::tz::TimeZone::system());
    s.watched().iter().filter_map(|place| arrival_text(w, place, now, &zone, s.units)).collect()
}

/// When the storm comes near each of the user's places.
fn arrivals(s: &State, w: &Warning) -> Option<El> {
    let lines = arrival_lines(s, w);
    let line = |line: String| text(line).font(STRONG).color(s.theme.ink()).wrap().w_full();
    (!lines.is_empty()).then(|| col().w_full().pt(8.0).gap(4.0).children(lines.into_iter().map(line)))
}

/// A line that shows or hides a long group, whose press the caller gives.
fn fold(t: Theme, key: &str, color: Option<Color>, name: String, open: bool) -> El {
    row()
        .key(key.to_owned())
        .role("button")
        .label(format!("{} {name}", if open { "Hide" } else { "Show" }))
        .w_full()
        .h(34.0)
        .px(10.0)
        .gap(10.0)
        .items_center()
        .radius(9.0)
        .hover(t.tint(0.05))
        .focusable(true)
        .children(color.map(|color| el().w(3.0).h(14.0).radius(1.5).fill(color)))
        .child(text(name).font(STRONG).color(t.soft()))
        .child(spacer())
        .child(if open { chevron_up(t) } else { chevron(t) })
}

/// A warning in the list, in full while it's open. `yours` says which of the user's places it covers, and the part of it they're in.
fn warning_row(s: &State, w: &Warning, yours: Option<&panel::Yours>) -> El {
    let (t, open, key) = (s.theme, is_open(s, w), w.key.clone());
    let part = yours.map_or(w, |yours| yours.part);
    let left = panel::remaining(part, &jiff::Zoned::now());
    let head = row()
        .w_full()
        .gap(8.0)
        .items_center()
        .child(text(w.title()).font(STRONG).color(t.ink()).grow(1.0).truncate())
        .child(text(left.clone()).font(SMALL).color(t.soft()));
    let mut body = col().grow(1.0).shrink().min_w(0.0).gap(3.0).child(head);
    if let Some(yours) = yours {
        body = body.child(text(yours.places.clone()).font(NAMES).color(t.ink()).w_full().truncate());
    }
    if !open || w.parts.is_empty() {
        let areas = small(t, part.areas.clone());
        body = body.child(if open { areas.wrap() } else { areas.truncate() });
    }
    if open {
        body = body.children(in_full(s, w, part));
    }
    row()
        .key(format!("warning-{}", w.key))
        .role("button")
        .label(format!("{}{}, {}, {}", w.title(), yours.map_or_else(String::new, |yours| format!(" at {}", yours.places)), part.areas, left))
        .w_full()
        .px(10.0)
        .py(9.0)
        .gap(10.0)
        .radius(9.0)
        .fill(t.tint(if open { 0.06 } else { 0.0 }))
        .hover(t.tint(0.05))
        .focusable(true)
        .on_press(move |s: &mut State| if s.selected.as_ref() == Some(&key) { s.selected = None } else { s.select(&key) })
        .child(el().w(3.0).radius(1.5).fill(rgb(t.warning(w.kind))))
        .child(body)
}

fn small(t: Theme, words: String) -> El {
    text(words).font(SMALL).color(t.soft()).w_full()
}

/// All there is to read of an open warning, beginning with `first`, the part the user's places are in.
fn in_full(s: &State, w: &Warning, first: &Warning) -> Vec<El> {
    let (t, now) = (s.theme, jiff::Zoned::now());
    let mut all: Vec<El> = (!w.tags.is_empty()).then(|| tags(t, w)).into_iter().chain(arrivals(s, w)).collect();
    let mut parts: Vec<&Warning> = w.parts().iter().collect();
    parts.sort_by_key(|part| *part != first);
    for part in parts {
        if !w.parts.is_empty() {
            all.push(text(part.areas.clone()).font(NAMES).color(t.ink()).wrap().w_full().pt(9.0));
        }
        if w.kind.is_other() {
            all.push(small(t, units::lasts(part.still_to_start(now.timestamp()), part.expires, part.open_ended, &now)).wrap());
        }
        all.push(text(part.body.clone()).font(TextStyle::new(12.0, 420.0).lh(18.0)).color(t.prose()).wrap().w_full().pt(5.0));
    }
    all.extend(map_note(s, w).map(|note| small(t, note.to_owned()).wrap().pt(6.0)));
    all.push(small(t, w.office.clone()).wrap().pt(6.0));
    all
}

/// What the Weather Service adds to a warning's name, such as what was seen.
fn tags(t: Theme, w: &Warning) -> El {
    let color = rgb(t.warning(w.kind));
    let (ink, shade) = if t == Theme::Light { (t.ink(), 0.24) } else { (color, 0.13) };
    let tag = |tag: &String| text(tag.clone()).font(SMALL).color(ink).px(7.0).py(2.5).radius(6.0).fill(color.alpha(shade));
    row().pt(6.0).gap(5.0).flex_wrap().children(w.tags.iter().map(tag))
}

/// Why the map doesn't show where a warning is, or not all of it.
pub fn map_note(s: &State, w: &Warning) -> Option<&'static str> {
    if !w.kind.is_other() {
        return None;
    }
    if w.area.edges.is_empty() {
        Some("The map can\u{2019}t show where this is")
    } else if w.area.missing > 0 {
        Some("The map can\u{2019}t show all of this")
    } else {
        s.is_drawn_as_coast(&w.event).then_some("The map marks this along the coast, with the hurricane\u{2019}s track")
    }
}

/// The same with the other warnings turned off, none at a saved place, and of the kinds that stand out only these.
pub fn others_off(s: &mut State, stays: impl Fn(Kind) -> bool) {
    scene(s);
    s.places.clear();
    let left = s.warnings.list.iter().filter(|w| w.kind.is_other() || stays(w.kind)).cloned().collect();
    s.warnings.stage(left);
    s.layers.warnings = false;
}

/// Made-up warnings of many kinds at once around the Chesapeake Bay, with three saved places among them.
pub fn scene(s: &mut State) {
    use serde_json::{Value, json};
    let now = jiff::Timestamp::now();
    let after = |hours: f64| (now + jiff::SignedDuration::from_secs((hours * 3600.0) as i64)).to_string();
    // What it's called, its VTEC code, the areas and zones it names, and the hours in which it starts and ends.
    let alert = |event: &str, code: &str, areas: &str, zones: &[&str], [starts, ends]: [f64; 2]| {
        let zones: Vec<String> = zones.iter().map(|zone| format!("https://api.weather.gov/zones/{zone}")).collect();
        json!({ "geometry": null, "properties": {
            "id": format!("made-up {event} {areas}"), "areaDesc": areas, "event": event, "urgency": "Expected", "senderName": "Made up, for a snapshot",
            "onset": after(starts), "expires": after(ends), "ends": after(ends), "affectedZones": zones, "description": "A made-up warning for a snapshot.",
            "parameters": { "VTEC": if code.is_empty() { vec![] } else { vec![format!("/O.NEW.{code}.261227T1800Z-261228T1800Z/")] } },
        } })
    };
    let boxed = |mut alert: Value, [west, south, east, north]: [f64; 4]| {
        alert["geometry"] = json!({ "type": "Polygon", "coordinates": [[[west, south], [east, south - 0.08], [east + 0.06, north], [west + 0.1, north + 0.07], [west, south]]] });
        alert
    };
    let mut alerts = vec![
        boxed(alert("Tornado Warning", "KAKQ.TO.W.0001", "Louisa, VA", &[], [0.0, 0.5]), [-78.2, 37.85, -77.75, 38.1]),
        boxed(alert("Severe Thunderstorm Warning", "KAKQ.SV.W.0001", "Goochland, VA; Hanover, VA", &[], [0.0, 0.7]), [-78.1, 37.5, -77.2, 37.9]),
        boxed(alert("Flash Flood Warning", "KAKQ.FF.W.0001", "Dinwiddie, VA; Prince George, VA", &[], [0.0, 3.0]), [-77.8, 36.95, -77.1, 37.35]),
        alert("Tornado Watch", "KAKQ.TO.A.0740", "Henrico, VA; Hanover, VA", &["county/VAC087", "county/VAC085"], [0.0, 5.0]),
        alert("Evacuation Immediate", "", "Lancaster, PA", &["county/PAC071"], [0.0, 6.0]),
        boxed(alert("Snow Squall Warning", "KCTP.SQ.W.0001", "Centre, PA; Mifflin, PA", &[], [0.0, 0.6]), [-78.2, 40.6, -77.2, 41.0]),
        boxed(
            alert("Special Marine Warning", "KLWX.MA.W.0001", "Chesapeake Bay from Sandy Point to North Beach MD", &["forecast/ANZ532"], [0.0, 1.0]),
            [-76.55, 38.7, -76.25, 39.0],
        ),
        alert("Hurricane Warning", "KAKQ.HU.W.1014", "Accomack; Northampton", &["forecast/VAZ099", "forecast/VAZ100"], [0.0, 30.0]),
        alert(
            "Tropical Storm Warning",
            "KAKQ.TR.W.1014",
            "Gloucester; Middlesex; Mathews; Lancaster",
            &["forecast/VAZ084", "forecast/VAZ085", "forecast/VAZ086", "forecast/VAZ078"],
            [0.0, 30.0],
        ),
        alert(
            "Blizzard Warning",
            "KLWX.BZ.W.0001",
            "Garrett; Allegany; Grant; Mineral; Pendleton",
            &[
                "forecast/MDZ501",
                "forecast/MDZ502",
                "forecast/MDZ509",
                "forecast/MDZ510",
                "forecast/WVZ501",
                "forecast/WVZ502",
                "forecast/WVZ503",
                "forecast/WVZ504",
                "forecast/WVZ505",
                "forecast/WVZ506",
            ],
            [0.0, 20.0],
        ),
        alert("Winter Storm Warning", "KLWX.WS.W.0004", "Augusta; Rockingham; Page", &["forecast/VAZ025", "forecast/VAZ026", "forecast/VAZ029"], [5.0, 20.0]),
        alert(
            "Winter Storm Warning",
            "KLWX.WS.W.0004",
            "Northern Virginia Blue Ridge; Central Virginia Blue Ridge",
            &["forecast/VAZ507", "forecast/VAZ508"],
            [5.0, 23.0],
        ),
        alert(
            "Ice Storm Warning",
            "KLWX.IS.W.0001",
            "Nelson; Albemarle; Greene; Madison",
            &["forecast/VAZ036", "forecast/VAZ037", "forecast/VAZ038", "forecast/VAZ039"],
            [0.0, 14.0],
        ),
        alert(
            "High Wind Warning",
            "KPHI.HW.W.0009",
            "New Castle; Kent; Inland Sussex; Caroline",
            &["forecast/DEZ001", "forecast/DEZ002", "forecast/DEZ003", "forecast/MDZ020"],
            [0.0, 9.0],
        ),
        alert(
            "Extreme Cold Warning",
            "KCTP.EC.W.0002",
            "Cambria; Blair; Huntingdon; Bedford",
            &["forecast/PAZ024", "forecast/PAZ025", "forecast/PAZ026", "forecast/PAZ034"],
            [9.0, 26.0],
        ),
        alert("Red Flag Warning", "KPHI.FW.W.0003", "Burlington; Ocean", &["fire/NJZ019", "fire/NJZ020", "fire/NJZ027"], [0.0, 7.0]),
        alert(
            "Coastal Flood Warning",
            "KPHI.CF.W.0003",
            "Coastal Atlantic; Coastal Ocean; Atlantic Coastal Cape May",
            &["forecast/NJZ024", "forecast/NJZ025", "forecast/NJZ026"],
            [0.0, 11.0],
        ),
        boxed(alert("Flood Warning", "KCTP.FL.W.0023", "Dauphin, PA; Perry, PA", &["county/PAC043"], [0.0, 60.0]), [-77.1, 40.3, -76.8, 40.6]),
        alert("Freeze Warning", "KRNK.FZ.W.0002", "Charlotte; Campbell; Appomattox", &["forecast/VAZ059", "forecast/VAZ045", "forecast/VAZ046"], [8.0, 17.0]),
        alert(
            "Storm Warning",
            "KAKQ.SR.W.0001",
            "Waters from Fenwick Island DE to Cape Charles Light VA",
            &["forecast/ANZ680", "forecast/ANZ682", "forecast/ANZ684"],
            [3.0, 22.0],
        ),
        alert(
            "Hazardous Seas Warning",
            "KPHI.SE.W.0001",
            "Waters from Little Egg Inlet NJ to Fenwick Island DE",
            &["forecast/ANZ482", "forecast/ANZ483", "forecast/ANZ485"],
            [0.0, 22.0],
        ),
        // One added since this was written, for a zone drawn since.
        alert("Meteotsunami Warning", "", "Somewhere new", &["forecast/ANZ999"], [0.0, 2.0]),
    ];
    let gales = [
        ("ANZ630", "Smith Point to Windmill Point"),
        ("ANZ631", "Windmill Point to New Point Comfort"),
        ("ANZ632", "New Point Comfort to Little Creek"),
        ("ANZ650", "Fenwick Island to Chincoteague"),
        ("ANZ652", "Chincoteague to Parramore Island"),
        ("ANZ654", "Parramore Island to Cape Charles Light"),
        ("ANZ656", "Cape Charles Light to North Carolina"),
    ];
    alerts.extend(
        gales
            .iter()
            .enumerate()
            .map(|(i, (zone, name))| alert("Gale Warning", &format!("KAKQ.GL.W.{:04}", i + 1), name, &[&format!("forecast/{zone}")], [0.0, 15.0])),
    );
    s.warnings.stage(crate::alerts::parse(&json!({ "features": alerts }).to_string()).expect("made-up warnings are well formed"));
    s.staged = true;
    let place =
        |name: &str, lat, lon, zones: [&str; 3]| Place { zones: zones.map(str::to_owned).to_vec(), ..Place::new(name, geo::Point::from_lat_lon(lat, lon)) };
    s.places = vec![
        place("Home", 38.03, -78.48, ["VAC540", "VAZ037", "fire/VAZ037"]),
        place("Cabin", 38.45, -78.87, ["VAC165", "VAZ026", "fire/VAZ026"]),
        place("Office", 38.9, -77.03, ["DCC001", "DCZ001", "fire/DCZ001"]),
    ];
    (s.national, s.list_open) = (true, true);
    s.size = [1280.0, 820.0];
    s.camera = geo::Camera::around(geo::Point::from_lat_lon(38.9, -76.4), 260_000.0, s.size);
}
