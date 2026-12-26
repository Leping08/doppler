//! GFS, NOAA's Global Forecast System: the whole world in quarter-degree cells, 16 days out, four times a day.

use super::field::Field;
use super::noaa::{self, AS_IS, CELSIUS, GROUND, TEN_M, TWO_M, Time};
use super::{Earlier, Found, Model, Part, Run};
use crate::net::Result;

pub struct Gfs;

/// How often its short totals start again.
const TOTAL_HOURS: u16 = 6;

impl Gfs {
    fn folder(run: Run) -> String {
        run.stamp("gfs.%Y%m%d/%H/atmos/gfs.t%Hz.pgrb2.0p25.f")
    }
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

    /// A quarter of a degree: 28 km from north to south, and about 21 from east to west across the United States.
    fn cell_km(&self) -> f64 {
        25.0
    }

    fn fields(&self) -> &'static [Field] {
        use Field::*;
        &[Radar, Precipitation, Snowfall, Temperature, DewPoint, Wind, Gusts, Pressure, Cape]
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

    /// The first hours come about 3½ hours after a run starts, and the last about 5¼.
    fn ready_minutes(&self, _: Run) -> i64 {
        325
    }

    fn hosts(&self) -> &'static [&'static str] {
        &["https://noaa-gfs-bdp-pds.s3.amazonaws.com", "https://storage.googleapis.com/global-forecast-system"]
    }

    fn listing(&self, run: Run) -> String {
        format!("?list-type=2&prefix={}", Self::folder(run))
    }

    fn listed(&self, run: Run, key: &str) -> Option<u16> {
        key.strip_prefix(&Self::folder(run))?.strip_suffix(".idx")?.parse().ok()
    }

    fn file(&self, run: Run, hour: u16, _: Field) -> String {
        format!("{}{hour:03}", Self::folder(run))
    }

    fn contents(&self, run: Run, hour: u16, field: Field) -> String {
        self.file(run, hour, field) + ".idx"
    }

    fn find(&self, contents: &str, run: Run, hour: u16, field: Field) -> Result<Found> {
        let now = Time::At(hour);
        let since = hour.saturating_sub(1) / TOTAL_HOURS * TOTAL_HOURS;
        let mut earlier = None;
        let pieces = match field {
            Field::Radar => &[&[("REFC", "entire atmosphere", now, AS_IS)][..], &noaa::falling(now)].concat(),
            Field::Precipitation => &[("APCP", GROUND, Time::Over { from: 0, to: hour, what: "acc" }, AS_IS)][..],
            // It gives no snowfall, only whether it mostly snowed since its short totals last started again.
            Field::Snowfall => {
                earlier = (since > 0).then_some(Earlier::Rest(since));
                &[
                    ("CSNOW", GROUND, Time::Over { from: since, to: hour, what: "ave" }, Part::Share(|snowed| snowed)),
                    ("APCP", GROUND, Time::Over { from: since, to: hour, what: "acc" }, Part::Value(|mm| mm * 10.0)),
                ]
            }
            Field::Temperature => &[("TMP", TWO_M, now, CELSIUS)],
            Field::DewPoint => &[("DPT", TWO_M, now, CELSIUS)],
            Field::Wind => &[("UGRD", TEN_M, now, Part::East), ("VGRD", TEN_M, now, Part::North)],
            Field::Gusts => &[("GUST", GROUND, now, AS_IS)],
            Field::Pressure => &[("PRMSL", "mean sea level", now, noaa::HECTOPASCALS)],
            Field::Cape => &[("CAPE", GROUND, now, AS_IS)],
            Field::Rate | Field::Helicity => return Err(format!("GFS has no {}", field.name()).into()),
        };
        Ok(Found { pieces: noaa::pieces(contents, run, pieces)?, earlier })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-26 06:00 UTC.
    const RUN: Run = Run { ms: 1_798_264_800_000 };

    /// Lines from the list for 123 hours after it.
    const LIST: &str = "\
1:0:d=2026122606:PRMSL:mean sea level:123 hour fcst:
9:3379174:d=2026122606:REFC:entire atmosphere:123 hour fcst:
14:6541343:d=2026122606:GUST:surface:123 hour fcst:
0:28541343:d=2026122606:HGT:500 mb:123 hour fcst:
0:50541343:d=2026122606:HGT:500 mb:123 hour fcst:
0:72541343:d=2026122606:HGT:500 mb:123 hour fcst:
0:94541343:d=2026122606:HGT:500 mb:123 hour fcst:
0:116541343:d=2026122606:HGT:500 mb:123 hour fcst:
151:119564067:d=2026122606:UGRD:10 mb:123 hour fcst:
152:120048551:d=2026122606:VGRD:10 mb:123 hour fcst:
0:142048551:d=2026122606:HGT:500 mb:123 hour fcst:
0:164048551:d=2026122606:HGT:500 mb:123 hour fcst:
0:186048551:d=2026122606:HGT:500 mb:123 hour fcst:
0:208048551:d=2026122606:HGT:500 mb:123 hour fcst:
0:230048551:d=2026122606:HGT:500 mb:123 hour fcst:
0:252048551:d=2026122606:HGT:500 mb:123 hour fcst:
0:274048551:d=2026122606:HGT:500 mb:123 hour fcst:
0:296048551:d=2026122606:HGT:500 mb:123 hour fcst:
400:300000000:d=2026122606:TMP:2 mb:123 hour fcst:
401:300400000:d=2026122606:TMP:3 mb:123 hour fcst:
0:322400000:d=2026122606:HGT:500 mb:123 hour fcst:
0:344400000:d=2026122606:HGT:500 mb:123 hour fcst:
0:366400000:d=2026122606:HGT:500 mb:123 hour fcst:
0:388400000:d=2026122606:HGT:500 mb:123 hour fcst:
0:410400000:d=2026122606:HGT:500 mb:123 hour fcst:
581:416583431:d=2026122606:TMP:2 m above ground:123 hour fcst:
582:417400000:d=2026122606:SPFH:2 m above ground:123 hour fcst:
583:418628069:d=2026122606:DPT:2 m above ground:123 hour fcst:
588:422556210:d=2026122606:UGRD:10 m above ground:123 hour fcst:
589:423516651:d=2026122606:VGRD:10 m above ground:123 hour fcst:
591:424477491:d=2026122606:CPOFP:surface:123 hour fcst:
596:427747522:d=2026122606:APCP:surface:120-123 hour acc fcst:
597:428052918:d=2026122606:APCP:surface:0-123 hour acc fcst:
601:429803318:d=2026122606:CSNOW:surface:123 hour fcst:
602:429842996:d=2026122606:CICEP:surface:123 hour fcst:
603:429843206:d=2026122606:CFRZR:surface:123 hour fcst:
604:429844105:d=2026122606:CRAIN:surface:123 hour fcst:
605:429951080:d=2026122606:CSNOW:surface:120-123 hour ave fcst:
606:429984508:d=2026122606:CICEP:surface:120-123 hour ave fcst:
624:437450587:d=2026122606:CAPE:surface:123 hour fcst:
710:438431549:d=2026122606:CAPE:180-0 mb above ground:123 hour fcst:
";

    #[test]
    fn every_field_is_found() {
        let places = |field| Gfs.find(LIST, RUN, 123, field).unwrap_or_else(|e| panic!("{field:?}: {e}")).pieces.iter().map(|p| p.from).collect::<Vec<_>>();
        for field in Gfs.fields() {
            places(*field);
        }
        assert_eq!(places(Field::Temperature), [416583431], "2 m up, not at 2 mb");
        assert_eq!(places(Field::Precipitation), [428052918], "the whole run's");
        assert_eq!(places(Field::Radar), [3379174, 429844105, 429803318, 429842996, 429843206], "what falls now, not lately");
        assert!(Gfs.find(LIST, RUN, 120, Field::Radar).is_err(), "another hour");
        assert!(Gfs.find(LIST, RUN, 123, Field::Helicity).is_err());
    }

    #[test]
    fn snow_is_added_up_six_hours_at_a_time() {
        let snow = Gfs.find(LIST, RUN, 123, Field::Snowfall).unwrap();
        assert_eq!(snow.pieces.iter().map(|p| p.from).collect::<Vec<_>>(), [429951080, 427747522]);
        assert_eq!(snow.earlier, Some(Earlier::Rest(120)));
        let list = |span: &str| format!("1:0:d=2026122606:APCP:surface:{span} acc fcst:\n2:9:d=2026122606:CSNOW:surface:{span} ave fcst:\n");
        for (hour, span, earlier) in [(1, "0-1 hour", None), (6, "0-6 hour", None), (7, "6-7 hour", Some(6)), (24, "18-24 hour", Some(18)), (120, "114-120 hour", Some(114))] {
            let snow = Gfs.find(&list(span), RUN, hour, Field::Snowfall).unwrap_or_else(|e| panic!("{hour}: {e}"));
            assert_eq!(snow.earlier, earlier.map(Earlier::Rest));
        }
        // Every hour it goes back to is one it has.
        assert!(Gfs.hours(RUN).iter().all(|hour| hour.saturating_sub(1) / 6 * 6 == 0 || Gfs.hours(RUN).contains(&((hour - 1) / 6 * 6))));
    }

    #[test]
    fn addresses_match_the_bucket() {
        assert_eq!(Gfs.file(RUN, 6, Field::Radar), "gfs.20261226/06/atmos/gfs.t06z.pgrb2.0p25.f006");
        assert_eq!(Gfs.listed(RUN, "gfs.20261226/06/atmos/gfs.t06z.pgrb2.0p25.f384.idx"), Some(384));
        assert_eq!(Gfs.listed(RUN, "gfs.20261226/06/atmos/gfs.t06z.pgrb2.0p25.f384"), None, "its list isn't out yet");
        assert_eq!(Gfs.listed(RUN, "gfs.20261226/12/atmos/gfs.t12z.pgrb2.0p25.f384.idx"), None);
        assert_eq!((Gfs.hours(RUN).len(), Gfs.hours(RUN).last()), (208, Some(&384)));
    }
}
