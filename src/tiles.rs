//! The detailed ground under the radar: streets from OpenFreeMap, and photos of the ground from the
//! USGS and USDA. What's here decides which tiles the view needs, and what stands in until they come.

mod cache;
mod fetch;
pub mod mvt;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use rune::AppHandle;

use crate::State;
use crate::geo::{Camera, Point};

/// The zoom streets start at. Further out, the embedded map says as much.
pub const STREETS_FROM: f64 = 15.2;
/// The zoom from which the USGS's own photos would look soft, so the USDA's take over.
const CLOSE_UPS_FROM: f64 = 23.2;
/// How much the tiles in memory may come to. What's on show stays whatever it comes to.
const MOST_BYTES: usize = crate::limits::HERE.tiles;
/// How far past the edges of the map tiles are fetched, in points, so that panning finds them there.
const MARGIN: f64 = 48.0;
/// How many levels coarser the tiles are that come first, to stand in for the rest.
const COARSER: u8 = 3;
/// The finest level at which the USGS's photos cover the whole world, sea and all.
const EVERYWHERE: u8 = 8;
const FADE_SECONDS: f64 = 0.25;
/// How long a tile that couldn't be had is left alone.
const LEAVE_SECONDS: f64 = 600.0;

/// A square of the map: the whole world at `z` 0, and quarters of the one above from then on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct TileId {
    pub z: u8,
    pub x: u32,
    pub y: u32,
}

impl TileId {
    pub fn over(p: Point, z: u8) -> Self {
        let count = 1u32 << z;
        let along = |v: f64| ((v * count as f64).max(0.0) as u32).min(count - 1);
        Self { z, x: along(p.x), y: along(p.y) }
    }

    /// Its north-west and south-east corners.
    pub fn bounds(self) -> (Point, Point) {
        let side = self.side();
        let min = Point { x: self.x as f64 * side, y: self.y as f64 * side };
        (min, Point { x: min.x + side, y: min.y + side })
    }

    pub fn side(self) -> f64 {
        (-(self.z as f64)).exp2()
    }

    fn up(self, levels: u8) -> Self {
        Self { z: self.z - levels, x: self.x >> levels, y: self.y >> levels }
    }

    fn quarters(self) -> [Self; 4] {
        [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(x, y)| Self { z: self.z + 1, x: self.x * 2 + x, y: self.y * 2 + y })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    /// OpenStreetMap's roads, water, parks and buildings, from OpenFreeMap.
    Streets,
    /// The USGS's photos, at any zoom.
    Photos,
    /// The USDA's sharper ones, for close up. They cover the lower 48 states and parts of the islands.
    CloseUps,
}

impl Source {
    const ALL: [Source; 3] = [Source::Streets, Source::Photos, Source::CloseUps];

    /// The coarsest and finest tiles asked for.
    fn levels(self) -> (u8, u8) {
        match self {
            Source::Streets => (6, 14),
            Source::Photos => (3, 16),
            Source::CloseUps => (15, 18),
        }
    }

    /// The level that looks sharp at a zoom, if this source is any use there.
    fn level(self, zoom: f64) -> Option<u8> {
        let (from, level) = match self {
            Source::Streets => (STREETS_FROM, (zoom - 8.65).floor()),
            Source::Photos => (0.0, (zoom - 7.6).round()),
            Source::CloseUps => (CLOSE_UPS_FROM, (zoom - 8.2).round()),
        };
        let (coarsest, finest) = self.levels();
        (zoom >= from).then(|| (level as u8).clamp(coarsest, finest))
    }
}

pub type Key = (Source, TileId);

/// What the GPU needs of a tile, once.
pub enum Upload {
    Streets { points: Vec<[i16; 2]>, indices: Vec<u32>, segments: Vec<[i16; 4]> },
    Photo { width: u32, height: u32, rgba: Vec<u8> },
}

pub struct Tile {
    pub key: Key,
    /// Taken when it's uploaded, so that it isn't kept twice.
    pub upload: Mutex<Option<Upload>>,
    /// Which parts of the upload are what, and the names, for a street tile.
    pub streets: mvt::Streets,
    /// It has no clear parts, where a coarser photo must show through.
    whole: bool,
    bytes: usize,
}

impl Tile {
    fn streets(key: Key, mut streets: mvt::Streets) -> Self {
        let bytes = streets.bytes();
        let upload = Upload::Streets {
            points: std::mem::take(&mut streets.points),
            indices: std::mem::take(&mut streets.indices),
            segments: std::mem::take(&mut streets.segments),
        };
        Self { key, upload: Mutex::new(Some(upload)), streets, whole: true, bytes }
    }

    fn photo(key: Key, (width, height, rgba): (u32, u32, Vec<u8>)) -> Self {
        let whole = key.0 != Source::Photos || rgba.as_chunks::<4>().0.iter().all(|p| p[3] > 250);
        Self { key, bytes: rgba.len(), whole, upload: Mutex::new(Some(Upload::Photo { width, height, rgba })), streets: mvt::Streets::default() }
    }
}

struct Held {
    /// `None` for one that couldn't be had.
    tile: Option<Arc<Tile>>,
    landed: f64,
    used: u64,
}

/// A tile to draw, or the part of one that stands in for a tile that hasn't come.
pub struct Piece {
    pub tile: Arc<Tile>,
    pub within: TileId,
    /// How far it has faded in.
    pub opacity: f32,
}

/// The detailed ground in view.
#[derive(Default)]
pub struct Ground {
    pub streets: Vec<Piece>,
    /// In the order they're drawn: a sharper one may lie over a softer one.
    pub photos: Vec<Piece>,
    /// Streets, or what stands in for them, reach every corner of the view.
    pub streets_cover: bool,
    pub photos_cover: bool,
}

#[derive(Default)]
pub struct Tiles {
    held: HashMap<Key, Held>,
    /// The tiles the view is made of, nearest its middle first.
    view: Vec<Key>,
    /// What the feed was last asked for.
    asked: Vec<Key>,
    failing: HashSet<Source>,
    feed: Option<fetch::Feed>,
    /// The GPU has lost what it was given.
    lost: Arc<AtomicBool>,
    turn: u64,
}

enum Heard {
    Tile(Arc<Tile>),
    Missing(Key),
    Failing(Source),
}

impl Tiles {
    /// Shared with the GPU's side, which says through it when a tile must be fetched again.
    pub fn lost(&self) -> &Arc<AtomicBool> {
        &self.lost
    }

    fn tile(&self, key: Key) -> Option<(&Arc<Tile>, f64)> {
        self.held.get(&key).and_then(|h| Some((h.tile.as_ref()?, h.landed)))
    }

    /// Finds what to draw over `id`: its own tile, or finer ones already here, or part of a coarser
    /// one. Says whether that leaves no gap.
    fn resolve(&self, source: Source, id: TileId, now: f64, out: &mut Vec<Piece>) -> bool {
        let Some((tile, landed)) = self.tile((source, id)) else { return self.stand_in(source, id, 2, out) };
        // Photos fade in over what stood in for them. A street tile matches the one before it closely.
        let opacity = if source == Source::Streets || rune::is_headless() { 1.0 } else { ((now - landed) / FADE_SECONDS).clamp(0.0, 1.0) as f32 };
        if opacity < 1.0 {
            self.stand_in(source, id, 2, out);
        } else {
            self.lay_under(tile, id, out);
        }
        out.push(Piece { tile: tile.clone(), within: id, opacity });
        true
    }

    fn stand_in(&self, source: Source, id: TileId, deeper: u8, out: &mut Vec<Piece>) -> bool {
        let (coarsest, finest) = source.levels();
        if deeper > 0 && id.z < finest && self.has_finer(source, id, deeper) {
            let quarters = id.quarters().map(|q| match self.tile((source, q)) {
                Some((tile, _)) => {
                    self.lay_under(tile, q, out);
                    out.push(Piece { tile: tile.clone(), within: q, opacity: 1.0 });
                    true
                }
                None => self.stand_in(source, q, deeper - 1, out),
            });
            return quarters.iter().all(|q| *q);
        }
        let coarser = (1..=id.z.saturating_sub(coarsest)).find_map(|n| self.tile((source, id.up(n))));
        if let Some((tile, _)) = coarser {
            self.lay_under(tile, id, out);
            out.push(Piece { tile: tile.clone(), within: id, opacity: 1.0 });
        }
        coarser.is_some()
    }

    /// Photos stop a little way out to sea and past the border. A coarser one goes on under them.
    fn lay_under(&self, tile: &Tile, within: TileId, out: &mut Vec<Piece>) {
        let (source, id) = tile.key;
        if !tile.whole {
            let coarser = (1..=id.z - source.levels().0).filter_map(|n| self.tile((source, id.up(n)))).find(|(t, _)| t.whole);
            out.extend(coarser.map(|(tile, _)| Piece { tile: tile.clone(), within, opacity: 1.0 }));
        }
    }

    fn has_finer(&self, source: Source, id: TileId, deeper: u8) -> bool {
        id.quarters().into_iter().any(|q| self.tile((source, q)).is_some() || deeper > 1 && q.z < source.levels().1 && self.has_finer(source, q, deeper - 1))
    }

    fn of(&self, source: Source) -> impl Iterator<Item = TileId> {
        self.view.iter().filter(move |k| k.0 == source).map(|k| k.1)
    }

    fn ground(&self, now: f64) -> Ground {
        let mut ground = Ground::default();
        ground.streets_cover = self.lay(Source::Streets, now, &mut ground.streets);
        ground.photos_cover = self.lay(Source::Photos, now, &mut ground.photos);
        self.lay(Source::CloseUps, now, &mut ground.photos);
        ground
    }

    /// Lays out a source's tiles, and says whether it has any over the view and they leave no gap.
    fn lay(&self, source: Source, now: f64, out: &mut Vec<Piece>) -> bool {
        let (mut any, mut whole) = (false, true);
        for id in self.of(source) {
            any = true;
            whole &= self.resolve(source, id, now, out);
        }
        any && whole
    }

    /// Some of a source's tiles for this view haven't come.
    fn lacks(&self, source: Source) -> bool {
        self.of(source).any(|id| !self.held.contains_key(&(source, id)))
    }

    /// Forgets the tiles the GPU has lost, and which couldn't be had once it's time to try them again.
    fn forget(&mut self, now: f64) {
        if self.lost.swap(false, Ordering::Relaxed) {
            self.held.retain(|_, h| h.tile.is_none());
        }
        self.held.retain(|_, h| h.tile.is_some() || (now - h.landed) < LEAVE_SECONDS);
    }

    /// Notes that what's on show, and what's wanted, is in use.
    fn mark_used(&mut self, wanted: &[Key], now: f64) {
        self.turn += 1;
        let shown = self.ground(now);
        for key in shown.streets.iter().chain(&shown.photos).map(|p| p.tile.key).chain(wanted.iter().copied()) {
            if let Some(held) = self.held.get_mut(&key) {
                held.used = self.turn;
            }
        }
    }

    /// Lets go of the tiles unused for longest once there are too many.
    fn trim(&mut self, most: usize) {
        let mut total: usize = self.held.values().filter_map(|h| Some(h.tile.as_ref()?.bytes)).sum();
        if total <= most {
            return;
        }
        let mut spare: Vec<(u64, Key)> = self.held.iter().filter(|(_, h)| h.used < self.turn && h.tile.is_some()).map(|(k, h)| (h.used, *k)).collect();
        spare.sort_by_key(|s| s.0);
        for (_, key) in spare {
            if total <= most {
                return;
            }
            total -= self.held.remove(&key).and_then(|h| Some(h.tile?.bytes)).unwrap_or(0);
        }
    }

    /// Tells the feed which tiles are wanted, if that has changed.
    fn ask(&mut self, wanted: Vec<Key>, online: bool) {
        let Some(feed) = &self.feed else { return };
        feed.set_online(online);
        if wanted != self.asked {
            feed.want(&wanted);
            self.asked = wanted;
        }
    }

    fn hear(&mut self, heard: Heard, now: f64) {
        let (key, tile) = match heard {
            Heard::Tile(tile) => (tile.key, Some(tile)),
            Heard::Missing(key) => (key, None),
            Heard::Failing(source) => {
                self.failing.insert(source);
                return;
            }
        };
        self.failing.remove(&key.0);
        // A fresh copy of one already here takes its place without fading in again.
        let landed = self.held.get(&key).filter(|h| h.tile.is_some() && tile.is_some()).map_or(now, |h| h.landed);
        self.held.insert(key, Held { tile, landed, used: self.turn });
        if let Some(feed) = &self.feed {
            feed.heard(key);
        }
    }

    /// Tries again at once, on a network that may not be the one that failed.
    pub fn again(&mut self) {
        self.failing.clear();
        self.held.retain(|_, h| h.tile.is_some());
        if let Some(feed) = &self.feed {
            feed.again();
        }
    }
}

impl State {
    /// The detailed ground in view, as far as it has come.
    pub fn detailed_ground(&self) -> Ground {
        self.tiles.ground(self.now)
    }

    /// Works out which tiles the view needs, and asks for those that aren't here.
    pub fn steer_tiles(&mut self) {
        if self.size[0] == 0.0 {
            return;
        }
        let sources: &[Source] = if self.theme.has_photos() { &Source::ALL } else { &[Source::Streets] };
        // On the way somewhere, only what's there is worth fetching.
        let mut wanted = tiles_for(sources, self.bound_for(), self.size);
        self.tiles.forget(self.now);
        self.tiles.view = tiles_over(sources, self.camera, self.size, 0);
        self.tiles.mark_used(&wanted, self.now);
        self.tiles.trim(MOST_BYTES);
        wanted.retain(|k| !self.tiles.held.contains_key(k));
        if self.machine.is_resting() {
            wanted.clear();
        }
        self.tiles.ask(wanted, self.machine.is_online());
    }

    /// Photos that came a moment ago are still fading in.
    pub fn are_tiles_fading(&self) -> bool {
        let fading = |k: &Key| k.0 != Source::Streets && self.tiles.tile(*k).is_some_and(|(_, landed)| self.now - landed < FADE_SECONDS + 0.05);
        !rune::is_headless() && self.tiles.view.iter().any(fading)
    }

    fn hear_tile(&mut self, heard: Heard) {
        self.tiles.hear(heard, self.now);
    }

    /// Every tile in view is here, or can't be had.
    pub fn are_tiles_settled(&self) -> bool {
        self.tiles.feed.is_some() && !self.tiles.view.is_empty() && Source::ALL.into_iter().all(|s| self.tiles.failing.contains(&s) || !self.tiles.lacks(s))
            || self.tiles.view.is_empty() && self.size[0] > 0.0
    }

    /// Why the map is short of detail, if it is and more isn't on its way.
    pub fn tiles_trouble(&self) -> Option<&'static str> {
        let short = |s: Source| self.tiles.lacks(s) && (!self.is_online() || self.tiles.failing.contains(&s));
        let (photos, streets) = (short(Source::Photos), short(Source::Streets));
        let online = self.is_online();
        if photos {
            Some(if online { "Satellite map unavailable. Trying again." } else { "Satellite map incomplete while offline" })
        } else if streets {
            Some(if online { "Streets unavailable. Trying again." } else { "Streets incomplete while offline" })
        } else {
            None
        }
    }

    /// The view is somewhere the sharper photos don't reach, so only a blur can show.
    pub fn lacks_photos(&self) -> bool {
        let has = |id| self.tiles.held.get(&(Source::Photos, id)).is_none_or(|h| h.tile.is_some());
        self.camera.zoom > 17.5 && self.tiles.of(Source::Photos).next().is_some() && !self.tiles.of(Source::Photos).any(has)
    }

    /// Whose work is on the map: streets, then photos.
    pub fn credits(&self) -> (bool, bool) {
        let ground = self.detailed_ground();
        (!ground.streets.is_empty(), !ground.photos.is_empty())
    }
}

pub fn start(app: &AppHandle<State>) {
    let heard = app.clone();
    let feed = fetch::start(move |tile| heard.update(move |s, _| s.hear_tile(tile)));
    app.update(move |s, _| s.tiles.feed = Some(feed));
}

/// The tiles of a level over the view, nearest its middle first.
fn cover(camera: Camera, size: [f32; 2], z: u8) -> Vec<TileId> {
    let half = size.map(|s| (s as f64 / 2.0 + MARGIN) / camera.scale());
    let (c, count) = (camera.center, (z as f64).exp2());
    let from = TileId::over(Point { x: c.x - half[0], y: c.y - half[1] }, z);
    let to = TileId::over(Point { x: c.x + half[0], y: c.y + half[1] }, z);
    let mut out: Vec<TileId> = (from.y..=to.y).flat_map(|y| (from.x..=to.x).map(move |x| TileId { z, x, y })).collect();
    let away = |t: &TileId| (t.x as f64 + 0.5 - c.x * count).hypot(t.y as f64 + 0.5 - c.y * count);
    out.sort_by(|a, b| away(a).total_cmp(&away(b)));
    out
}

/// The tiles some sources have over a view, a number of levels coarser than would look sharp.
fn tiles_over(sources: &[Source], camera: Camera, size: [f32; 2], coarser: u8) -> Vec<Key> {
    let level = |source: &Source| Some((*source, source.level(camera.zoom)?.checked_sub(coarser).filter(|z| *z >= source.levels().0)?));
    sources.iter().filter_map(level).flat_map(|(source, z)| cover(camera, size, z).into_iter().map(move |id| (source, id))).collect()
}

/// The tiles worth fetching for a view, most wanted first: photos to lie beneath the rest, coarse ones to stand in, and then its own.
fn tiles_for(sources: &[Source], camera: Camera, size: [f32; 2]) -> Vec<Key> {
    let lies_deeper = Source::Photos.level(camera.zoom).is_some_and(|z| z > EVERYWHERE);
    let beneath = if lies_deeper && sources.contains(&Source::Photos) { cover(camera, size, EVERYWHERE) } else { Vec::new() };
    let beneath = beneath.into_iter().map(|id| (Source::Photos, id));
    let stands_in = |(source, id): &Key| *source != Source::CloseUps && (*source != Source::Photos || id.z != EVERYWHERE);
    let coarse = tiles_over(sources, camera, size, COARSER).into_iter().filter(stands_in);
    beneath.chain(coarse).chain(tiles_over(sources, camera, size, 0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: [f32; 2] = [1280.0, 820.0];

    fn tampa(zoom: f64) -> Camera {
        Camera { center: Point::from_lat_lon(27.95, -82.46), zoom }
    }

    fn photo(id: TileId) -> Tile {
        Tile::photo((Source::Photos, id), (1, 1, vec![255; 4]))
    }

    fn holding(ids: &[TileId]) -> Tiles {
        let mut tiles = Tiles::default();
        ids.iter().for_each(|id| tiles.hear(Heard::Tile(photo(*id).into()), 0.0));
        tiles
    }

    fn drawn(tiles: &Tiles, id: TileId) -> (Vec<(TileId, TileId)>, bool) {
        let mut out = Vec::new();
        let whole = tiles.resolve(Source::Photos, id, 9.0, &mut out);
        (out.iter().map(|p| (p.tile.key.1, p.within)).collect(), whole)
    }

    #[test]
    fn a_view_is_covered_from_its_middle_out() {
        for zoom in [12.0, 16.1, 22.0, 27.0] {
            let camera = tampa(zoom);
            for source in Source::ALL {
                let Some(z) = source.level(zoom) else { continue };
                let ids = cover(camera, SIZE, z);
                assert_eq!(ids[0], TileId::over(camera.center, z));
                assert!(ids.len() <= 77, "{} tiles of {source:?} at {zoom}", ids.len());
                for corner in [[0.0, 0.0], [1280.0, 0.0], [0.0, 820.0], [1280.0, 820.0]] {
                    assert!(ids.contains(&TileId::over(camera.unproject(corner, SIZE), z)));
                }
            }
        }
        assert_eq!(Source::Streets.level(12.0), None);
        assert_eq!((Source::Streets.level(27.0), Source::Photos.level(27.0), Source::CloseUps.level(20.0)), (Some(14), Some(16), None));
    }

    #[test]
    fn a_missing_tile_is_stood_in_for_without_overlap() {
        let id = TileId::over(tampa(20.0).center, 12);
        let [nw, ne, sw, se] = id.quarters();
        assert_eq!(drawn(&holding(&[]), id), (vec![], false));
        assert_eq!(drawn(&holding(&[id, id.up(2)]), id), (vec![(id, id)], true));
        assert_eq!(drawn(&holding(&[id.up(2), id.up(4)]), id), (vec![(id.up(2), id)], true), "the nearest coarser one");
        assert_eq!(drawn(&holding(&[nw, se]), id), (vec![(nw, nw), (se, se)], false));
        let mixed = holding(&[nw, se.quarters()[0], id.up(1)]);
        let finer = se.quarters();
        assert_eq!(
            drawn(&mixed, id),
            (vec![(nw, nw), (id.up(1), ne), (id.up(1), sw), (finer[0], finer[0]), (id.up(1), finer[1]), (id.up(1), finer[2]), (id.up(1), finer[3])], true)
        );
    }

    #[test]
    fn a_tile_that_could_not_be_had_does_not_hide_a_coarser_one() {
        let id = TileId::over(tampa(20.0).center, 12);
        let mut tiles = holding(&[id.up(1)]);
        tiles.hear(Heard::Missing((Source::Photos, id)), 0.0);
        assert_eq!(drawn(&tiles, id), (vec![(id.up(1), id)], true));
        tiles.view = vec![(Source::Photos, id)];
        assert!(!tiles.lacks(Source::Photos), "there's nothing more to come");
    }

    #[test]
    fn a_coarser_photo_shows_through_one_with_gaps() {
        let id = TileId::over(tampa(20.0).center, 12);
        let gaps = |id| Heard::Tile(Tile::photo((Source::Photos, id), (2, 1, vec![255, 255, 255, 255, 0, 0, 0, 0])).into());
        let mut tiles = holding(&[id.up(4)]);
        tiles.hear(gaps(id), 0.0);
        tiles.hear(gaps(id.up(3)), 0.0);
        assert_eq!(drawn(&tiles, id), (vec![(id.up(4), id), (id, id)], true), "the nearest without gaps of its own");
        let beside = TileId { x: id.x ^ 1, ..id };
        assert_eq!(drawn(&tiles, beside), (vec![(id.up(4), beside), (id.up(3), beside)], true));
    }

    #[test]
    fn a_view_with_no_sharp_photos_is_told_apart_from_one_still_loading() {
        let mut s = State::new();
        (s.size, s.camera) = (SIZE, tampa(20.0));
        s.set_appearance(crate::theme::Appearance::Satellite);
        s.steer_tiles();
        assert!(!s.lacks_photos(), "still loading");
        for key in s.tiles.view.clone() {
            s.hear_tile(Heard::Missing(key));
        }
        assert!(s.lacks_photos());
        let id = s.tiles.of(Source::Photos).last().unwrap();
        s.hear_tile(Heard::Tile(photo(id).into()));
        assert!(!s.lacks_photos());
    }

    #[test]
    fn memory_is_kept_down_but_never_what_is_on_show() {
        let ids = cover(tampa(20.0), SIZE, 12);
        let mut tiles = holding(&ids);
        tiles.turn = 5;
        tiles.held.get_mut(&(Source::Photos, ids[0])).unwrap().used = 5;
        tiles.held.get_mut(&(Source::Photos, ids[1])).unwrap().used = 4;
        tiles.trim(8);
        assert_eq!(tiles.held.len(), 2);
        assert!(tiles.held.contains_key(&(Source::Photos, ids[1])), "used most recently of the rest");
        tiles.trim(0);
        assert!(tiles.held.contains_key(&(Source::Photos, ids[0])) && tiles.held.len() == 1);
    }

    #[test]
    fn trouble_is_told_of_only_when_the_map_is_short_of_something() {
        let mut s = State::new();
        (s.size, s.camera) = (SIZE, tampa(20.0));
        s.set_appearance(crate::theme::Appearance::Satellite);
        s.steer_tiles();
        assert_eq!(s.tiles_trouble(), None, "still loading");
        s.hear_tile(Heard::Failing(Source::Photos));
        assert_eq!(s.tiles_trouble(), Some("Satellite map unavailable. Trying again."));
        s.on_network(rune::NetworkStatus::OFFLINE, &mut rune::Tx::default());
        assert_eq!(s.tiles_trouble(), Some("Satellite map incomplete while offline"));
        for key in s.tiles.view.clone() {
            s.hear_tile(Heard::Missing(key));
        }
        assert_eq!(s.tiles_trouble(), None);
    }

    #[test]
    fn photos_are_asked_for_only_by_the_satellite_map() {
        let mut s = State::new();
        (s.size, s.camera) = (SIZE, tampa(24.0));
        s.steer_tiles();
        assert!(s.tiles.view.iter().all(|k| k.0 == Source::Streets) && !s.tiles.view.is_empty());
        s.set_appearance(crate::theme::Appearance::Satellite);
        s.steer_tiles();
        assert!(Source::ALL.into_iter().all(|source| s.tiles.of(source).count() > 0));
    }
}
