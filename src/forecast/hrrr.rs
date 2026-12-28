//! HRRR, NOAA's High-Resolution Rapid Refresh: the lower 48 states in 3 km cells, run every hour. Most fields come every 15
//! minutes for the first 18 hours.

use super::field::{Field, Group};
use super::{Earlier, Found, Lead, Model, Part, Run, noaa};
use crate::net::Result;

pub struct Hrrr;

/// What the names of its two kinds of files have in common: those on the hour, and those with the quarters before one.
const HOURLY: &str = "sfcf";
const QUARTERS: &str = "subhf";

/// The first and last of a run's files come about 50 and 75 minutes after it starts, or 105 for a long run.
const READY_MINUTES: [i64; 2] = [80, 115];

/// Smoke is all it has in the air, so its lists say no more of it.
const NAMES: noaa::Names = noaa::Names { pressure: "MSLMA", smoke: "" };

impl Hrrr {
    /// The runs that go on to 48 hours. The rest stop at 18.
    fn is_long(run: Run) -> bool {
        run.hour().is_multiple_of(6)
    }

    fn folder(run: Run) -> String {
        run.stamp("hrrr.%Y%m%d/conus/hrrr.t%Hz.wrf")
    }

    /// The hour a listed file is for, if its list of contents is out, which comes after the file.
    fn hour(run: Run, kind: &str, key: &str) -> Option<u16> {
        key.strip_prefix(&Self::folder(run))?.strip_prefix(kind)?.strip_suffix(".grib2.idx")?.parse().ok()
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
        noaa::STORM_FIELDS
    }

    fn note(&self, field: Field) -> Option<&'static str> {
        match field {
            Field::Helicity => Some("The strongest in the hour before"),
            Field::Spin => Some(noaa::AVERAGED),
            _ => None,
        }
    }

    fn runs(&self) -> &'static [u8] {
        &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23]
    }

    fn hours(&self, run: Run) -> Vec<u16> {
        (1..=if Self::is_long(run) { 48 } else { 18 }).collect()
    }

    fn quarters(&self) -> u16 {
        noaa::QUARTER_HOURS
    }

    /// Between hours it has no pressure, storm energy, snowfall, smoke or anything higher up, and rotation only for the moment
    /// itself.
    fn has(&self, _: Run, lead: Lead, field: Field) -> bool {
        lead.is_whole()
            || !(matches!(field, Field::Snowfall | Field::Pressure | Field::Cape | Field::Helicity) || matches!(field.group(), Group::Smoke | Group::UpperAir))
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

    fn listed(&self, run: Run, key: &str) -> Option<u16> {
        Self::hour(run, HOURLY, key)
    }

    fn listed_quarters(&self, run: Run, key: &str) -> Option<u16> {
        Self::hour(run, QUARTERS, key)
    }

    fn file(&self, run: Run, lead: Lead, _: Field) -> String {
        let kind = if lead.is_whole() { HOURLY } else { QUARTERS };
        format!("{}{kind}{:02}.grib2", Self::folder(run), lead.up_to_hours())
    }

    fn contents(&self, run: Run, lead: Lead, field: Field) -> String {
        self.file(run, lead, field) + ".idx"
    }

    fn find(&self, contents: &str, run: Run, lead: Lead, field: Field) -> Result<Found> {
        // Between hours it only says what fell in the last 15 minutes.
        if !lead.is_whole() && field == Field::Precipitation {
            let before = lead.quarter_before();
            let fell = [("APCP", noaa::GROUND, noaa::Time::Over { from: before, to: lead, what: "acc" }, noaa::AS_IS)];
            return Ok(Found { pieces: noaa::pieces(contents, run, &fell)?, earlier: (before > Lead::hours(0)).then_some(Earlier::Rest(before)) });
        }
        let now = noaa::Time::At(lead);
        let wanted = match field {
            // It has the wind at 500 mb, but not how fast that turns.
            Field::Spin => vec![("HGT", "500 mb", now, Part::Height), ("UGRD", "500 mb", now, Part::East), ("VGRD", "500 mb", now, Part::North)],
            Field::TemperatureAloft => [vec![noaa::ground(now)], noaa::aloft(field, now)].concat(),
            _ => return noaa::storm_field(contents, run, lead, field, &NAMES),
        };
        Ok(Found { pieces: noaa::pieces(contents, run, &wanted)?, earlier: None })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forecast::HOUR_MS;

    /// 2026-12-26 15:00 UTC.
    const RUN: Run = Run::new(1_798_297_200_000);

    /// Lines from the lists for 6 and 24 hours after it, and what follows each.
    const SIX: &str = "\
1:0:d=2026122615:REFC:entire atmosphere:6 hour fcst:
2:555688:d=2026122615:RETOP:cloud top:6 hour fcst:
6:2820593:d=2026122615:REFD:1000 m above ground:6 hour fcst:
7:3096159:d=2026122615:REFD:4000 m above ground:6 hour fcst:
10:4800000:d=2026122615:GUST:surface:6 hour fcst:
11:5900000:d=2026122615:UGRD:250 mb:6 hour fcst:
12:6700000:d=2026122615:VGRD:250 mb:6 hour fcst:
15:8000000:d=2026122615:HGT:500 mb:6 hour fcst:
16:8800000:d=2026122615:TMP:500 mb:6 hour fcst:
18:9400000:d=2026122615:UGRD:500 mb:6 hour fcst:
19:10000000:d=2026122615:VGRD:500 mb:6 hour fcst:
25:14000000:d=2026122615:TMP:850 mb:6 hour fcst:
28:16000000:d=2026122615:UGRD:850 mb:6 hour fcst:
29:16700000:d=2026122615:VGRD:850 mb:6 hour fcst:
41:28960007:d=2026122615:MSLMA:mean sea level:6 hour fcst:
45:31000000:d=2026122615:MXUPHL:5000-2000 m above ground:5-6 hour max fcst:
62:50000000:d=2026122615:PRES:surface:6 hour fcst:
71:52000000:d=2026122615:TMP:2 m above ground:6 hour fcst:
74:54000000:d=2026122615:DPT:2 m above ground:6 hour fcst:
76:55000000:d=2026122615:MASSDEN:8 m above ground:6 hour fcst:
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
108:81000000:d=2026122615:PWAT:entire atmosphere (considered as a single layer):6 hour fcst:
111:81501224:d=2026122615:AOTK:entire atmosphere (considered as a single layer):6 hour fcst:
112:81901891:d=2026122615:COLMD:entire atmosphere (considered as a single layer):6 hour fcst:
";

    #[test]
    fn every_field_is_found() {
        for field in Hrrr.fields() {
            let found = Hrrr.find(SIX, RUN, Lead::hours(6), *field).unwrap_or_else(|e| panic!("{field:?}: {e}"));
            assert_eq!(found.earlier, None);
        }
        let places = |field| Hrrr.find(SIX, RUN, Lead::hours(6), field).unwrap().pieces.iter().map(|p| (p.from, p.to)).collect::<Vec<_>>();
        assert_eq!(places(Field::Radar)[0], (2820593, Some(3096159)), "near the ground, not the strongest at any height");
        assert_eq!(places(Field::Radar)[1..3], [(65612149, Some(73000000)), (65580037, Some(65605511))]);
        assert_eq!(places(Field::Precipitation), [(61000000, Some(63000000))], "the total, not the past hour's");
        assert_eq!((places(Field::Smoke), places(Field::SmokeOverhead)), (vec![(55000000, Some(56000000))], vec![(81901891, None)]));
        assert_eq!(places(Field::Cape), [(73000000, Some(81000000))]);
        assert_eq!(places(Field::Spin), [(8000000, Some(8800000)), (9400000, Some(10000000)), (10000000, Some(14000000))], "from the wind");
        assert_eq!(places(Field::TemperatureAloft).iter().map(|place| place.0).collect::<Vec<_>>(), [50000000, 14000000, 16000000, 16700000]);
        assert!(Hrrr.find(SIX, RUN, Lead::hours(7), Field::Radar).is_err(), "another hour");
        assert!(Hrrr.find(SIX, Run::new(RUN.ms - HOUR_MS), Lead::hours(6), Field::Radar).is_err(), "another run");
    }

    /// Lines from the list of the quarters before 6 hours, where rain starts again each time.
    const QUARTERS_LIST: &str = "\
1:0:d=2026122615:REFC:entire atmosphere:315 min fcst:
6:2741198:d=2026122615:REFD:1000 m above ground:315 min fcst:
9:12000000:d=2026122615:GUST:surface:315 min fcst:
15:13500000:d=2026122615:TMP:2 m above ground:315 min fcst:
16:14700000:d=2026122615:DPT:2 m above ground:315 min fcst:
17:15789498:d=2026122615:UGRD:10 m above ground:315 min fcst:
18:18200000:d=2026122615:VGRD:10 m above ground:315 min fcst:
20:22274813:d=2026122615:UGRD:10 m above ground:310-315 min ave fcst:
26:26972096:d=2026122615:APCP:surface:300-315 min acc fcst:
29:27514484:d=2026122615:CSNOW:surface:315 min fcst:
30:27540000:d=2026122615:CICEP:surface:315 min fcst:
31:27545000:d=2026122615:CFRZR:surface:315 min fcst:
32:27549208:d=2026122615:CRAIN:surface:315 min fcst:
40:40000000:d=2026122615:UPHL:5000-2000 m above ground:315 min fcst:
50:51654212:d=2026122615:REFC:entire atmosphere:330 min fcst:
55:54400000:d=2026122615:REFD:1000 m above ground:330 min fcst:
75:73000000:d=2026122615:APCP:surface:315-330 min acc fcst:
80:75000000:d=2026122615:CAPE:surface:345 min fcst:
";

    #[test]
    fn quarters_have_most_fields_and_rain_goes_on_from_the_hour() {
        let find = |minutes, field| Hrrr.find(QUARTERS_LIST, RUN, Lead::minutes(minutes), field);
        let (has, lacks): (Vec<Field>, Vec<Field>) = Hrrr.fields().iter().partition(|field| Hrrr.has(RUN, Lead::minutes(315), **field));
        assert_eq!(
            lacks,
            [
                Field::Snowfall,
                Field::Pressure,
                Field::Cape,
                Field::Helicity,
                Field::Smoke,
                Field::SmokeOverhead,
                Field::JetStream,
                Field::Spin,
                Field::TemperatureAloft,
                Field::Moisture
            ]
        );
        assert!(
            has.iter().all(|field| find(315, *field).is_ok()) && lacks.iter().all(|field| find(315, *field).is_err() && Hrrr.has(RUN, Lead::hours(5), *field))
        );
        assert_eq!(find(315, Field::Wind).unwrap().pieces[0].from, 15789498, "at the moment, not lately");
        assert_eq!(find(330, Field::Radar).unwrap_err().to_string().split(" for").next(), Some("no CRAIN at surface"));
        for (minutes, from, before) in [(315, 26972096, Lead::hours(5)), (330, 73000000, Lead::minutes(315))] {
            let rain = find(minutes, Field::Precipitation).unwrap();
            assert_eq!((rain.pieces[0].from, rain.earlier), (from, Some(Earlier::Rest(before))));
        }
        let first = "1:0:d=2026122615:APCP:surface:0-15 min acc fcst:\n";
        assert_eq!(Hrrr.find(first, RUN, Lead::minutes(15), Field::Precipitation).unwrap().earlier, None);
    }

    #[test]
    fn totals_are_found_once_they_are_counted_in_days() {
        let two_days = "84:0:d=2026122615:APCP:surface:0-2 day acc fcst:\n85:9:d=2026122615:APCP:surface:47-48 hour acc fcst:\n";
        assert_eq!(Hrrr.find(two_days, RUN, Lead::hours(48), Field::Precipitation).unwrap().pieces[0].from, 0);
    }

    #[test]
    fn addresses_match_the_bucket() {
        assert_eq!(Hrrr.file(RUN, Lead::hours(6), Field::Radar), "hrrr.20261226/conus/hrrr.t15z.wrfsfcf06.grib2");
        let key = |hour, ending| format!("hrrr.20261226/conus/hrrr.t15z.wrfsfcf{hour:02}.{ending}");
        assert_eq!(Hrrr.listed(RUN, &key(18, "grib2.idx")), Some(18));
        assert_eq!(Hrrr.listed(RUN, &key(18, "grib2")), None, "its list isn't out yet");
        assert_eq!(Hrrr.listed(Run::new(RUN.ms + HOUR_MS), &key(18, "grib2.idx")), None);
        // Each quarter is in the file of the hour it leads up to.
        for lead in Lead::quarters_before(6) {
            assert_eq!(Hrrr.file(RUN, lead, Field::Radar), "hrrr.20261226/conus/hrrr.t15z.wrfsubhf06.grib2");
        }
        let quarters = Hrrr.contents(RUN, Lead::minutes(345), Field::Radar);
        assert_eq!((Hrrr.listed(RUN, &quarters), Hrrr.listed_quarters(RUN, &quarters)), (None, Some(6)));
        assert_eq!(Hrrr.listed_quarters(RUN, &key(18, "grib2.idx")), None);
        assert_eq!((Hrrr.hours(RUN).len(), Hrrr.hours(Run::new(RUN.ms - 3 * HOUR_MS)).len()), (18, 48));
    }
}
