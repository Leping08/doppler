//! GFS, NOAA's Global Forecast System: the whole world, 16 days out, four times a day. Temperature, dew point, wind and the first
//! days' rain are in the model's own 13 km cells, and the rest in quarter-degree ones.

use super::field::Field;
use super::noaa::{self, AS_IS, CELSIUS, GROUND, TEN_M, TWO_M, Time};
use super::{Earlier, Found, Lead, Model, Part, Run};
use crate::net::Result;

pub struct Gfs;

/// How often its short totals and averages start again.
const TOTAL_HOURS: u16 = 6;
/// How far ahead rain is added up from the finer files. They have no total for the whole run, so each day of one takes 11 MB
/// more, where the coarser files have it in a third of one.
const FINE_RAIN_HOURS: u16 = 48;

impl Gfs {
    /// What every file of a run begins with. The finer files hold the model's own cells, which the others are worked out from.
    fn folder(run: Run) -> String {
        run.stamp(if run.fine { "gfs.%Y%m%d/%H/atmos/gfs.t%Hz.sfluxgrbf" } else { "gfs.%Y%m%d/%H/atmos/gfs.t%Hz.pgrb2.0p25.f" })
    }

    /// Whether the finer files are used for a field. They have no radar, gusts, sea-level pressure or storm energy, and of snow only how
    /// much of what falls is frozen at the hour, which says little of the hours before.
    fn is_fine(hour: u16, field: Field) -> bool {
        match field {
            Field::Temperature | Field::DewPoint | Field::Wind => true,
            Field::Precipitation => hour <= FINE_RAIN_HOURS,
            _ => false,
        }
    }

    fn find_fine(contents: &str, run: Run, lead: Lead, field: Field) -> Result<Found> {
        let (now, hour) = (Time::At(lead), lead.in_hours());
        let since = hour.saturating_sub(1) / TOTAL_HOURS * TOTAL_HOURS;
        let mut earlier = None;
        let pieces = match field {
            _ if !Self::is_fine(hour, field) => return Err(format!("GFS's finer files have no {}", field.name()).into()),
            Field::Temperature => &[("TMP", TWO_M, now, CELSIUS)][..],
            Field::DewPoint => &[("SPFH", TWO_M, now, Part::Humidity), ("PRES", GROUND, now, Part::GroundPressure)],
            Field::Wind => &[("UGRD", TEN_M, now, Part::East), ("VGRD", TEN_M, now, Part::North)],
            // The average rate since it last started again, each second.
            _ => {
                earlier = (since > 0).then_some(Earlier::Rest(Lead::hours(since)));
                &[("PRATE", GROUND, Time::Over { from: Lead::hours(since), to: lead, what: "ave" }, Part::Value(fallen(hour - since)?))]
            }
        };
        Ok(Found { pieces: noaa::pieces(contents, run, pieces)?, earlier })
    }
}

/// What has fallen after some hours at a rate for each second.
fn fallen(hours: u16) -> Result<fn(f32) -> f32> {
    fn after<const HOURS: u16>(rate: f32) -> f32 {
        rate * (HOURS as f32 * 3600.0)
    }
    Ok(match hours {
        1 => after::<1>,
        2 => after::<2>,
        3 => after::<3>,
        4 => after::<4>,
        5 => after::<5>,
        6 => after::<6>,
        _ => return Err(format!("an average over {hours} hours").into()),
    })
}

impl Model for Gfs {
    fn id(&self) -> &'static str {
        "gfs"
    }

    fn name(&self) -> &'static str {
        "GFS"
    }

    fn full_name(&self) -> &'static str {
        "Global Forecast System"
    }

    fn covers(&self) -> &'static str {
        "The whole world"
    }

    fn cell_km(&self) -> f64 {
        self.run_km(Run::new(0).finer())
    }

    /// The finer cells are 13 km from north to south, and about 10 from east to west across the United States. A quarter of a
    /// degree is 28 and 21.
    fn run_km(&self, run: Run) -> f64 {
        if run.fine { 13.0 } else { 25.0 }
    }

    fn fields(&self) -> &'static [Field] {
        use Field::*;
        &[Radar, Precipitation, Snowfall, Temperature, DewPoint, Wind, Gusts, Pressure, Cape, JetStream, Spin, TemperatureAloft, Moisture]
    }

    fn note(&self, field: Field) -> Option<&'static str> {
        match field {
            Field::Radar => Some("Too coarse to show single storms"),
            Field::Snowfall => Some("Assumes 10 inches of snow from each inch of water, and that each 6 hours is all snow or none"),
            _ => None,
        }
    }

    fn runs(&self) -> &'static [u8] {
        &[0, 6, 12, 18]
    }

    fn hours(&self, _: Run) -> Vec<u16> {
        (1..=120).chain((123..=384).step_by(3)).collect()
    }

    fn has(&self, run: Run, lead: Lead, field: Field) -> bool {
        !run.fine || Self::is_fine(lead.in_hours(), field)
    }

    /// The first hours come about 3½ hours after a run starts, and the last about 5¼.
    fn ready_minutes(&self, _: Run) -> i64 {
        325
    }

    /// Each hour's two files come out within a minute or so of each other.
    fn fine_minutes(&self, run: Run) -> Option<i64> {
        Some(self.ready_minutes(run))
    }

    fn hosts(&self) -> &'static [&'static str] {
        &["https://noaa-gfs-bdp-pds.s3.amazonaws.com", "https://storage.googleapis.com/global-forecast-system"]
    }

    fn listing(&self, run: Run) -> String {
        format!("?list-type=2&prefix={}", Self::folder(run))
    }

    fn listed(&self, run: Run, key: &str) -> Option<u16> {
        key.strip_prefix(&Self::folder(run))?.strip_suffix(if run.fine { ".grib2.idx" } else { ".idx" })?.parse().ok()
    }

    fn file(&self, run: Run, lead: Lead, _: Field) -> String {
        format!("{}{:03}{}", Self::folder(run), lead.in_hours(), if run.fine { ".grib2" } else { "" })
    }

    fn contents(&self, run: Run, lead: Lead, field: Field) -> String {
        self.file(run, lead, field) + ".idx"
    }

    fn find(&self, contents: &str, run: Run, lead: Lead, field: Field) -> Result<Found> {
        if run.fine {
            return Self::find_fine(contents, run, lead, field);
        }
        let (now, hour) = (Time::At(lead), lead.in_hours());
        let since = hour.saturating_sub(1) / TOTAL_HOURS * TOTAL_HOURS;
        let mut earlier = None;
        let pieces = match field {
            Field::Radar => &noaa::radar(now)[..],
            Field::Precipitation => &[("APCP", GROUND, Time::Over { from: Lead::hours(0), to: lead, what: "acc" }, AS_IS)],
            // It gives no snowfall, only whether it mostly snowed since its short totals last started again.
            Field::Snowfall => {
                earlier = (since > 0).then_some(Earlier::Rest(Lead::hours(since)));
                &[
                    ("CSNOW", GROUND, Time::Over { from: Lead::hours(since), to: lead, what: "ave" }, Part::Share(|snowed| snowed)),
                    ("APCP", GROUND, Time::Over { from: Lead::hours(since), to: lead, what: "acc" }, Part::Value(|mm| mm * 10.0)),
                ]
            }
            Field::Temperature => &[("TMP", TWO_M, now, CELSIUS)],
            Field::DewPoint => &[("DPT", TWO_M, now, CELSIUS)],
            Field::Wind => &[("UGRD", TEN_M, now, Part::East), ("VGRD", TEN_M, now, Part::North)],
            Field::Gusts => &[("GUST", GROUND, now, AS_IS)],
            // Not PRMSL, which over high, cold ground makes highs of 1050 that aren't there.
            Field::Pressure => &[("MSLET", "mean sea level", now, noaa::HECTOPASCALS)],
            Field::Cape => &[("CAPE", GROUND, now, AS_IS)],
            Field::TemperatureAloft => &[&[noaa::ground(now)][..], &noaa::aloft(field, now)].concat(),
            Field::JetStream | Field::Spin | Field::Moisture => &noaa::aloft(field, now),
            Field::Rate | Field::Helicity | Field::Smoke | Field::SmokeOverhead | Field::Spread(_) | Field::Chance(_) => {
                return Err(format!("GFS has no {}", field.name()).into());
            }
        };
        Ok(Found { pieces: noaa::pieces(contents, run, pieces)?, earlier })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-26 06:00 UTC.
    const RUN: Run = Run::new(1_798_264_800_000);

    /// Lines from the list for 123 hours after it.
    const LIST: &str = "\
1:0:d=2026122606:PRMSL:mean sea level:123 hour fcst:
9:3379174:d=2026122606:REFC:entire atmosphere:123 hour fcst:
14:6541343:d=2026122606:GUST:surface:123 hour fcst:
0:28541343:d=2026122606:O3MR:20 mb:123 hour fcst:
0:50541343:d=2026122606:O3MR:20 mb:123 hour fcst:
0:72541343:d=2026122606:O3MR:20 mb:123 hour fcst:
0:94541343:d=2026122606:O3MR:20 mb:123 hour fcst:
0:116541343:d=2026122606:O3MR:20 mb:123 hour fcst:
151:119564067:d=2026122606:UGRD:10 mb:123 hour fcst:
152:120048551:d=2026122606:VGRD:10 mb:123 hour fcst:
0:142048551:d=2026122606:O3MR:20 mb:123 hour fcst:
0:164048551:d=2026122606:O3MR:20 mb:123 hour fcst:
0:186048551:d=2026122606:O3MR:20 mb:123 hour fcst:
0:208048551:d=2026122606:O3MR:20 mb:123 hour fcst:
0:230048551:d=2026122606:O3MR:20 mb:123 hour fcst:
0:252048551:d=2026122606:O3MR:20 mb:123 hour fcst:
0:274048551:d=2026122606:O3MR:20 mb:123 hour fcst:
0:296048551:d=2026122606:O3MR:20 mb:123 hour fcst:
400:300000000:d=2026122606:TMP:2 mb:123 hour fcst:
401:300400000:d=2026122606:TMP:3 mb:123 hour fcst:
340:320000000:d=2026122606:UGRD:250 mb:123 hour fcst:
341:320600000:d=2026122606:VGRD:250 mb:123 hour fcst:
400:340000000:d=2026122606:HGT:500 mb:123 hour fcst:
401:340800000:d=2026122606:TMP:500 mb:123 hour fcst:
405:342800000:d=2026122606:UGRD:500 mb:123 hour fcst:
407:344600000:d=2026122606:ABSV:500 mb:123 hour fcst:
480:366000000:d=2026122606:TMP:850 mb:123 hour fcst:
484:369000000:d=2026122606:UGRD:850 mb:123 hour fcst:
485:370000000:d=2026122606:VGRD:850 mb:123 hour fcst:
500:390000000:d=2026122606:O3MR:20 mb:123 hour fcst:
560:411000000:d=2026122606:PRES:surface:123 hour fcst:
581:416583431:d=2026122606:TMP:2 m above ground:123 hour fcst:
582:417400000:d=2026122606:SPFH:2 m above ground:123 hour fcst:
583:418628069:d=2026122606:DPT:2 m above ground:123 hour fcst:
588:422556210:d=2026122606:UGRD:10 m above ground:123 hour fcst:
589:423516651:d=2026122606:VGRD:10 m above ground:123 hour fcst:
591:424477491:d=2026122606:CPOFP:surface:123 hour fcst:
596:427747522:d=2026122606:APCP:surface:120-123 hour acc fcst:
597:428052918:d=2026122606:APCP:surface:0-123 hour acc fcst:
598:428300000:d=2026122606:MSLET:mean sea level:123 hour fcst:
601:429803318:d=2026122606:CSNOW:surface:123 hour fcst:
602:429842996:d=2026122606:CICEP:surface:123 hour fcst:
603:429843206:d=2026122606:CFRZR:surface:123 hour fcst:
604:429844105:d=2026122606:CRAIN:surface:123 hour fcst:
605:429951080:d=2026122606:CSNOW:surface:120-123 hour ave fcst:
606:429984508:d=2026122606:CICEP:surface:120-123 hour ave fcst:
624:437450587:d=2026122606:CAPE:surface:123 hour fcst:
627:437900000:d=2026122606:PWAT:entire atmosphere (considered as a single layer):123 hour fcst:
710:438431549:d=2026122606:CAPE:180-0 mb above ground:123 hour fcst:
742:439000000:d=2026122606:REFD:4000 m above ground:123 hour fcst:
743:439280000:d=2026122606:REFD:1000 m above ground:123 hour fcst:
";

    #[test]
    fn every_field_is_found() {
        let places =
            |field| Gfs.find(LIST, RUN, Lead::hours(123), field).unwrap_or_else(|e| panic!("{field:?}: {e}")).pieces.iter().map(|p| p.from).collect::<Vec<_>>();
        for field in Gfs.fields() {
            places(*field);
        }
        assert_eq!(places(Field::Temperature), [416583431], "2 m up, not at 2 mb");
        assert_eq!(places(Field::Precipitation), [428052918], "the whole run's");
        assert_eq!(places(Field::Pressure), [428300000], "the one that holds up over mountains");
        assert_eq!(places(Field::Radar), [439280000, 429844105, 429803318, 429842996, 429843206], "what falls now, not lately");
        assert_eq!((places(Field::JetStream), places(Field::Spin)), (vec![320000000, 320600000], vec![340000000, 344600000]), "each on its own level");
        assert_eq!(places(Field::TemperatureAloft), [411000000, 366000000, 369000000, 370000000], "where it's under the ground comes first");
        assert_eq!(places(Field::Moisture), [437900000]);
        assert!(Gfs.find(LIST, RUN, Lead::hours(120), Field::Radar).is_err(), "another hour");
        let without = LIST.replace("ABSV:500 mb", "ABSV:550 mb");
        assert_eq!(
            Gfs.find(&without, RUN, Lead::hours(123), Field::Spin).unwrap_err().to_string(),
            "no ABSV at 500 mb for At(Lead { minutes: 7380 })",
            "a missing level says so"
        );
        assert!(Gfs.find(LIST, RUN, Lead::hours(123), Field::Helicity).is_err());
    }

    #[test]
    fn snow_is_added_up_six_hours_at_a_time() {
        let snow = Gfs.find(LIST, RUN, Lead::hours(123), Field::Snowfall).unwrap();
        assert_eq!(snow.pieces.iter().map(|p| p.from).collect::<Vec<_>>(), [429951080, 427747522]);
        assert_eq!(snow.earlier, Some(Earlier::Rest(Lead::hours(120))));
        let list = |span: &str| format!("1:0:d=2026122606:APCP:surface:{span} acc fcst:\n2:9:d=2026122606:CSNOW:surface:{span} ave fcst:\n");
        for (hour, span, earlier) in
            [(1, "0-1 hour", None), (6, "0-6 hour", None), (7, "6-7 hour", Some(6)), (24, "18-24 hour", Some(18)), (120, "114-120 hour", Some(114))]
        {
            let snow = Gfs.find(&list(span), RUN, Lead::hours(hour), Field::Snowfall).unwrap_or_else(|e| panic!("{hour}: {e}"));
            assert_eq!(snow.earlier, earlier.map(|hour| Earlier::Rest(Lead::hours(hour))));
        }
        // Every hour it goes back to is one it has.
        assert!(Gfs.hours(RUN).iter().all(|hour| hour.saturating_sub(1) / 6 * 6 == 0 || Gfs.hours(RUN).contains(&((hour - 1) / 6 * 6))));
    }

    /// Lines from the finer files' list for 9 hours after it.
    const FINE_LIST: &str = "\
6:16932066:d=2026122606:PRES:surface:9 hour fcst:
7:20192256:d=2026122606:HGT:surface:9 hour fcst:
23:35350244:d=2026122606:WEASD:surface:9 hour fcst:
24:52738314:d=2026122606:SNOWC:surface:6-9 hour ave fcst:
33:67905459:d=2026122606:TMP:2 m above ground:9 hour fcst:
34:71460286:d=2026122606:SPFH:2 m above ground:9 hour fcst:
35:76538608:d=2026122606:TMAX:2 m above ground:6-9 hour max fcst:
39:88594085:d=2026122606:UGRD:10 m above ground:9 hour fcst:
40:92283180:d=2026122606:VGRD:10 m above ground:9 hour fcst:
41:95649579:d=2026122606:CPOFP:surface:9 hour fcst:
42:97572359:d=2026122606:CPRAT:surface:6-9 hour ave fcst:
43:100307563:d=2026122606:PRATE:surface:6-9 hour ave fcst:
44:103100000:d=2026122606:SSRUN:surface:6-9 hour acc fcst:
";

    #[test]
    fn the_finer_files_have_some_fields_and_rain_for_a_while() {
        let find = |hour, field| Gfs.find(FINE_LIST, RUN.finer(), Lead::hours(hour), field);
        let places = |field| find(9, field).unwrap_or_else(|e| panic!("{field:?}: {e}")).pieces.iter().map(|p| p.from).collect::<Vec<_>>();
        assert_eq!(places(Field::Temperature), [67905459]);
        assert_eq!(places(Field::DewPoint), [71460286, 16932066]);
        assert_eq!(places(Field::Wind), [88594085, 92283180]);
        assert_eq!(places(Field::Precipitation), [100307563], "all of it, not only what falls in showers");
        assert!([Field::Radar, Field::Snowfall, Field::Gusts, Field::Pressure, Field::Cape].iter().all(|field| find(9, *field).is_err()));
        assert!(find(12, Field::Precipitation).is_err() && find(12, Field::Temperature).is_err(), "another hour");
        let fine = |hour, field| Gfs.has(RUN.finer(), Lead::hours(hour), field);
        assert!(fine(48, Field::Precipitation) && !fine(49, Field::Precipitation) && fine(384, Field::Temperature) && !fine(6, Field::Radar));
        let km = |field| Gfs.field_km(field);
        assert_eq!([km(Field::Wind), km(Field::Precipitation), km(Field::Snowfall)], [13.0, 13.0, 25.0]);
    }

    #[test]
    fn rain_is_a_rate_for_as_long_as_it_was_averaged() {
        for (hour, span, hours, earlier) in [(1, "0-1", 1.0, None), (6, "0-6", 6.0, None), (9, "6-9", 3.0, Some(6)), (48, "42-48", 6.0, Some(42))] {
            let list = format!("1:0:d=2026122606:PRATE:surface:{span} hour ave fcst:\n");
            let rain = Gfs.find(&list, RUN.finer(), Lead::hours(hour), Field::Precipitation).unwrap_or_else(|e| panic!("{hour}: {e}"));
            assert_eq!(rain.earlier, earlier.map(|hour| Earlier::Rest(Lead::hours(hour))));
            let Part::Value(fell) = rain.pieces[0].part else { panic!("it's a value") };
            assert!((fell(0.001) - 3.6 * hours).abs() < 1e-4, "a thousandth of a millimetre a second");
        }
        assert!(fallen(0).is_err() && fallen(7).is_err());
    }

    #[test]
    fn addresses_match_the_bucket() {
        assert_eq!(Gfs.file(RUN.finer(), Lead::hours(6), Field::Wind), "gfs.20261226/06/atmos/gfs.t06z.sfluxgrbf006.grib2");
        assert_eq!(Gfs.listed(RUN.finer(), "gfs.20261226/06/atmos/gfs.t06z.sfluxgrbf384.grib2.idx"), Some(384));
        assert_eq!(Gfs.listed(RUN.finer(), "gfs.20261226/06/atmos/gfs.t06z.sfluxgrbf384.grib2"), None, "its list isn't out yet");
        assert_eq!(Gfs.listed(RUN.finer(), "gfs.20261226/06/atmos/gfs.t06z.pgrb2.0p25.f384.idx"), None);
        assert_eq!(Gfs.file(RUN, Lead::hours(6), Field::Radar), "gfs.20261226/06/atmos/gfs.t06z.pgrb2.0p25.f006");
        assert_eq!(Gfs.listed(RUN, "gfs.20261226/06/atmos/gfs.t06z.pgrb2.0p25.f384.idx"), Some(384));
        assert_eq!(Gfs.listed(RUN, "gfs.20261226/06/atmos/gfs.t06z.pgrb2.0p25.f384"), None, "its list isn't out yet");
        assert_eq!(Gfs.listed(RUN, "gfs.20261226/12/atmos/gfs.t12z.pgrb2.0p25.f384.idx"), None);
        assert_eq!((Gfs.hours(RUN).len(), Gfs.hours(RUN).last()), (208, Some(&384)));
    }
}
