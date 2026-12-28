//! The radar around a place as one picture, from the lowest tilt of the nearest radar.
//!
//! The Level II files the app follows are some fifty for each scan. NOAA also has the lowest tilt's reflectivity as one file, at the
//! same detail: 50 to 400 KB, about every seven minutes. What's fetched stays in memory. Only the time it's from is ever saved.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use rune::Color;

use super::layout::{Look, PAD, line, say, that_fits};
use super::picture::{Align, Area, Mark, Picture, Words, argb, height, width};
use super::{Drawn, clock};
use crate::basemap::{self, Layer};
use crate::feed::tags;
use crate::files;
use crate::geo::{self, Camera, ORIGIN, PLACES, Site};
use crate::level3::radials::Radials;
use crate::level3::{BUCKET, stamp, starts};
use crate::net::{Client, Result};
use crate::palette::{Moment, Product};
use crate::places::Place;
use crate::recovery::now_ms;
use crate::sweep::{Format, Sweep};
use crate::theme::Theme;

/// Super-resolution reflectivity at the lowest tilt, and the number its files give themselves.
const PRODUCT: &str = "N0B";
const CODE: i16 = 153;
const ROWS: usize = 720;
const GATE_M: f32 = 250.0;

const MINUTE_MS: i64 = 60_000;
/// A picture older than this isn't shown at all.
pub const GONE_MS: i64 = 30 * MINUTE_MS;
/// Without a look for a new one in this long, something is wrong. There's one every fifteen minutes or so.
pub const LATE_MS: i64 = 20 * MINUTE_MS;
/// From the place to the nearer edges.
const REACH_M: f64 = 60_000.0;
const FILE: &str = "widget-radar-times.json";

pub struct Held {
    pub sweep: Arc<Sweep>,
    /// When it was last known to be the newest.
    pub checked_ms: i64,
}

static HELD: Mutex<BTreeMap<&str, Held>> = Mutex::new(BTreeMap::new());

/// The radar that covers a place, if one does.
fn over(place: &Place) -> Option<&'static Site> {
    let site = geo::nearest_site(place.at());
    (geo::distance_bearing(site.at, place.at()).0 <= geo::RANGE_M).then_some(site)
}

// ---- fetching

/// Fetches the newest picture for each place, unless it's here already. It says whether all went well.
pub fn renew(places: &[Place]) -> bool {
    let client = Client::unnamed();
    let mut sites: Vec<&Site> = places.iter().filter_map(over).collect();
    sites.sort_by_key(|site| site.id);
    sites.dedup_by_key(|site| site.id);
    HELD.lock().unwrap_or_else(PoisonError::into_inner).retain(|id, _| sites.iter().any(|site| site.id == *id));
    let went: Vec<bool> = sites.iter().map(|site| renew_one(&client, site).inspect_err(|error| eprintln!("widget: {}: {error}", site.id)).is_ok()).collect();
    went.into_iter().all(|well| well)
}

fn renew_one(client: &Client, site: &'static Site) -> Result<()> {
    let asked_ms = now_ms();
    let prefix = format!("{}_{PRODUCT}_", &site.id[1..]);
    let since = stamp(asked_ms - GONE_MS)?;
    let listing = client.text(&format!("{BUCKET}/?list-type=2&prefix={prefix}&start-after={prefix}{since}"))?;
    let newest = tags(&listing, "Key").filter_map(|key| key.strip_prefix(&prefix)).filter(|time| starts(time).is_some()).max();
    let held_ms = HELD.lock().unwrap_or_else(PoisonError::into_inner).get(site.id).map(|held| held.sweep.newest_ms);
    let sweep = match newest {
        Some(time) if held_ms.is_none_or(|held| starts(time).is_some_and(|ms| ms > held + MINUTE_MS)) => {
            Some(sweep(&client.bytes(&format!("{BUCKET}/{prefix}{time}"))?, site)?)
        }
        // The radar may be down, which is no fault of the network's.
        _ => None,
    };
    let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(sweep) = sweep {
        note_time(site, sweep.newest_ms);
        held.insert(site.id, Held { sweep: Arc::new(sweep), checked_ms: asked_ms });
    } else if let Some(held) = held.get_mut(site.id) {
        held.checked_ms = asked_ms;
    }
    Ok(())
}

pub fn sweep(file: &[u8], site: &Site) -> Result<Sweep> {
    let read = Radials::read(file, CODE, site)?;
    let format = Format { rows: ROWS, gates: read.gates, first_gate_m: GATE_M / 2.0, gate_m: GATE_M, scale: read.scale, offset: read.offset, interval: 0.0 };
    Ok(Sweep::whole(Moment::Reflectivity, format, read.elevation_deg, read.ms, read.radials.iter().map(|(at, codes)| (*at, codes.as_slice()))))
}

/// When each radar's last picture was from, for after Android has stopped the widgets and what they had in memory is gone.
fn times() -> BTreeMap<String, i64> {
    file().and_then(|file| serde_json::from_slice(&std::fs::read(file).ok()?).ok()).unwrap_or_default()
}

fn file() -> Option<PathBuf> {
    Some(files::cache()?.join(FILE))
}

fn note_time(site: &Site, ms: i64) {
    let mut times = times();
    times.insert(site.id.into(), ms);
    if let Some(file) = file() {
        files::replace(&file, &serde_json::to_string(&times).expect("times are plain data"), false).ok();
    }
}

// ---- drawing

/// `is_blank` is whether the home screen has no picture from before.
pub fn draw(look: &Look, place: &Place, is_blank: bool, now_ms: i64) -> Drawn {
    let Some(site) = over(place) else { return said(look, place, "No radar here covers this place.", None) };
    let held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
    let last_ms = times().get(site.id).copied().filter(|_| !is_blank);
    draw_held(look, place, site, held.get(site.id), last_ms, now_ms)
}

/// `last_ms` is when the picture on the home screen is from, even if what it was drawn from is no longer held.
pub fn draw_held(look: &Look, place: &Place, site: &Site, held: Option<&Held>, last_ms: Option<i64>, now_ms: i64) -> Drawn {
    let from = held.map(|held| held.sweep.newest_ms).or(last_ms);
    let Some(from_ms) = from else { return said(look, place, "No radar picture yet.\n\nTap to see it live in Doppler.", None) };
    // A clock that has been set back would keep it for too long.
    if !(-5 * MINUTE_MS..GONE_MS).contains(&(now_ms - from_ms)) {
        return said(look, place, &format!("The last radar picture, from {}, is too old to show.\n\nTap to see it live in Doppler.", clock(from_ms)), None);
    }
    let gone_ms = from_ms + GONE_MS;
    // The home screen still has the picture that was drawn from it.
    let Some(held) = held else { return Drawn { picture: Picture::default(), spoken: String::new(), again_ms: Some(gone_ms) } };
    let is_late = now_ms - held.checked_ms >= LATE_MS;
    let mut picture = Picture::default();
    around(&mut picture, look, place, site, held, is_late);
    let time = clock(from_ms);
    let spoken = if is_late {
        format!("{}. Not updated. Radar from {time}. Tap for live radar.", place.name)
    } else {
        format!("{}. Radar from {time}. Not live. Tap for live radar.", place.name)
    };
    let late_ms = (!is_late).then_some(held.checked_ms + LATE_MS);
    Drawn { picture, spoken, again_ms: late_ms.into_iter().chain([gone_ms]).min() }
}

fn said(look: &Look, place: &Place, words: &str, again_ms: Option<i64>) -> Drawn {
    let mut picture = Picture::default();
    picture.fill([0.0, 0.0, look.size[0], look.size[1]], 0.0, look.theme.widget());
    say(&mut picture, look, &place.name, words);
    Drawn { picture, spoken: format!("{}. {}", place.name, words.replace("\n\n", " ")), again_ms }
}

fn around(p: &mut Picture, look: &Look, place: &Place, site: &Site, held: &Held, is_late: bool) {
    let (t, [w, h]) = (look.theme, look.size);
    let time = clock(held.sweep.newest_ms);
    let (strong, small, pad) = (look.sized(14.5), look.sized(13.0), look.sized(9.0));
    let (first, second) = if is_late {
        ([format!("Not updated. Radar from {time}"), format!("Old: {time}")], "Tap for live radar")
    } else {
        ([format!("Radar from {time}"), time], "Not live. Tap for live radar")
    };
    let first = that_fits(first, look.wide(), strong);
    let is_one_line = width(&first, strong) + width(second, small) + 14.0 <= look.wide();
    let strip = 2.0 * pad + height(strong) + if is_one_line { 0.0 } else { height(small) };
    let map = [w, h - strip];

    let camera = Camera::around(place.at(), REACH_M, map);
    p.marks.push(ground(look, map, camera, site, &held.sweep));
    lines(p, look, map, camera);
    let pill = [10.0, 10.0, (10.0 + width(&place.name, strong) + 24.0).min(w - 10.0), 10.0 + height(strong) + 10.0];
    names(p, t, map, camera, look, pill);
    let [x, y] = camera.project(place.at(), map);
    for (radius, color) in [(7.5, Color::srgb(0x05070a).alpha(0.35)), (6.5, Color::WHITE), (4.3, t.accent())] {
        p.fill([x - radius, y - radius, x + radius, y + radius], radius, color);
    }
    p.fill(pill, (pill[3] - pill[1]) / 2.0, t.widget());
    line(p, place.name.as_str(), [pill[0] + 6.0, pill[1], pill[2] - 6.0, pill[3]], Align::Middle, strong, 700, t.ink());
    if is_late {
        p.fill([0.0, 0.0, map[0], map[1]], 0.0, t.widget().alpha(0.55));
    }
    p.fill([0.0, map[1], w, h], 0.0, t.widget());
    let color = if is_late { t.amber() } else { t.ink() };
    let top = map[1] + pad;
    line(p, first, [PAD, top, w - PAD, top + height(strong)], Align::Left, strong, 700, color);
    let (y, align) = if is_one_line { (top, Align::Right) } else { (top + height(strong), Align::Left) };
    line(p, second, [PAD, y, w - PAD, y + if is_one_line { height(strong) } else { height(small) }], align, small, 400, t.soft());
}

/// Where a point the built-in map gives is in the picture.
fn placing(camera: Camera, size: [f32; 2]) -> impl Fn([f32; 2]) -> [f32; 2] {
    let scale = camera.scale();
    let middle = [ORIGIN.x - camera.center.x, ORIGIN.y - camera.center.y];
    move |at| std::array::from_fn(|i| ((at[i] as f64 + middle[i]) * scale) as f32 + size[i] / 2.0)
}

/// The box the picture covers, as the built-in map has it.
fn covered(camera: Camera, size: [f32; 2]) -> [[f32; 2]; 2] {
    [camera.unproject([0.0, 0.0], size).local(), camera.unproject(size, size).local()]
}

/// Land and water with the radar's echoes over them. The colours are the app's own.
fn ground(look: &Look, size: [f32; 2], camera: Camera, site: &Site, sweep: &Sweep) -> Mark {
    let density = look.density.clamp(0.5, 4.0);
    let [across, down] = size.map(|points| (points * density).round().max(1.0) as usize);
    let paint = look.theme.paint();
    let [land, water] = [Color::srgb(land_rgb(paint.land)), look.theme.water()].map(argb);
    let mut pixels = vec![water; across * down];
    let place = placing(camera, size);
    for corners in basemap::parts().land(covered(camera, size)) {
        fill(&mut pixels, across, corners.map(|at| place(at).map(|n| n * density)), land);
    }
    for (i, pixel) in pixels.iter_mut().enumerate() {
        let at = [i % across, i / across].map(|n| (n as f32 + 0.5) / density);
        let (away, bearing) = geo::distance_bearing(site.at, camera.unproject(at, size));
        if let Some(value) = sweep.sample(away, bearing, false) {
            *pixel = over_ground(Product::Reflectivity.color(value), *pixel);
        }
    }
    Mark::Pixels { area: [0.0, 0.0, size[0], size[1]], across, argb: pixels }
}

fn land_rgb(land: [f32; 3]) -> u32 {
    land.iter().fold(0, |rgb, c| rgb << 8 | (c * 255.0).round() as u32)
}

/// Paints the pixels whose middles are in a triangle.
fn fill(pixels: &mut [u32], across: usize, [a, b, c]: [[f32; 2]; 3], color: u32) {
    let down = pixels.len() / across;
    let least = |i: usize| a[i].min(b[i]).min(c[i]).floor().max(0.0) as usize;
    let most = |i: usize, end: usize| (a[i].max(b[i]).max(c[i]).ceil().max(0.0) as usize).min(end);
    let side = |a: [f32; 2], b: [f32; 2], p: [f32; 2]| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    for y in least(1)..most(1, down) {
        for x in least(0)..most(0, across) {
            let p = [x as f32 + 0.5, y as f32 + 0.5];
            let sides = [side(a, b, p), side(b, c, p), side(c, a, p)];
            if sides.iter().all(|s| *s >= 0.0) || sides.iter().all(|s| *s <= 0.0) {
                pixels[y * across + x] = color;
            }
        }
    }
}

fn over_ground([r, g, b, a]: [u8; 4], under: u32) -> u32 {
    let [_, red, green, blue] = under.to_be_bytes();
    let mix = |over: u8, under: u8| ((over as u32 * a as u32 + under as u32 * (255 - a as u32) + 127) / 255) as u8;
    u32::from_be_bytes([255, mix(r, red), mix(g, green), mix(b, blue)])
}

/// Borders, coasts and main roads, as strong as the app has them this close.
fn lines(p: &mut Picture, look: &Look, size: [f32; 2], camera: Camera) {
    let paint = look.theme.paint();
    let [ink, halo, road] = [paint.ink, paint.halo, paint.road].map(|c| Color::srgb(land_rgb(c)));
    let (parts, place, within) = (basemap::parts(), placing(camera, size), covered(camera, size));
    let strokes = [
        (Layer::County, 1.0, ink.alpha(0.2)),
        (Layer::Road, 2.6, halo.alpha(0.3)),
        (Layer::Road, 1.1, road.alpha(0.55)),
        (Layer::Coast, 1.0, ink.alpha(0.2)),
        (Layer::State, 3.0, halo.alpha(0.32)),
        (Layer::State, 1.1, ink.alpha(0.42)),
    ];
    for (layer, width, color) in strokes {
        let runs = joined(parts.lines(layer, within)).into_iter().map(|run| run.into_iter().map(&place).collect::<Vec<_>>()).collect::<Vec<_>>();
        if !runs.is_empty() {
            p.marks.push(Mark::Line { runs, width, color });
        }
    }
}

/// Joins each segment to the one before it when it goes on from there.
fn joined(segments: impl Iterator<Item = [[f32; 2]; 2]>) -> Vec<Vec<[f32; 2]>> {
    let mut runs: Vec<Vec<[f32; 2]>> = Vec::new();
    for [from, to] in segments {
        match runs.last_mut() {
            Some(run) if run.last() == Some(&from) => run.push(to),
            _ => runs.push(vec![from, to]),
        }
    }
    runs
}

/// The larger towns, where their names have room.
fn names(p: &mut Picture, t: Theme, size: [f32; 2], camera: Camera, look: &Look, pill: Area) {
    const MOST: usize = 9;
    const LEAST_PEOPLE: u32 = 15_000;
    let [x, y] = [size[0] / 2.0, size[1] / 2.0];
    let mut taken = vec![pill, [x - 10.0, y - 10.0, x + 10.0, y + 10.0]];
    for town in PLACES.iter().take_while(|town| town.population >= LEAST_PEOPLE) {
        let [x, y] = camera.project(town.at, size);
        let words = look.sized(if town.population >= 200_000 { 13.5 } else { 12.0 });
        let (half, tall) = (width(town.name, words) / 2.0 + 3.0, height(words));
        // The place's own dot covers the middle of its town, whose name then goes under it.
        let y = if (x - size[0] / 2.0).abs() < half + 10.0 && (y - size[1] / 2.0).abs() < tall / 2.0 + 10.0 { size[1] / 2.0 + 10.0 + tall / 2.0 } else { y };
        let room = [x - half, y - tall / 2.0, x + half, y + tall / 2.0];
        let is_inside = room[0] > 2.0 && room[1] > 2.0 && room[2] < size[0] - 2.0 && room[3] < size[1] - 2.0;
        if !is_inside || taken.iter().any(|t| room[0] < t[2] && t[0] < room[2] && room[1] < t[3] && t[1] < room[3]) {
            continue;
        }
        let color = t.ink().alpha(if town.population >= 200_000 { 0.96 } else { 0.82 });
        p.write(Words {
            text: town.name.into(),
            at: [room[0], room[1]],
            wide: 2.0 * half,
            lines: 1,
            align: Align::Middle,
            size: words,
            weight: 600,
            color,
            halo: Some(t.name_halo()),
        });
        taken.push(room);
        if taken.len() == MOST {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::example;

    fn look() -> Look {
        Look { size: [348.0, 350.0], words: 1.0, theme: Theme::Dark, density: 1.0 }
    }

    fn text(drawn: &Drawn) -> String {
        drawn
            .picture
            .marks
            .iter()
            .filter_map(|mark| if let Mark::Words(words) = mark { Some(words.text.as_str()) } else { None })
            .collect::<Vec<_>>()
            .join(" | ")
    }

    #[test]
    fn a_real_file_of_the_lowest_tilt_reads_in_full_detail() {
        let site = geo::site("KATX").unwrap();
        let sweep = sweep(include_bytes!("../../assets/example-radar.bin"), site).unwrap();
        assert_eq!(Some(sweep.newest_ms), starts("2026_12_28_00_58_14"));
        let near = (0..720)
            .flat_map(|row| (4..400).map(move |gate| (gate as f64 * 250.0, row as f64 / 2.0)))
            .filter_map(|(away, bearing)| sweep.sample(away, bearing, false))
            .collect::<Vec<f32>>();
        assert!(near.len() > 1000 && near.iter().all(|dbz| (-32.0..80.0).contains(dbz)), "{}", near.len());
        assert!(super::sweep(b"nonsense", site).is_err());
    }

    #[test]
    fn it_never_passes_for_live_and_goes_after_half_an_hour() {
        let at = |minutes: i64| example::seattle(&look(), (minutes - 6) * MINUTE_MS);
        let (new, late, gone) = (at(6), at(25), at(30));
        assert!(text(&new).contains("Radar from") && text(&new).contains("Not live") && new.spoken.contains("Not live"), "{}", text(&new));
        assert!(text(&late).contains("Not updated"), "{}", text(&late));
        assert!(text(&gone).contains("too old to show"), "{}", text(&gone));
        let has_picture = |drawn: &Drawn| drawn.picture.marks.iter().any(|mark| matches!(mark, Mark::Pixels { .. }));
        assert_eq!([&new, &late, &gone].map(has_picture), [true, true, false]);
        assert!(new.again_ms < late.again_ms && gone.again_ms.is_none(), "it's drawn again for each");
    }

    #[test]
    fn with_its_data_gone_from_memory_the_picture_on_the_screen_stays_until_it_is_too_old() {
        let (site, place) = (geo::site("KATX").unwrap(), Place::new("Seattle", geo::Point::from_lat_lon(47.6, -122.3)));
        let at = |minutes: i64| draw_held(&look(), &place, site, None, Some(0), minutes * MINUTE_MS);
        assert!(at(10).picture.marks.is_empty() && at(10).again_ms == Some(GONE_MS));
        assert!(text(&at(31)).contains("too old to show"));
        assert!(text(&draw_held(&look(), &place, site, None, None, 0)).contains("No radar picture yet"));
    }

    #[test]
    fn a_place_no_radar_covers_says_so() {
        let place = Place::new("Paris", geo::Point::from_lat_lon(48.86, 2.35));
        assert!(text(&draw(&look(), &place, false, 0)).contains("No radar here covers this place"));
    }

    #[test]
    fn at_any_size_its_words_stay_inside_and_what_it_says_of_its_age_has_room() {
        for size in [[180.0, 150.0], [250.0, 180.0], [348.0, 350.0], [700.0, 200.0]] {
            for words in [0.8, 1.0, 1.5] {
                for after in [0, 19 * MINUTE_MS] {
                    let drawn = example::seattle(&Look { size, words, ..look() }, after);
                    for mark in &drawn.picture.marks {
                        let Mark::Words(one) = mark else { continue };
                        let right = one.at[0] + one.wide;
                        assert!(one.at[0] >= 0.0 && right <= size[0] && one.at[1] >= 0.0 && one.at[1] + height(one.size) <= size[1], "{one:?} at {size:?}");
                        assert!(!one.text.contains("7:58") || width(&one.text, one.size) <= one.wide, "{one:?} at {size:?} {words}");
                    }
                }
            }
        }
    }
}
