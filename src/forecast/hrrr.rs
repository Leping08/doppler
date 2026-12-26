//! HRRR, NOAA's High-Resolution Rapid Refresh: the lower 48 states in 3 km cells, run every hour.

use super::field::{Field, Kind};
use super::noaa::{Time, lines};
use super::{Found, Model, Part, Run};
use crate::net::Result;

pub struct Hrrr;

/// The first and last of a run's files come about 50 and 75 minutes after it starts, or 105 for a long run.
const READY_MINUTES: [i64; 2] = [80, 115];

impl Hrrr {
    /// The runs that go on to 48 hours. The rest stop at 18.
    fn is_long(run: Run) -> bool {
        run.hour().is_multiple_of(6)
    }

    fn folder(run: Run) -> String {
        run.stamp("hrrr.%Y%m%d/conus/hrrr.t%Hz.wrfsfcf")
    }
}

impl Model for Hrrr {
    fn id(&self) -> &'static str {
        "hrrr"
    }

    fn name(&self) -> &'static str {
        "HRRR"
    }

    fn full_name(&self) -> &'static str {
        "High-Resolution Rapid Refresh"
    }

    fn covers(&self) -> &'static str {
        "Lower 48 states"
    }

    fn cell_km(&self) -> f64 {
        3.0
    }

    fn fields(&self) -> &'static [Field] {
        use Field::*;
        &[Radar, Precipitation, Snowfall, Temperature, DewPoint, Wind, Gusts, Pressure, Cape, Helicity]
    }

    fn runs(&self) -> &'static [u8] {
        &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23]
    }

    fn hours(&self, run: Run) -> Vec<u16> {
        (1..=if Self::is_long(run) { 48 } else { 18 }).collect()
    }

    fn ready_minutes(&self, run: Run) -> i64 {
        READY_MINUTES[Self::is_long(run) as usize]
    }

    fn hosts(&self) -> &'static [&'static str] {
        &["https://noaa-hrrr-bdp-pds.s3.amazonaws.com", "https://storage.googleapis.com/high-resolution-rapid-refresh"]
    }

    fn listing(&self, run: Run) -> String {
        format!("?list-type=2&prefix={}", Self::folder(run))
    }

    /// The list of contents comes after the file it describes.
    fn listed(&self, run: Run, key: &str) -> Option<u16> {
        key.strip_prefix(&Self::folder(run))?.strip_suffix(".grib2.idx")?.parse().ok()
    }

    fn file(&self, run: Run, hour: u16, _: Field) -> String {
        format!("{}{hour:02}.grib2", Self::folder(run))
    }

    fn contents(&self, run: Run, hour: u16, field: Field) -> String {
        self.file(run, hour, field) + ".idx"
    }

    fn find(&self, contents: &str, run: Run, hour: u16, field: Field) -> Result<Found> {
        const GROUND: &str = "surface";
        const TWO_M: &str = "2 m above ground";
        const TEN_M: &str = "10 m above ground";
        let (now, celsius) = (Time::At(hour), Part::Value(|kelvin| kelvin - 273.15));
        let (total, past_hour) = (Time::Over { from: 0, to: hour, what: "acc" }, Time::Over { from: hour.saturating_sub(1), to: hour, what: "max" });
        let as_is = Part::Value(|value| value);
        let wanted: &[(&str, &str, Time<'_>, Part)] = match field {
            // Simulated radar shows where rain and snow are in more detail.
            Field::Rate => return Err("HRRR has simulated radar instead".into()),
            // Each kind is 1 where it falls.
            Field::Radar => &[
                ("REFC", "entire atmosphere", now, as_is),
                ("CRAIN", GROUND, now, Part::Falling(|on| (on > 0.5).then_some(Kind::Rain))),
                ("CSNOW", GROUND, now, Part::Falling(|on| (on > 0.5).then_some(Kind::Snow))),
                ("CICEP", GROUND, now, Part::Falling(|on| (on > 0.5).then_some(Kind::Mix))),
                ("CFRZR", GROUND, now, Part::Falling(|on| (on > 0.5).then_some(Kind::Mix))),
            ],
            Field::Precipitation => &[("APCP", GROUND, total, as_is)],
            Field::Snowfall => &[("ASNOW", GROUND, total, Part::Value(|metres| metres * 1000.0))],
            Field::Temperature => &[("TMP", TWO_M, now, celsius)],
            Field::DewPoint => &[("DPT", TWO_M, now, celsius)],
            Field::Wind => &[("UGRD", TEN_M, now, Part::East), ("VGRD", TEN_M, now, Part::North)],
            Field::Gusts => &[("GUST", GROUND, now, as_is)],
            Field::Pressure => &[("MSLMA", "mean sea level", now, Part::Value(|pascals| pascals / 100.0))],
            Field::Cape => &[("CAPE", GROUND, now, as_is)],
            Field::Helicity => &[("MXUPHL", "5000-2000 m above ground", past_hour, as_is)],
        };
        let lines = lines(contents, run)?;
        let find = |(name, level, time, part): &(&str, &str, Time<'_>, Part)| {
            let line = lines.iter().find(|line| line.is(name, level, *time)).ok_or_else(|| format!("no {name} at hour {hour}"))?;
            Ok(line.piece(*part))
        };
        Ok(Found { pieces: wanted.iter().map(find).collect::<Result<_>>()?, earlier: None })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forecast::HOUR_MS;

    /// 2026-12-26 15:00 UTC.
    const RUN: Run = Run { ms: 1_798_297_200_000 };

    /// Lines from the lists for 6 and 24 hours after it, and what follows each.
    const SIX: &str = "\
1:0:d=2026122615:REFC:entire atmosphere:6 hour fcst:
2:555688:d=2026122615:RETOP:cloud top:6 hour fcst:
10:4800000:d=2026122615:GUST:surface:6 hour fcst:
41:28960007:d=2026122615:MSLMA:mean sea level:6 hour fcst:
45:31000000:d=2026122615:MXUPHL:5000-2000 m above ground:5-6 hour max fcst:
71:52000000:d=2026122615:TMP:2 m above ground:6 hour fcst:
74:54000000:d=2026122615:DPT:2 m above ground:6 hour fcst:
77:56000000:d=2026122615:UGRD:10 m above ground:6 hour fcst:
78:58000000:d=2026122615:VGRD:10 m above ground:6 hour fcst:
84:61000000:d=2026122615:APCP:surface:0-6 hour acc fcst:
88:63000000:d=2026122615:ASNOW:surface:0-6 hour acc fcst:
90:64000000:d=2026122615:APCP:surface:5-6 hour acc fcst:
93:65580037:d=2026122615:CSNOW:surface:6 hour fcst:
94:65605511:d=2026122615:CICEP:surface:6 hour fcst:
95:65608855:d=2026122615:CFRZR:surface:6 hour fcst:
96:65612149:d=2026122615:CRAIN:surface:6 hour fcst:
107:73000000:d=2026122615:CAPE:surface:6 hour fcst:
";

    #[test]
    fn every_field_is_found() {
        for field in Hrrr.fields() {
            let found = Hrrr.find(SIX, RUN, 6, *field).unwrap_or_else(|e| panic!("{field:?}: {e}"));
            assert_eq!(found.earlier, None);
        }
        let places = |field| Hrrr.find(SIX, RUN, 6, field).unwrap().pieces.iter().map(|p| (p.from, p.to)).collect::<Vec<_>>();
        assert_eq!(places(Field::Radar)[0], (0, Some(555688)));
        assert_eq!(places(Field::Radar)[1..3], [(65612149, Some(73000000)), (65580037, Some(65605511))]);
        assert_eq!(places(Field::Precipitation), [(61000000, Some(63000000))], "the total, not the past hour's");
        assert_eq!(places(Field::Cape), [(73000000, None)]);
        assert!(Hrrr.find(SIX, RUN, 7, Field::Radar).is_err(), "another hour");
        assert!(Hrrr.find(SIX, Run { ms: RUN.ms - HOUR_MS }, 6, Field::Radar).is_err(), "another run");
    }

    #[test]
    fn totals_are_found_once_they_are_counted_in_days() {
        let two_days = "84:0:d=2026122615:APCP:surface:0-2 day acc fcst:\n85:9:d=2026122615:APCP:surface:47-48 hour acc fcst:\n";
        assert_eq!(Hrrr.find(two_days, RUN, 48, Field::Precipitation).unwrap().pieces[0].from, 0);
    }

    #[test]
    fn addresses_match_the_bucket() {
        assert_eq!(Hrrr.file(RUN, 6, Field::Radar), "hrrr.20261226/conus/hrrr.t15z.wrfsfcf06.grib2");
        let key = |hour, ending| format!("hrrr.20261226/conus/hrrr.t15z.wrfsfcf{hour:02}.{ending}");
        assert_eq!(Hrrr.listed(RUN, &key(18, "grib2.idx")), Some(18));
        assert_eq!(Hrrr.listed(RUN, &key(18, "grib2")), None, "its list isn't out yet");
        assert_eq!(Hrrr.listed(Run { ms: RUN.ms + HOUR_MS }, &key(18, "grib2.idx")), None);
        assert_eq!((Hrrr.hours(RUN).len(), Hrrr.hours(Run { ms: RUN.ms - 3 * HOUR_MS }).len()), (18, 48));
    }
}
