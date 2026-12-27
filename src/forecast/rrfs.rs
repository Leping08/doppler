//! RRFS, NOAA's Rapid Refresh Forecast System: the lower 48 states in 3 km cells, up to 3½ days out, and every 15 minutes for the
//! first 18 hours. It took over from NAM in November 2026. What's on levels above the ground is in larger files of its own.

use super::field::{Field, Group};
use super::{Found, Lead, Model, Piece, Run, noaa};
use crate::net::Result;

pub struct Rrfs;

/// What the names of its two kinds of files have in common: those on the hour, and those with the quarters before one.
const HOURLY: &str = "f";
const QUARTERS: &str = "subh.f";

/// The last of a run's files come about 110 minutes after it starts, or 220 for a long run.
const READY_MINUTES: [i64; 2] = [115, 230];

/// It has dust in the air too. Smoke is what its lists call dry organic matter, of which it has no other kind.
const NAMES: noaa::Names = noaa::Names {
    pressure: "MSLET",
    smoke: "aerosol=Particulate organic matter dry:aerosol_size <2.5e-06",
};

impl Rrfs {
    /// The runs that go on to 84 hours. The rest stop at 18.
    fn is_long(run: Run) -> bool {
        run.hour().is_multiple_of(6)
    }

    fn folder(run: Run) -> String {
        run.stamp("rrfs.%Y%m%d/%H/rrfs.t%Hz.2dfld.3km.")
    }

    /// What the names of its files with levels begin with. An hour's comes out within a minute of its other one.
    fn levels(run: Run) -> String {
        run.stamp("rrfs.%Y%m%d/%H/rrfs.t%Hz.prslev.3km.")
    }

    /// The hour a listed file is for, if its list of contents is out. Alaska's files are in the same folder.
    fn hour(run: Run, kind: &str, key: &str) -> Option<u16> {
        key.strip_prefix(&Self::folder(run))?.strip_prefix(kind)?.strip_suffix(".conus.grib2.idx")?.parse().ok()
    }
}

impl Model for Rrfs {
    fn id(&self) -> &'static str {
        "rrfs"
    }

    fn name(&self) -> &'static str {
        "RRFS"
    }

    fn full_name(&self) -> &'static str {
        "Rapid Refresh Forecast System"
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

    /// The runs between these leave most fields out.
    fn runs(&self) -> &'static [u8] {
        &[0, 3, 6, 9, 12, 15, 18, 21]
    }

    fn hours(&self, run: Run) -> Vec<u16> {
        (1..=if Self::is_long(run) { 84 } else { 18 }).collect()
    }

    fn quarters(&self) -> u16 {
        noaa::QUARTER_HOURS
    }

    /// Between hours it has no storm energy, smoke or anything higher up, and rotation only for the moment itself.
    fn has(&self, _: Run, lead: Lead, field: Field) -> bool {
        lead.is_whole() || !(matches!(field, Field::Cape | Field::Helicity) || matches!(field.group(), Group::Smoke | Group::UpperAir))
    }

    fn ready_minutes(&self, run: Run) -> i64 {
        READY_MINUTES[Self::is_long(run) as usize]
    }

    fn hosts(&self) -> &'static [&'static str] {
        &["https://noaa-rrfs-ops-pds.s3.amazonaws.com"]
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

    fn file(&self, run: Run, lead: Lead, field: Field) -> String {
        let folder = if field.level_mb().is_some() { Self::levels(run) } else { Self::folder(run) };
        let kind = if lead.is_whole() { HOURLY } else { QUARTERS };
        format!("{folder}{kind}{:03}.conus.grib2", lead.up_to_hours())
    }

    fn contents(&self, run: Run, lead: Lead, field: Field) -> String {
        self.file(run, lead, field) + ".idx"
    }

    fn find(&self, contents: &str, run: Run, lead: Lead, field: Field) -> Result<Found> {
        noaa::storm_field(contents, run, lead, field, &NAMES)
    }

    /// The files with levels don't have the pressure at the ground.
    fn beside(&self, run: Run, lead: Lead, field: Field) -> Option<[String; 2]> {
        (field == Field::TemperatureAloft).then(|| [self.file(run, lead, Field::Pressure), self.contents(run, lead, Field::Pressure)])
    }

    fn find_beside(&self, contents: &str, run: Run, lead: Lead, _: Field) -> Result<Vec<Piece>> {
        noaa::pieces(contents, run, &[noaa::ground(noaa::Time::At(lead))])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forecast::HOUR_MS;

    /// 2026-12-26 12:00 UTC.
    const RUN: Run = Run::new(1_798_286_400_000);

    /// Lines from the list for 18 hours after it.
    const LIST: &str = "\
1:0:d=2026122612:REFC:entire atmosphere (considered as a single layer):18 hour fcst:
2:900000:d=2026122612:RETOP:cloud top:18 hour fcst:
10:9504744:d=2026122612:GUST:surface:18 hour fcst:
16:11900000:d=2026122612:REFD:1000 m above ground:18 hour fcst:
17:12000000:d=2026122612:REFD:4000 m above ground:18 hour fcst:
14:12049334:d=2026122612:MSLET:mean sea level:18 hour fcst:
20:17378388:d=2026122612:MXUPHL:5000-2000 m above ground:17-18 hour max fcst:
21:17453952:d=2026122612:MNUPHL:5000-2000 m above ground:17-18 hour min fcst:
36:31936184:d=2026122612:ASNOW:surface:0-18 hour acc fcst:
0:53936184:d=2026122612:HGT:500 mb:18 hour fcst:
0:75936184:d=2026122612:HGT:500 mb:18 hour fcst:
70:76000000:d=2026122612:PRES:surface:18 hour fcst:
74:77404881:d=2026122612:TMP:2 m above ground:18 hour fcst:
76:80536264:d=2026122612:DPT:2 m above ground:18 hour fcst:
83:90050031:d=2026122612:MASSDEN:8 m above ground:18 hour fcst:aerosol=Particulate organic matter dry:aerosol_size <2.5e-06:
84:90550513:d=2026122612:MASSDEN:8 m above ground:18 hour fcst:aerosol=Dust dry:aerosol_size <2.5e-06:
85:90822277:d=2026122612:MASSDEN:8 m above ground:17-18 hour ave fcst:aerosol=Total aerosol:aerosol_size <2.5e-06
88:93326407:d=2026122612:UGRD:10 m above ground:18 hour fcst:
89:95245315:d=2026122612:VGRD:10 m above ground:18 hour fcst:
97:101861126:d=2026122612:APCP:surface:17-18 hour acc fcst:
98:101965799:d=2026122612:APCP:surface:0-18 hour acc fcst:
114:105598519:d=2026122612:CSNOW:surface:18 hour fcst:
115:105617542:d=2026122612:CICEP:surface:18 hour fcst:
116:105617761:d=2026122612:CFRZR:surface:18 hour fcst:
117:105618506:d=2026122612:CRAIN:surface:18 hour fcst:
0:127618506:d=2026122612:HGT:500 mb:18 hour fcst:
140:128888400:d=2026122612:CAPE:surface:18 hour fcst:
142:130000000:d=2026122612:PWAT:entire atmosphere (considered as a single layer):18 hour fcst:
144:130920206:d=2026122612:COLMD:entire atmosphere (considered as a single layer):18 hour fcst:aerosol=Particulate organic matter dry:aerosol_size <2.5e-06:
145:131416846:d=2026122612:COLMD:entire atmosphere (considered as a single layer):18 hour fcst:aerosol=Dust dry:aerosol_size <2.5e-06:
";

    /// Lines from the list of its file with levels, which has some water too, but only near the ground.
    const LEVELS: &str = "\
203:119607599:d=2026122612:UGRD:250 mb:18 hour fcst:
204:120464511:d=2026122612:VGRD:250 mb:18 hour fcst:
205:121324966:d=2026122612:ABSV:250 mb:18 hour fcst:
338:140000000:d=2026122612:HGT:500 mb:18 hour fcst:
344:150000000:d=2026122612:UGRD:500 mb:18 hour fcst:
346:153000000:d=2026122612:ABSV:500 mb:18 hour fcst:
347:155000000:d=2026122612:O3MR:500 mb:18 hour fcst:
536:170000000:d=2026122612:TMP:850 mb:18 hour fcst:
542:180000000:d=2026122612:UGRD:850 mb:18 hour fcst:
543:182000000:d=2026122612:VGRD:850 mb:18 hour fcst:
644:190000000:d=2026122612:PWAT:30-0 mb above ground:18 hour fcst:
";

    #[test]
    fn levels_come_from_files_of_their_own_and_the_ground_from_the_others() {
        let places = |field| Rrfs.find(LEVELS, RUN, Lead::hours(18), field).unwrap().pieces.iter().map(|p| p.from).collect::<Vec<_>>();
        assert_eq!((places(Field::JetStream), places(Field::Spin)), (vec![119607599, 120464511], vec![140000000, 153000000]));
        assert_eq!(places(Field::TemperatureAloft), [170000000, 180000000, 182000000]);
        assert!(Rrfs.find(LEVELS, RUN, Lead::hours(18), Field::Moisture).is_err(), "not only the water near the ground");
        let (levels, others) = ("rrfs.20261226/12/rrfs.t12z.prslev.3km.f006.conus.grib2", "rrfs.20261226/12/rrfs.t12z.2dfld.3km.f006.conus.grib2");
        assert_eq!((Rrfs.file(RUN, Lead::hours(6), Field::Spin), Rrfs.file(RUN, Lead::hours(6), Field::Moisture)), (levels.to_owned(), others.to_owned()));
        assert_eq!(Rrfs.beside(RUN, Lead::hours(6), Field::TemperatureAloft), Some([others.to_owned(), format!("{others}.idx")]));
        assert_eq!(Rrfs.beside(RUN, Lead::hours(6), Field::Spin), None);
        assert_eq!(Rrfs.find_beside(LIST, RUN, Lead::hours(18), Field::TemperatureAloft).unwrap()[0].from, 76000000);
        assert!(Rrfs.find_beside(LEVELS, RUN, Lead::hours(18), Field::TemperatureAloft).is_err());
    }

    #[test]
    fn every_field_is_found() {
        for field in Rrfs.fields().iter().filter(|field| field.level_mb().is_none()) {
            let found = Rrfs.find(LIST, RUN, Lead::hours(18), *field).unwrap_or_else(|e| panic!("{field:?}: {e}"));
            assert_eq!(found.earlier, None);
        }
        assert_eq!(Rrfs.find(LIST, RUN, Lead::hours(18), Field::Radar).unwrap().pieces[0].from, 11900000, "near the ground, not the strongest at any height");
        assert_eq!(Rrfs.find(LIST, RUN, Lead::hours(18), Field::Precipitation).unwrap().pieces[0].from, 101965799, "the total, not the past hour's");
        assert!(Rrfs.find(LIST, RUN, Lead::hours(17), Field::Radar).is_err());
        let smoke = [Field::Smoke, Field::SmokeOverhead].map(|field| Rrfs.find(LIST, RUN, Lead::hours(18), field).unwrap().pieces[0].from);
        assert_eq!(smoke, [90050031, 130920206], "not the dust");
        assert!(Rrfs.find(&LIST.replace("Particulate organic matter dry", "Dust dry"), RUN, Lead::hours(18), Field::Smoke).is_err());
    }

    #[test]
    fn quarters_have_totals_from_the_start_of_the_run() {
        let list = "1:0:d=2026122612:ASNOW:surface:0-315 min acc fcst:\n2:9:d=2026122612:APCP:surface:0-315 min acc fcst:\n3:19:d=2026122612:UPHL:5000-2000 m above ground:315 min fcst:\n";
        let find = |field| Rrfs.find(list, RUN, Lead::minutes(315), field);
        for field in [Field::Precipitation, Field::Snowfall] {
            assert!(Rrfs.has(RUN, Lead::minutes(315), field) && find(field).unwrap().earlier.is_none());
        }
        for field in [Field::Cape, Field::Helicity, Field::Smoke, Field::SmokeOverhead, Field::JetStream, Field::Spin, Field::TemperatureAloft, Field::Moisture] {
            assert!(!Rrfs.has(RUN, Lead::minutes(315), field) && Rrfs.has(RUN, Lead::hours(5), field) && find(field).is_err());
        }
    }

    #[test]
    fn addresses_match_the_bucket() {
        assert_eq!(Rrfs.file(RUN, Lead::hours(6), Field::Radar), "rrfs.20261226/12/rrfs.t12z.2dfld.3km.f006.conus.grib2");
        let key = |region| format!("rrfs.20261226/12/rrfs.t12z.2dfld.3km.f084.{region}.grib2.idx");
        assert_eq!(Rrfs.listed(RUN, &key("conus")), Some(84));
        assert_eq!(Rrfs.listed(RUN, &key("ak")), None, "Alaska's");
        let quarters = Rrfs.contents(RUN, Lead::minutes(345), Field::Radar);
        assert_eq!(quarters, "rrfs.20261226/12/rrfs.t12z.2dfld.3km.subh.f006.conus.grib2.idx");
        assert_eq!((Rrfs.listed(RUN, &quarters), Rrfs.listed_quarters(RUN, &quarters)), (None, Some(6)));
        assert_eq!(Rrfs.listed_quarters(RUN, &key("conus")), None);
        assert_eq!((Rrfs.hours(RUN).len(), Rrfs.hours(Run::new(RUN.ms + 3 * HOUR_MS)).len()), (84, 18));
    }
}
