//! The clouds' own hour, for when the radar is off and no scan says which pictures to show.

use super::{Area, Ask, NO_DATA, Picture, State};
use crate::History;
use crate::feed::HISTORY_SECONDS;
use crate::playback::Ending;
use crate::recovery::now_ms;

/// The satellites scan the lower 48 states this often.
const STEP_MS: i64 = 5 * 60_000;
const STEPS: i64 = 12;

impl State {
    /// The clouds are on and the radar isn't, so the loop is theirs.
    pub(super) fn clouds_lead(&self) -> bool {
        self.layers.satellite && !self.layers.radar
    }

    /// When each picture of the past hour was taken, oldest first. Like the radar's, the loop fills in as they come.
    pub fn cloud_times(&self) -> Vec<i64> {
        if !self.clouds_lead() {
            return Vec::new();
        }
        let plan = self.satellite_plan();
        let of_kind = || self.satellite.pictures.iter().filter(|p| p.plan.kind == self.layers.clouds);
        let ours = |p: &Picture| Some(&p.plan) == plan;
        // Those of the view before this one stand in until the hour is here, if they show any of it.
        let shows_some = |p: &Picture| Area::of(self.camera, self.size).sample(5).any(|at| p.at(at) != NO_DATA);
        let stands_in = !self.has_cloud_hour() && of_kind().find(|p| !ours(p)).is_some_and(|p| shows_some(p));
        let mut times: Vec<i64> = of_kind().filter(|p| stands_in || ours(p)).map(|p| p.ms).collect();
        times.sort_unstable();
        times.dedup();
        let newest = times.last().copied().unwrap_or_default();
        // No two scans are quite the same time apart.
        times.retain(|ms| newest - ms < HISTORY_SECONDS * 1000 + STEP_MS / 2);
        times
    }

    /// The picture on show, by when it was taken.
    pub fn shown_cloud_ms(&self) -> Option<i64> {
        let times = self.cloud_times();
        self.playback.at.and_then(|at| times.iter().copied().find(|ms| *ms >= at)).or(times.last().copied())
    }

    /// Everything the feed can give of the past hour is here.
    fn has_cloud_hour(&self) -> bool {
        let done = self.satellite.done.as_ref().filter(|done| done.times.len() > 1);
        done.is_some_and(|done| self.satellite_plan() == Some(&done.plan))
    }

    /// The feed was asked for the past hour, not only the newest picture.
    fn wants_cloud_hour(&self) -> bool {
        matches!(&self.satellite.asked, Ask::Show(want) if want.times.len() > 1)
    }

    pub fn cloud_history(&self) -> History {
        match () {
            _ if self.has_cloud_hour() => History::Complete,
            _ if self.satellite.failing || !self.online() => History::Failed,
            _ if self.wants_cloud_hour() => History::Loading,
            // Nothing is on its way until someone looks at the past.
            _ => History::Complete,
        }
    }

    /// Has the past hour fetched, now that someone looks at it.
    pub fn look_back(&mut self) {
        self.satellite.looks_back = self.clouds_lead();
        self.steer_satellite();
    }

    /// Playing waits for something to play. A loop that goes through only once waits for all of it.
    pub fn awaits_clouds(&self) -> bool {
        let once = self.playback.pace.ending == Ending::Stop && self.at_newest();
        self.clouds_lead() && self.cloud_history() == History::Loading && (once || self.cloud_times().len() < 2)
    }

    /// Where the timeline ends, given the newest picture that's here. While the hour loads around a past time on show, newer
    /// ones are still to come.
    pub fn cloud_end(&self, newest: i64) -> i64 {
        let whole = self.at_newest() || self.is_playing() || self.has_cloud_hour();
        if !self.clouds_lead() || whole { newest } else { newest.max(now_ms() - 2 * STEP_MS) }
    }

    /// The times to ask the feed for, by the clock, so that a new picture is noticed when it comes. With none, the newest
    /// will do.
    pub(super) fn cloud_hour(looping: bool) -> Vec<i64> {
        let last = now_ms().div_euclid(STEP_MS) * STEP_MS;
        // The newest picture can be a step or two behind the clock.
        if looping { (0..=STEPS + 1).rev().map(|back| last - back * STEP_MS).collect() } else { Vec::new() }
    }
}

#[cfg(test)]
mod tests {
    use rune::Tx;

    use super::*;
    use crate::command::Command;
    use crate::layers::Layer;
    use crate::satellite::Status;
    use crate::satellite::feed::{Update, Want};
    use crate::satellite::kind::Kind;
    use crate::satellite::tests::{MINUTE, filled, over};

    /// The clouds alone over Oklahoma, with no radar ever heard from, and the minute their newest picture was taken.
    fn alone() -> (State, i64) {
        let mut s = State::new();
        (s.size, s.camera, s.now) = ([1280.0, 820.0], over(35.3, -97.3, 16.0), 10.0);
        (s.layers.radar, s.radar.link) = (false, crate::Link::Offline);
        s.toggle_layer(Layer::Satellite);
        let minute = now_ms() / MINUTE - 6;
        hear(&mut s, &[minute]);
        (s, minute)
    }

    fn want(s: &State) -> Want {
        if let Ask::Show(want) = &s.satellite.asked { want.clone() } else { panic!("nothing is asked for") }
    }

    fn hear(s: &mut State, minutes: &[i64]) {
        let want = want(s);
        let pictures = minutes.iter().map(|m| filled(*m, &want.plan, 100)).collect();
        s.hear_satellite(Update::Pictures(pictures, Some(want)));
    }

    #[test]
    fn clouds_load_and_say_their_age_with_no_radar_to_go_by() {
        let (s, minute) = alone();
        assert!(s.scan().is_none() && want(&s).times.is_empty(), "the newest will do");
        let Some(Status::Shown { ms, behind_ms: Some(behind), .. }) = s.satellite_status() else { panic!("they're on show") };
        assert!(ms == minute * MINUTE && (6 * MINUTE..8 * MINUTE).contains(&behind));
        assert_eq!(s.shown_ms(), Some(ms));
    }

    #[test]
    fn the_newest_clouds_stay_on_show_however_old_and_say_so() {
        let (mut s, minute) = alone();
        hear(&mut s, &[minute - 40]);
        let Some(Status::Shown { behind_ms: Some(behind), .. }) = s.satellite_status() else { panic!("they're on show") };
        assert!(behind >= 46 * MINUTE && s.clouds().is_some());
    }

    /// As one more frame is drawn, some seconds later.
    fn wait(s: &mut State) {
        s.now += 2.0;
        s.play_loop();
        s.steer_satellite();
    }

    #[test]
    fn the_past_hour_of_clouds_plays_by_the_pictures_there_are() {
        let (mut s, minute) = alone();
        assert!(s.can(Command::Play) && s.times().len() == 1 && s.history() == History::Complete, "nothing more was asked for");
        s.run(Command::StepBack, &mut Tx::default());
        assert!(want(&s).times.len() > 12 && s.history() == History::Loading, "the hour is fetched once someone looks at it");
        // One of them can't be had.
        let had = [60, 50, 40, 30, 10, 5, 0].map(|back| minute - back);
        hear(&mut s, &had);
        assert!(s.history() == History::Complete);
        assert_eq!(s.times(), had.map(|m| m * MINUTE));
        s.step(-3);
        assert_eq!(s.clouds().unwrap().ms, (minute - 30) * MINUTE);
        s.toggle_play(&mut Tx::default());
        s.play_loop();
        assert_eq!(s.clouds().unwrap().ms, (minute - 10) * MINUTE);
    }

    #[test]
    fn playing_never_shows_a_map_without_clouds_while_the_hour_loads() {
        for ending in Ending::ALL {
            let (mut s, minute) = alone();
            s.playback.pace.ending = ending;
            s.toggle_play(&mut Tx::default());
            let whole = want(&s);
            for so_far in 1..=13 {
                let pictures = (0..so_far).map(|i| filled(minute - i * 5, &whole.plan, 100)).collect();
                s.hear_satellite(Update::Pictures(pictures, (so_far == 13).then(|| whole.clone())));
                (0..3).for_each(|_| wait(&mut s));
                assert!(s.is_playing() && s.clouds().is_some() && s.times().len() == so_far as usize, "{ending:?} {so_far}");
            }
            if ending == Ending::Stop {
                assert!(s.frame_index() < 3, "it waited, so as to go through all of it");
                (0..13).for_each(|_| wait(&mut s));
                assert!(!s.is_playing() && s.at_newest());
            }
        }
    }

    #[test]
    fn the_past_hour_of_clouds_is_only_an_hour() {
        let (mut s, minute) = alone();
        s.look_back();
        // From before the Mac slept, and since.
        hear(&mut s, &[240, 235, 230, 60, 30, 0].map(|back| minute - back));
        assert_eq!(s.times(), [60, 30, 0].map(|back| (minute - back) * MINUTE));
    }

    #[test]
    fn another_kind_of_picture_or_another_radar_keeps_the_time_on_show() {
        let (mut s, minute) = alone();
        s.look_back();
        hear(&mut s, &[60, 45, 30, 15, 0].map(|back| minute - back));
        s.step(-2);
        let at = s.playback.at;
        assert_eq!(at, Some((minute - 30) * MINUTE));
        s.show_clouds(Kind::WaterVapor);
        assert!(s.times().is_empty() && s.playback.at == at);
        assert_eq!(s.clouds_ms(), at.unwrap());
        // The one on show comes first, and doesn't pass for the newest.
        let plan = want(&s).plan;
        s.hear_satellite(Update::Pictures(vec![filled(minute - 30, &plan, 100)], None));
        assert!((0.3..0.7).contains(&s.along(at.unwrap())), "{}", s.along(at.unwrap()));
        s.step(1);
        assert!(s.playback.at == at && s.clouds().is_some(), "there's nothing newer to go to yet");
        s.follow(crate::geo::site(if s.site.id == "KFWS" { "KTLX" } else { "KFWS" }).unwrap());
        assert_eq!(s.playback.at, at, "which radar is nearest makes no difference to clouds");
    }

    #[test]
    fn a_moved_map_fetches_the_hour_again_only_while_the_past_is_on_show() {
        let (mut s, minute) = alone();
        s.look_back();
        hear(&mut s, &[60, 30, 0].map(|back| minute - back));
        s.camera = over(35.3, -97.0, 16.0);
        s.steer_satellite();
        assert!(want(&s).times.is_empty());
        s.step(-1);
        s.camera = over(35.3, -97.3, 16.0);
        s.steer_satellite();
        assert!(want(&s).times.len() > 12);
    }

    #[test]
    fn trouble_with_the_clouds_is_said_while_the_last_ones_are_on_show() {
        let (mut s, _) = alone();
        assert!(!crate::ui::about_clouds(&s).1);
        s.hear_satellite(Update::Offline);
        let (words, trouble) = crate::ui::about_clouds(&s);
        assert!(trouble && words.contains("unavailable") && s.clouds().is_some() && s.history() == History::Failed);
        s.on_network(rune::NetworkStatus::OFFLINE, &mut Tx::default());
        assert!(crate::ui::about_clouds(&s).0.contains("ffline"));
    }
}
