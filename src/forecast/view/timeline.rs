//! The times there are to show, and which run each of them comes from.

use std::collections::BTreeMap;

use super::Forecast;
use crate::compare::Side;
use crate::forecast::feed::{Frame, Listed};
use crate::forecast::{HOUR_MS, Lead, MODELS, Run};

/// A time in a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Source {
    pub run: Run,
    pub lead: Lead,
    /// Where a total begins. See [`Frame::since`].
    pub since: Lead,
}

impl Source {
    /// With any total from the start of the run.
    pub fn new(run: Run, lead: Lead) -> Self {
        Self { run, lead, since: Lead::START }
    }
}

/// A time on the timeline, and what each half of the map has for it, left first. A whole map is a left half.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    pub ms: i64,
    pub from: [Option<Source>; 2],
}

impl Step {
    /// One that only a half has something for.
    pub fn alone(side: Side, ms: i64, from: Source) -> Self {
        Self { ms, from: side.pick([Some(from), None], [None, Some(from)]) }
    }

    pub fn source(&self, side: Side) -> Option<Source> {
        self.from[side as usize]
    }
}

impl Forecast {
    /// What a run has of the field, for times to come. Hours that couldn't be read are left out.
    fn usable<'a>(&'a self, model: usize, listed: &'a Listed, now_ms: i64) -> impl Iterator<Item = (i64, Source)> + 'a {
        let field = self.field();
        let sources = listed.leads.iter().map(|lead| Source::new(listed.run, *lead));
        let sources = sources.map(|from| (from.run.at(from.lead), from));
        // The field is worked out once: a run has hundreds of hours, and this runs several times a frame.
        let is_bad = move |from: &Source| self.is_bad(&Frame { model, field, run: from.run, lead: from.lead, since: from.since });
        sources.filter(move |(ms, from)| *ms > now_ms && MODELS[model].has(from.run, from.lead, field) && !is_bad(from))
    }

    /// Every time to come that one model has the field for, each from the newest run that does.
    pub(super) fn sources(&self, model: usize, now_ms: i64) -> BTreeMap<i64, Source> {
        self.newest_of(model, &self.runs[model], now_ms)
    }

    pub(in crate::forecast) fn newest_of(&self, model: usize, runs: &[Listed], now_ms: i64) -> BTreeMap<i64, Source> {
        let mut sources = BTreeMap::new();
        for listed in runs {
            fill_in(&mut sources, self.usable(model, listed, now_ms));
        }
        sources
    }

    /// Times that two models have a total for, each from the newest run of both that started at the same time.
    fn matched_totals(&self, [left, right]: [usize; 2], now_ms: i64) -> BTreeMap<i64, [Source; 2]> {
        let mut totals = BTreeMap::new();
        for listed in &self.runs[left] {
            let together = self.runs[right].iter().filter(|other| other.run.ms == listed.run.ms);
            let mut theirs: BTreeMap<i64, Source> = BTreeMap::new();
            for (ms, from) in together.flat_map(|other| self.usable(right, other, now_ms)) {
                theirs.entry(ms).or_insert(from);
            }
            fill_in(&mut totals, self.usable(left, listed, now_ms).filter_map(|(ms, from)| Some((ms, [from, *theirs.get(&ms)?]))));
        }
        totals
    }

    /// Every time there is to show, in order.
    pub fn steps(&self, now_ms: i64) -> Vec<Step> {
        if let Some(run) = self.chosen_run() {
            return self.own_steps(run, now_ms);
        }
        if self.beside.is_some() {
            return self.steps_beside(now_ms);
        }
        self.sources(self.model, now_ms).into_iter().map(|(ms, from)| Step::alone(Side::Left, ms, from)).collect()
    }

    /// Of two models, the times that both have, and then where one ends, the rest of the other's.
    fn steps_beside(&self, now_ms: i64) -> Vec<Step> {
        let pair = Side::BOTH.map(|side| self.model_in(side));
        let [left, right] = pair.map(|model| self.sources(model, now_ms));
        let is_total = self.field().is_total();
        let both: BTreeMap<i64, [Source; 2]> =
            if is_total { self.matched_totals(pair, now_ms) } else { left.iter().filter_map(|(ms, from)| Some((*ms, [*from, *right.get(ms)?]))).collect() };
        // Going on alone from where one ends would only hide that they can't be compared.
        if both.is_empty() && is_total && !left.is_empty() && !right.is_empty() {
            return Vec::new();
        }
        let [left_end, right_end] = [&left, &right].map(|sources| sources.last_key_value().map_or(i64::MIN, |last| *last.0));
        let both = both.into_iter().map(|(ms, from)| Step { ms, from: from.map(Some) });
        let left = left.into_iter().filter(|(ms, _)| *ms > right_end).map(|(ms, from)| Step::alone(Side::Left, ms, from));
        let right = right.into_iter().filter(|(ms, _)| *ms > left_end).map(|(ms, from)| Step::alone(Side::Right, ms, from));
        both.chain(left).chain(right).collect()
    }

    /// Runs that started together have been looked for.
    pub(super) fn is_matched(&self) -> bool {
        self.matched.is_some_and(|pair| self.models().all(|id| pair.contains(&id)))
    }

    /// Which of the steps is chosen: the nearest to the time asked for.
    pub fn index(&self, steps: &[Step]) -> usize {
        let away = |step: &Step| self.at.map_or(0, |at| (step.ms - at).abs());
        self.at.and_then(|_| (0..steps.len()).min_by_key(|&i| away(&steps[i]))).unwrap_or(0)
    }

    pub fn step(&self, now_ms: i64) -> Option<Step> {
        let steps = self.steps(now_ms);
        steps.get(self.index(&steps)).copied()
    }

    /// The time on show, in Unix milliseconds.
    pub fn time_on_show(&self, now_ms: i64) -> Option<i64> {
        self.step(now_ms).map(|step| step.ms)
    }

    /// The time a model has before a step, which an average or a change since then is counted from. The run's start if there's none.
    pub fn lead_before(&self, side: Side, from: Source) -> Lead {
        MODELS[self.model_in(side)].leads(from.run).into_iter().take_while(|lead| *lead < from.lead).last().unwrap_or(Lead::hours(0))
    }
}

/// Adds the times that an older run has to those of newer ones. Its quarter hours only go past the last of theirs: in between, each
/// step would switch from one run to the other and back.
fn fill_in<T>(times: &mut BTreeMap<i64, T>, older: impl Iterator<Item = (i64, T)>) {
    let reach = times.last_key_value().map(|last| *last.0);
    for (ms, from) in older.filter(|(ms, _)| ms % HOUR_MS == 0 || reach.is_none_or(|reach| *ms > reach)) {
        times.entry(ms).or_insert(from);
    }
}

/// Where a time sits between the first step and the last, from 0 to 1.
pub fn along_steps(steps: &[Step], ms: i64) -> f32 {
    match steps {
        [first, .., last] => (ms - first.ms) as f32 / (last.ms - first.ms) as f32,
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forecast::feed::{Looked, Update};
    use crate::forecast::field::Field;
    use crate::forecast::runs::Fault;
    use crate::forecast::view::tests::*;
    use crate::forecast::view::{BAD_MS, Kept, Status};

    #[test]
    fn each_hour_comes_from_the_newest_run_that_has_it() {
        let mut f = forecast(vec![Listed { run: run(0), leads: hours([1, 2]) }, Listed { run: run(-1), leads: hours(1..=5) }]);
        let from = |f: &Forecast, now| f.steps(now).iter().map(|s| ((s.ms - NOON) / HOUR_MS, s.source(Side::Left).unwrap().run == run(0))).collect::<Vec<_>>();
        assert_eq!(from(&f, NOON + 1), [(1, true), (2, true), (3, false), (4, false)]);
        assert_eq!(from(&f, NOON + HOUR_MS), [(2, true), (3, false), (4, false)], "an hour that has come isn't a forecast");
        // A damaged file gives way to the run before, and an hour no run has is left out.
        f.hear(Update::Bad(f.frame(0, hour(run(0), 2)), Fault::Damaged), NOON, ONCE);
        f.hear(Update::Bad(f.frame(0, hour(run(-1), 5)), Fault::Damaged), NOON, ONCE);
        assert_eq!(from(&f, NOON + 1), [(1, true), (2, false), (3, false)]);
        f.tidy(NOON + BAD_MS);
        assert_eq!(from(&f, NOON + 1).len(), 4, "it's worth another try later");
    }

    #[test]
    fn the_time_chosen_stays_as_runs_and_models_change() {
        let mut f = forecast(vec![Listed { run: run(-6), leads: hours(1..=48) }]);
        assert_eq!(f.step(NOON).unwrap().ms, NOON + HOUR_MS, "it opens on the next hour");
        f.at = Some(NOON + 10 * HOUR_MS);
        f.hear(Update::Runs(0, vec![Listed { run: run(0), leads: hours([1, 2]) }, Listed { run: run(-6), leads: hours(1..=48) }], Looked::Through), NOON, ONCE);
        assert_eq!(f.step(NOON), Some(step(run(-6), 16)));
        f.model = model("ifs");
        assert_eq!(f.step(NOON), None);
        f.runs[f.model] = vec![Listed { run: run(0), leads: hours([3, 6, 9, 12]) }];
        assert_eq!(hour_shown(&f, NOON), 9, "the nearest it has");
        f.runs[f.model] = vec![Listed { run: run(0), leads: hours([9, 10]) }];
        assert_eq!(hour_shown(&f, NOON), 10);
    }

    #[test]
    fn hours_without_the_field_are_left_out() {
        let blend = model("nbm");
        let mut f = Forecast::kept(&Kept { model: "nbm".into(), field: Field::Temperature });
        f.runs[blend] = vec![Listed { run: run(0), leads: hours(1..=12) }];
        assert_eq!(f.steps(NOON).len(), 12);
        f.at = Some(NOON + 7 * HOUR_MS);
        f.chosen = Field::Precipitation;
        assert!(
            f.steps(NOON).iter().all(|step| MODELS[blend].has(run(0), step.source(Side::Left).unwrap().lead, Field::Precipitation)) && f.steps(NOON).len() < 12
        );
        assert_eq!(hour_shown(&f, NOON), 6);
    }

    #[test]
    fn a_newer_run_beats_a_finer_one_and_finer_files_beat_the_rest() {
        let mut f = forecast(vec![
            Listed { run: run(0), leads: hours([1, 2]) },
            Listed { run: run(-1).finer(), leads: hours([2, 3, 4]) },
            Listed { run: run(-1), leads: hours(1..=5) },
        ]);
        let from = |f: &Forecast| f.steps(NOON).iter().map(|s| s.source(Side::Left).unwrap()).collect::<Vec<_>>();
        assert_eq!(from(&f), [hour(run(0), 1), hour(run(0), 2), hour(run(-1).finer(), 4), hour(run(-1), 5)]);
        // A damaged finer file gives way to the same run's other.
        f.hear(Update::Bad(f.frame(0, hour(run(-1).finer(), 4)), Fault::Damaged), NOON, ONCE);
        assert_eq!(from(&f)[2], hour(run(-1), 4));
        // The coarser picture stays up until the finer one is here.
        f.runs[0].insert(0, Listed { run: run(0).finer(), leads: hours([1, 2]) });
        f.keep(f.frame(0, hour(run(0), 1)), picture(Field::Radar, run(0), 1), NOON, ONCE);
        let step = f.step(NOON).unwrap();
        assert_eq!((step.source(Side::Left).unwrap().run, f.picture_in(Side::Left, &step).unwrap().run), (run(0).finer(), run(0)));
        f.keep(f.frame(0, hour(run(0).finer(), 1)), picture(Field::Radar, run(0).finer(), 1), NOON, ONCE);
        assert_eq!(f.picture_in(Side::Left, &step).unwrap().run, run(0).finer());
    }

    #[test]
    fn scrubbing_goes_by_time_not_by_step() {
        let steps = [3, 6, 12, 15].map(|hour| step(run(0), hour));
        assert_eq!(steps.map(|s| along_steps(&steps, s.ms)), [0.0, 0.25, 0.75, 1.0]);
        assert_eq!((along_steps(&steps[..1], NOON), along_steps(&[], NOON)), (0.0, 0.0));
    }

    #[test]
    fn halves_are_always_for_the_same_time_and_one_goes_on_alone_past_the_others_end() {
        let mut f = pair(Field::Temperature, [("hrrr", vec![listed(-1, 1..=7)]), ("ifs", vec![listed(-6, (3..=18).step_by(3))])]);
        let both = [Some(-1), Some(-6)];
        assert_eq!(times(&f), [(3, both), (6, both), (9, [None, Some(-6)]), (12, [None, Some(-6)])], "never 5 PM beside 6 PM");
        for step in f.steps(NOON) {
            assert!(step.from.iter().flatten().all(|from| from.run.at(from.lead) == step.ms));
        }
        f.at = Some(NOON + 12 * HOUR_MS);
        assert_eq!(f.status_in(Side::Left, NOON), Status::Ended(NOON + 6 * HOUR_MS));
        assert_eq!(f.status_in(Side::Right, NOON), Status::Loading);
        let before = f.steps(NOON);
        f.focus_on(Side::Right);
        assert_eq!((f.steps(NOON), f.model().id()), (before, "ifs"), "the timeline doesn't depend on the focus");
        // Until the other's runs are known, the first has the timeline to itself.
        f.runs[model("ifs")].clear();
        assert_eq!(times(&f).len(), 6);
        assert_eq!(f.status_in(Side::Right, NOON), Status::Loading);
    }

    #[test]
    fn totals_side_by_side_start_at_the_same_time() {
        let hrrr = || vec![listed(-1, 1..=18), listed(-6, 1..=48)];
        let mut f = pair(Field::Precipitation, [("hrrr", hrrr()), ("gfs", vec![listed(-6, 1..=20), listed(-12, 1..=50)])]);
        let times = times(&f);
        assert_eq!(times[0], (1, [Some(-6); 2]), "not the HRRR's newest run, which has five hours' less rain");
        assert!(times.iter().filter(|time| time.1.iter().all(Option::is_some)).all(|time| time.1[0] == time.1[1]));
        // Nor does a picture of another run stand in.
        let step = f.step(NOON).unwrap();
        f.keep(f.frame(0, hour(run(-1), 2)), picture(Field::Precipitation, run(-1), 2), NOON, ONCE);
        assert!(f.picture_in(Side::Left, &step).is_none());
        f.chosen = Field::Temperature;
        assert_eq!(f.step(NOON).unwrap().from[0].unwrap().run, run(-1), "which other fields do come from");

        let mut f = pair(Field::Precipitation, [("hrrr", vec![listed(-1, 1..=18)]), ("gfs", vec![listed(-6, 1..=20)])]);
        assert_eq!((f.steps(NOON).len(), f.status_in(Side::Left, NOON)), (0, Status::Loading), "older runs may yet turn up");
        f.hear(Update::Matched([model("hrrr"), model("gfs")]), NOON, ONCE);
        assert_eq!(f.status_in(Side::Left, NOON), Status::Unmatched);
    }

    #[test]
    fn finer_files_pair_with_a_run_that_started_with_them() {
        // Two of the Euro's finer hours are out, and all of its others.
        let euro = || vec![Listed { run: run(-6).finer(), leads: hours([9, 12]) }, Listed { run: run(-6), leads: hours((3..=30).step_by(3)) }];
        for flip in [false, true] {
            let models = [("ifs", euro()), ("gfs", vec![listed(-6, 1..=30)])];
            let f = pair(
                Field::Precipitation,
                if flip {
                    {
                        let [a, b] = models;
                        [b, a]
                    }
                } else {
                    models
                },
            );
            let side = if flip { Side::Right } else { Side::Left };
            let runs: Vec<_> = f.steps(NOON).iter().map(|s| s.source(side).unwrap()).map(|from| (from.run.fine, from.lead.in_hours())).collect();
            assert_eq!(runs[..4], [(true, 9), (true, 12), (false, 15), (false, 18)]);
            assert_eq!(runs.len(), 8);
        }
    }

    #[test]
    fn a_field_that_only_comes_hourly_keeps_to_the_hours() {
        let mut f = forecast(vec![quarters(0, 2, 4)]);
        assert_eq!(minutes(&f), [15, 30, 45, 60, 75, 90, 105, 120, 180, 240]);
        f.at = Some(NOON + 75 * 60_000);
        for field in [Field::Cape, Field::Helicity, Field::Pressure, Field::Snowfall, Field::Smoke] {
            f.chosen = field;
            assert_eq!(minutes(&f), [60, 120, 180, 240], "{field:?}");
            assert_eq!(hour_shown(&f, NOON), 1);
        }
        f.chosen = Field::Wind;
        assert_eq!(f.step(NOON).unwrap().ms, NOON + 75 * 60_000, "the time chosen is kept");
    }

    #[test]
    fn beside_a_model_with_only_hours_there_are_only_hours() {
        for field in [Field::Temperature, Field::Precipitation] {
            let f = pair(field, [("hrrr", vec![quarters(0, 18, 18)]), ("gfs", vec![listed(0, 1..=20)])]);
            assert_eq!(minutes(&f), (1..=20).map(|hour| hour * 60).collect::<Vec<_>>());
            let f = pair(field, [("hrrr", vec![quarters(0, 18, 18)]), ("rrfs", vec![quarters(0, 18, 18)])]);
            assert_eq!(minutes(&f).len(), 72);
        }
        // Only one of these two has quarters for snow.
        let f = pair(Field::Snowfall, [("hrrr", vec![quarters(0, 18, 18)]), ("rrfs", vec![quarters(0, 18, 18)])]);
        assert_eq!(minutes(&f).len(), 18);
    }

    #[test]
    fn an_older_runs_quarters_never_take_turns_with_a_newer_runs_hours() {
        // The newest run's third hour came out before its quarters.
        let runs = || vec![quarters(0, 2, 3), quarters(-6, 18, 48)];
        for f in [forecast(runs()), pair(Field::Precipitation, [("hrrr", runs()), ("rrfs", runs())])] {
            let steps = f.steps(NOON);
            let newest = steps.iter().take_while(|step| step.source(Side::Left).unwrap().run == run(0)).count();
            assert_eq!(minutes(&f)[newest - 2..newest + 2], [120, 180, 195, 210]);
            assert!(steps[newest..].iter().all(|step| step.source(Side::Left).unwrap().run == run(-6)));
        }
    }
}
