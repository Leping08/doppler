//! REFS, NOAA's RRFS Ensemble Forecast System: the lower 48 states in 3 km cells, 2½ days out. It puts together six RRFS forecasts
//! and an HRRR one with the same from six hours before, 14 in all. The HRRR's stop first and then the older ones, so that
//! the last hours are from six.

use super::ensemble::{Chance, Spread};
use super::field::Field;
use super::noaa::{self, GROUND, SEA_LEVEL, SKY, TEN_M, TWO_M, Time, Wanted};
use super::{Found, Lead, Model, Part, Run};
use crate::net::Result;

pub struct Refs;

/// How long each part of a total is for.
const TOTAL_HOURS: u16 = 6;

impl Refs {
    fn prefix(run: Run, kind: &str) -> String {
        run.stamp(&format!("refs.%Y%m%d/%H/ensprod/refs.t%Hz.{kind}.f"))
    }

    /// Averages, spreads, plain chances and those by the "ensemble agreement scale" are in files of their own.
    fn kind(field: Field) -> &'static str {
        match field {
            Field::Spread(_) => "sprd",
            Field::Chance(Chance::Freezing) => "prob",
            Field::Chance(_) => "eas",
            _ => "mean",
        }
    }

    fn find_chance(contents: &str, run: Run, lead: Lead, chance: Chance) -> Result<Found> {
        let over = |hours: u16| Time::total(Lead::hours(lead.in_hours().saturating_sub(hours)), lead);
        let (name, level, time, limit) = match chance {
            Chance::RainHalfInch => ("APCP", GROUND, over(24), ">12.7"),
            Chance::RainInch => ("APCP", GROUND, over(24), ">25.4"),
            Chance::RainTwoInches => ("APCP", GROUND, over(24), ">50.8"),
            Chance::SnowInch => ("ASNOW", GROUND, over(6), ">0.025"),
            Chance::SnowThreeInches => ("ASNOW", GROUND, over(6), ">0.076"),
            Chance::Freezing => ("TMP", TWO_M, Time::At(lead), "<273.15"),
            _ => return Err(format!("REFS has no {}", Field::Chance(chance).name()).into()),
        };
        // By the agreement scale, or else a plain count of forecasts, and never another circle's strongest.
        let ends = if chance == Chance::Freezing { "" } else { "process=197" };
        let is_meant = |more: &str| {
            let mut parts = more.split(':');
            parts.next().and_then(|first| first.strip_prefix("prob ")) == Some(limit)
                && parts.next().is_some_and(|count| count.starts_with("prob fcst "))
                && parts.next().unwrap_or_default() == ends
        };
        Ok(Found { pieces: noaa::pieces_where(contents, run, &[(name, level, time, Part::AS_IS)], is_meant)?, earlier: None })
    }
}

impl Model for Refs {
    fn id(&self) -> &'static str {
        "refs"
    }

    fn name(&self) -> &'static str {
        "REFS"
    }

    fn full_name(&self) -> &'static str {
        "RRFS Ensemble Forecast System"
    }

    fn covers(&self) -> &'static str {
        "Lower 48 states"
    }

    fn cell_km(&self) -> f64 {
        3.0
    }

    fn members(&self) -> Option<u8> {
        Some(14)
    }

    /// Its temperature at 850 mb is left out, since nothing here says where the ground is higher than that.
    fn fields(&self) -> &'static [Field] {
        use Field::*;
        &[
            Precipitation,
            Snowfall,
            Temperature,
            DewPoint,
            Wind,
            Pressure,
            Cape,
            JetStream,
            Moisture,
            Spread(self::Spread::Temperature),
            Spread(self::Spread::DewPoint),
            Spread(self::Spread::Wind),
            Spread(self::Spread::Pressure),
            Spread(self::Spread::Cape),
            Spread(self::Spread::JetStream),
            Spread(self::Spread::Moisture),
            Chance(self::Chance::RainHalfInch),
            Chance(self::Chance::RainInch),
            Chance(self::Chance::RainTwoInches),
            Chance(self::Chance::SnowInch),
            Chance(self::Chance::SnowThreeInches),
            Chance(self::Chance::Freezing),
        ]
    }

    fn note(&self, field: Field) -> Option<&'static str> {
        match field {
            Field::Chance(Chance::Freezing) => None,
            // Not the chance of it somewhere in there, which is higher: how much of the circle has it, over all the forecasts.
            // NOAA's circles are 10 to 100 km in radius, larger where the forecasts agree less.
            Field::Chance(_) => Some("Averaged over 6 to 60 miles"),
            _ => None,
        }
    }

    fn runs(&self) -> &'static [u8] {
        &[0, 6, 12, 18]
    }

    fn hours(&self, _: Run) -> Vec<u16> {
        (1..=60).collect()
    }

    fn has(&self, _: Run, lead: Lead, field: Field) -> bool {
        let hour = lead.in_hours();
        match field {
            Field::Chance(chance) if chance.hours() > 0 => hour >= chance.hours() && hour.is_multiple_of(3),
            _ => !field.is_total() || hour.is_multiple_of(TOTAL_HOURS),
        }
    }

    /// The first hours come two hours after a run starts, and the last about 3 hours 35 minutes.
    fn ready_minutes(&self, _: Run) -> i64 {
        225
    }

    fn hosts(&self) -> &'static [&'static str] {
        &["https://noaa-rrfs-ops-pds.s3.amazonaws.com"]
    }

    fn listing(&self, run: Run) -> String {
        format!("?list-type=2&prefix={}", Self::prefix(run, "eas"))
    }

    /// An hour's four files come within a minute or two of each other, these last. Alaska's and the islands' are in the same folder.
    fn listed(&self, run: Run, key: &str) -> Option<u16> {
        key.strip_prefix(&Self::prefix(run, "eas"))?.strip_suffix(".conus.grib2.idx")?.parse().ok()
    }

    fn file(&self, run: Run, lead: Lead, field: Field) -> String {
        format!("{}{:02}.conus.grib2", Self::prefix(run, Self::kind(field)), lead.in_hours())
    }

    fn contents(&self, run: Run, lead: Lead, field: Field) -> String {
        self.file(run, lead, field) + ".idx"
    }

    fn find(&self, contents: &str, run: Run, lead: Lead, field: Field) -> Result<Found> {
        if !self.has(run, lead, field) {
            return Err(format!("REFS has no {} {lead} after its start", field.name()).into());
        }
        if let Field::Chance(chance) = field {
            return Self::find_chance(contents, run, lead, chance);
        }
        let (now, since) = (Time::At(lead), noaa::mark_before(lead, TOTAL_HOURS));
        let wanted: Wanted<'_> = match field {
            Field::Precipitation => ("APCP", GROUND, Time::total(since, lead), Part::AS_IS),
            Field::Snowfall => ("ASNOW", GROUND, Time::total(since, lead), Part::MILLIMETRES),
            Field::Temperature => ("TMP", TWO_M, now, Part::CELSIUS),
            Field::DewPoint => ("DPT", TWO_M, now, Part::CELSIUS),
            // The average of their speeds, which goes with no one direction.
            Field::Wind => ("WIND", TEN_M, now, Part::Bare(|speed| speed)),
            Field::JetStream => ("WIND", "250 mb", now, Part::Bare(|speed| speed)),
            Field::Pressure | Field::Spread(Spread::Pressure) => ("MSLET", SEA_LEVEL, now, Part::HECTOPASCALS),
            Field::Cape | Field::Spread(Spread::Cape) => ("CAPE", GROUND, now, Part::AS_IS),
            Field::Moisture | Field::Spread(Spread::Moisture) => ("PWAT", SKY, now, Part::AS_IS),
            Field::Spread(Spread::Temperature) => ("TMP", TWO_M, now, Part::AS_IS),
            Field::Spread(Spread::DewPoint) => ("DPT", TWO_M, now, Part::AS_IS),
            Field::Spread(Spread::Wind) => ("WIND", TEN_M, now, Part::AS_IS),
            Field::Spread(Spread::JetStream) => ("WIND", "250 mb", now, Part::AS_IS),
            _ => return Err(format!("REFS has no {}", field.name()).into()),
        };
        let ends = if matches!(field, Field::Spread(_)) { "ens spread" } else { "wt ens mean" };
        let earlier = if field.is_total() { noaa::rest(since) } else { None };
        Ok(Found { pieces: noaa::pieces_where(contents, run, &[wanted], |more| more == ends)?, earlier })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forecast::Earlier;

    /// 2026-12-27 00:00 UTC.
    const RUN: Run = Run::new(1_798_329_600_000);

    /// Lines from the lists for 36 hours after it.
    const AVERAGES: &str = "\
3:343975:d=2026122700:CAPE:surface:36 hour fcst:wt ens mean
8:2601489:d=2026122700:MSLET:mean sea level:36 hour fcst:wt ens mean
19:17670410:d=2026122700:WIND:250 mb:36 hour fcst:wt ens mean
40:38799618:d=2026122700:TMP:2 m above ground:36 hour fcst:wt ens mean
46:45338928:d=2026122700:DPT:2 m above ground:36 hour fcst:wt ens mean
48:47491424:d=2026122700:PWAT:entire atmosphere (considered as a single layer):36 hour fcst:wt ens mean
56:57980680:d=2026122700:APCP:surface:30-36 hour acc fcst:wt ens mean
57:60022314:d=2026122700:APCP:surface:35-36 hour acc fcst:wt ens mean
63:64689247:d=2026122700:ASNOW:surface:30-36 hour acc fcst:wt ens mean
64:65002042:d=2026122700:ASNOW:surface:24-36 hour acc fcst:wt ens mean
71:66162452:d=2026122700:WIND:10 m above ground:36 hour fcst:wt ens mean
";
    const CHANCES: &str = "\
20:2189639:d=2026122700:ASNOW:surface:30-36 hour acc fcst:prob >0.025:prob fcst 0/14:process=197
21:2244749:d=2026122700:ASNOW:surface:30-36 hour acc fcst:prob >0.076:prob fcst 0/14:process=197
22:2262613:d=2026122700:ASNOW:surface:30-36 hour acc fcst:prob >0.152:prob fcst 0/14:process=197
30:2300000:d=2026122700:APCP:surface:33-36 hour acc fcst:prob >12.7:prob fcst 0/14:process=197
31:2400000:d=2026122700:APCP:surface:12-36 hour acc fcst:prob >12.7:prob fcst 0/14:process=197
32:2500000:d=2026122700:APCP:surface:12-36 hour acc fcst:prob >25.4:prob fcst 0/14:process=197
33:2600000:d=2026122700:APCP:surface:12-36 hour acc fcst:prob >50.8:prob fcst 0/14:process=197
34:2700000:d=2026122700:APCP:surface:12-36 hour acc fcst:prob >76.2:prob fcst 0/14:process=197
";
    const PLAIN_CHANCES: &str = "\
20:2610780:d=2026122700:TMP:2 m above ground:36 hour fcst:prob <273.15:prob fcst 0/14
62:7075151:d=2026122700:ASNOW:surface:30-36 hour acc fcst:prob >0.025:prob fcst 0/14:Neighborhood Probability
";

    fn from(contents: &str, field: Field) -> Option<u64> {
        Refs.find(contents, RUN, Lead::hours(36), field).ok().map(|found| found.pieces[0].from)
    }

    #[test]
    fn every_field_is_found_in_its_own_file_and_no_other() {
        let spreads = AVERAGES.replace("wt ens mean", "ens spread");
        for field in Refs.fields() {
            let places = [AVERAGES, &spreads, CHANCES, PLAIN_CHANCES].map(|contents| from(contents, *field).is_some());
            let own = ["mean", "sprd", "eas", "prob"]
                .map(|name| Refs.file(RUN, Lead::hours(36), *field) == format!("refs.20261227/00/ensprod/refs.t00z.{name}.f36.conus.grib2"));
            assert_eq!(places, own, "{field:?}");
        }
    }

    #[test]
    fn a_chance_is_for_its_own_limit_and_hours() {
        let at = |chance| from(CHANCES, Field::Chance(chance));
        assert_eq!([Chance::RainHalfInch, Chance::RainInch, Chance::RainTwoInches].map(at), [Some(2_400_000), Some(2_500_000), Some(2_600_000)]);
        assert_eq!([Chance::SnowInch, Chance::SnowThreeInches].map(at), [Some(2_189_639), Some(2_244_749)]);
        assert_eq!(from(&PLAIN_CHANCES.replace('<', ">"), Field::Chance(Chance::Freezing)), None, "above freezing");
        assert_eq!(from(PLAIN_CHANCES, Field::Chance(Chance::SnowInch)), None, "the strongest nearby is another chance");
        assert_eq!(from(CHANCES, Field::Chance(Chance::Rain10Mm)), None);
    }

    #[test]
    fn chances_and_totals_come_only_where_whole_windows_end() {
        let hours = |field| Refs.leads(RUN).into_iter().filter(|lead| Refs.has(RUN, *lead, field)).map(Lead::in_hours).collect::<Vec<_>>();
        assert_eq!(hours(Field::Chance(Chance::RainInch)), (24..=60).step_by(3).collect::<Vec<_>>());
        assert_eq!(hours(Field::Chance(Chance::SnowInch)), (6..=60).step_by(3).collect::<Vec<_>>());
        assert_eq!(hours(Field::Chance(Chance::Freezing)).len(), 60);
        assert_eq!(hours(Field::Precipitation), (6..=60).step_by(6).collect::<Vec<_>>());
        assert!(Refs.find(CHANCES, RUN, Lead::hours(35), Field::Chance(Chance::RainInch)).is_err());
    }

    #[test]
    fn a_total_goes_on_from_six_hours_before() {
        let found = |hour: u16| {
            let (contents, since) = (AVERAGES.replace("30-36 hour", &format!("{}-{hour} hour", hour - 6)), hour - 6);
            (Refs.find(&contents, RUN, Lead::hours(hour), Field::Precipitation).unwrap().earlier, since)
        };
        assert_eq!(found(36), (Some(Earlier::Rest(Lead::hours(30))), 30));
        assert_eq!(found(6), (None, 0));
    }

    #[test]
    fn an_hour_is_out_once_its_last_file_is() {
        let listed = |key: &str| Refs.listed(RUN, key);
        assert_eq!(listed("refs.20261227/00/ensprod/refs.t00z.eas.f09.conus.grib2.idx"), Some(9));
        for other in [
            "refs.20261227/00/ensprod/refs.t00z.eas.f09.ak.grib2.idx",
            "refs.20261227/00/ensprod/refs.t00z.eas.f09.conus.grib2",
            "refs.20261227/00/ensprod/refs.t00z.mean.f09.conus.grib2.idx",
        ] {
            assert_eq!(listed(other), None, "{other}");
        }
    }
}
