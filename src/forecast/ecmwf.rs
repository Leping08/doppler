//! Where ECMWF's open forecasts are: its own model, IFS, and its AI model, AIFS.
//!
//! Each run has a folder with one GRIB2 file for each hour it forecasts, about 100 MB of the whole
//! world. An index beside each file says where every field starts, so that one can be fetched alone.

use serde::Deserialize;

use crate::feed::tags;
use crate::net::Result;

/// The same files from Google and from Amazon. Amazon's often asks callers to slow down, so it's second.
#[allow(dead_code, reason = "the forecast view uses these once it lands")]
pub const HOSTS: [&str; 2] = ["https://storage.googleapis.com/ecmwf-open-data", "https://ecmwf-forecasts.s3.amazonaws.com"];

const HOUR_MS: i64 = 3600 * 1000;
/// Between one run and the next.
const RUN_MS: i64 = 6 * HOUR_MS;
/// How many runs to look back through for one that's all there.
const RUNS: i64 = 5;
/// Several times the largest field, so that a bad index can't ask for the whole file.
const MOST_BYTES: u64 = 16 << 20;

#[allow(dead_code, reason = "the forecast view picks one once it lands")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    Ifs,
    Aifs,
}

/// Where one field lies in its file.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    /// ECMWF's short name for it, such as `2t`.
    pub name: String,
    pub from: u64,
    pub length: u64,
}

#[allow(dead_code, reason = "the forecast view uses these once it lands")]
impl Model {
    fn folder(self) -> &'static str {
        match self {
            Model::Ifs => "ifs",
            Model::Aifs => "aifs-single",
        }
    }

    /// The hours a run forecasts, counted from its start. Every run of AIFS goes 15 days out in
    /// six-hour steps. IFS takes three-hour steps for six days, then goes on to 15 days in six-hour
    /// steps only in the runs from 00 and 12 UTC.
    pub fn hours(self, run_ms: i64) -> Vec<u32> {
        match self {
            Model::Aifs => (0..=360).step_by(6).collect(),
            Model::Ifs if run_ms.rem_euclid(2 * RUN_MS) == 0 => (0..144).step_by(3).chain((144..=360).step_by(6)).collect(),
            Model::Ifs => (0..=144).step_by(3).collect(),
        }
    }

    /// No run has come out sooner than this after its start. IFS takes about 7½ hours from 00 and
    /// 12 UTC and 6½ from 06 and 18 UTC, and AIFS about 5½.
    fn soonest_ms(self) -> i64 {
        match self {
            Model::Ifs => 6 * HOUR_MS,
            Model::Aifs => 5 * HOUR_MS,
        }
    }

    /// The starts of the runs that may be out, newest first, in Unix milliseconds.
    pub fn runs(self, now_ms: i64) -> impl Iterator<Item = i64> {
        let newest = (now_ms - self.soonest_ms()).div_euclid(RUN_MS) * RUN_MS;
        (0..RUNS).map(move |back| newest - back * RUN_MS)
    }

    /// Lists a run's files. All of them fit in one answer.
    pub fn listing(self, host: &str, run_ms: i64) -> Result<String> {
        Ok(format!("{host}/?list-type=2&prefix={}", self.prefix(run_ms)?))
    }

    /// The file for an hour of a run. Its index is at the same address, ending in `.index`.
    pub fn file(self, host: &str, run_ms: i64, hour: u32) -> Result<String> {
        Ok(format!("{host}/{}{}", self.prefix(run_ms)?, name(run_ms, hour, "grib2")?))
    }

    pub fn index(self, host: &str, run_ms: i64, hour: u32) -> Result<String> {
        Ok(format!("{host}/{}{}", self.prefix(run_ms)?, name(run_ms, hour, "index")?))
    }

    fn prefix(self, run_ms: i64) -> Result<String> {
        Ok(format!("{}/{}/0p25/oper/", utc(run_ms, "%Y%m%d/%Hz")?, self.folder()))
    }

    /// Whether a run's listing has every hour's file and index. The files take a few minutes to
    /// come out, in no set order.
    pub fn is_whole(self, listing: &str, run_ms: i64) -> Result<bool> {
        let prefix = self.prefix(run_ms)?;
        let held: std::collections::HashSet<&str> = tags(listing, "Key").filter_map(|key| key.strip_prefix(prefix.as_str())).collect();
        for hour in self.hours(run_ms) {
            if !held.contains(name(run_ms, hour, "grib2")?.as_str()) || !held.contains(name(run_ms, hour, "index")?.as_str()) {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

fn utc(ms: i64, format: &str) -> Result<String> {
    Ok(jiff::Timestamp::from_millisecond(ms)?.strftime(format).to_string())
}

fn name(run_ms: i64, hour: u32, ending: &str) -> Result<String> {
    Ok(format!("{}0000-{hour}h-oper-fc.{ending}", utc(run_ms, "%Y%m%d%H")?))
}

/// A line of an index.
#[derive(Deserialize)]
struct Line {
    date: String,
    time: String,
    step: String,
    levtype: String,
    param: String,
    #[serde(rename = "_offset")]
    from: u64,
    #[serde(rename = "_length")]
    length: u64,
}

/// The fields at or near the ground, or for the whole depth of the air, that an index lists for its
/// hour. The first hour's file also holds the highest and lowest temperatures of the three after it,
/// which are left out. An index for another run is refused, and so is one that was cut off.
#[allow(dead_code, reason = "the forecast view uses this once it lands")]
pub fn fields(index: &str, run_ms: i64, hour: u32) -> Result<Vec<Field>> {
    let (date, time, step) = (utc(run_ms, "%Y%m%d")?, utc(run_ms, "%H%M")?, hour.to_string());
    let mut fields = Vec::new();
    for line in index.lines().filter(|line| !line.trim().is_empty()) {
        let line: Line = serde_json::from_str(line)?;
        if (&line.date, &line.time) != (&date, &time) {
            return Err("the index is for another run".into());
        }
        if line.levtype != "sfc" || line.step != step {
            continue;
        }
        if line.length == 0 || line.length > MOST_BYTES || line.from.checked_add(line.length).is_none() {
            return Err("the index is damaged".into());
        }
        fields.push(Field { name: line.param, from: line.from, length: line.length });
    }
    if fields.is_empty() { Err("the index has nothing for this hour".into()) } else { Ok(fields) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(time: &str) -> i64 {
        time.parse::<jiff::Timestamp>().unwrap().as_millisecond()
    }

    #[test]
    fn steps_grow_longer_and_some_runs_stop_sooner() {
        let long = Model::Ifs.hours(ms("2026-12-26T00:00:00Z"));
        assert_eq!((long.len(), long.last()), (85, Some(&360)));
        assert_eq!(long[47..51], [141, 144, 150, 156]);
        assert_eq!(Model::Ifs.hours(ms("2026-12-25T12:00:00Z")), long);
        for run in ["2026-12-26T06:00:00Z", "2026-12-25T18:00:00Z"] {
            let short = Model::Ifs.hours(ms(run));
            assert_eq!((short.len(), short.last()), (49, Some(&144)));
            assert_eq!(Model::Aifs.hours(ms(run)).len(), 61);
        }
    }

    #[test]
    fn looks_only_for_runs_that_may_be_out() {
        let newest = |model: Model, now: &str| model.runs(ms(now)).next().unwrap();
        assert_eq!(newest(Model::Ifs, "2026-12-26T05:59:00Z"), ms("2026-12-25T18:00:00Z"));
        assert_eq!(newest(Model::Ifs, "2026-12-26T12:27:00Z"), ms("2026-12-26T06:00:00Z"));
        assert_eq!(newest(Model::Aifs, "2026-12-26T05:29:00Z"), ms("2026-12-26T00:00:00Z"));
        let runs: Vec<i64> = Model::Ifs.runs(ms("2026-12-26T17:13:00Z")).collect();
        assert_eq!((runs.len(), runs[4]), (5, ms("2026-12-25T06:00:00Z")));
    }

    #[test]
    fn addresses_match_the_bucket() {
        let run = ms("2026-12-26T06:00:00Z");
        let file = Model::Ifs.file(HOSTS[1], run, 24).unwrap();
        assert_eq!(file, "https://ecmwf-forecasts.s3.amazonaws.com/20261226/06z/ifs/0p25/oper/20261226060000-24h-oper-fc.grib2");
        let index = Model::Aifs.index(HOSTS[0], run, 0).unwrap();
        assert_eq!(index, "https://storage.googleapis.com/ecmwf-open-data/20261226/06z/aifs-single/0p25/oper/20261226060000-0h-oper-fc.index");
        let listing = Model::Aifs.listing(HOSTS[0], run).unwrap();
        assert_eq!(listing, "https://storage.googleapis.com/ecmwf-open-data/?list-type=2&prefix=20261226/06z/aifs-single/0p25/oper/");
    }

    #[test]
    fn a_run_counts_only_once_every_hour_is_there() {
        let run = ms("2026-12-26T06:00:00Z");
        let keys: Vec<String> = Model::Aifs
            .hours(run)
            .into_iter()
            .flat_map(|hour| ["grib2", "index"].map(|ending| format!("<Key>20261226/06z/aifs-single/0p25/oper/{}</Key>", name(run, hour, ending).unwrap())))
            .collect();
        assert!(Model::Aifs.is_whole(&keys.concat(), run).unwrap());
        for missing in [0, 1, 60, keys.len() - 1] {
            let mut keys = keys.clone();
            keys.remove(missing);
            assert!(!Model::Aifs.is_whole(&keys.concat(), run).unwrap());
        }
        assert!(!Model::Aifs.is_whole(&keys.concat(), run - RUN_MS).unwrap(), "another run's files don't count");
        assert!(!Model::Ifs.is_whole("", run).unwrap());
    }

    const INDEX: &str = r#"{"domain": "g", "date": "20261226", "time": "0000", "expver": "0001", "class": "od", "type": "fc", "stream": "oper", "step": "3", "levelist": "4", "levtype": "sol", "param": "vsw", "_offset": 0, "_length": 284953}
{"domain": "g", "date": "20261226", "time": "0000", "expver": "0001", "class": "od", "type": "fc", "stream": "oper", "levtype": "sfc", "step": "3", "param": "tp", "_offset": 14515276, "_length": 245431}
"#;

    #[test]
    fn an_index_says_where_each_surface_field_lies() {
        let run = ms("2026-12-26T00:00:00Z");
        assert_eq!(fields(INDEX, run, 3).unwrap(), [Field { name: "tp".into(), from: 14515276, length: 245431 }]);
        assert!(fields(INDEX, run, 6).is_err(), "another hour");
        let later = INDEX.lines().last().unwrap().replace(r#""step": "3", "param": "tp""#, r#""step": "6", "param": "mx2t3""#);
        assert_eq!(fields(&format!("{INDEX}{later}"), run, 3).unwrap().len(), 1, "another hour's field among this one's");
        assert!(fields(INDEX, run + RUN_MS, 3).is_err(), "another run");
        assert!(fields(&INDEX[..INDEX.len() - 20], run, 3).is_err(), "cut off");
        assert!(fields("", run, 3).is_err());
        assert!(fields(&INDEX.replace("245431", "99999999999"), run, 3).is_err(), "too long to be a field");
        assert!(fields(&INDEX.replace("14515276", "18446744073709551615"), run, 3).is_err());
    }
}
