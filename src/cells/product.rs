//! Reads two of NOAA's Level III products: storm tracking (NST) and mesocyclone detection (NMD).
//!
//! Each holds the same storms several ways: drawn, as positions in quarter kilometres from the radar,
//! and in tables of text. The tables stop after 34 storms and the drawing doesn't, but only they give
//! the movement. Whatever is given twice must agree, so that a change of layout is noticed rather
//! than read as a wrong number.

use std::collections::HashMap;

use super::{Cell, Rotation};
use crate::geo::{Point, Site, destination, distance_bearing};
use crate::net::Result;

const NST: i16 = 58;
const NMD: i16 = 141;
const NAUTICAL_MILE_M: f64 = 1852.0;
const MPS_PER_KNOT: f64 = 1852.0 / 3600.0;
const KILOFOOT_M: f64 = 304.8;
/// Between the positions of a forecast.
pub const FORECAST_SECONDS: f64 = 15.0 * 60.0;
/// The header each message and each table begins with.
const HEADER: usize = 120;

/// Metres east and north of the radar.
type Offset = [f64; 2];

/// A volume's circulations, each with the ID of the storm it was matched to.
pub type Circulations = Vec<(String, Rotation)>;

/// The storms in an NST file, and when their volume began, in Unix milliseconds.
pub fn storms(file: &[u8], site: &Site) -> Result<(i64, Vec<Cell>)> {
    let message = Message::open(file, NST, site)?;
    let notes = message.block(112, 2)?.map(|b| notes(b).ok_or("an unreadable summary")).transpose()?.unwrap_or_default();
    let Some(drawing) = message.block(108, 1)? else {
        let none = notes.iter().any(|n| n.contains("NO STORMS DETECTED"));
        return if none { Ok((message.ms, Vec::new())) } else { Err("neither storms nor word of there being none".into()) };
    };
    let drawn = drawn(drawing).ok_or("an unreadable drawing")?;
    let pages = message.block(116, 3)?.and_then(pages).ok_or("no table of storms")?;
    let (count, rows) = tracking(&pages)?;
    if count != drawn.len() {
        return Err(format!("{} of {count} storms", drawn.len()).into());
    }
    let mut movements = HashMap::new();
    for row in &rows {
        let storm = drawn.iter().find(|d| d.id == row.id).ok_or("a storm that isn't drawn")?;
        if !storm.agrees(row) {
            return Err(format!("two accounts of storm {}", row.id).into());
        }
        movements.insert(row.id.as_str(), row.motion);
    }
    let strongest = strongest(&notes);
    let ground = |[east, north]: Offset| destination(site.at, east.hypot(north), east.atan2(north).to_degrees());
    let cells = drawn.iter().map(|d| Cell {
        id: d.id.clone(),
        at: ground(d.at),
        motion: movements.get(d.id.as_str()).copied().unwrap_or_else(|| d.drift()).map(|v| v.map(|v| v as f32)),
        steady: d.still || !d.ahead.is_empty(),
        past: d.past.iter().copied().map(ground).collect(),
        ahead: d.ahead.iter().copied().map(ground).collect(),
        echo: strongest.get(&d.id).copied(),
        rotations: Vec::new(),
    });
    Ok((message.ms, cells.collect()))
}

/// The circulations in an NMD file, and when their volume began, in Unix milliseconds.
pub fn circulations(file: &[u8], site: &Site) -> Result<(i64, Circulations)> {
    let message = Message::open(file, NMD, site)?;
    let Some(table) = message.block(116, 3)? else {
        // A volume without any is only a header.
        let bare = message.body.len() == HEADER;
        return if bare { Ok((message.ms, Vec::new())) } else { Err("no table of circulations".into()) };
    };
    let pages = pages(table).ok_or("an unreadable table")?;
    let units = "ID deg/nm ID RV DV BASE kft STMREL% kft kts deg/kts";
    let rows = rows(&pages, "MESOCYCLONE DETECTION ALGORITHM", units)?;
    let circulation = |row: &String| {
        let words = words(row);
        // The motion is left out of a new one's row.
        let [_, at, rank, storm, _, _, _, _, _, _, _, tornado, rest @ ..] = words.as_slice() else { return None };
        if !(1..=2).contains(&rest.len()) || !is_id(storm) {
            return None;
        }
        let (bearing, miles) = polar(at)?;
        let rank = rank.trim_end_matches(['L', 'S']).parse().ok().filter(|r| (1..=25).contains(r))?;
        let tornado = match tornado.as_str() {
            "Y" => true,
            "N" => false,
            _ => return None,
        };
        Some((storm.clone(), Rotation { at: destination(site.at, miles * NAUTICAL_MILE_M, bearing), rank, tornado }))
    };
    let found: Option<Circulations> = rows.iter().map(circulation).collect();
    Ok((message.ms, found.filter(|f| !f.is_empty()).ok_or("an unreadable circulation")?))
}

// ---- the message

struct Message<'a> {
    body: &'a [u8],
    ms: i64,
}

fn i16_at(bytes: &[u8], at: usize) -> Option<i16> {
    Some(i16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn i32_at(bytes: &[u8], at: usize) -> Option<i32> {
    Some(i32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

impl<'a> Message<'a> {
    /// Skips the two lines that address the file, and checks that it's whole, of this kind, and from this radar.
    fn open(file: &'a [u8], code: i16, site: &Site) -> Result<Self> {
        const NEAR_M: f64 = 20_000.0;
        const END: &[u8] = b"\r\r\n";
        let ends: Vec<usize> = file.windows(END.len()).take(120).enumerate().filter(|(_, w)| *w == END).map(|(i, _)| i + END.len()).collect();
        let body = file.get(*ends.get(1).ok_or("no heading")?..).unwrap_or_default();
        if body.len() < HEADER || i16_at(body, 0) != Some(code) || i16_at(body, 18) != Some(-1) {
            return Err("not the product asked for".into());
        }
        let length = i32_at(body, 8).and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
        let body = body.get(..length).filter(|b| b.len() >= HEADER).ok_or("a file cut short")?;
        let degrees = |at| i32_at(body, at).map_or(f64::NAN, |v| v as f64 / 1000.0);
        let (lat, lon) = (degrees(20), degrees(24));
        if !((-85.0..=85.0).contains(&lat) && distance_bearing(site.at, Point::from_lat_lon(lat, lon)).0 < NEAR_M) {
            return Err("a product from another radar".into());
        }
        let (day, second) = (i16_at(body, 40).unwrap_or(0) as i64, i32_at(body, 42).unwrap_or(0) as i64);
        Ok(Self { body, ms: ((day - 1) * 86_400 + second) * 1000 })
    }

    /// What follows a block's own header, or `None` when the message has no such block.
    fn block(&self, pointer: usize, id: i16) -> Result<Option<&'a [u8]>> {
        let start = i32_at(self.body, pointer).and_then(|n| usize::try_from(n).ok()).and_then(|n| n.checked_mul(2)).ok_or("a bad offset")?;
        if start == 0 {
            return Ok(None);
        }
        let block = self.body.get(start..).unwrap_or_default();
        let length = i32_at(block, 4).and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
        let whole = i16_at(block, 0) == Some(-1) && i16_at(block, 2) == Some(id);
        Ok(Some(block.get(8..length).filter(|_| whole).ok_or("a damaged block")?))
    }
}

// ---- the drawing

/// A storm as drawn, in metres from the radar.
struct Drawn {
    id: String,
    at: Offset,
    /// Newest first.
    past: Vec<Offset>,
    /// Every quarter of an hour from now.
    ahead: Vec<Offset>,
    /// Drawn with a circle around it for a forecast, since it hardly moves.
    still: bool,
}

impl Drawn {
    /// Metres per second toward the east and north, as the forecast has it.
    fn drift(&self) -> Option<Offset> {
        self.ahead.first().map(|to| [0, 1].map(|i| (to[i] - self.at[i]) / FORECAST_SECONDS))
    }

    /// The table puts the storm in the same place, going the same way, to within what each is rounded to.
    fn agrees(&self, row: &Row) -> bool {
        const DRIFT_MPS: f64 = 1.5;
        // The radar's own limit is 2.5, before rounding to a knot.
        const STILL_MPS: f64 = 3.0;
        let apart = |a: Offset, b: Offset| (a[0] - b[0]).hypot(a[1] - b[1]);
        let near = |a: Offset, b: Offset| apart(a, b) < 1500.0 + 0.01 * a[0].hypot(a[1]);
        if self.still {
            return near(self.at, row.at) && row.motion.is_some_and(|v| apart(v, [0.0; 2]) < STILL_MPS);
        }
        let same_way = match (self.drift(), row.motion) {
            (Some(drawn), Some(told)) => apart(drawn, told) < DRIFT_MPS,
            (drawn, _) => drawn.is_none(),
        };
        near(self.at, row.at) && same_way && self.ahead.len() == row.ahead.len() && self.ahead.iter().zip(&row.ahead).all(|(a, b)| near(*a, *b))
    }
}

/// Splits data into its packets: a code, a length, and so many bytes.
fn packets(mut data: &[u8]) -> Option<Vec<(i16, &[u8])>> {
    let mut found = Vec::new();
    while !data.is_empty() {
        let (code, length) = (i16_at(data, 0)?, usize::try_from(i16_at(data, 2)?).ok()?);
        found.push((code, data.get(4..4 + length)?));
        data = &data[4 + length..];
    }
    Some(found)
}

/// A position in quarter kilometres.
fn offset(data: &[u8], at: usize) -> Option<Offset> {
    Some([i16_at(data, at)? as f64 * 250.0, i16_at(data, at + 2)? as f64 * 250.0])
}

fn drawn(block: &[u8]) -> Option<Vec<Drawn>> {
    const NAME: i16 = 15;
    const PAST: i16 = 23;
    const AHEAD: i16 = 24;
    const LINE: i16 = 6;
    const CIRCLE: i16 = 25;
    let mut storms: Vec<Drawn> = Vec::new();
    let mut rest = block.get(2..)?;
    for _ in 0..i16_at(block, 0)? {
        let length = usize::try_from(i32_at(rest, 2)?).ok()?;
        for (code, data) in packets(rest.get(6..6 + length)?)? {
            match code {
                NAME => {
                    let id = String::from_utf8_lossy(data.get(4..)?).trim().to_owned();
                    if !is_id(&id) || storms.iter().any(|s| s.id == id) {
                        return None;
                    }
                    storms.push(Drawn { id, at: offset(data, 0)?, past: Vec::new(), ahead: Vec::new(), still: false });
                }
                // The line through a storm's positions, which starts from the storm.
                PAST | AHEAD => {
                    let storm = storms.last_mut()?;
                    let parts = packets(data)?;
                    if code == AHEAD && parts.iter().any(|p| p.0 == CIRCLE) {
                        storm.still = true;
                        continue;
                    }
                    let line = parts.into_iter().find(|p| p.0 == LINE)?.1;
                    let points: Vec<Offset> = (0..line.len() / 4).map(|i| offset(line, i * 4)).collect::<Option<_>>()?;
                    let (from, on) = points.split_first()?;
                    if *from != storm.at {
                        return None;
                    }
                    *(if code == PAST { &mut storm.past } else { &mut storm.ahead }) = on.to_vec();
                }
                _ => {}
            }
        }
        rest = &rest[6 + length..];
    }
    Some(storms)
}

// ---- the text

/// The lines of the summary shown over the drawing.
fn notes(block: &[u8]) -> Option<Vec<String>> {
    const TEXT: i16 = 8;
    let mut lines = Vec::new();
    let mut rest = block.get(2..)?;
    for _ in 0..i16_at(block, 0)? {
        let length = usize::try_from(i16_at(rest, 2)?).ok()?;
        for (_, data) in packets(rest.get(4..4 + length)?)?.into_iter().filter(|p| p.0 == TEXT) {
            lines.push(String::from_utf8_lossy(data.get(6..)?).into_owned());
        }
        rest = &rest[4 + length..];
    }
    Some(lines)
}

/// The pages of a table, each as its lines.
fn pages(block: &[u8]) -> Option<Vec<Vec<String>>> {
    let text = block.get(HEADER..)?;
    if i16_at(text, 0)? != -1 {
        return None;
    }
    let (count, mut rest) = (i16_at(text, 2)?, &text[4..]);
    let mut pages = Vec::new();
    for _ in 0..count {
        let mut page = Vec::new();
        loop {
            let length = i16_at(rest, 0)?;
            rest = &rest[2..];
            if length == -1 {
                break;
            }
            let length = usize::try_from(length).ok()?;
            page.push(String::from_utf8_lossy(rest.get(..length)?).into_owned());
            rest = &rest[length..];
        }
        pages.push(page);
    }
    Some(pages)
}

/// The rows under the headings of each page with this title. Headings in other units, or none, mean the
/// columns can't be trusted.
fn rows(pages: &[Vec<String>], title: &str, units: &str) -> Result<Vec<String>> {
    let mut found = Vec::new();
    for page in pages.iter().filter(|p| p.iter().any(|l| l.contains(title))) {
        let heading = page.iter().position(|l| l.split_whitespace().eq(units.split(' '))).ok_or("unfamiliar columns")?;
        found.extend(page[heading + 1..].iter().filter(|l| !l.trim().is_empty()).cloned());
    }
    if found.is_empty() { Err("an empty table".into()) } else { Ok(found) }
}

/// A row's values, each in one piece: `300/ 63` and `< 5` have a space inside them.
fn words(row: &str) -> Vec<String> {
    let mut row = row.replace("NO DATA", "-");
    for mark in ["/", "<", ">"] {
        while row.contains(&format!("{mark} ")) {
            row = row.replace(&format!("{mark} "), mark);
        }
    }
    row.split_whitespace().map(str::to_owned).collect()
}

/// A letter and a digit.
fn is_id(word: &str) -> bool {
    matches!(word.as_bytes(), [a, b] if a.is_ascii_uppercase() && b.is_ascii_digit())
}

/// Two numbers with a stroke between: degrees, then nautical miles or knots.
fn polar(word: &str) -> Option<(f64, f64)> {
    const MOST: f64 = 300.0;
    let (degrees, amount) = word.split_once('/')?;
    let (degrees, amount) = (degrees.parse::<u16>().ok()? as f64, amount.parse::<u16>().ok()? as f64);
    (degrees <= 360.0 && amount <= MOST).then_some((degrees, amount))
}

fn toward((degrees, amount): (f64, f64)) -> Offset {
    let (sin, cos) = degrees.to_radians().sin_cos();
    [amount * sin, amount * cos]
}

/// A storm's row in the tracking table, in metres and seconds.
struct Row {
    id: String,
    at: Offset,
    motion: Option<Offset>,
    ahead: Vec<Offset>,
}

/// How many storms the table says there are, and those it has room for.
fn tracking(pages: &[Vec<String>]) -> Result<(usize, Vec<Row>)> {
    const COUNT: &str = "NUMBER OF STORM CELLS";
    let units = "(DEG/NM) (DEG/KTS) (DEG/NM) (DEG/NM) (DEG/NM) (DEG/NM) (NM)";
    let rows = rows(pages, "STORM POSITION/FORECAST", units)?;
    let count = pages.iter().flatten().find_map(|l| l.split_once(COUNT)?.1.trim().parse().ok()).ok_or("no count of storms")?;
    let rows: Option<Vec<Row>> = rows.iter().map(|row| tracked(&words(row))).collect();
    Ok((count, rows.ok_or("an unreadable storm")?))
}

fn tracked(words: &[String]) -> Option<Row> {
    let [id, at, motion, ahead @ .., _errors] = words else { return None };
    if !is_id(id) || ahead.len() != 4 {
        return None;
    }
    let place = |word: &String| polar(word).map(|p| toward(p).map(|v| v * NAUTICAL_MILE_M));
    let motion = match motion.as_str() {
        "NEW" | "UNKNOWN" | "-" => None,
        // The direction is the one it comes from.
        given => Some(toward(polar(given)?).map(|v| -v * MPS_PER_KNOT)),
    };
    let given = ahead.iter().take_while(|w| *w != "-").count();
    if ahead[given..].iter().any(|w| w != "-") {
        return None;
    }
    Some(Row { id: id.clone(), at: place(at)?, motion, ahead: ahead[..given].iter().map(place).collect::<Option<_>>()? })
}

/// Each storm's strongest echo, in dBZ, and its height above the radar in metres. The summary gives six
/// storms at a time, and not every storm.
fn strongest(notes: &[String]) -> HashMap<String, (f32, f64)> {
    let mut found = HashMap::new();
    let mut ids: Vec<String> = Vec::new();
    for line in notes {
        if let Some(names) = line.trim().strip_prefix("STORM ID") {
            ids = names.split_whitespace().map(str::to_owned).collect();
        } else if let Some(values) = line.trim().strip_prefix("DBZM HGT") {
            let ids = std::mem::take(&mut ids);
            let values: Option<Vec<f64>> = values.split_whitespace().map(|v| v.parse().ok()).collect();
            let values = values.filter(|v| v.len() == ids.len() * 2).unwrap_or_default();
            for (id, pair) in ids.into_iter().zip(values.chunks(2)) {
                if (0.0..=90.0).contains(&pair[0]) && (0.0..=70.0).contains(&pair[1]) {
                    found.insert(id, (pair[0] as f32, pair[1] * KILOFOOT_M));
                }
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo;

    const STORMS: &[u8] = include_bytes!("../../assets/example-storms.bin");
    const CIRCULATIONS: &[u8] = include_bytes!("../../assets/example-rotation.bin");

    fn site() -> &'static Site {
        geo::site("KTLX").unwrap()
    }

    fn read() -> Vec<Cell> {
        storms(STORMS, site()).unwrap().1
    }

    fn cell(cells: &[Cell], id: &str) -> Cell {
        cells.iter().find(|c| c.id == id).unwrap().clone()
    }

    /// The file with every `from` replaced by a `to` of the same length.
    fn with(file: &[u8], from: &str, to: &str) -> Vec<u8> {
        assert_eq!(from.len(), to.len());
        let mut file = file.to_vec();
        let found: Vec<usize> = file.windows(from.len()).enumerate().filter(|(_, w)| *w == from.as_bytes()).map(|(i, _)| i).collect();
        assert!(!found.is_empty(), "{from:?} isn't there");
        found.into_iter().for_each(|i| file[i..i + to.len()].copy_from_slice(to.as_bytes()));
        file
    }

    /// The example's heading and header, with one block of text or none.
    fn quiet(text: Option<&str>) -> Vec<u8> {
        let mut file = STORMS[..30 + HEADER].to_vec();
        file[30 + 108..30 + 120].fill(0);
        if let Some(text) = text {
            let packet = [&8i16.to_be_bytes()[..], &(6 + text.len() as i16).to_be_bytes(), &[0; 6], text.as_bytes()].concat();
            let page = [&1i16.to_be_bytes()[..], &1i16.to_be_bytes(), &(packet.len() as i16).to_be_bytes(), &packet].concat();
            file.extend([&(-1i16).to_be_bytes()[..], &2i16.to_be_bytes(), &(8 + page.len() as i32).to_be_bytes(), &page].concat());
            file[30 + 112..30 + 116].copy_from_slice(&(HEADER as i32 / 2).to_be_bytes());
        }
        let length = file.len() as i32 - 30;
        file[30 + 8..30 + 12].copy_from_slice(&length.to_be_bytes());
        file
    }

    #[test]
    fn a_real_volume_gives_every_storm_where_the_table_puts_it() {
        let (ms, cells) = storms(STORMS, site()).unwrap();
        assert_eq!(ms, "2024-05-07T01:05:28Z".parse::<jiff::Timestamp>().unwrap().as_millisecond());
        assert_eq!(cells.len(), 22);
        let j4 = cell(&cells, "J4");
        let (metres, bearing) = distance_bearing(site().at, j4.at);
        assert!((metres / NAUTICAL_MILE_M - 63.0).abs() < 1.0 && (bearing - 300.0).abs() < 1.0, "{metres} {bearing}");
        assert_eq!((j4.past.len(), j4.ahead.len()), (2, 2));
        let (dbz, up) = j4.echo.unwrap();
        assert_eq!((dbz, (up / KILOFOOT_M).round()), (58.0, 29.0));
        let new = cell(&cells, "R4");
        assert!(new.motion.is_none() && new.past.is_empty() && new.ahead.is_empty() && new.echo.is_some());
    }

    #[test]
    fn a_storm_moves_away_from_the_direction_given_and_toward_its_forecast() {
        let j4 = cell(&read(), "J4");
        // From 329 degrees at 26 knots: toward the southeast.
        let [east, north] = j4.motion.unwrap();
        assert!((east - 6.89).abs() < 0.01 && (north + 11.47).abs() < 0.01, "{east} {north}");
        let mut checked = 0;
        for cell in read() {
            let (Some([east, north]), Some(&next)) = (cell.motion, cell.ahead.first()) else { continue };
            let (metres, bearing) = distance_bearing(cell.at, next);
            let (speed, toward) = (east.hypot(north) as f64, (east.atan2(north) as f64).to_degrees().rem_euclid(360.0));
            let turned = (bearing - toward + 540.0).rem_euclid(360.0) - 180.0;
            assert!((metres / FORECAST_SECONDS - speed).abs() < 1.0 && turned.abs() < 4.0, "{}: {metres} {bearing} {toward}", cell.id);
            // It came from the other way.
            let (back, behind) = distance_bearing(cell.at, *cell.past.last().unwrap());
            assert!(back > 1000.0 && ((behind - toward).rem_euclid(360.0) - 180.0).abs() < 90.0, "{}", cell.id);
            checked += 1;
        }
        assert!(checked >= 12, "{checked}");
    }

    #[test]
    fn storms_the_table_has_no_room_for_keep_their_place_and_move_as_forecast() {
        let row = "  W3      26/ 67   213/ 35      27/ 75    27/ 84    28/ 93    28/102    0.6/ 0.7";
        let cut = read_from(&with(STORMS, row, &" ".repeat(row.len())));
        let (whole, cut) = (cell(&read(), "W3"), cell(&cut, "W3"));
        assert_eq!(whole.at, cut.at);
        let (a, b) = (whole.motion.unwrap(), cut.motion.unwrap());
        assert!((a[0] - b[0]).hypot(a[1] - b[1]) < 1.0, "{a:?} {b:?}");
    }

    fn read_from(file: &[u8]) -> Vec<Cell> {
        storms(file, site()).unwrap().1
    }

    #[test]
    fn a_motion_that_is_not_known_is_left_out() {
        for word in ["UNKNOWN", "NO DATA"] {
            let cells = read_from(&with(STORMS, "R4     360/ 94     NEW    ", &format!("R4     360/ 94   {word}  ")));
            assert_eq!(cell(&cells, "R4").motion, None);
        }
    }

    #[test]
    fn a_table_at_odds_with_the_drawing_is_refused() {
        for (from, to) in [
            ("300/ 63   329/ 26  ", "300/ 63   149/ 26  "),
            ("300/ 63   329/ 26  ", "300/ 63   329/ 62  "),
            ("J4     300/ 63", "J4     120/ 63"),
            ("J4     300/ 63", "J9     300/ 63"),
            ("300/ 63   329/ 26  ", "300/ 63   329/ xx  "),
            ("(DEG/KTS)", "(DEG/MPS)"),
            ("STORM CELLS  22", "STORM CELLS  23"),
        ] {
            assert!(storms(&with(STORMS, from, to), site()).is_err(), "{to:?}");
        }
    }

    /// As a radar near Omaha drew one of the storms of 26 April 2024.
    #[test]
    fn a_storm_that_hardly_moves_is_circled_and_has_no_line_ahead() {
        let packet = |code: i16, data: &[u8]| [&code.to_be_bytes()[..], &(data.len() as i16).to_be_bytes(), data].concat();
        let numbers = |n: &[i16]| n.iter().flat_map(|n| n.to_be_bytes()).collect::<Vec<u8>>();
        let name = packet(15, &[numbers(&[-392, 115]), b"G2".to_vec()].concat());
        let packets = [name, packet(24, &packet(25, &numbers(&[-392, 115, 6])))].concat();
        let block = [&numbers(&[1, -1])[..], &(packets.len() as i32).to_be_bytes(), &packets].concat();
        let storm = drawn(&block).unwrap().remove(0);
        assert!(storm.still && storm.ahead.is_empty());
        let row = |text: &str| tracked(&words(text)).unwrap();
        assert!(storm.agrees(&row("  G2     286/ 55   268/  5     287/ 54   287/ 53   NO DATA   NO DATA    1.5/ 1.6")));
        assert!(!storm.agrees(&row("  G2     286/ 55   268/ 25     287/ 54   287/ 53   NO DATA   NO DATA    1.5/ 1.6")));
        assert!(!storm.agrees(&row("  G2     286/ 55     NEW       NO DATA   NO DATA   NO DATA   NO DATA    0.0/ 0.0")));
    }

    #[test]
    fn no_storms_is_only_believed_when_the_radar_says_so() {
        assert!(storms(&quiet(Some("NO STORMS DETECTED")), site()).unwrap().1.is_empty());
        assert!(storms(&quiet(Some("SOMETHING ELSE....")), site()).is_err());
        assert!(storms(&quiet(None), site()).is_err());
    }

    #[test]
    fn circulations_come_with_their_storm_and_any_tornado_signature() {
        let (ms, found) = circulations(CIRCULATIONS, site()).unwrap();
        assert_eq!(ms, storms(STORMS, site()).unwrap().0);
        let ranks: Vec<_> = found.iter().map(|(id, r)| (id.as_str(), r.rank, r.tornado)).collect();
        assert_eq!(ranks, [("M2", 9, false), ("Y4", 7, false), ("N0", 6, true), ("V4", 6, false), ("S4", 5, false), ("N0", 5, false), ("J0", 5, false)]);
        let (metres, bearing) = distance_bearing(site().at, found[0].1.at);
        assert!((metres / NAUTICAL_MILE_M - 53.0).abs() < 0.1 && (bearing - 322.0).abs() < 0.1);
        for (from, to) in [("deg/kts", "deg/mps"), ("  50  Y  ", "  50  ?  "), ("  9L M2  ", "  xL M2  "), ("  9L M2  ", "  9L     ")] {
            assert!(circulations(&with(CIRCULATIONS, from, to), site()).is_err(), "{to:?}");
        }
    }

    #[test]
    fn a_volume_without_circulations_is_only_a_header() {
        let mut bare = CIRCULATIONS[..30 + HEADER].to_vec();
        bare[30 + 108..30 + 120].fill(0);
        assert!(circulations(&bare, site()).is_err(), "it says it's longer");
        bare[30 + 8..30 + 12].copy_from_slice(&(HEADER as i32).to_be_bytes());
        assert!(circulations(&bare, site()).unwrap().1.is_empty());
    }

    #[test]
    fn a_product_of_another_kind_or_radar_is_refused() {
        assert!(storms(CIRCULATIONS, site()).is_err() && circulations(STORMS, site()).is_err());
        assert!(storms(STORMS, geo::site("KFWS").unwrap()).is_err());
        assert!(storms(b"<?xml version=\"1.0\"?><Error/>", site()).is_err());
    }

    #[test]
    fn a_file_cut_short_or_damaged_is_never_read_past_its_end() {
        for length in 0..STORMS.len() {
            assert!(storms(&STORMS[..length], site()).is_err(), "{length}");
        }
        for length in 0..CIRCULATIONS.len() {
            assert!(circulations(&CIRCULATIONS[..length], site()).is_err(), "{length}");
        }
        for (at, value) in (30..STORMS.len()).step_by(5).flat_map(|at| [(at, 0xff), (at, 0x00), (at, 0x7f)]) {
            let mut file = STORMS.to_vec();
            file[at] = value;
            storms(&file, site()).ok();
            if let Some(byte) = CIRCULATIONS.get(at) {
                let mut file = CIRCULATIONS.to_vec();
                file[at] = byte ^ value;
                circulations(&file, site()).ok();
            }
        }
    }
}
