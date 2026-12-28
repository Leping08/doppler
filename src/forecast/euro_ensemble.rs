//! ECMWF's ensemble, IFS ENS: 51 forecasts of the whole world by the Euro's own model, 15 days out, twice a day. ECMWF works out
//! their averages, spreads and chances itself, all in two files for each run: one up to 240 hours, and one past that.

use super::ecmwf::{self, Ecmwf};
use super::ensemble::{Chance, Spread};
use super::field::Field;
use super::{Credit, Found, Lead, Model, Part, Piece, Run};
use crate::net::Result;

pub struct EuroEnsemble;

/// The last hour in the first of a run's two files, and in the second.
const FILES: [u16; 2] = [240, 360];

impl EuroEnsemble {
    /// What both files of a run begin with.
    fn prefix(run: Run) -> String {
        format!("{}/ifs/0p25/enfo/{}-", run.stamp("%Y%m%d/%Hz"), run.stamp("%Y%m%d%H0000"))
    }

    /// The file that ends at an hour, up to the dot.
    fn stem(run: Run, up_to: u16) -> String {
        format!("{}{up_to}h-enfo-ep", Self::prefix(run))
    }

    /// The same for the file with a time.
    fn stem_with(run: Run, lead: Lead) -> String {
        Self::stem(run, if lead <= Lead::hours(FILES[0]) { FILES[0] } else { FILES[1] })
    }
}

impl Model for EuroEnsemble {
    fn id(&self) -> &'static str {
        "ifs_ens"
    }

    fn name(&self) -> &'static str {
        "Euro ensemble"
    }

    fn full_name(&self) -> &'static str {
        "ECMWF Integrated Forecasting System, ensemble"
    }

    fn covers(&self) -> &'static str {
        "The whole world"
    }

    fn cell_km(&self) -> f64 {
        25.0
    }

    fn members(&self) -> Option<u8> {
        Some(51)
    }

    fn credit(&self) -> Option<Credit> {
        Ecmwf::Ifs.credit()
    }

    /// It has how high 500 mb is too, but not the spin that goes with it.
    fn fields(&self) -> &'static [Field] {
        use Field::*;
        &[
            Pressure,
            JetStream,
            TemperatureAloft,
            Spread(self::Spread::Pressure),
            Spread(self::Spread::JetStream),
            Spread(self::Spread::TemperatureAloft),
            Chance(self::Chance::Rain10Mm),
            Chance(self::Chance::RainInch),
            Chance(self::Chance::RainTwoInches),
            Chance(self::Chance::Gusts15),
            Chance(self::Chance::Gusts25),
        ]
    }

    fn note(&self, field: Field) -> Option<&'static str> {
        match field {
            Field::Chance(Chance::RainInch) => Some("Over 25 mm, just under an inch"),
            Field::Chance(Chance::RainTwoInches) => Some("Over 50 mm, just under 2 inches"),
            _ => None,
        }
    }

    /// Those between have the 51 forecasts, but nothing worked out from them.
    fn runs(&self) -> &'static [u8] {
        &[0, 12]
    }

    fn hours(&self, _: Run) -> Vec<u16> {
        (3..144).step_by(3).chain((144..=360).step_by(6)).collect()
    }

    /// Chances are for 24 hours, and end twice a day.
    fn has(&self, _: Run, lead: Lead, field: Field) -> bool {
        !matches!(field, Field::Chance(_)) || lead >= Lead::hours(24) && lead.in_hours().is_multiple_of(12)
    }

    /// Both files come within 5 minutes of each other, 8 hours 23 to 27 minutes after a run starts.
    fn ready_minutes(&self, _: Run) -> i64 {
        515
    }

    fn hosts(&self) -> &'static [&'static str] {
        Ecmwf::Ifs.hosts()
    }

    fn listing(&self, run: Run) -> String {
        format!("?list-type=2&prefix={}", Self::prefix(run))
    }

    /// The last of the hours in a file. See [`Model::listed_hours`].
    fn listed(&self, run: Run, key: &str) -> Option<u16> {
        FILES.into_iter().find(|up_to| key == Self::stem(run, *up_to) + ".index")
    }

    fn listed_hours(&self, run: Run, key: &str) -> Vec<u16> {
        let Some(last) = self.listed(run, key) else { return Vec::new() };
        let first = if last == FILES[0] { 0 } else { FILES[0] };
        self.hours(run).into_iter().filter(|hour| (first + 1..=last).contains(hour)).collect()
    }

    fn file(&self, run: Run, lead: Lead, _: Field) -> String {
        Self::stem_with(run, lead) + ".grib2"
    }

    fn contents(&self, run: Run, lead: Lead, _: Field) -> String {
        Self::stem_with(run, lead) + ".index"
    }

    fn find(&self, contents: &str, run: Run, lead: Lead, field: Field) -> Result<Found> {
        if !self.has(run, lead, field) {
            return Err(format!("the Euro ensemble has no {} {lead} after its start", field.name()).into());
        }
        let hour = lead.in_hours();
        // What it is, as ECMWF has it: the ensemble's mean, its standard deviation or its probability.
        let (kind, wanted) = match field {
            Field::Pressure => ("em", ("msl", "", Part::HECTOPASCALS)),
            // The average of their speeds, which goes with no one direction.
            Field::JetStream => ("em", ("ws", "250", Part::Bare(|speed| speed))),
            Field::TemperatureAloft => ("em", ("t", "850", Part::Bare(|kelvin| kelvin - 273.15))),
            Field::Spread(Spread::Pressure) => ("es", ("msl", "", Part::HECTOPASCALS)),
            Field::Spread(Spread::JetStream) => ("es", ("ws", "250", Part::AS_IS)),
            Field::Spread(Spread::TemperatureAloft) => ("es", ("t", "850", Part::AS_IS)),
            Field::Chance(Chance::Rain10Mm) => ("ep", ("tpg10", "", Part::AS_IS)),
            Field::Chance(Chance::RainInch) => ("ep", ("tpg25", "", Part::AS_IS)),
            Field::Chance(Chance::RainTwoInches) => ("ep", ("tpg50", "", Part::AS_IS)),
            Field::Chance(Chance::Gusts15) => ("ep", ("10fgg15", "", Part::AS_IS)),
            Field::Chance(Chance::Gusts25) => ("ep", ("10fgg25", "", Part::AS_IS)),
            _ => return Err(format!("the Euro ensemble has no {}", field.name()).into()),
        };
        let step = if kind == "ep" { format!("{}-{hour}", hour.saturating_sub(24)) } else { hour.to_string() };
        Ok(Found { pieces: ecmwf::pieces_of(contents, run, &step, kind, &[wanted])?, earlier: None })
    }

    /// Where the ground is higher than 850 mb, by the single forecast that starts with it.
    fn beside(&self, run: Run, lead: Lead, field: Field) -> Option<[String; 2]> {
        (field.level_mb() == Some(850.0)).then(|| [Ecmwf::Ifs.file(run, lead, Field::Pressure), Ecmwf::Ifs.contents(run, lead, Field::Pressure)])
    }

    fn find_beside(&self, contents: &str, run: Run, lead: Lead, field: Field) -> Result<Vec<Piece>> {
        Ecmwf::Ifs.find_beside(contents, run, lead, field)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-26 12:00 UTC.
    const RUN: Run = Run::new(1_798_286_400_000);

    /// A line of an index, 1000 bytes long.
    fn line(kind: &str, step: &str, param: &str, at: u64) -> String {
        let (param, level) =
            param.split_once('@').map_or((param, "\"sfc\"".to_owned()), |(param, level)| (param, format!("\"pl\", \"levelist\": \"{level}\"")));
        format!(
            "{{\"domain\": \"g\", \"date\": \"20261226\", \"time\": \"1200\", \"type\": \"{kind}\", \"stream\": \"enfo\", \"step\": \"{step}\", \"levtype\": {level}, \"param\": \"{param}\", \"_offset\": {at}, \"_length\": 1000}}\n"
        )
    }

    /// Averages and spreads under the same names, and chances for windows that overlap, as the file has them.
    fn index(hour: u16) -> String {
        let (step, before) = (hour.to_string(), hour - 24);
        let mut lines = String::new();
        for (kind, from) in [("em", 0), ("es", 10_000)] {
            for (i, param) in ["msl", "ws@250", "ws@850", "t@850", "gh@500"].into_iter().enumerate() {
                lines += &line(kind, &step, param, from + i as u64 * 1000);
            }
        }
        for (i, window) in [format!("{}-{}", before.saturating_sub(12), hour - 12), format!("{before}-{hour}")].iter().enumerate() {
            for (j, param) in ["tpg10", "tpg25", "tpg50", "10fgg15", "10fgg25"].into_iter().enumerate() {
                lines += &line("ep", window, param, 20_000 + i as u64 * 10_000 + j as u64 * 1000);
            }
        }
        lines
    }

    #[test]
    fn an_average_a_spread_and_a_chance_each_come_from_their_own_line() {
        let from = |field| EuroEnsemble.find(&index(48), RUN, Lead::hours(48), field).unwrap().pieces[0].from;
        assert_eq!([Field::Pressure, Field::JetStream, Field::TemperatureAloft].map(from), [0, 1000, 3000]);
        assert_eq!([Spread::Pressure, Spread::JetStream, Spread::TemperatureAloft].map(|spread| from(Field::Spread(spread))), [10_000, 11_000, 13_000]);
        let chances = [Chance::Rain10Mm, Chance::RainInch, Chance::RainTwoInches, Chance::Gusts15, Chance::Gusts25];
        assert_eq!(chances.map(|chance| from(Field::Chance(chance))), [30_000, 31_000, 32_000, 33_000, 34_000], "for the 24 hours up to it");
        assert!(EuroEnsemble.find(&index(48), RUN, Lead::hours(48), Field::Temperature).is_err());
    }

    #[test]
    fn the_single_forecast_never_stands_in_for_the_average_or_the_other_way_round() {
        let single = index(48).replace("\"em\"", "\"fc\"");
        assert!(EuroEnsemble.find(&single, RUN, Lead::hours(48), Field::Pressure).is_err());
        assert!(Ecmwf::Ifs.find(&single, RUN, Lead::hours(48), Field::Pressure).is_ok());
        assert!(Ecmwf::Ifs.find(&index(48), RUN, Lead::hours(48), Field::Pressure).is_err());
    }

    #[test]
    fn two_files_show_every_hour_there_is() {
        let keys = FILES.map(|up_to| EuroEnsemble::stem(RUN, up_to) + ".index");
        assert_eq!(keys[0], "20261226/12z/ifs/0p25/enfo/20261226120000-240h-enfo-ep.index");
        assert_eq!(EuroEnsemble.listing(RUN), "?list-type=2&prefix=20261226/12z/ifs/0p25/enfo/20261226120000-");
        let hours = keys.each_ref().map(|key| EuroEnsemble.listed_hours(RUN, key));
        assert_eq!((hours[0].first(), hours[0].last(), hours[1].first(), hours[1].last()), (Some(&3), Some(&240), Some(&246), Some(&360)));
        assert_eq!(hours.concat(), EuroEnsemble.hours(RUN));
        for (hours, key) in hours.iter().zip(&keys) {
            assert!(hours.iter().all(|hour| EuroEnsemble.contents(RUN, Lead::hours(*hour), Field::Pressure) == *key));
        }
        for other in [keys[0].replace(".index", ".grib2"), keys[0].replace("-ep", "-ef")] {
            assert!(EuroEnsemble.listed_hours(RUN, &other).is_empty(), "{other}");
        }
    }

    #[test]
    fn chances_end_every_twelve_hours_from_the_first_day_on() {
        let has = |hour| EuroEnsemble.has(RUN, Lead::hours(hour), Field::Chance(Chance::RainInch));
        assert_eq!([12, 24, 30, 36, 246, 252, 360].map(has), [false, true, false, true, false, true, true]);
        assert!(EuroEnsemble.has(RUN, Lead::hours(3), Field::Pressure));
    }

    #[test]
    fn land_above_850_mb_is_known_from_the_single_forecast_that_starts_with_it() {
        let beside = |field| EuroEnsemble.beside(RUN, Lead::hours(48), field).map(|[_, contents]| contents);
        let wanted = Some("20261226/12z/ifs/0p25/oper/20261226120000-48h-oper-fc.index".to_owned());
        assert_eq!(
            [beside(Field::TemperatureAloft), beside(Field::Spread(Spread::TemperatureAloft)), beside(Field::JetStream)],
            [wanted.clone(), wanted, None]
        );
        let hours = Ecmwf::Ifs.hours(RUN);
        assert!(EuroEnsemble.hours(RUN).iter().all(|hour| hours.contains(hour)));
        assert!(EuroEnsemble.find_beside(&line("fc", "48", "sp", 0), RUN, Lead::hours(48), Field::TemperatureAloft).is_ok());
    }
}
