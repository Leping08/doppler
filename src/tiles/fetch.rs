//! The threads that fetch tiles: from disk where they're kept there, else from their servers. Each
//! source has its own few, so a slow one holds up nothing else.

use std::collections::HashSet;
use std::io::{Read, Write};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use rune::image::ImageLimits;
use serde::Deserialize;

use super::cache::{Cache, Label};
use super::{Heard, Key, Source, Tile, mvt};
use crate::net::{self, Client, Result};
use crate::recovery::{now_ms, retry_after};
use crate::threads;

/// How many tiles of a source are fetched at once.
const WORKERS: usize = 4;
const DAY_MS: i64 = 24 * 3600 * 1000;
/// OpenFreeMap's tiles never change, but newer ones take their place every week.
const LONGEST_MS: i64 = 30 * DAY_MS;
/// How long an address stays good. Planetary Computer's expire after a day.
const ADDRESS_MS: i64 = 20 * 3600 * 1000;

const STREETS: &str = "https://tiles.openfreemap.org/";
const PHOTOS: &str = "https://basemap.nationalmap.gov/arcgis/rest/services/USGSImageryOnly/MapServer/tile";
const CLOSE_UPS: &str = "https://planetarycomputer.microsoft.com/api/data/v1/mosaic";
/// All of the USDA's photos, the newest on top.
const NEWEST: &str = r#"{"collections":["naip"],"sortby":[{"field":"datetime","direction":"desc"}]}"#;

/// What the workers share.
struct Desk {
    order: Mutex<Order>,
    changed: Condvar,
    client: Mutex<Client>,
    cache: Cache,
    /// Where streets and close-ups are to be had now, and when that was looked up.
    addresses: [Mutex<Option<(String, i64)>>; 2],
}

#[derive(Default)]
struct Order {
    /// Most wanted first.
    wanted: Vec<Key>,
    /// Being fetched, or fetched and not yet heard of.
    taken: HashSet<Key>,
    /// Not on disk, so there's no use looking there again.
    not_kept: HashSet<Key>,
    online: bool,
    /// One for each source.
    servers: [Server; Source::ALL.len()],
}

/// How a source's server has been answering.
#[derive(Default)]
struct Server {
    /// In a row.
    failures: u32,
    /// When to ask it again.
    until: Option<Instant>,
}

/// What came of looking for a tile.
enum Outcome {
    /// The map has it, or knows it can't be had.
    HandedOver,
    /// It isn't on disk, and its server can't be asked yet.
    Waits,
}

impl Order {
    fn server(&mut self, source: Source) -> &mut Server {
        &mut self.servers[source as usize]
    }

    /// Whether a source's server can be asked now.
    fn is_open(&self, source: Source) -> bool {
        self.online && self.servers[source as usize].until.is_none_or(|at| Instant::now() >= at)
    }

    fn next(&self, source: Source) -> Option<Key> {
        let open = self.is_open(source);
        self.wanted.iter().copied().find(|k| k.0 == source && !self.taken.contains(k) && (open || !self.not_kept.contains(k)))
    }

    /// Leaves a tile to be fetched later, from its server.
    fn put_back(&mut self, key: Key) {
        self.taken.remove(&key);
        self.not_kept.insert(key);
    }

    /// Counts a failure, and says whether the trouble lasts: one lost answer is asked for again before anyone would notice.
    fn count_failure(&mut self, source: Source) -> bool {
        // Several fail together when a connection drops. That's one failure.
        let is_new = self.is_open(source);
        let server = self.server(source);
        if is_new {
            server.failures += 1;
            server.until = Some(Instant::now() + retry_after(server.failures));
        }
        server.failures > 1
    }
}

pub struct Feed(Arc<Desk>);

impl Feed {
    /// Replaces everything asked for before.
    pub fn want(&self, keys: &[Key]) {
        let mut order = self.0.order();
        order.wanted = keys.to_vec();
        order.not_kept.retain(|k| keys.contains(k));
        self.0.changed.notify_all();
    }

    /// The map has this one, or knows it can't be had.
    pub fn heard(&self, key: Key) {
        let mut order = self.0.order();
        order.taken.remove(&key);
        order.wanted.retain(|k| *k != key);
    }

    pub fn set_online(&self, online: bool) {
        let mut order = self.0.order();
        if std::mem::replace(&mut order.online, online) != online {
            self.0.changed.notify_all();
        }
    }

    /// Tries everything again now, on new connections: those from before a sleep are dead.
    pub fn again(&self) {
        *self.0.client.lock().unwrap_or_else(|e| e.into_inner()) = Client::patient();
        let mut order = self.0.order();
        order.servers = Default::default();
        self.0.changed.notify_all();
    }
}

pub(super) fn start(publish: impl Fn(Heard) + Clone + Send + 'static) -> Feed {
    let desk = Arc::new(Desk {
        order: Mutex::new(Order { online: true, ..Order::default() }),
        changed: Condvar::new(),
        client: Mutex::new(Client::patient()),
        cache: Cache::new(crate::files::cache().map(|f| f.join("map"))),
        addresses: Default::default(),
    });
    for source in Source::ALL {
        for _ in 0..WORKERS {
            let (desk, publish) = (desk.clone(), publish.clone());
            threads::start("map tiles", move || desk.work(source, &publish));
        }
    }
    Feed(desk)
}

impl Desk {
    fn order(&self) -> MutexGuard<'_, Order> {
        self.order.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn work(&self, source: Source, publish: &impl Fn(Heard)) {
        loop {
            let key = self.take(source);
            match self.fetch(key, publish) {
                Ok(Outcome::HandedOver) => *self.order().server(source) = Server::default(),
                Ok(Outcome::Waits) => self.order().put_back(key),
                Err(error) => {
                    eprintln!("map tile: {error}");
                    self.fail(key, publish);
                }
            }
        }
    }

    fn fail(&self, key: Key, publish: &impl Fn(Heard)) {
        let mut order = self.order();
        order.put_back(key);
        let lasts = order.count_failure(key.0);
        drop(order);
        if lasts {
            publish(Heard::Failing(key.0));
        }
    }

    /// Waits for something to fetch.
    fn take(&self, source: Source) -> Key {
        let mut order = self.order();
        loop {
            if let Some(key) = order.next(source) {
                order.taken.insert(key);
                return key;
            }
            let left = order.server(source).until.map_or(Duration::from_secs(3600), |at| at.saturating_duration_since(Instant::now()));
            order = self.changed.wait_timeout(order, left.max(Duration::from_millis(20))).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    /// Finds a tile and hands it over.
    fn fetch(&self, key: Key, publish: &impl Fn(Heard)) -> Result<Outcome> {
        let kept = self.cache.get(key).filter(|_| !self.order().not_kept.contains(&key));
        // One that's damaged is as good as none.
        let shown = kept.as_ref().filter(|(_, bytes)| show_kept(key, bytes, publish)).map(|(label, _)| label);
        if shown.is_some_and(|label| label.until_ms > now_ms() || !self.order().is_open(key.0)) {
            return Ok(Outcome::HandedOver);
        }
        if !self.order().is_open(key.0) {
            return Ok(Outcome::Waits);
        }
        match self.ask(key, shown.and_then(|label| label.tag.as_deref())) {
            Ok(answer) => self.hand_over(key, &answer, kept.as_ref(), publish)?,
            Err(error) if net::is_missing(&*error) => publish(Heard::Missing(key)),
            // The one on show may be old, but it's there.
            Err(error) if shown.is_some() => eprintln!("map tile: {error}"),
            Err(error) => return Err(error),
        }
        Ok(Outcome::HandedOver)
    }

    /// Publishes a server's answer and keeps it on disk, or if it's still the one that's kept, notes for how much longer.
    fn hand_over(&self, key: Key, answer: &net::Answer, kept: Option<&(Label, Vec<u8>)>, publish: &impl Fn(Heard)) -> Result<()> {
        let until_ms = now_ms() + (answer.fresh_seconds.unwrap_or(0) as i64).saturating_mul(1000).min(LONGEST_MS);
        let Some(bytes) = &answer.bytes else {
            if let Some((old, bytes)) = kept {
                self.cache.put(key, &Label { until_ms, tag: answer.tag.clone().or(old.tag.clone()) }, bytes);
            }
            return Ok(());
        };
        match read(key, bytes) {
            Ok(tile) => {
                if !answer.private {
                    self.cache.put(key, &Label { until_ms, tag: answer.tag.clone() }, &pack(key, bytes)?);
                }
                publish(heard(key, tile));
            }
            Err(error) => {
                eprintln!("map tile {key:?}: {error}");
                publish(Heard::Missing(key));
            }
        }
        Ok(())
    }

    fn client(&self) -> Client {
        self.client.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn ask(&self, (source, id): Key, tag: Option<&str>) -> Result<net::Answer> {
        let (client, address) = (self.client(), self.address(source)?);
        let url = |address: &str| address.replace("{z}", &id.z.to_string()).replace("{x}", &id.x.to_string()).replace("{y}", &id.y.to_string());
        match client.fetch(&url(&address), tag) {
            // Last week's streets are gone. This week's have another address.
            Err(error) if source == Source::Streets && net::is_missing(&*error) => {
                self.forget(source, &address);
                let fresh = self.address(source)?;
                if fresh == address { Err(error) } else { client.fetch(&url(&fresh), None) }
            }
            Err(error) => {
                if net::is_refusal(&*error) && !net::is_missing(&*error) {
                    self.forget(source, &address);
                }
                Err(error)
            }
            answer => answer,
        }
    }

    fn slot(&self, source: Source) -> Option<&Mutex<Option<(String, i64)>>> {
        match source {
            Source::Streets => Some(&self.addresses[0]),
            Source::CloseUps => Some(&self.addresses[1]),
            Source::Photos => None,
        }
    }

    fn forget(&self, source: Source, address: &str) {
        if let Some(slot) = self.slot(source) {
            slot.lock().unwrap_or_else(|e| e.into_inner()).take_if(|a| a.0 == address);
        }
    }

    /// Where a source's tiles are, with `{z}`, `{x}` and `{y}` to fill in.
    fn address(&self, source: Source) -> Result<String> {
        let Some(slot) = self.slot(source) else { return Ok(format!("{PHOTOS}/{{z}}/{{y}}/{{x}}")) };
        // Held while it's looked up, so that only one worker does.
        let mut slot = slot.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((address, _)) = slot.as_ref().filter(|a| (now_ms() - a.1).abs() < ADDRESS_MS) {
            return Ok(address.clone());
        }
        let address = match source {
            Source::Streets => streets_address(&self.client().bytes(&format!("{STREETS}planet"))?)?,
            _ => close_ups_address(&self.client().post(&format!("{CLOSE_UPS}/register"), NEWEST)?)?,
        };
        *slot = Some((address.clone(), now_ms()));
        Ok(address)
    }
}

/// Publishes a tile from the disk, and says whether it could be read.
fn show_kept(key: Key, bytes: &[u8], publish: &impl Fn(Heard)) -> bool {
    match unpack(key, bytes).and_then(|bytes| read(key, &bytes)) {
        Ok(tile) => {
            publish(heard(key, tile));
            true
        }
        Err(error) => {
            eprintln!("map tile on disk: {error}");
            false
        }
    }
}

fn heard(key: Key, tile: Option<Tile>) -> Heard {
    tile.map_or(Heard::Missing(key), |tile| Heard::Tile(tile.into()))
}

fn streets_address(answer: &[u8]) -> Result<String> {
    #[derive(Deserialize)]
    struct Description {
        tiles: Vec<String>,
    }
    let tiles = serde_json::from_slice::<Description>(answer)?.tiles;
    let good = |a: &String| a.starts_with(STREETS) && ["{z}", "{x}", "{y}"].iter().all(|part| a.contains(part));
    Ok(tiles.into_iter().find(good).ok_or("OpenFreeMap doesn\u{2019}t say where its tiles are")?)
}

fn close_ups_address(answer: &[u8]) -> Result<String> {
    #[derive(Deserialize)]
    struct Search {
        searchid: String,
    }
    let id = serde_json::from_slice::<Search>(answer)?.searchid;
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')) {
        return Err("Planetary Computer doesn\u{2019}t say where its photos are".into());
    }
    // Without a format it sends a JPEG, or a PNG where part of the tile has no photo.
    Ok(format!("{CLOSE_UPS}/{id}/tiles/WebMercatorQuad/{{z}}/{{x}}/{{y}}@2x?collection=naip&assets=image&asset_bidx=image%7C1,2,3"))
}

/// Streets come without compression from [`Client`], and take a third of the room with it.
fn pack((source, _): Key, bytes: &[u8]) -> Result<Vec<u8>> {
    if source != Source::Streets {
        return Ok(bytes.to_vec());
    }
    let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    packed.write_all(bytes)?;
    Ok(packed.finish()?)
}

fn unpack((source, _): Key, bytes: &[u8]) -> Result<Vec<u8>> {
    const MOST: u64 = 32 << 20;
    if source != Source::Streets {
        return Ok(bytes.to_vec());
    }
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(bytes).take(MOST).read_to_end(&mut out)?;
    Ok(out)
}

/// `None` for a photo of nothing.
fn read(key: Key, bytes: &[u8]) -> Result<Option<Tile>> {
    const SIDE: u32 = 512;
    match key.0 {
        Source::Streets if bytes.is_empty() => Err("the tile is empty".into()),
        Source::Streets => Ok(Some(Tile::streets(key, mvt::read(key.1, bytes)?))),
        Source::Photos | Source::CloseUps => {
            let mut photo = rune::task::block_on(rune::decode_rgba_scaled(bytes, SIDE, ImageLimits::new().with_max_side(SIDE)))?;
            clear_blanks(&mut photo.2);
            Ok(photo.2.as_chunks::<4>().0.iter().any(|p| p[3] > 8).then(|| Tile::photo(key, photo)))
        }
    }
}

/// Where it has no photo the USGS sends a clear one, or outside the country a white one.
fn clear_blanks(rgba: &mut [u8]) {
    let blank = |p: &[u8; 4]| p[..3].iter().all(|c| *c > 251);
    let blanks = rgba.as_chunks::<4>().0.iter().filter(|p| blank(p)).count();
    // Fewer are bright roofs.
    if blanks > rgba.len() / 4 / 25 {
        rgba.as_chunks_mut::<4>().0.iter_mut().filter(|p| blank(p)).for_each(|p| p.fill(0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tiles::TileId;

    fn key(source: Source, x: u32) -> Key {
        (source, TileId { z: 14, x, y: 1 })
    }

    #[test]
    fn a_closed_source_still_gives_what_is_on_disk() {
        let [a, b] = [1, 2].map(|x| key(Source::Streets, x));
        let mut order = Order { online: true, wanted: vec![key(Source::Photos, 9), a, b], ..Order::default() };
        assert_eq!(order.next(Source::Streets), Some(a), "each source has its own");
        order.taken.insert(a);
        assert_eq!(order.next(Source::Streets), Some(b));
        order.not_kept.insert(b);
        assert_eq!(order.next(Source::Streets), Some(b));
        order.online = false;
        assert_eq!(order.next(Source::Streets), None);
        order.online = true;
        order.server(Source::Streets).until = Some(Instant::now() + Duration::from_secs(60));
        assert_eq!(order.next(Source::Streets), None);
        order.taken.clear();
        assert_eq!(order.next(Source::Streets), Some(a), "it may be on disk");
    }

    #[test]
    fn failures_that_come_together_count_as_one_and_only_a_second_lasts() {
        let mut order = Order { online: true, ..Order::default() };
        assert!(!order.count_failure(Source::Photos) && !order.count_failure(Source::Photos));
        assert!(order.server(Source::Photos).failures == 1 && !order.is_open(Source::Photos) && order.is_open(Source::Streets));
        order.server(Source::Photos).until = Some(Instant::now());
        assert!(order.count_failure(Source::Photos));
    }

    #[test]
    fn addresses_are_only_taken_from_answers_that_make_sense() {
        let good = br#"{"tiles":["https://tiles.openfreemap.org/planet/20261220_080001_pt/{z}/{x}/{y}.pbf"]}"#;
        assert!(streets_address(good).unwrap().ends_with("_pt/{z}/{x}/{y}.pbf"));
        for bad in [r#"{"tiles":["https://example.com/{z}/{x}/{y}.pbf"]}"#, r#"{"tiles":[]}"#, "<html>"] {
            assert!(streets_address(bad.as_bytes()).is_err());
        }
        assert!(close_ups_address(br#"{"searchid":"pc1.17.5dca"}"#).unwrap().contains("/pc1.17.5dca/tiles/WebMercatorQuad/{z}/{x}/{y}@2x?"));
        assert!(close_ups_address(br#"{"searchid":"../x"}"#).is_err());
    }

    #[test]
    fn a_blank_picture_counts_as_no_photo() {
        let png = |c: u8, alpha: u8| {
            let mut out = Vec::new();
            let mut encoder = png::Encoder::new(&mut out, 2, 2);
            encoder.set_color(png::ColorType::Rgba);
            encoder.write_header().unwrap().write_image_data(&[[c, c, c, alpha]; 4].concat()).unwrap();
            out
        };
        assert!(read(key(Source::Photos, 1), &png(9, 0)).unwrap().is_none());
        assert!(read(key(Source::Photos, 1), &png(255, 255)).unwrap().is_none(), "white is what's past the border");
        assert!(read(key(Source::Photos, 1), &png(9, 255)).unwrap().is_some());
        assert!(read(key(Source::Photos, 1), b"<html>").is_err());
    }

    #[test]
    fn streets_are_packed_for_the_disk() {
        let (streets, bytes) = (key(Source::Streets, 1), vec![7; 5000]);
        let packed = pack(streets, &bytes).unwrap();
        assert!(packed.len() < 200);
        assert_eq!(unpack(streets, &packed).unwrap(), bytes);
    }
}
