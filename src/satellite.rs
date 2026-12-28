//! Satellite clouds, under the radar: infrared, water vapor, visible, and two that combine them.
//!
//! The pictures come from the GOES satellites' own files, which NOAA puts in public buckets about
//! three minutes after a scan begins, every five minutes, or every minute where a satellite is watching a
//! storm. Only the squares in view are fetched, and at no more detail than the screen can show. When the
//! files can't be had, NOAA's nowCOAST stands in with coarser pictures.

mod alone;
mod drift;
mod example;
pub mod feed;
pub mod goes;
mod hdf5;
pub mod kind;
pub mod nowcoast;
mod picture;
mod plan;
mod shown;
mod status;
mod sunlight;

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::mpsc::Sender;

use crate::State;
use crate::geo::Camera;
use crate::recovery::now_ms;

pub use alone::STEP_MS as CLOUD_STEP_MS;
pub use drift::Drift;
pub use example::{example, example_of};
use feed::{Ask, Update, Want};
use goes::StormBox;
use kind::{Kind, NO_DATA};
use picture::Area;
pub use picture::{Codes, Ground, Layer, Origin, Picture, Sheet};
pub use plan::Plan;
pub use shown::{Onward, Shown};
pub use status::{Dark, Status};

/// The most pictures wanted at once. An hour has 13.
const MOST: usize = 16;
/// Pictures come about 3 minutes after they're taken, 10 for the whole disk, and sometimes more.
const EARLIER_MS: i64 = 20 * 60_000;
/// A picture from after the scan is no more than the gap between two, so that now never shows over then.
const LATER_MS: i64 = 5 * 60_000;
/// How long the map must be still before its clouds are fetched.
const SETTLE_SECONDS: f64 = 0.4;

#[derive(Default)]
pub struct Satellite {
    pictures: Vec<Arc<Picture>>,
    /// How the clouds moved between those next to each other.
    drifts: Vec<Arc<Drift>>,
    /// What the feed has finished fetching.
    done: Option<Want>,
    failing: bool,
    /// Someone looked at the clouds' own past hour, so it's kept up.
    looks_back: bool,
    /// The past hour isn't fetched unasked where the network is paid for by use.
    saves: bool,
    /// Someone saw how much the past hour is and wants it anyway.
    allowed: bool,
    /// The view when it last moved, and when that was.
    view: Option<(Camera, [f32; 2], f64)>,
    /// What the plan last asked for was found to serve.
    served: Option<(Camera, [f32; 2], Kind, bool)>,
    /// The boxes scanned every minute, once the feed has looked.
    boxes: Option<Vec<StormBox>>,
    /// What the feed was last told.
    asked: Ask,
    feed: Option<Sender<Ask>>,
    /// Counts what the feed has been told, so that it can drop a picture no one wants any more.
    told: Arc<AtomicU64>,
    /// The time on show, whose picture the feed fetches first.
    showing: Arc<AtomicI64>,
    /// The time a loop last showed the clouds at, and once it's paused, since when they've been coming to rest.
    rest: Option<(i64, Option<f64>)>,
    /// The time of the clouds on show when the loop began to play, and when that was.
    set_off: Option<(i64, f64)>,
}

impl Satellite {
    pub fn new(saves: bool) -> Self {
        Self { saves, ..Self::default() }
    }

    /// Lets go of everything the feed gave and was asked for by looking back, now that the clouds are off.
    fn clear(&mut self) {
        (self.pictures, self.drifts, self.done, self.failing) = (Vec::new(), Vec::new(), None, false);
        (self.boxes, self.served, self.looks_back, self.allowed) = (None, None, false, false);
    }
}

impl State {
    /// Shows a kind of picture, turning the clouds on.
    pub fn show_clouds(&mut self, kind: Kind) {
        self.layers.clouds = kind;
        self.layers.satellite |= !self.is_satellite_view();
        self.steer_satellite();
    }

    /// Goes on to the next kind of picture. With the clouds off, it brings back the last one.
    pub fn next_clouds(&mut self) {
        let kind = self.layers.clouds;
        self.show_clouds(if self.layers.satellite || self.is_satellite_view() { kind.next() } else { kind });
    }

    /// The layer is on. Over a forecast it stays hidden: no satellite has seen the hours to come.
    pub fn wants_clouds(&self) -> bool {
        self.is_satellite_view() || self.layers.satellite && !self.forecast.on
    }

    /// The time the clouds should match.
    fn clouds_ms(&self) -> i64 {
        self.shown_ms().or(self.playback.at).unwrap_or_else(now_ms)
    }

    /// The time they say how old they are at: the scan's, or now for the newest by themselves.
    fn clouds_due_ms(&self) -> i64 {
        if self.clouds_lead() && self.is_at_newest() { now_ms() } else { self.clouds_ms() }
    }

    fn satellite_plan(&self) -> Option<&Plan> {
        match &self.satellite.asked {
            Ask::Show(want) => Some(&want.plan),
            _ => None,
        }
    }

    /// The feed can't fetch any more for now, though what it had may still show.
    pub fn are_clouds_failing(&self) -> bool {
        self.satellite.failing
    }

    /// Tells the feed what the view needs now, if that has changed. Cheap enough to call every frame.
    pub fn steer_satellite(&mut self) {
        // Made-up clouds stand in for the feed's.
        if self.staged {
            return;
        }
        self.satellite.showing.store(self.clouds_due_ms(), Ordering::Relaxed);
        self.follow_clouds_view();
        let ask = self.satellite_ask();
        if ask == self.satellite.asked {
            return;
        }
        if ask == Ask::Off {
            self.satellite.clear();
        }
        self.satellite.asked = ask.clone();
        self.tell_satellite(ask);
    }

    /// Notes when the map last moved, and that what was asked of the past was asked of another view.
    fn follow_clouds_view(&mut self) {
        let (camera, size) = (self.camera, self.size);
        if self.satellite.view.is_some_and(|(c, s, _)| (c, s) == (camera, size)) {
            return;
        }
        let in_the_past = !self.is_at_newest() || self.is_playing();
        self.satellite.view = Some((camera, size, self.now));
        // An hour of every view on the way would be a lot to ask for.
        self.satellite.looks_back &= in_the_past;
        // Another view is another hour to fetch, but not in the middle of a loop.
        self.satellite.allowed &= self.satellite.looks_back || in_the_past;
    }

    fn satellite_ask(&mut self) -> Ask {
        if !self.wants_clouds() {
            // Behind rainfall or a forecast they wait, to be back at once.
            return if self.layers.radar { Ask::Off } else { Ask::Paused };
        }
        if self.is_resting() || !self.is_online() || self.size[0] == 0.0 {
            return Ask::Paused;
        }
        // The past is fetched once someone looks at it.
        let looping = !self.is_at_newest() || self.is_playing() || self.satellite.looks_back;
        if looping && self.holds_cloud_hour() && !self.is_at_newest() {
            return Ask::Paused;
        }
        let looping = looping && !self.holds_cloud_hour();
        let Some(plan) = self.clouds_plan(looping) else { return Ask::Paused };
        let times = if self.clouds_lead() {
            Self::cloud_hour(looping)
        } else if looping {
            self.times()
        } else {
            self.shown_ms().into_iter().collect()
        };
        Ask::Show(Want { plan, times })
    }

    /// The plan last asked for while it still does or the map still moves, or else another.
    fn clouds_plan(&mut self, looping: bool) -> Option<Plan> {
        let settled = self.satellite.view.is_some_and(|(.., since)| self.now - since >= SETTLE_SECONDS);
        let need = (self.camera, self.size, self.layers.clouds, looping);
        let (camera, size, kind, _) = need;
        let boxes = self.satellite.boxes.as_deref().unwrap_or_default();
        let had = self.satellite_plan().filter(|plan| plan.kind == kind);
        let had = had.filter(|plan| !settled || self.satellite.served == Some(need) || plan.serves(camera, size, kind, looping, boxes));
        let plan = had.cloned().or_else(|| Plan::around(camera, size, kind, looping, boxes))?;
        if settled {
            self.satellite.served = Some(need);
        }
        Some(plan)
    }

    /// Has the feed try now, whatever it was waiting for.
    pub fn retry_satellite(&self) {
        self.tell_satellite(Ask::Again);
    }

    fn tell_satellite(&self, ask: Ask) {
        self.satellite.told.fetch_add(1, Ordering::Relaxed);
        if let Some(feed) = &self.satellite.feed {
            feed.send(ask).ok();
        }
    }

    fn hear_satellite(&mut self, update: Update) {
        // One sent before the layer went off.
        if !(self.layers.satellite || self.clouds_lead()) || self.staged {
            return;
        }
        match update {
            Update::Pictures(pictures, done) => (self.satellite.pictures, self.satellite.done, self.satellite.failing) = (pictures, done, false),
            Update::Drifts(drifts) => self.satellite.drifts = drifts,
            Update::Boxes(boxes) => {
                (self.satellite.boxes, self.satellite.served) = (Some(boxes), None);
                // A map that's still moving says so again with its next frame.
                if let Some((.., since)) = &mut self.satellite.view {
                    *since = f64::MIN;
                }
                self.steer_satellite();
            }
            Update::Offline => self.satellite.failing = true,
        }
    }
}

/// Whether a picture shows the sky much as it was at a time.
fn fits(picture_ms: i64, ms: i64) -> bool {
    (-LATER_MS..=EARLIER_MS).contains(&(ms - picture_ms))
}

#[cfg(test)]
pub mod tests {
    use rune::{NetworkKind, NetworkStatus, Tx};

    use super::*;
    use crate::geo::Point;
    use goes::{Bird, Window};

    pub const SIZE: [f32; 2] = [1280.0, 820.0];
    pub const MINUTE: i64 = 60_000;

    pub fn over(lat: f64, lon: f64, zoom: f64) -> Camera {
        Camera { center: Point::from_lat_lon(lat, lon), zoom }
    }

    pub fn norman() -> Camera {
        over(35.3, -97.3, 16.0)
    }

    pub fn plan(camera: Camera) -> Plan {
        Plan::around(camera, SIZE, Kind::Infrared, false, &[]).unwrap()
    }

    /// The same code everywhere the satellites' part of a plan reaches.
    pub fn filled(minute: i64, plan: &Plan, code: u16) -> Arc<Picture> {
        let sheet = |w: &Window| Sheet::new(Layer::Main, Ground::Sky(*w), Codes::Deep(vec![code; w.cols * w.rows]));
        Arc::new(Picture { ms: minute * MINUTE, plan: plan.clone(), origin: Origin::Files, rough: false, sheets: plan.windows.iter().map(sheet).collect() })
    }

    pub fn picture(minute: i64, plan: &Plan) -> Arc<Picture> {
        filled(minute, plan, 100)
    }

    /// Over a radar with a scan at minute 100, the layer on and the map still.
    pub fn watching() -> State {
        let mut s = State::new();
        (s.size, s.camera, s.now) = (SIZE, norman(), 10.0);
        let mut scan = crate::rotation::example(crate::rotation::Spot { ground_m: 62_000.0, bearing: 228.0 }, 100 * MINUTE);
        scan.start_ms = 100 * MINUTE;
        s.show_example(scan, norman());
        s.product = crate::Product::Velocity;
        assert_eq!(s.shown_ms(), Some(100 * MINUTE));
        s.toggle_layer(crate::layers::Layer::Satellite);
        s
    }

    pub fn wanted(s: &State) -> Option<Want> {
        if let Ask::Show(want) = &s.satellite.asked { Some(want.clone()) } else { None }
    }

    #[test]
    fn nothing_is_asked_for_while_the_map_moves() {
        let mut s = watching();
        let first = wanted(&s).unwrap();
        s.camera = over(40.0, -80.0, 16.0);
        s.steer_satellite();
        s.now += 0.2;
        s.steer_satellite();
        assert_eq!(wanted(&s).unwrap().plan, first.plan);
        s.now += 0.3;
        s.steer_satellite();
        assert_ne!(wanted(&s).unwrap().plan, first.plan);
    }

    #[test]
    fn the_next_kind_comes_round_and_turns_the_layer_on() {
        let mut s = watching();
        s.toggle_layer(crate::layers::Layer::Satellite);
        s.next_clouds();
        assert_eq!((s.layers.satellite, s.layers.clouds), (true, Kind::Infrared), "the last one comes back first");
        for kind in [Kind::WaterVapor, Kind::StormTops, Kind::TrueColor, Kind::Visible, Kind::Infrared] {
            s.next_clouds();
            assert_eq!((s.layers.clouds, wanted(&s).unwrap().plan.kind), (kind, kind));
        }
        let told = s.satellite.told.load(Ordering::Relaxed);
        s.show_clouds(Kind::Infrared);
        assert_eq!(s.satellite.told.load(Ordering::Relaxed), told, "nothing new was asked for");
        s.show_clouds(Kind::Visible);
        assert!(s.satellite.told.load(Ordering::Relaxed) > told, "so the feed drops what it was fetching");
    }

    #[test]
    fn the_feed_rests_when_the_layer_is_off_or_the_network_is_gone() {
        let mut s = watching();
        assert!(wanted(&s).is_some());
        s.on_network(NetworkStatus::OFFLINE, &mut Tx::default());
        s.steer_satellite();
        assert_eq!((&s.satellite.asked, s.satellite_status()), (&Ask::Paused, Some(Status::Offline)));
        s.on_network(NetworkStatus::online_with(NetworkKind::Wifi), &mut Tx::default());
        s.steer_satellite();
        assert!(wanted(&s).is_some());
        s.toggle_layer(crate::layers::Layer::Satellite);
        assert_eq!((&s.satellite.asked, s.satellite_status()), (&Ask::Off, None));
        s.hear_satellite(Update::Pictures(vec![picture(100, &plan(norman()))], None));
        assert!(s.satellite.pictures.is_empty(), "one on its way when the layer went off");
    }

    #[test]
    fn a_box_over_the_view_is_used_once_found_and_let_go_when_it_moves() {
        let mut s = watching();
        s.satellite.pictures = vec![picture(98, &wanted(&s).unwrap().plan)];
        assert!(!s.is_satellite_settled(), "there may be a fresher one");
        s.camera = over(35.3, -97.3, 18.0);
        s.now += 1.0;
        s.steer_satellite();
        s.now += 1.0;
        s.steer_satellite();
        // However lately the map moved.
        s.camera = over(35.3, -97.2, 18.0);
        s.steer_satellite();
        // A box around Norman, from where GOES-East sees it.
        let [x, y] = Bird::East.sees(norman().center).unwrap();
        let at = [(x + 0.151_872) / 14e-6 - 1000.0, (0.151_872 - y) / 14e-6 - 1000.0].map(|v| v as u16);
        s.hear_satellite(Update::Boxes(vec![StormBox { bird: Bird::East, number: 1, at }]));
        assert!(wanted(&s).unwrap().plan.is_of_a_storm());
        s.hear_satellite(Update::Boxes(Vec::new()));
        assert!(!wanted(&s).unwrap().plan.is_of_a_storm());
        s.toggle_layer(crate::layers::Layer::Satellite);
        assert_eq!(s.satellite.boxes, None, "they're looked for again next time");
    }
}
