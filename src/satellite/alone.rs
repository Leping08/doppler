//! The clouds' own hour, for the satellite's own view, where no scan says which pictures to show.

use super::{Area, Ask, NO_DATA, Picture, Plan, State};
use crate::History;
use crate::feed::HISTORY_SECONDS;
use crate::limits::SQUARE_BYTES;
use crate::playback::Ending;
use crate::recovery::now_ms;

/// The satellites scan the lower 48 states this often.
pub const STEP_MS: i64 = 5 * 60_000;
const STEPS: i64 = 12;

impl State {
    /// The clouds aren't there to go with the radar, so the loop is theirs.
    pub fn clouds_lead(&self) -> bool {
        !self.layers.radar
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
        if self.has_cloud_hour() {
            History::Complete
        } else if self.satellite.failing || !self.is_online() {
            History::Failed
        } else if self.wants_cloud_hour() {
            History::Loading
        } else {
            // Nothing is on its way until someone looks at the past.
            History::Complete
        }
    }

    /// Has the past hour fetched, now that someone looks at it.
    pub fn look_back(&mut self) {
        self.satellite.looks_back = self.clouds_lead();
        self.steer_satellite();
    }

    /// The past hour is more than someone on mobile data may want to pay for, so it waits for them to say.
    pub fn holds_cloud_hour(&self) -> bool {
        self.satellite.saves && !self.satellite.allowed && self.machine.pays_by_use()
    }

    /// About how many megabytes the past hour of clouds over this view takes to fetch.
    pub fn cloud_hour_mb(&self) -> usize {
        let times = Self::cloud_hour(true);
        let boxes = self.satellite.boxes.as_deref().unwrap_or_default();
        let Some(plan) = Plan::around(self.camera, self.size, self.layers.clouds, true, boxes) else { return 1 };
        let pictures = plan.most(&times).min(times.len());
        (plan.squares(&times) * pictures * SQUARE_BYTES).div_ceil(1_000_000).max(1)
    }

    /// Goes ahead with the past hour, on mobile data too.
    pub fn allow_cloud_hour(&mut self) {
        self.satellite.allowed = true;
    }

    /// Playing waits for something to play. A loop that goes through only once waits for all of it.
    pub fn awaits_clouds(&self) -> bool {
        let once = self.playback.pace.ending == Ending::Stop && self.is_at_newest();
        self.clouds_lead() && self.cloud_history() == History::Loading && (once || self.cloud_times().len() < 2)
    }

    /// Where the timeline ends, given the newest picture that's here. While the hour loads around a past time on show, newer
    /// ones are still to come.
    pub fn cloud_end(&self, newest: i64) -> i64 {
        let whole = self.is_at_newest() || self.is_playing() || self.has_cloud_hour();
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
    use crate::menus::Open;
    use crate::satellite::feed::{Update, Want};
    use crate::satellite::kind::Kind;
    use crate::satellite::tests::{MINUTE, filled, over};
    use crate::satellite::{Drift, Status};

    /// The clouds alone over Oklahoma, with no radar ever heard from, and the minute their newest picture was taken.
    fn alone() -> (State, i64) {
        let mut s = State::new();
        (s.size, s.camera, s.now) = ([1280.0, 820.0], over(35.3, -97.3, 16.0), 10.0);
        s.radar.link = crate::Link::Offline;
        s.show_satellite();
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

    #[test]
    fn on_mobile_data_the_past_hour_waits_until_its_size_was_seen_and_play_pressed() {
        let (mut s, minute) = alone();
        s.satellite.saves = true;
        s.on_network(rune::NetworkStatus::new(true, true, false, rune::NetworkKind::Cellular), &mut Tx::default());
        s.look_back();
        assert!(want(&s).times.is_empty(), "looking isn't asking");
        s.toggle_play(&mut Tx::default());
        assert!(!s.is_playing() && s.is_open(Open::Hour), "its size comes first");
        assert!((2..160).contains(&s.cloud_hour_mb()), "{} MB", s.cloud_hour_mb());
        s.close_menu();
        s.playback.at = Some((minute - 30) * MINUTE);
        s.steer_satellite();
        assert_eq!(s.satellite.asked, Ask::Paused, "nothing older is fetched");
        s.show_newest();
        s.allow_cloud_hour();
        s.toggle_play(&mut Tx::default());
        s.steer_satellite();
        assert!(s.is_playing() && want(&s).times.len() > 12);

        // Where it costs nothing there's nothing to ask.
        let (mut s, _) = alone();
        s.satellite.saves = true;
        s.toggle_play(&mut Tx::default());
        assert!(s.is_playing() && s.open.is_none() && want(&s).times.len() > 12);
    }

    /// Long enough for a loop to look again whether it has begun.
    const LOOP: f64 = 2.0;

    /// As one more frame is drawn, some seconds later.
    fn wait(s: &mut State) {
        s.now += LOOP;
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

    /// An hour of pictures ten minutes apart, playing from its first, with how the clouds moved between them.
    fn playing() -> (State, i64) {
        let (mut s, minute) = alone();
        s.look_back();
        let whole = want(&s);
        let pictures: Vec<_> = (0..=6).rev().map(|i| filled(minute - i * 10, &whole.plan, 100)).collect();
        let drifts = pictures.windows(2).map(|two| Drift::between(&two[0], &two[1]).unwrap().into()).collect();
        s.hear_satellite(Update::Pictures(pictures, Some(whole)));
        s.hear_satellite(Update::Drifts(drifts));
        s.toggle_play(&mut Tx::default());
        s.play_loop();
        (s, (minute - 60) * MINUTE)
    }

    #[test]
    fn clouds_alone_glide_from_picture_to_picture_and_their_hour_takes_as_long_however_few_there_are() {
        let (mut s, first) = playing();
        let start = s.now;
        assert_eq!(s.gliding_ms(), Some(first));
        let stay = s.playback.next_frame.unwrap() - start;
        assert!((stay - 0.32).abs() < 1e-9, "twice as long as for five minutes: {stay}");
        s.now += stay / 2.0;
        assert!(!s.play_loop() && s.rest_clouds(), "each picture of the screen moves them on");
        assert!((s.gliding_ms().unwrap() - first - 5 * MINUTE).abs() < 1000);
        assert!((s.shown_clouds().unwrap().onward.unwrap().share - 0.5).abs() < 0.01);
        assert!(matches!(s.satellite_status(), Some(Status::Shown { between: true, .. })));
        assert!(crate::ui::about_clouds(&s).0.contains("stimated between pictures"));
        // At the end they rest on the newest picture, and don't run back through the hour to start over.
        while !s.is_at_newest() {
            s.now = s.playback.next_frame.unwrap();
            s.play_loop();
        }
        assert!((s.now - start - stay * 6.0).abs() < 1e-6);
        assert!(s.gliding_ms().is_none() && !s.rest_clouds() && s.shown_clouds().unwrap().onward.is_none());
    }

    #[test]
    fn clouds_alone_that_are_paused_come_to_rest_on_the_nearest_picture() {
        for (share, minutes) in [(0.3, 0), (0.7, 10)] {
            let (mut s, first) = playing();
            s.now += 0.32 * share;
            s.rest_clouds();
            let before = s.shown_clouds().unwrap().onward.unwrap().share;
            s.toggle_play(&mut Tx::default());
            assert!(s.rest_clouds() && (s.shown_clouds().unwrap().onward.unwrap().share - before).abs() < 0.01, "with no jump");
            assert_eq!(s.playback.at, Some(first + minutes * MINUTE));
            s.now += 1.0;
            s.rest_clouds();
            assert!(!s.rest_clouds() && shown_is(&s, first + minutes * MINUTE));
        }
    }

    #[test]
    fn clouds_alone_go_on_from_where_they_are_when_they_set_off_and_when_the_speed_changes() {
        let (mut s, first) = playing();
        s.step(1);
        let at = s.playback.at.unwrap();
        s.now += 1.0;
        s.rest_clouds();
        s.toggle_play(&mut Tx::default());
        s.play_loop();
        s.now += 1.0 / 60.0;
        s.rest_clouds();
        let gone = s.satellite.rest.unwrap().0 - at;
        assert!(at > first && (0..MINUTE).contains(&gone), "{gone}");
        s.now += 0.1;
        let before = s.gliding_ms().unwrap();
        s.set_speed(crate::playback::Speed::ALL[crate::playback::Speed::ALL.len() - 1]);
        assert!((s.gliding_ms().unwrap() - before).abs() < 1000);
    }

    #[test]
    fn clouds_alone_paused_while_the_hour_loads_rest_on_the_nearest_there_is() {
        let (mut s, minute) = alone();
        s.look_back();
        let whole = want(&s);
        s.toggle_play(&mut Tx::default());
        s.hear_satellite(Update::Pictures([40, 35, 30].map(|back| filled(minute - back, &whole.plan, 100)).into(), None));
        s.now += LOOP;
        s.play_loop();
        s.now = s.playback.next_frame.unwrap() - 0.11;
        let ms = s.gliding_ms().unwrap();
        s.toggle_play(&mut Tx::default());
        assert!(s.playback.at.is_some_and(|at| (at - ms).abs() <= 5 * MINUTE / 2), "{:?} {ms}", s.playback.at);
    }

    /// A real picture is on show, as it was taken.
    fn shown_is(s: &State, ms: i64) -> bool {
        s.shown_clouds().is_some_and(|c| c.onward.is_none() && c.picture.ms == ms)
    }

    #[test]
    fn a_loop_that_rocks_glides_back_as_it_came() {
        let (mut s, first) = playing();
        s.playback.pace.ending = Ending::Rock;
        while !s.is_at_newest() {
            s.now = s.playback.next_frame.unwrap();
            s.play_loop();
        }
        let newest = first + 60 * MINUTE;
        assert_eq!(s.gliding_ms(), Some(newest), "it rests first");
        s.now = s.playback.next_frame.unwrap() - 0.16;
        assert!((s.gliding_ms().unwrap() - (newest - 5 * MINUTE)).abs() < 1000);
        s.now = s.playback.next_frame.unwrap();
        s.play_loop();
        assert!((s.gliding_ms().unwrap() - (newest - 10 * MINUTE)).abs() < 1000);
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
                assert!(!s.is_playing() && s.is_at_newest());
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
