//! Cloud pictures from NOAA's nowCOAST, for when the satellites' own files can't be had.
//!
//! It has the same pictures in the map's own projection, but blurred to about 2 km for the infrared
//! ones and a few minutes later. Its greys are turned back into measurements, so that a picture means
//! the same whichever service it came from.

use std::io::Cursor;
use std::sync::LazyLock;

use crate::geo::{Camera, Point};
use crate::net::{Client, Result};

use super::kind::{DARK, Kind, NO_DATA, Scale};
use super::sunlight::Sunlight;
use super::{Area, Codes, Ground, Layer, Sheet};

const MOST_LISTING_BYTES: u64 = 1 << 20;
/// One of the largest pictures takes about a megabyte.
const MOST_PICTURE_BYTES: u64 = 8 << 20;

/// How far a picture reaches, against the view.
const REACH: f64 = 1.5;
const MOST_PIXELS: f64 = 1600.0;
/// A picture is replaced once the view could show one this many times finer.
const COARSE: f64 = 1.6;

/// The ground the service has pictures of. Alaska is beyond it.
pub static COVERAGE: LazyLock<Area> = LazyLock::new(|| Area { min: Point::from_lat_lon(50.55, -179.5), max: Point::from_lat_lon(10.92, -50.75) });

/// One of the service's pictures.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Feed {
    Infrared,
    Vapor,
    Visible,
}

/// What it has to stand in for a kind of picture. It has no colour, so true colour comes out grey.
pub fn feeds(kind: Kind) -> &'static [Feed] {
    match kind {
        Kind::Infrared => &[Feed::Infrared],
        Kind::WaterVapor => &[Feed::Vapor],
        Kind::Visible => &[Feed::Visible],
        Kind::StormTops | Kind::TrueColor => &[Feed::Visible, Feed::Infrared],
    }
}

impl Feed {
    fn scale(self) -> Scale {
        match self {
            Feed::Infrared => Scale::Tops,
            Feed::Vapor => Scale::Vapor,
            Feed::Visible => Scale::Light,
        }
    }

    /// What the service calls it.
    fn name(self) -> &'static str {
        match self {
            Feed::Infrared => "goes_longwave_imagery",
            Feed::Vapor => "goes_water_vapor_imagery",
            Feed::Visible => "goes_visible_imagery",
        }
    }

    fn service(self) -> String {
        format!("https://nowcoast.noaa.gov/geoserver/satellite/{}/ows?service=WMS&version=1.3.0", self.name())
    }

    /// What the service's greys measure, from comparing its pictures with the files they were made from on
    /// 26 December 2026: degrees Celsius, or the share of an overhead sun's light sent back. Its water
    /// vapor is channel 8, which sees a little higher than channel 9, and is black where that's driest.
    fn greys(self) -> &'static [(f32, f32)] {
        match self {
            Feed::Infrared => &[
                (0.0, 44.0),
                (66.0, 20.9),
                (82.0, 15.3),
                (98.0, 9.3),
                (114.0, 2.9),
                (130.0, -3.2),
                (146.0, -10.7),
                (162.0, -19.3),
                (178.0, -28.5),
                (194.0, -38.5),
                (225.0, -60.0),
                (255.0, -84.0),
            ],
            Feed::Vapor => &[
                (0.0, -9.9),
                (18.0, -14.3),
                (34.0, -16.9),
                (50.0, -19.5),
                (66.0, -21.4),
                (82.0, -23.3),
                (98.0, -27.1),
                (114.0, -31.3),
                (130.0, -37.0),
                (146.0, -44.8),
                (200.0, -66.0),
                (255.0, -88.0),
            ],
            Feed::Visible => &[
                (0.0, 0.0),
                (34.0, 0.029),
                (50.0, 0.066),
                (66.0, 0.107),
                (82.0, 0.156),
                (98.0, 0.209),
                (114.0, 0.264),
                (130.0, 0.327),
                (146.0, 0.387),
                (162.0, 0.449),
                (178.0, 0.505),
                (255.0, 0.95),
            ],
        }
    }

    fn measured(self, grey: u8) -> f32 {
        let (greys, grey) = (self.greys(), grey as f32);
        let next = greys.partition_point(|g| g.0 <= grey).clamp(1, greys.len() - 1);
        let ((a, low), (b, high)) = (greys[next - 1], greys[next]);
        low + (high - low) * (grey - a) / (b - a)
    }
}

/// The finest pixel worth asking for, and how far from its centre a picture reaches at least, in
/// metres. Up close more ground costs little.
fn grain(kind: Kind) -> (f64, f64) {
    if kind.needs_sun() { (600.0, 200_000.0) } else { (1500.0, 500_000.0) }
}

/// The ground a picture covers, and its pixels across and down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub area: Area,
    pub cols: usize,
    pub rows: usize,
}

impl Frame {
    /// The picture to fetch for a view, if the service covers any of it.
    pub fn around(camera: Camera, size: [f32; 2], kind: Kind) -> Option<Self> {
        let view = Area::of(camera, size);
        view.meet(*COVERAGE)?;
        let (finest, least) = grain(kind);
        let (center, least) = (camera.center, least * camera.center.per_metre());
        let half = |across: f64| (across / 2.0 * REACH).max(least);
        let (w, h) = (half(view.max.x - view.min.x), half(view.max.y - view.min.y));
        let around = Area { min: Point { x: center.x - w, y: center.y - h }, max: Point { x: center.x + w, y: center.y + h } };
        let area = around.meet(*COVERAGE)?;
        let (w, h) = (area.max.x - area.min.x, area.max.y - area.min.y);
        let pixel = (1.0 / camera.scale()).max(finest * center.per_metre()).max(w.max(h) / MOST_PIXELS);
        let count = |across: f64| (across / pixel).round().max(1.0) as usize;
        Some(Self { area, cols: count(w), rows: count(h) })
    }

    /// Mercator units per pixel.
    pub fn pixel(self) -> f64 {
        (self.area.max.x - self.area.min.x) / self.cols as f64
    }

    /// Whether it still does for a view, or another should be fetched.
    pub fn serves(self, camera: Camera, size: [f32; 2], kind: Kind) -> bool {
        let Some(view) = Area::of(camera, size).meet(*COVERAGE) else { return false };
        self.area.holds(view) && Self::around(camera, size, kind).is_some_and(|best| self.pixel() <= best.pixel() * COARSE)
    }

    pub fn cell(self, p: Point) -> [f64; 2] {
        let across = |at: f64, from: f64, to: f64, count: usize| (at - from) / (to - from) * count as f64;
        [across(p.x, self.area.min.x, self.area.max.x, self.cols), across(p.y, self.area.min.y, self.area.max.y, self.rows)]
    }

    fn url(self, feed: Feed, ms: i64) -> Result<String> {
        const HALF_WORLD_M: f64 = 20_037_508.342_789;
        let [west, east] = [self.area.min.x, self.area.max.x].map(|x| (x * 2.0 - 1.0) * HALF_WORLD_M);
        let [north, south] = [self.area.min.y, self.area.max.y].map(|y| (1.0 - y * 2.0) * HALF_WORLD_M);
        // As the service lists it: one written any other way counts as a near miss.
        let time = jiff::Timestamp::from_millisecond(ms)?.strftime("%Y-%m-%dT%H:%M:%S%.3fZ");
        let (service, layer, cols, rows) = (feed.service(), feed.name(), self.cols, self.rows);
        Ok(format!(
            "{service}&request=GetMap&layers={layer}&styles=&crs=EPSG:3857&format=image/png&transparent=true\
             &width={cols}&height={rows}&bbox={west:.0},{south:.0},{east:.0},{north:.0}&time={time}"
        ))
    }
}

/// The times the service has pictures from, oldest first.
pub fn list(client: &Client, feed: Feed) -> Result<Vec<i64>> {
    let (_, body) = client.answer(&format!("{}&request=GetCapabilities", feed.service()), MOST_LISTING_BYTES)?;
    times(&String::from_utf8(body)?)
}

pub fn fetch(client: &Client, frame: Frame, feed: Feed, ms: i64, layer: Layer) -> Result<Sheet> {
    let (headers, body) = client.answer(&frame.url(feed, ms)?, MOST_PICTURE_BYTES)?;
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or_default();
    check(ms, header("content-type"), header("warning"), &body)?;
    Ok(Sheet::new(layer, Ground::Map(frame), decode(&body, frame, feed, ms)?))
}

/// The times in the service's description of itself, oldest first.
fn times(xml: &str) -> Result<Vec<i64>> {
    let list = xml.split("<Dimension").skip(1).find(|d| d.split('>').next().is_some_and(|tag| tag.contains("name=\"time\"")));
    let list = list.and_then(|d| d.split_once('>')?.1.split('<').next()).ok_or_else(|| format!("no list of pictures: {}", complaint(xml)))?;
    let mut times: Vec<i64> = list.split(',').filter_map(|t| Some(t.trim().parse::<jiff::Timestamp>().ok()?.as_millisecond())).collect();
    times.sort_unstable();
    times.dedup();
    if times.is_empty() { Err("the list of pictures is empty".into()) } else { Ok(times) }
}

/// What an answer that isn't what was asked for says, cut short.
fn complaint(body: &str) -> String {
    let said = body.split_once("<ServiceException ").and_then(|(_, rest)| rest.split_once('>')?.1.split('<').next()).unwrap_or(body);
    said.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(160).collect()
}

/// Whether an answer is the picture asked for. The service sends its errors as XML with status 200,
/// and answers for a time it lacks with the nearest it has, or with nothing drawn.
fn check(ms: i64, content_type: &str, warning: &str, body: &[u8]) -> Result<()> {
    if content_type.split(';').next().map(str::trim) != Some("image/png") {
        return Err(format!("not a picture: {}", complaint(&String::from_utf8_lossy(&body[..body.len().min(4096)]))).into());
    }
    // It may also name the very time asked for.
    let used = warning.split_once("time=").and_then(|(_, rest)| rest.split_whitespace().next()?.parse::<jiff::Timestamp>().ok());
    if warning.contains("nearest value") || warning.contains("Nearest value") && used.map(|t| t.as_millisecond()) != Some(ms) {
        return Err("the picture is from another time".into());
    }
    Ok(())
}

fn decode(png: &[u8], frame: Frame, feed: Feed, ms: i64) -> Result<Codes> {
    let (pixels, samples) = unpack(png, frame)?;
    let values: [f32; 256] = std::array::from_fn(|grey| feed.measured(grey as u8));
    let Area { min, max } = frame.area;
    let light = Sunlight::over(ms, |x, y| {
        let p = Point { x: min.x + (max.x - min.x) * x, y: min.y + (max.y - min.y) * y };
        Some([p.lat(), p.lon()])
    });
    let share = |i: usize, count: usize| (i as f32 + 0.5) / count as f32;
    let mut codes = Vec::with_capacity(frame.cols * frame.rows);
    for (i, pixel) in pixels.chunks_exact(samples).enumerate() {
        let (grey, alpha) = grey_and_alpha(pixel)?;
        let value = values[grey as usize];
        codes.push(match feed {
            _ if alpha < 128 => NO_DATA,
            Feed::Visible => light.code(value, share(i % frame.cols, frame.cols), share(i / frame.cols, frame.rows)).unwrap_or(DARK),
            Feed::Infrared | Feed::Vapor => feed.scale().code(value),
        });
    }
    if codes.len() != frame.cols * frame.rows {
        return Err("the picture is cut short".into());
    }
    if codes.iter().all(|&c| c == NO_DATA) {
        return Err("the picture is blank".into());
    }
    Ok(if feed == Feed::Visible { Codes::Bytes(codes.into_iter().map(|c| c as u8).collect()) } else { Codes::Deep(codes) })
}

/// A picture's bytes, and how many each pixel has.
fn unpack(png: &[u8], frame: Frame) -> Result<(Vec<u8>, usize)> {
    let mut decoder = png::Decoder::new_with_limits(Cursor::new(png), png::Limits { bytes: 32 << 20 });
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    // Before anything is set aside for its pixels.
    let info = decoder.read_header_info()?;
    if (info.width as usize, info.height as usize) != (frame.cols, frame.rows) {
        return Err("the picture is the wrong size".into());
    }
    let mut reader = decoder.read_info()?;
    let mut pixels = vec![0; reader.output_buffer_size().ok_or("the picture is too big")?];
    reader.next_frame(&mut pixels)?;
    Ok((pixels, reader.output_color_type().0.samples()))
}

fn grey_and_alpha(pixel: &[u8]) -> Result<(u8, u8)> {
    const MOST_GREY_OFF: u8 = 8;
    match *pixel {
        [grey] => Ok((grey, 255)),
        [grey, alpha] => Ok((grey, alpha)),
        [r, g, b, ref rest @ ..] => {
            let (low, high) = (r.min(g).min(b), r.max(g).max(b));
            let alpha = rest.first().copied().unwrap_or(255);
            if alpha > 0 && high - low > MOST_GREY_OFF {
                return Err("the picture is in colour, so its greys can't be trusted".into());
            }
            Ok((g, alpha))
        }
        [] => Err("the picture has no pixels".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: [f32; 2] = [1280.0, 820.0];
    const MINUTE: i64 = 60_000;

    fn over(lat: f64, lon: f64, zoom: f64) -> Camera {
        Camera { center: Point::from_lat_lon(lat, lon), zoom }
    }

    fn norman() -> Camera {
        over(35.3, -97.3, 16.0)
    }

    fn encoded(cols: u32, rows: u32, color: png::ColorType, pixels: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, cols, rows);
        encoder.set_color(color);
        encoder.write_header().unwrap().write_image_data(pixels).unwrap();
        out
    }

    fn frame(cols: usize, rows: usize) -> Frame {
        Frame { cols, rows, ..Frame::around(norman(), SIZE, Kind::Infrared).unwrap() }
    }

    #[test]
    fn a_small_move_keeps_the_picture_and_a_big_one_replaces_it() {
        for kind in Kind::ALL {
            let camera = norman();
            let frame = Frame::around(camera, SIZE, kind).unwrap();
            assert!(frame.serves(camera, SIZE, kind));
            let mut moved = camera;
            moved.pan(150.0, -100.0);
            moved.zoom += 0.3;
            assert!(frame.serves(moved, SIZE, kind));
            assert!(!frame.serves(over(35.3, -90.0, 16.0), SIZE, kind), "out of its reach");
            let country = Frame::around(crate::geo::country(SIZE), SIZE, kind).unwrap();
            assert!(country.area.holds(Area::of(camera, SIZE)) && !country.serves(camera, SIZE, kind), "too coarse up close");
        }
    }

    #[test]
    fn pictures_stay_small_and_inside_the_coverage() {
        for (camera, size) in
            [(norman(), SIZE), (crate::geo::country(SIZE), SIZE), (over(39.0, -98.0, 12.0), [5120.0, 2880.0]), (over(28.0, -81.0, 20.5), SIZE)]
        {
            for kind in Kind::ALL {
                let frame = Frame::around(camera, size, kind).unwrap();
                assert!(COVERAGE.holds(frame.area) && frame.cols.max(frame.rows) <= MOST_PIXELS as usize, "{frame:?}");
                let down = (frame.area.max.y - frame.area.min.y) / frame.rows as f64;
                assert!((down / frame.pixel() - 1.0).abs() < 0.01, "pixels are square");
                assert!(frame.serves(camera, size, kind), "or it would be fetched again and again");
            }
        }
        assert!(Frame::around(over(64.0, -150.0, 16.0), SIZE, Kind::Infrared).is_none(), "Alaska");
    }

    #[test]
    fn times_are_read_from_the_service_and_nonsense_is_not() {
        let xml = r#"<Layer><Dimension name="elevation">5</Dimension><Dimension name="time" default="x" nearestValue="1">2026-12-26T14:53:00.000Z,oops,2026-12-26T14:48:00.000Z</Dimension></Layer>"#;
        let minutes: Vec<i64> = times(xml).unwrap().iter().map(|ms| ms / MINUTE % 60).collect();
        assert_eq!(minutes, [48, 53]);
        assert!(times(r#"<Dimension name="time"></Dimension>"#).is_err());
        assert!(times("<html>Down for maintenance</html>").is_err());
        assert!(times("").is_err());
    }

    #[test]
    fn an_error_sent_as_a_success_is_not_a_picture() {
        let xml = br#"<?xml version="1.0"?><ServiceExceptionReport><ServiceException code="LayerNotDefined">
            Could not find layer</ServiceException></ServiceExceptionReport>"#;
        let error = check(0, "text/xml;charset=UTF-8", "", xml).unwrap_err().to_string();
        assert_eq!(error, "not a picture: Could not find layer");
        assert!(check(0, "", "", b"").is_err());
        assert!(decode(xml, frame(2, 2), Feed::Infrared, 0).is_err());
    }

    #[test]
    fn a_picture_from_another_time_is_refused() {
        let ms = "2026-12-26T14:48:00Z".parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let answer = |warning: &str| check(ms, "image/png", warning, b"");
        assert!(answer("").is_ok());
        assert!(answer("99 Nearest value used: time=2026-12-26T14:48:00.000Z ISO8601 (satellite)").is_ok());
        assert!(answer("99 Nearest value used: time=2026-12-26T14:43:00.000Z ISO8601 (satellite)").is_err());
        assert!(answer("99 Nearest value used: soon").is_err());
        assert!(answer("99 No nearest value found on satellite: time").is_err(), "nothing is drawn");
        assert!(frame(2, 2).url(Feed::Visible, ms).unwrap().ends_with("&time=2026-12-26T14:48:00.000Z"));
    }

    #[test]
    fn a_picture_is_read_as_coldness_with_gaps_where_it_is_clear() {
        let png = encoded(2, 2, png::ColorType::GrayscaleAlpha, &[0, 255, 200, 255, 90, 0, 255, 255]);
        let codes = decode(&png, frame(2, 2), Feed::Infrared, 0).unwrap();
        let [warm, cold, gap, coldest] = [0, 1, 2, 3].map(|i| codes.get(i));
        assert!(warm > DARK && warm < cold && cold < coldest, "black is warm, not missing");
        assert_eq!(gap, NO_DATA);
        assert_eq!(cold, Scale::Tops.code(Feed::Infrared.measured(200)));
    }

    #[test]
    fn a_visible_picture_says_where_it_is_night() {
        let png = encoded(1, 1, png::ColorType::Grayscale, &[0]);
        let at = |time: &str| decode(&png, frame(1, 1), Feed::Visible, time.parse::<jiff::Timestamp>().unwrap().as_millisecond()).unwrap().get(0);
        assert_eq!(at("2026-12-26T06:00:00Z"), DARK);
        assert!(at("2026-12-26T18:00:00Z") > DARK);
    }

    #[test]
    fn a_picture_that_is_not_what_was_asked_for_is_refused() {
        let read = |png: &[u8], cols, rows| decode(png, frame(cols, rows), Feed::Infrared, 0);
        let grey = encoded(4, 4, png::ColorType::Grayscale, &[80; 16]);
        assert!(read(&grey, 4, 4).is_ok());
        assert!(read(&grey, 4, 5).is_err(), "the wrong size");
        assert!(read(&grey[..grey.len() - 24], 4, 4).is_err(), "cut short");
        assert!(read(&encoded(1, 1, png::ColorType::Rgb, &[250, 40, 40]), 1, 1).is_err(), "in colour");
        assert!(read(&encoded(1, 1, png::ColorType::GrayscaleAlpha, &[80, 0]), 1, 1).is_err(), "blank");
    }
}
