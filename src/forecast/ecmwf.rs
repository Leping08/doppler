//! ECMWF's two models: IFS, which most people call the Euro, and AIFS, which learned from past weather.
//!
//! Each run has a folder with one GRIB2 file for each hour it forecasts, about 100 MB of the whole
//! world. An index beside each file says where every field starts, so that one can be fetched alone.
//! About two hours later IFS has another folder with the same in cells of a tenth of a degree rather
//! than a quarter, where what's at the ground and what's on levels above it have files of their own.
//! The two models give the same names to their fields, but not always the same units.

use serde::Deserialize;

use super::field::{Field, Kind};
use super::{Credit, Earlier, Found, Lead, Model, Part, Piece, Run};
use crate::net::Result;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ecmwf {
    Ifs,
    Aifs,
}

/// Several times the largest field, so that a bad index can't ask for the whole file.
const MOST_BYTES: u64 = 16 << 20;
/// Millimetres of snow from each millimetre of water in it. ECMWF gives only the water.
const SNOW_RATIO: f32 = 10.0;

pub const AS_IS: Part = Part::Value(|value| value);
pub const HECTOPASCALS: Part = Part::Value(|pascals| pascals / 100.0);
const CELSIUS: Part = Part::Value(|kelvin| kelvin - 273.15);

/// A field's name and level as an index has them, and what it's for. What's on no level has an empty one.
pub type Wanted<'a> = (&'a str, &'a str, Part);

impl Ecmwf {
    fn folder(self) -> &'static str {
        match self {
            Ecmwf::Ifs => "ifs",
            Ecmwf::Aifs => "aifs-single",
        }
    }

    /// The runs from 00 and 12 UTC, which IFS takes further.
    fn is_long(run: Run) -> bool {
        run.hour().is_multiple_of(12)
    }

    /// What every file of a run begins with.
    fn prefix(self, run: Run) -> String {
        let grid = if run.fine { "0p1" } else { "0p25" };
        format!("{}/{}/{grid}/oper/{}-", run.stamp("%Y%m%d/%Hz"), self.folder(), run.stamp("%Y%m%d%H0000"))
    }

    /// What comes after the hour in the names of files with what's at the ground, up to the dot. Of a run in larger cells that's
    /// all of them.
    fn suffix(run: Run) -> &'static str {
        if run.fine { "h-oper-fc-sfc" } else { "h-oper-fc" }
    }

    /// Which hour's file has a field, up to the dot.
    fn stem(self, run: Run, lead: Lead, field: Field) -> String {
        let suffix = if run.fine && field.level_mb().is_some() { "h-oper-fc-pl" } else { Self::suffix(run) };
        format!("{}{}{suffix}", self.prefix(run), lead.in_hours())
    }

    /// The hour before one of a run's, or its start.
    fn before(self, run: Run, lead: Lead) -> Lead {
        self.leads(run).into_iter().take_while(|before| *before < lead).last().unwrap_or(Lead::START)
    }

    /// Turns a total into millimetres of water. IFS counts in metres, and AIFS in kilograms on each square metre,
    /// which are millimetres.
    fn water(self) -> fn(f32) -> f32 {
        match self {
            Ecmwf::Ifs => |metres| metres * 1000.0,
            Ecmwf::Aifs => |mm| mm,
        }
    }
}

impl Model for Ecmwf {
    fn id(&self) -> &'static str {
        self.folder().split('-').next().unwrap_or_default()
    }

    fn name(&self) -> &'static str {
        match self {
            Ecmwf::Ifs => "Euro",
            Ecmwf::Aifs => "Euro AI",
        }
    }

    fn full_name(&self) -> &'static str {
        match self {
            Ecmwf::Ifs => "ECMWF Integrated Forecasting System",
            Ecmwf::Aifs => "ECMWF Artificial Intelligence Forecasting System",
        }
    }

    fn covers(&self) -> &'static str {
        "The whole world"
    }

    fn cell_km(&self) -> f64 {
        self.run_km(Run { ms: 0, fine: *self == Ecmwf::Ifs })
    }

    /// A tenth of a degree is 11 km from north to south, and about 8.5 from east to west across the United States. A quarter
    /// is 28 and 21.
    fn run_km(&self, run: Run) -> f64 {
        if run.fine { 10.0 } else { 25.0 }
    }

    fn credit(&self) -> Option<Credit> {
        Some(Credit {
            short: "Based on data and products of the European Centre for Medium-Range Weather Forecasts (ECMWF)",
            full: "This service is based on data and products of the European Centre for Medium-Range Weather Forecasts (ECMWF), www.ecmwf.int. \
             Doppler converts units, works out rates, snow depths and spin, and smooths between points. This ECMWF data is published under a \
             Creative Commons Attribution 4.0 International (CC BY 4.0) licence, creativecommons.org/licenses/by/4.0. ECMWF does not accept any \
             liability whatsoever for any error or omission in the data, their availability, or for any loss or damage arising from their use.",
        })
    }

    fn fields(&self) -> &'static [Field] {
        use Field::*;
        match self {
            Ecmwf::Ifs => &[Rate, Precipitation, Snowfall, Temperature, DewPoint, Wind, Gusts, Pressure, Cape, JetStream, Spin, TemperatureAloft, Moisture],
            // It has all the water in the sky too, but only with the clouds' own.
            Ecmwf::Aifs => &[Rate, Precipitation, Snowfall, Temperature, DewPoint, Wind, Pressure, JetStream, Spin, TemperatureAloft],
        }
    }

    fn note(&self, field: Field) -> Option<&'static str> {
        match (field, self) {
            (Field::Rate, Ecmwf::Aifs) => Some("Freezing rain shows as rain"),
            (Field::Snowfall, _) => Some("Assumes 10 inches of snow from each inch of water"),
            (Field::Gusts, _) => Some("The strongest in the hour before. Past 90 hours, in the 3 or 6 hours before"),
            (Field::Cape, _) => Some("For the air with the most energy, not always the air at the ground"),
            _ => None,
        }
    }

    fn runs(&self) -> &'static [u8] {
        &[0, 6, 12, 18]
    }

    /// Every run of AIFS goes 15 days out in six-hour steps. IFS takes three-hour steps for six days, then goes on
    /// to 15 days in six-hour steps only in its long runs.
    fn hours(&self, run: Run) -> Vec<u16> {
        match self {
            Ecmwf::Aifs => (6..=360).step_by(6).collect(),
            Ecmwf::Ifs if Self::is_long(run) => (3..144).step_by(3).chain((144..=360).step_by(6)).collect(),
            Ecmwf::Ifs => (3..=144).step_by(3).collect(),
        }
    }

    /// IFS comes out all at once, 7 hours 34 minutes after its long runs start and 6 hours 27 after the others. AIFS
    /// takes from 5 hours 24 to 5 hours 36.
    fn ready_minutes(&self, run: Run) -> i64 {
        match self {
            Ecmwf::Ifs if Self::is_long(run) => 460,
            Ecmwf::Ifs => 395,
            Ecmwf::Aifs => 345,
        }
    }

    /// 9 hours 41 minutes after its long runs start, and 8 hours 31 after the others.
    fn fine_minutes(&self, run: Run) -> Option<i64> {
        (*self == Ecmwf::Ifs).then(|| if Self::is_long(run) { 585 } else { 515 })
    }

    /// Amazon's often asks callers to slow down, so it's second.
    fn hosts(&self) -> &'static [&'static str] {
        &["https://storage.googleapis.com/ecmwf-open-data", "https://ecmwf-forecasts.s3.amazonaws.com"]
    }

    fn listing(&self, run: Run) -> String {
        format!("?list-type=2&prefix={}", self.prefix(run))
    }

    fn listed(&self, run: Run, key: &str) -> Option<u16> {
        key.strip_prefix(&self.prefix(run))?.strip_suffix(".index")?.strip_suffix(Self::suffix(run))?.parse().ok()
    }

    fn file(&self, run: Run, lead: Lead, field: Field) -> String {
        self.stem(run, lead, field) + ".grib2"
    }

    fn contents(&self, run: Run, lead: Lead, field: Field) -> String {
        self.stem(run, lead, field) + ".index"
    }

    fn find(&self, contents: &str, run: Run, lead: Lead, field: Field) -> Result<Found> {
        const ICE: Part = Part::Falling(|code| ice(code).then_some(Kind::Mix));
        let (rain, snow) = (("tp", "", Part::Value(self.water())), ("sf", "", Part::Snow(self.water())));
        let wanted: &[Wanted<'_>] = match (field, self) {
            (Field::Rate, Ecmwf::Ifs) => &[rain, snow, ("ptype", "", ICE)],
            (Field::Rate, Ecmwf::Aifs) => &[rain, snow],
            (Field::Precipitation, _) => &[rain],
            (Field::Snowfall, Ecmwf::Ifs) => &[("sf", "", Part::Value(|metres| metres * 1000.0 * SNOW_RATIO))],
            (Field::Snowfall, Ecmwf::Aifs) => &[("sf", "", Part::Value(|mm| mm * SNOW_RATIO))],
            (Field::Temperature, _) => &[("2t", "", CELSIUS)],
            (Field::DewPoint, _) => &[("2d", "", CELSIUS)],
            (Field::Wind, _) => &[("10u", "", Part::East), ("10v", "", Part::North)],
            (Field::Gusts, Ecmwf::Ifs) => &[("10fg", "", AS_IS)],
            (Field::Pressure, _) => &[("msl", "", HECTOPASCALS)],
            (Field::Cape, Ecmwf::Ifs) => &[("mucape", "", AS_IS)],
            (Field::JetStream, _) => &[("u", "250", Part::East), ("v", "250", Part::North)],
            (Field::Spin, Ecmwf::Ifs) => &[("gh", "500", Part::Height), ("vo", "500", Part::Value(|a_second| a_second * 1e5))],
            (Field::Spin, Ecmwf::Aifs) => &[("gh", "500", Part::Height), ("u", "500", Part::East), ("v", "500", Part::North)],
            // The pressure at the ground is in the other file.
            (Field::TemperatureAloft, _) if run.fine => &[("t", "850", CELSIUS), ("u", "850", Part::East), ("v", "850", Part::North)],
            (Field::TemperatureAloft, _) => &[("sp", "", Part::GroundPressure), ("t", "850", CELSIUS), ("u", "850", Part::East), ("v", "850", Part::North)],
            (Field::Moisture, Ecmwf::Ifs) => &[("tcwv", "", AS_IS)],
            _ => return Err(format!("{} has no {}", self.name(), field.name()).into()),
        };
        let before = self.before(run, lead);
        let earlier = (field == Field::Rate && before > Lead::START).then_some(Earlier::Before(before));
        Ok(Found { pieces: pieces(contents, run, lead, wanted)?, earlier })
    }

    fn beside(&self, run: Run, lead: Lead, field: Field) -> Option<[String; 2]> {
        (run.fine && field == Field::TemperatureAloft).then(|| [self.file(run, lead, Field::Pressure), self.contents(run, lead, Field::Pressure)])
    }

    fn find_beside(&self, contents: &str, run: Run, lead: Lead, _: Field) -> Result<Vec<Piece>> {
        pieces(contents, run, lead, &[("sp", "", Part::GroundPressure)])
    }
}

/// Where each of these lies, from an index.
fn pieces(contents: &str, run: Run, lead: Lead, wanted: &[Wanted<'_>]) -> Result<Vec<Piece>> {
    pieces_of(contents, run, &lead.in_hours().to_string(), "fc", wanted)
}

/// The same for what's made in one way, and for a time as the index has it: "24", or "0-24" for all of the time up to it. An
/// ensemble's average and spread go by the same names as the forecast itself, and only how they're made tells them apart.
pub fn pieces_of(contents: &str, run: Run, step: &str, made: &str, wanted: &[Wanted<'_>]) -> Result<Vec<Piece>> {
    let lines = lines(contents, run, step, made)?;
    let find = |(name, level, part): &Wanted<'_>| {
        // Gusts since three hours before have that in their name, from hour 93 to 144.
        let is = |line: &&Line| line.level == *level && (line.param == *name || *name == "10fg" && line.param == "10fg3");
        let line = lines.iter().find(is).ok_or_else(|| format!("no {name}{level} at {step}"))?;
        Ok(Piece { from: line.from, to: Some(line.from + line.length), nth: 0, part: *part })
    };
    wanted.iter().map(find).collect()
}

/// Whether a kind of precipitation is freezing rain or drizzle, a mix of rain and snow, or ice pellets.
fn ice(code: f32) -> bool {
    matches!(code.round() as i32, 3 | 7 | 8 | 12)
}

/// A line of an index.
#[derive(Deserialize)]
struct Line {
    date: String,
    time: String,
    step: String,
    /// What made it: `fc` is the forecast itself, and `em`, `es` and `ep` are an ensemble's mean, spread and probabilities.
    #[serde(rename = "type")]
    kind: String,
    levtype: String,
    /// In hPa. Empty for what's at the ground or in all of the air.
    #[serde(default, rename = "levelist")]
    level: String,
    /// Which of many forecasts made side by side it's from, if it's from one.
    number: Option<String>,
    param: String,
    #[serde(rename = "_offset")]
    from: u64,
    #[serde(rename = "_length")]
    length: u64,
}

/// The fields at the ground, on levels above it and for the whole depth of the air that an index lists for a time, if they're
/// made in this way and from no one member of an ensemble. The first hour's file also holds the highest and lowest temperatures of the three after it,
/// which are left out. An index for another run is refused, and so is one that was cut off.
fn lines(index: &str, run: Run, step: &str, made: &str) -> Result<Vec<Line>> {
    let (date, time) = (run.stamp("%Y%m%d"), run.stamp("%H%M"));
    let mut lines = Vec::new();
    for text in index.lines().filter(|text| !text.trim().is_empty()) {
        let line: Line = serde_json::from_str(text)?;
        if (&line.date, &line.time) != (&date, &time) {
            return Err("the index is for another run".into());
        }
        if !matches!(line.levtype.as_str(), "sfc" | "pl") || line.step != step || line.kind != made || line.number.is_some() {
            continue;
        }
        if line.length == 0 || line.length > MOST_BYTES || line.from.checked_add(line.length).is_none() {
            return Err("the index is damaged".into());
        }
        lines.push(line);
    }
    if lines.is_empty() { Err("the index has nothing for this hour".into()) } else { Ok(lines) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(time: &str) -> Run {
        Run::new(time.parse::<jiff::Timestamp>().unwrap().as_millisecond())
    }

    #[test]
    fn steps_grow_longer_and_some_runs_stop_sooner() {
        let long = Ecmwf::Ifs.hours(run("2026-12-26T00:00:00Z"));
        assert_eq!((long.len(), long.last()), (84, Some(&360)));
        assert_eq!(long[46..50], [141, 144, 150, 156]);
        assert_eq!(Ecmwf::Ifs.hours(run("2026-12-25T12:00:00Z")), long);
        for start in ["2026-12-26T06:00:00Z", "2026-12-25T18:00:00Z"] {
            let short = Ecmwf::Ifs.hours(run(start));
            assert_eq!((short.len(), short.last()), (48, Some(&144)));
            assert_eq!(Ecmwf::Aifs.hours(run(start)).len(), 60);
        }
    }

    #[test]
    fn addresses_match_the_buckets() {
        let run = run("2026-12-26T06:00:00Z");
        assert_eq!(Ecmwf::Ifs.file(run, Lead::hours(24), Field::Wind), "20261226/06z/ifs/0p25/oper/20261226060000-24h-oper-fc.grib2");
        let contents = Ecmwf::Aifs.contents(run, Lead::hours(6), Field::Wind);
        assert_eq!(contents, "20261226/06z/aifs-single/0p25/oper/20261226060000-6h-oper-fc.index");
        assert_eq!(Ecmwf::Aifs.listed(run, &contents), Some(6));
        assert_eq!(Ecmwf::Aifs.listed(run, &contents.replace("index", "grib2")), None);
        assert_eq!(Ecmwf::Ifs.listed(run, &contents), None);
        let fine = Ecmwf::Ifs.contents(run.finer(), Lead::hours(24), Field::Wind);
        assert_eq!(fine, "20261226/06z/ifs/0p1/oper/20261226060000-24h-oper-fc-sfc.index");
        assert_eq!((Ecmwf::Ifs.listed(run.finer(), &fine), Ecmwf::Ifs.listed(run, &fine)), (Some(24), None));
        assert_eq!(Ecmwf::Ifs.listed(run.finer(), &fine.replace("-sfc", "-pl")), None, "what's above the ground");
        let level = |run| Ecmwf::Ifs.file(run, Lead::hours(24), Field::Spin);
        assert_eq!(
            [level(run), level(run.finer())],
            ["20261226/06z/ifs/0p25/oper/20261226060000-24h-oper-fc.grib2", "20261226/06z/ifs/0p1/oper/20261226060000-24h-oper-fc-pl.grib2"]
        );
        // The finer files with levels lack the pressure at the ground.
        let beside = |run| Ecmwf::Ifs.beside(run, Lead::hours(24), Field::TemperatureAloft);
        assert_eq!((beside(run), beside(run.finer()).map(|[_, contents]| contents)), (None, Some(fine)));
        assert_eq!(Ecmwf::Ifs.beside(run.finer(), Lead::hours(24), Field::Spin), None);
    }

    /// Lines of an index, each 1000 bytes long. Those on a level have it after an @.
    fn index(date: &str, step: u16, params: &[&str]) -> String {
        let line = |(i, param): (usize, &&str)| {
            let (param, level) =
                param.split_once('@').map_or((*param, "\"sfc\"".to_owned()), |(param, level)| (param, format!("\"pl\", \"levelist\": \"{level}\"")));
            format!(
                "{{\"domain\": \"g\", \"date\": \"{date}\", \"time\": \"0000\", \"type\": \"fc\", \"step\": \"{step}\", \"levtype\": {level}, \"param\": \"{param}\", \"_offset\": {}, \"_length\": 1000}}\n",
                i * 1000
            )
        };
        params.iter().enumerate().map(line).collect()
    }

    #[test]
    fn every_field_is_found_at_every_step() {
        let run = run("2026-12-26T00:00:00Z");
        for model in [Ecmwf::Ifs, Ecmwf::Aifs] {
            for hour in model.hours(run) {
                let gusts = if (93..=144).contains(&hour) { "10fg3" } else { "10fg" };
                let shared = ["2t", "2d", "10u", "10v", "msl", "tp", "sf", "sp", "u@250", "v@250", "gh@500", "t@850", "u@850", "v@850"];
                let own: &[&str] = if model == Ecmwf::Ifs { &[gusts, "mucape", "ptype", "vo@500", "tcwv"] } else { &["u@500", "v@500"] };
                let contents = index("20261226", hour, &[&shared, own].concat());
                for field in model.fields() {
                    let found = model.find(&contents, run, Lead::hours(hour), *field).unwrap();
                    let before = matches!(found.earlier, Some(Earlier::Before(lead)) if lead < Lead::hours(hour));
                    assert_eq!(before, *field == Field::Rate && hour != model.hours(run)[0], "{field:?} at {hour}");
                }
            }
            assert!(model.find(&index("20261226", 6, &["2t"]), run, Lead::hours(6), Field::Radar).is_err());
        }
        let found = Ecmwf::Ifs.find(&index("20261226", 150, &["tp", "sf", "ptype"]), run, Lead::hours(150), Field::Rate).unwrap();
        assert_eq!(found.earlier, Some(Earlier::Before(Lead::hours(144))));
        assert_eq!((found.pieces[1].from, found.pieces[1].to), (1000, Some(2000)));
    }

    #[test]
    fn a_level_is_never_taken_for_another_or_for_one_of_many_forecasts() {
        let run = run("2026-12-26T00:00:00Z");
        let list = index("20261226", 6, &["u@850", "v@850", "u@250", "v@250", "t@925", "sp"]);
        let find = |contents: &str, field| Ecmwf::Ifs.find(contents, run, Lead::hours(6), field);
        assert_eq!(find(&list, Field::JetStream).unwrap().pieces.iter().map(|p| p.from).collect::<Vec<_>>(), [2000, 3000]);
        let finer = index("20261226", 6, &["t@850", "u@850", "v@850"]);
        assert_eq!(Ecmwf::Ifs.find(&finer, run.finer(), Lead::hours(6), Field::TemperatureAloft).unwrap().pieces.len(), 3);
        assert_eq!(Ecmwf::Ifs.find_beside(&list, run.finer(), Lead::hours(6), Field::TemperatureAloft).unwrap()[0].from, 5000);
        assert_eq!(find(&list, Field::TemperatureAloft).unwrap_err().to_string(), "no t850 at 6", "a missing level says so");
        for other in [list.replace("\"fc\"", "\"pf\", \"number\": \"7\""), list.replace("\"fc\"", "\"em\"")] {
            assert!(find(&other, Field::JetStream).is_err(), "{other}");
        }
    }

    #[test]
    fn a_bad_index_is_refused() {
        let run = run("2026-12-26T00:00:00Z");
        let good = index("20261226", 6, &["2t", "tp"]);
        let find = |contents: &str, hour| Ecmwf::Aifs.find(contents, run, Lead::hours(hour), Field::Precipitation);
        assert!(find(&good, 6).is_ok() && find(&good, 12).is_err());
        assert!(find(&index("20261225", 6, &["tp"]), 6).is_err(), "another run");
        assert!(find(&(good.clone() + &index("20261226", 9, &["mx2t3"])), 6).is_ok(), "another hour's field among this one's");
        assert!(find(&good[..good.len() - 20], 6).is_err(), "cut off");
        assert!(find("", 6).is_err() && find("<Error><Code>SlowDown</Code></Error>", 6).is_err());
        assert!(find(&good.replace("1000}", "99999999999}"), 6).is_err(), "too long to be a field");
        assert!(find(&good.replace("\"_offset\": 1000", "\"_offset\": 18446744073709551615"), 6).is_err());
    }

    /// The same storm in each model's units.
    #[test]
    fn both_models_count_water_in_millimetres() {
        assert_eq!((Ecmwf::Ifs.water()(0.025), Ecmwf::Aifs.water()(25.0)), (25.0, 25.0));
        let run = run("2026-12-26T00:00:00Z");
        for (model, inch) in [(Ecmwf::Ifs, 0.0254), (Ecmwf::Aifs, 25.4)] {
            let found = model.find(&index("20261226", 6, &["sf"]), run, Lead::hours(6), Field::Snowfall).unwrap();
            let Part::Value(depth) = found.pieces[0].part else { panic!("a depth") };
            assert!((depth(inch) - 254.0).abs() < 1e-3, "an inch of water makes ten of snow");
        }
    }

    /// Every field of the newest whole run, in each size of cell, from the index to the finished picture. `$OUT` names a
    /// folder for the values and kinds, to compare with another decoder.
    #[test]
    #[ignore = "asks ECMWF"]
    fn ecmwf_answers() {
        use crate::forecast::{grib, picture};
        use crate::geo::Point;
        let client = crate::net::Client::new();
        let get = |model: Ecmwf, path: &str| {
            let tries = (0..3).flat_map(|_| model.hosts()).map(|host| client.text(&format!("{host}/{path}")));
            tries.into_iter().find_map(Result::ok).expect("an answer from one of the hosts")
        };
        let now = jiff::Timestamp::now().as_millisecond();
        for (model, fine) in [(Ecmwf::Ifs, false), (Ecmwf::Ifs, true), (Ecmwf::Aifs, false)] {
            let whole = |run: &Run| {
                let listing = get(model, &model.listing(*run));
                let hours: std::collections::BTreeSet<u16> = crate::feed::tags(&listing, "Key").filter_map(|key| model.listed(*run, key)).collect();
                model.hours(*run).iter().all(|hour| hours.contains(hour))
            };
            const SIX_HOURS: i64 = 6 * crate::forecast::HOUR_MS;
            // One that goes all the way, since steps and names change on the way.
            let far = |run: &Run| model.hours(*run).last() == Some(&360);
            let run = (0..6).map(|back| Run { ms: (now / SIX_HOURS - back) * SIX_HOURS, fine }).filter(far).find(whole).expect("a whole run");
            for hour in [6, 96, 144, 150, 360] {
                std::thread::scope(|scope| {
                    for field in model.fields() {
                        let (client, get) = (&client, &get);
                        scope.spawn(move || {
                            let fetch = |at: Lead| {
                                let found = model.find(&get(model, &model.contents(run, at, *field)), run, at, *field).unwrap();
                                let read = |piece: &Piece| {
                                    let (path, length) = (model.file(run, at, *field), (piece.to.unwrap() - piece.from) as usize);
                                    let mut tries = (0..3).flat_map(|_| model.hosts()).map(|host| client.range(&format!("{host}/{path}"), piece.from, length));
                                    let bytes = tries.find_map(Result::ok).expect("the bytes from one of the hosts");
                                    (piece.part, grib::read(&bytes).unwrap().remove(piece.nth))
                                };
                                (found.pieces.iter().map(read).collect::<Vec<_>>(), found.earlier)
                            };
                            let (mut pieces, earlier) = fetch(Lead::hours(hour));
                            if let Some(Earlier::Before(before)) = earlier {
                                pieces.extend(fetch(before).0);
                            }
                            let picture = picture::assemble(*field, run, Lead::hours(hour), pieces).unwrap();
                            let miami = picture.at(Point::from_lat_lon(25.76, -80.19)).unwrap();
                            let name = format!("{}{}-{}-{hour}-{field:?}", model.id(), if fine { "_fine" } else { "" }, run.stamp("%Y%m%d%H"));
                            println!("{name}: {miami:?} in Miami");
                            if let Ok(out) = std::env::var("OUT") {
                                let read = |code: &u16| {
                                    field.read(*code).map_or([f32::NAN, 0.0], |(value, kind)| [value, kind.map_or(0.0, |kind| kind as u8 as f32 + 1.0)])
                                };
                                let bytes: Vec<u8> = picture.codes.iter().flat_map(read).flat_map(f32::to_le_bytes).collect();
                                std::fs::write(format!("{out}/{name}.f32"), bytes).unwrap();
                            }
                        });
                    }
                });
            }
        }
    }
}
