//! GEFS, NOAA's Global Ensemble Forecast System: 30 forecasts of the whole world, each from a slightly different start, in cells
//! of a quarter of a degree and 10 days out. The one with nothing changed isn't in the averages, nor in the spread.
//!
//! NOAA works out no chances from it. Doing that here would take all 30 files, 8 MB for each six hours of rain and three
//! times that for a temperature, so there are none.

use super::ensemble::Spread;
use super::field::Field;
use super::noaa::{self, GROUND, SEA_LEVEL, SKY, TEN_M, TWO_M, Time};
use super::{Found, Lead, Model, Part, Run};
use crate::net::Result;

pub struct Gefs;

/// How often its totals start again.
const TOTAL_HOURS: u16 = 6;

impl Gefs {
    fn prefix(run: Run, kind: &str) -> String {
        run.stamp(&format!("gefs.%Y%m%d/%H/atmos/pgrb2sp25/{kind}.t%Hz.pgrb2s.0p25.f"))
    }

    /// Averages and spreads are in files of their own.
    fn kind(field: Field) -> &'static str {
        if matches!(field, Field::Spread(_)) { "gespr" } else { "geavg" }
    }
}

impl Model for Gefs {
    fn id(&self) -> &'static str {
        "gefs"
    }

    fn name(&self) -> &'static str {
        "GEFS"
    }

    fn full_name(&self) -> &'static str {
        "Global Ensemble Forecast System"
    }

    fn covers(&self) -> &'static str {
        "The whole world"
    }

    fn cell_km(&self) -> f64 {
        25.0
    }

    fn members(&self) -> Option<u8> {
        Some(30)
    }

    fn fields(&self) -> &'static [Field] {
        use Field::*;
        &[
            Precipitation,
            Temperature,
            DewPoint,
            Wind,
            Gusts,
            Pressure,
            Cape,
            Moisture,
            Spread(self::Spread::Temperature),
            Spread(self::Spread::DewPoint),
            Spread(self::Spread::Gusts),
            Spread(self::Spread::Pressure),
            Spread(self::Spread::Cape),
            Spread(self::Spread::Moisture),
        ]
    }

    fn note(&self, field: Field) -> Option<&'static str> {
        // It can be calmer than any of the forecasts.
        (field == Field::Wind).then_some("Opposing winds cancel out")
    }

    fn runs(&self) -> &'static [u8] {
        &[0, 6, 12, 18]
    }

    fn hours(&self, _: Run) -> Vec<u16> {
        (3..=240).step_by(3).collect()
    }

    /// The first hours come about 3 hours 50 minutes after a run starts, and the last about 5 hours 35.
    fn ready_minutes(&self, _: Run) -> i64 {
        345
    }

    fn hosts(&self) -> &'static [&'static str] {
        &["https://noaa-gefs-pds.s3.amazonaws.com", "https://storage.googleapis.com/gfs-ensemble-forecast-system"]
    }

    fn listing(&self, run: Run) -> String {
        format!("?list-type=2&prefix={}", Self::prefix(run, "gespr"))
    }

    /// An hour's average and spread come out within seconds of each other.
    fn listed(&self, run: Run, key: &str) -> Option<u16> {
        key.strip_prefix(&Self::prefix(run, "gespr"))?.strip_suffix(".idx")?.parse().ok()
    }

    fn file(&self, run: Run, lead: Lead, field: Field) -> String {
        format!("{}{:03}", Self::prefix(run, Self::kind(field)), lead.in_hours())
    }

    fn contents(&self, run: Run, lead: Lead, field: Field) -> String {
        self.file(run, lead, field) + ".idx"
    }

    fn find(&self, contents: &str, run: Run, lead: Lead, field: Field) -> Result<Found> {
        let (now, since) = (Time::At(lead), noaa::mark_before(lead, TOTAL_HOURS));
        let wanted = match field {
            Field::Precipitation => &[("APCP", GROUND, Time::total(since, lead), Part::AS_IS)][..],
            Field::Temperature => &[("TMP", TWO_M, now, Part::CELSIUS)],
            Field::DewPoint => &[("DPT", TWO_M, now, Part::CELSIUS)],
            Field::Wind => &[("UGRD", TEN_M, now, Part::East), ("VGRD", TEN_M, now, Part::North)],
            Field::Gusts | Field::Spread(Spread::Gusts) => &[("GUST", GROUND, now, Part::AS_IS)],
            Field::Pressure | Field::Spread(Spread::Pressure) => &[("MSLET", SEA_LEVEL, now, Part::HECTOPASCALS)],
            Field::Cape | Field::Spread(Spread::Cape) => &[("CAPE", GROUND, now, Part::AS_IS)],
            Field::Moisture | Field::Spread(Spread::Moisture) => &[("PWAT", SKY, now, Part::AS_IS)],
            Field::Spread(Spread::Temperature) => &[("TMP", TWO_M, now, Part::AS_IS)],
            Field::Spread(Spread::DewPoint) => &[("DPT", TWO_M, now, Part::AS_IS)],
            _ => return Err(format!("GEFS has no {}", field.name()).into()),
        };
        let ends = if matches!(field, Field::Spread(_)) { "ens std dev" } else { "ens mean" };
        let earlier = if field.is_total() { noaa::rest(since) } else { None };
        Ok(Found { pieces: noaa::pieces_where(contents, run, wanted, |more| more == ends)?, earlier })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forecast::Earlier;

    /// 2026-12-26 18:00 UTC.
    const RUN: Run = Run::new(1_798_308_000_000);

    /// Lines from the list for 9 hours after it.
    const LIST: &str = "\
2:430301:d=2026122618:GUST:surface:9 hour fcst:ens mean
3:896795:d=2026122618:MSLET:mean sea level:9 hour fcst:ens mean
10:4000000:d=2026122618:TMP:2 m above ground:9 hour fcst:ens mean
11:4600000:d=2026122618:DPT:2 m above ground:9 hour fcst:ens mean
15:7000000:d=2026122618:UGRD:10 m above ground:9 hour fcst:ens mean
16:7800000:d=2026122618:VGRD:10 m above ground:9 hour fcst:ens mean
18:9834143:d=2026122618:APCP:surface:6-9 hour acc fcst:ens mean
25:11398991:d=2026122618:CAPE:surface:9 hour fcst:ens mean
27:12043568:d=2026122618:PWAT:entire atmosphere (considered as a single layer):9 hour fcst:ens mean
";

    #[test]
    fn averages_and_spreads_never_change_places() {
        let spreads = LIST.replace("ens mean", "ens std dev");
        for field in Gefs.fields() {
            let find = |list: &str| Gefs.find(list, RUN, Lead::hours(9), *field).is_ok();
            let is_spread = matches!(field, Field::Spread(_));
            assert_eq!([find(LIST), find(&spreads), find(&LIST.replace("ens mean", ""))], [!is_spread, is_spread, false], "{field:?}");
            let kind = if is_spread { "gespr" } else { "geavg" };
            assert_eq!(Gefs.contents(RUN, Lead::hours(9), *field), format!("gefs.20261226/18/atmos/pgrb2sp25/{kind}.t18z.pgrb2s.0p25.f009.idx"));
        }
    }

    #[test]
    fn rain_goes_back_to_the_last_six_hour_mark() {
        let find = |hour: u16, hours: &str| Gefs.find(&LIST.replace("6-9 hour", hours), RUN, Lead::hours(hour), Field::Precipitation).unwrap().earlier;
        assert_eq!(find(3, "0-3 hour"), None);
        assert_eq!(find(6, "0-6 hour"), None);
        assert_eq!(find(9, "6-9 hour"), Some(Earlier::Rest(Lead::hours(6))));
        assert_eq!(find(12, "6-12 hour"), Some(Earlier::Rest(Lead::hours(6))));
    }

    #[test]
    fn an_hour_is_counted_once_from_its_two_files() {
        let listed = |field| Gefs.listed(RUN, &Gefs.contents(RUN, Lead::hours(240), field));
        assert_eq!([listed(Field::Spread(Spread::Pressure)), listed(Field::Pressure)], [Some(240), None]);
    }
}
