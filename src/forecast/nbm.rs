//! The National Blend of Models: many models from NOAA and other countries, weighted by how well each has done lately. The
//! lower 48 states in 2.5 km cells, 11 days out.

use super::field::Field;
use super::noaa::{self, AS_IS, CELSIUS, GROUND, TEN_M, TWO_M, Time};
use super::{Earlier, Found, Lead, Model, Part, Run};
use crate::net::Result;

pub struct Nbm;

/// How long each part of a total is for. There are hourly amounts too, but they're blended on their own and add up to far more.
const TOTAL_HOURS: u16 = 6;

impl Nbm {
    fn folder(run: Run) -> String {
        run.stamp("blend.%Y%m%d/%H/core/blend.t%Hz.core.f")
    }
}

impl Model for Nbm {
    fn id(&self) -> &'static str {
        "nbm"
    }

    fn name(&self) -> &'static str {
        "NBM"
    }

    fn full_name(&self) -> &'static str {
        "National Blend of Models"
    }

    fn covers(&self) -> &'static str {
        "Lower 48 states"
    }

    fn cell_km(&self) -> f64 {
        2.5
    }

    fn fields(&self) -> &'static [Field] {
        use Field::*;
        &[Precipitation, Snowfall, Temperature, DewPoint, Wind, Gusts, Cape, Moisture]
    }

    fn note(&self, field: Field) -> Option<&'static str> {
        field.is_total().then_some("Blends many models, which smooths out the highest amounts")
    }

    /// It runs every hour, but only these have totals that start with the run and go on to its end.
    fn runs(&self) -> &'static [u8] {
        &[0, 6, 12, 18]
    }

    fn hours(&self, _: Run) -> Vec<u16> {
        (1..=48).chain((51..=192).step_by(3)).chain((198..=264).step_by(6)).collect()
    }

    fn has(&self, _: Run, lead: Lead, field: Field) -> bool {
        let hour = lead.in_hours();
        match field {
            Field::Precipitation | Field::Snowfall => hour.is_multiple_of(TOTAL_HOURS),
            Field::Cape => hour <= 36 || hour.is_multiple_of(3),
            _ => true,
        }
    }

    /// All of it comes 55 to 70 minutes after a run starts.
    fn ready_minutes(&self, _: Run) -> i64 {
        75
    }

    fn hosts(&self) -> &'static [&'static str] {
        &["https://noaa-nbm-grib2-pds.s3.amazonaws.com", "https://storage.googleapis.com/national-blend-of-models"]
    }

    fn listing(&self, run: Run) -> String {
        format!("?list-type=2&prefix={}", Self::folder(run))
    }

    /// Alaska's and the islands' files are in the same folder.
    fn listed(&self, run: Run, key: &str) -> Option<u16> {
        key.strip_prefix(&Self::folder(run))?.strip_suffix(".co.grib2.idx")?.parse().ok()
    }

    fn file(&self, run: Run, lead: Lead, _: Field) -> String {
        format!("{}{:03}.co.grib2", Self::folder(run), lead.in_hours())
    }

    fn contents(&self, run: Run, lead: Lead, field: Field) -> String {
        self.file(run, lead, field) + ".idx"
    }

    fn find(&self, contents: &str, run: Run, lead: Lead, field: Field) -> Result<Found> {
        if !self.has(run, lead, field) {
            return Err(format!("the Blend has no {} {lead} after its start", field.name()).into());
        }
        let (now, hour) = (Time::At(lead), lead.in_hours());
        let since = hour.saturating_sub(TOTAL_HOURS);
        let lately = Time::Over { from: Lead::hours(since), to: lead, what: "acc" };
        let pieces = match field {
            Field::Precipitation => &[("APCP", GROUND, lately, AS_IS)][..],
            Field::Snowfall => &[("ASNOW", GROUND, lately, noaa::MILLIMETRES)],
            Field::Temperature => &[("TMP", TWO_M, now, CELSIUS)],
            Field::DewPoint => &[("DPT", TWO_M, now, CELSIUS)],
            Field::Wind => &[("WIND", TEN_M, now, AS_IS), ("WDIR", TEN_M, now, Part::Bearing)],
            Field::Gusts => &[("GUST", TEN_M, now, AS_IS)],
            Field::Cape => &[("CAPE", GROUND, now, AS_IS)],
            Field::Moisture => &noaa::aloft(field, now),
            _ => return Err(format!("the Blend has no {}", field.name()).into()),
        };
        let earlier = (field.is_total() && since > 0).then_some(Earlier::Rest(Lead::hours(since)));
        Ok(Found { pieces: noaa::pieces(contents, run, pieces)?, earlier })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-26 12:00 UTC.
    const RUN: Run = Run::new(1_798_286_400_000);

    /// Lines from the list for 36 hours after it, where chances and spreads go by the same names.
    const LIST: &str = "\
13:12406553:d=2026122612:CAPE:surface:36 hour fcst:
14:15000000:d=2026122612:CAPE:surface:36 hour fcst:ens std dev
35:35274781:d=2026122612:DPT:2 m above ground:36 hour fcst:
36:37200000:d=2026122612:DPT:2 m above ground:36 hour fcst:ens std dev
0:59200000:d=2026122612:HGT:500 mb:36 hour fcst:
79:72000000:d=2026122612:PWAT:entire atmosphere (considered as a single layer):36 hour fcst:
80:73000000:d=2026122612:PWAT:entire atmosphere (considered as a single layer):36 hour fcst:50% level
81:73900000:d=2026122612:APCP:surface:35-36 hour acc fcst:prob >0.254:prob fcst 255/255
99:88232147:d=2026122612:APCP:surface:35-36 hour acc fcst:
100:89297508:d=2026122612:APCP:surface:30-36 hour acc fcst:
0:111297508:d=2026122612:HGT:500 mb:36 hour fcst:
120:115989202:d=2026122612:ASNOW:surface:35-36 hour acc@(fcst,dt=1 hour),missing=0:1% level
135:123347173:d=2026122612:ASNOW:surface:35-36 hour acc fcst:
144:127728894:d=2026122612:ASNOW:surface:30-36 hour acc@(fcst,dt=6 hour),missing=0:1% level
150:135000000:d=2026122612:ASNOW:surface:30-36 hour acc fcst:prob >0.0254:prob fcst 255/255
159:135528135:d=2026122612:ASNOW:surface:30-36 hour acc fcst:
191:144461563:d=2026122612:TMP:surface:36 hour fcst:
192:144879526:d=2026122612:TMP:2 m above ground:36 hour fcst:ens std dev
193:146879526:d=2026122612:TMP:2 m above ground:36 hour fcst:
205:163316456:d=2026122612:WDIR:30 m above ground:36 hour fcst:
207:166028078:d=2026122612:WDIR:10 m above ground:36 hour fcst:
208:167383889:d=2026122612:GUST:10 m above ground:36 hour fcst:
209:169300000:d=2026122612:GUST:10 m above ground:36 hour fcst:ens std dev
212:175519313:d=2026122612:WIND:10 m above ground:36 hour fcst:
213:177600000:d=2026122612:WIND:10 m above ground:36 hour fcst:ens std dev
";

    #[test]
    fn every_field_is_found_among_the_chances_and_spreads() {
        let known = [
            (Field::Precipitation, vec![89297508], Some(30)),
            (Field::Snowfall, vec![135528135], Some(30)),
            (Field::Temperature, vec![146879526], None),
            (Field::DewPoint, vec![35274781], None),
            (Field::Wind, vec![175519313, 166028078], None),
            (Field::Gusts, vec![167383889], None),
            (Field::Cape, vec![12406553], None),
            (Field::Moisture, vec![72000000], None),
        ];
        assert_eq!(known.len(), Nbm.fields().len());
        for (field, places, earlier) in known {
            let found = Nbm.find(LIST, RUN, Lead::hours(36), field).unwrap_or_else(|e| panic!("{field:?}: {e}"));
            assert_eq!(found.pieces.iter().map(|p| p.from).collect::<Vec<_>>(), places, "{field:?}");
            assert_eq!(found.earlier, earlier.map(|hour| Earlier::Rest(Lead::hours(hour))));
        }
        assert!(Nbm.find(LIST, RUN, Lead::hours(36), Field::Radar).is_err() && Nbm.find(LIST, RUN, Lead::hours(30), Field::Gusts).is_err());
    }

    /// Follows a total back from every hour that has one to the start of the run.
    #[test]
    fn totals_reach_back_to_the_start_through_hours_it_has() {
        let hours: Vec<u16> = Nbm.hours(RUN).into_iter().filter(|hour| Nbm.has(RUN, Lead::hours(*hour), Field::Precipitation)).collect();
        assert_eq!((hours.len(), hours[0], hours[43]), (44, 6, 264));
        for hour in &hours {
            let from = hour - 6;
            let list =
                format!("1:0:d=2026122612:APCP:surface:{}-{hour} hour acc fcst:\n2:9:d=2026122612:APCP:surface:{from}-{hour} hour acc fcst:\n", hour - 1);
            let found = Nbm.find(&list, RUN, Lead::hours(*hour), Field::Precipitation).unwrap_or_else(|e| panic!("{hour}: {e}"));
            assert_eq!((found.pieces[0].from, found.earlier), (9, (from > 0).then_some(Earlier::Rest(Lead::hours(from)))));
            assert!(from == 0 || hours.contains(&from), "{hour} goes back through {from}");
        }
        let hourly = "1:0:d=2026122612:APCP:surface:6-7 hour acc fcst:\n";
        assert!(Nbm.find(hourly, RUN, Lead::hours(7), Field::Precipitation).is_err(), "hourly amounts don't add up to the rest");
    }

    #[test]
    fn addresses_match_the_bucket() {
        assert_eq!(Nbm.file(RUN, Lead::hours(6), Field::Wind), "blend.20261226/12/core/blend.t12z.core.f006.co.grib2");
        assert_eq!(Nbm.listed(RUN, "blend.20261226/12/core/blend.t12z.core.f264.co.grib2.idx"), Some(264));
        assert_eq!(Nbm.listed(RUN, "blend.20261226/12/core/blend.t12z.core.f264.pr.grib2.idx"), None, "Puerto Rico's");
        assert_eq!((Nbm.hours(RUN).len(), Nbm.hours(RUN)[47..50].to_vec()), (108, vec![48, 51, 54]));
    }
}
