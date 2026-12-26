//! RRFS, NOAA's Rapid Refresh Forecast System: the lower 48 states in 3 km cells, up to 3½ days out. It took over from NAM in
//! November 2026.

use super::field::Field;
use super::{Found, Model, Run, noaa};
use crate::net::Result;

pub struct Rrfs;

/// The last of a run's files come about 110 minutes after it starts, or 220 for a long run.
const READY_MINUTES: [i64; 2] = [115, 230];

impl Rrfs {
    /// The runs that go on to 84 hours. The rest stop at 18.
    fn is_long(run: Run) -> bool {
        run.hour().is_multiple_of(6)
    }

    fn folder(run: Run) -> String {
        run.stamp("rrfs.%Y%m%d/%H/rrfs.t%Hz.2dfld.3km.f")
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

    /// The runs between these leave most fields out.
    fn runs(&self) -> &'static [u8] {
        &[0, 3, 6, 9, 12, 15, 18, 21]
    }

    fn hours(&self, run: Run) -> Vec<u16> {
        (1..=if Self::is_long(run) { 84 } else { 18 }).collect()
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

    /// Alaska's files are in the same folder.
    fn listed(&self, run: Run, key: &str) -> Option<u16> {
        key.strip_prefix(&Self::folder(run))?.strip_suffix(".conus.grib2.idx")?.parse().ok()
    }

    fn file(&self, run: Run, hour: u16, _: Field) -> String {
        format!("{}{hour:03}.conus.grib2", Self::folder(run))
    }

    fn contents(&self, run: Run, hour: u16, field: Field) -> String {
        self.file(run, hour, field) + ".idx"
    }

    fn find(&self, contents: &str, run: Run, hour: u16, field: Field) -> Result<Found> {
        noaa::storm_field(contents, run, hour, field, "entire atmosphere (considered as a single layer)", "MSLET")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forecast::HOUR_MS;

    /// 2026-12-26 12:00 UTC.
    const RUN: Run = Run { ms: 1_798_286_400_000 };

    /// Lines from the list for 18 hours after it.
    const LIST: &str = "\
1:0:d=2026122612:REFC:entire atmosphere (considered as a single layer):18 hour fcst:
2:900000:d=2026122612:RETOP:cloud top:18 hour fcst:
10:9504744:d=2026122612:GUST:surface:18 hour fcst:
14:12049334:d=2026122612:MSLET:mean sea level:18 hour fcst:
20:17378388:d=2026122612:MXUPHL:5000-2000 m above ground:17-18 hour max fcst:
21:17453952:d=2026122612:MNUPHL:5000-2000 m above ground:17-18 hour min fcst:
36:31936184:d=2026122612:ASNOW:surface:0-18 hour acc fcst:
0:53936184:d=2026122612:HGT:500 mb:18 hour fcst:
0:75936184:d=2026122612:HGT:500 mb:18 hour fcst:
74:77404881:d=2026122612:TMP:2 m above ground:18 hour fcst:
76:80536264:d=2026122612:DPT:2 m above ground:18 hour fcst:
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
";

    #[test]
    fn every_field_is_found() {
        for field in Rrfs.fields() {
            let found = Rrfs.find(LIST, RUN, 18, *field).unwrap_or_else(|e| panic!("{field:?}: {e}"));
            assert_eq!(found.earlier, None);
        }
        assert_eq!(Rrfs.find(LIST, RUN, 18, Field::Precipitation).unwrap().pieces[0].from, 101965799, "the total, not the past hour's");
        assert!(Rrfs.find(LIST, RUN, 17, Field::Radar).is_err());
    }

    #[test]
    fn addresses_match_the_bucket() {
        assert_eq!(Rrfs.file(RUN, 6, Field::Radar), "rrfs.20261226/12/rrfs.t12z.2dfld.3km.f006.conus.grib2");
        let key = |region| format!("rrfs.20261226/12/rrfs.t12z.2dfld.3km.f084.{region}.grib2.idx");
        assert_eq!(Rrfs.listed(RUN, &key("conus")), Some(84));
        assert_eq!(Rrfs.listed(RUN, &key("ak")), None, "Alaska's");
        assert_eq!(Rrfs.listed(RUN, "rrfs.20261226/12/rrfs.t12z.2dfld.3km.subh.f006.conus.grib2.idx"), None);
        assert_eq!((Rrfs.hours(RUN).len(), Rrfs.hours(Run { ms: RUN.ms + 3 * HOUR_MS }).len()), (84, 18));
    }
}
