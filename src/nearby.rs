//! The same ground from another radar: which ones see the middle of the view, and stepping
//! between them.

use crate::State;
use crate::geo::{self, Point, SITES, Site};
use crate::radar::LOWEST_TILT;
use crate::sweep::{BEAM_EARTH_M, Scan, same_tilt};

/// Farther out than this, even the lowest beam is over the top of most storms.
const REACH_M: f64 = 300_000.0;
/// The most radars to step through. Big cities have several airports' as well as the Weather Service's.
const MOST: usize = 8;
const CARD_SECONDS: f64 = 8.0;

/// A radar, and how it sees a spot.
#[derive(Clone, Copy)]
pub struct Radar {
    pub site: &'static Site,
    pub metres: f64,
    /// About how high above sea level its lowest beam passes over.
    pub beam_m: f64,
}

/// A round of the radars that see one spot. It lasts until the view moves.
pub struct Nearby {
    /// Decided once, so that the order holds while the user steps.
    pub ground: Point,
    /// Nearest first.
    pub radars: Vec<Radar>,
    /// When the card listing them goes away.
    until: f64,
    /// The last scan seen from each radar left, so that going back to one isn't to a blank map.
    left: Vec<(&'static Site, Scan)>,
}

impl Nearby {
    fn new(ground: Point) -> Self {
        Self { ground, radars: around(ground), until: 0.0, left: Vec::new() }
    }

    fn keep(&mut self, site: &'static Site, scan: Scan) {
        self.left.retain(|(left, _)| !std::ptr::eq(*left, site));
        self.left.push((site, scan));
    }

    fn kept(&self, site: &Site) -> Option<&Scan> {
        self.left.iter().find(|(left, _)| std::ptr::eq(*left, site)).map(|(_, scan)| scan)
    }
}

/// The nearest radars that see a spot, nearest first. The nearest usually sees lowest, but a radar
/// on a mountain may not, which is for the user to judge.
fn around(ground: Point) -> Vec<Radar> {
    let see = |site: &'static Site| {
        let metres = geo::distance_bearing(site.at, ground).0;
        Radar { site, metres, beam_m: beam_height_m(metres) + site.elevation_m as f64 }
    };
    let mut radars: Vec<Radar> = SITES.iter().map(see).filter(|r| r.metres < r.site.reach_m().min(REACH_M)).collect();
    radars.sort_by(|a, b| a.metres.total_cmp(&b.metres));
    radars.truncate(MOST);
    radars
}

/// How high above a radar its usual lowest beam is, this far out along the ground.
fn beam_height_m(ground_m: f64) -> f64 {
    let (arc, tilt) = (ground_m / BEAM_EARTH_M, (LOWEST_TILT as f64).to_radians());
    BEAM_EARTH_M * (tilt.cos() / (tilt + arc).cos() - 1.0)
}

/// The radar `by` places on from `current`, wrapping round, or the first or last if that isn't among
/// them. `None` when there is no other.
fn next(radars: &[Radar], current: &Site, by: i32) -> Option<&'static Site> {
    let count = radars.len() as i32;
    let to = match radars.iter().position(|r| std::ptr::eq(r.site, current)) {
        Some(at) => (at as i32 + by).checked_rem_euclid(count)?,
        None if by > 0 => 0,
        None => count - 1,
    };
    radars.get(usize::try_from(to).ok()?).map(|r| r.site).filter(|site| !std::ptr::eq(*site, current))
}

impl State {
    /// Shows the same ground from the next radar that covers it.
    pub fn step_radar(&mut self, by: i32) {
        if self.nearby.as_ref().is_none_or(|n| !self.is_over(n.ground)) {
            self.nearby = Some(Nearby::new(self.bound_for().center));
        }
        match self.nearby.as_ref().and_then(|n| next(&n.radars, self.site, by)) {
            Some(site) => self.show_from(site),
            None => {
                self.nearby = None;
                self.say("No other radar sees the middle of the map well");
            }
        }
    }

    /// Changes to a radar in the round, and nothing else: the map, the product and the time on show
    /// stay. A paused loop comes to rest on the new radar's scan nearest after that time once it
    /// has loaded, and until then says the time of whatever it shows.
    pub fn show_from(&mut self, site: &'static Site) {
        let Some(mut nearby) = self.nearby.take() else { return };
        if !std::ptr::eq(site, self.site) {
            let time = (self.playback.at, self.playback.next_frame);
            if let Some(scan) = self.radar.scans.iter().rfind(|s| same_tilt(s.tilt, LOWEST_TILT)) {
                nearby.keep(self.site, scan.clone());
            }
            let tools = (self.rotation.take(), self.section.take());
            self.follow(site);
            (self.playback.at, self.playback.next_frame) = time;
            // They're pointed at the ground, which is still in view.
            (self.rotation, self.section) = tools;
            if let Some(scan) = nearby.kept(site) {
                self.add_scans(vec![scan.clone()]);
            }
        }
        self.moving.drift = None;
        self.chosen_for = Some(nearby.ground);
        nearby.until = self.now + CARD_SECONDS;
        self.nearby = Some(nearby);
    }

    /// The round to list, while its card is up.
    pub fn nearby_card(&self) -> Option<&Nearby> {
        self.nearby.as_ref().filter(|n| self.now < n.until)
    }

    /// Keeps the card up while the pointer is over it.
    pub fn hold_nearby_card(&mut self) {
        if let Some(nearby) = &mut self.nearby {
            nearby.until = self.now + CARD_SECONDS;
        }
    }

    pub fn close_nearby_card(&mut self) {
        if let Some(nearby) = &mut self.nearby {
            nearby.until = self.now;
        }
    }

    /// Ends the round once the view has moved on.
    pub fn check_nearby(&mut self) {
        if self.nearby.as_ref().is_some_and(|n| self.national || !self.is_over(n.ground)) {
            self.nearby = None;
        }
    }

    /// Whether some ground is in the middle of the view, or where it's heading, give or take a nudge.
    fn is_over(&self, ground: Point) -> bool {
        const NUDGE: f32 = 4.0;
        let [x, y] = self.bound_for().project(ground, self.size);
        (x - self.size[0] / 2.0).hypot(y - self.size[1] / 2.0) < NUDGE
    }

    /// Whether the radar on show was chosen for the ground around a point, so that coming back to
    /// it from the national picture shouldn't pick another.
    pub fn is_chosen_for(&self, focus: Point) -> bool {
        const AROUND_M: f64 = 100_000.0;
        self.chosen_for.is_some_and(|ground| geo::distance_bearing(ground, focus).0 < AROUND_M)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo::Camera;
    use crate::palette::{Moment, Product};
    use crate::sweep::{Format, Sweep};
    use crate::{Link, feed};
    use std::sync::Arc;

    /// Looking at Wichita, from its own radar.
    fn wichita() -> State {
        let mut s = State::new();
        (s.size, s.site) = ([1280.0, 820.0], geo::site("KICT").unwrap());
        s.camera = Camera::around(Point::from_lat_lon(37.69, -97.34), 120_000.0, s.size);
        s
    }

    #[test]
    fn what_is_pointed_at_the_ground_stays_there_from_another_radar() {
        let mut s = wichita();
        let (a, b) = (Point::from_lat_lon(37.6, -97.5), Point::from_lat_lon(37.8, -97.2));
        s.toggle_section();
        s.section.as_mut().unwrap().line = crate::measuring::Measure { from: Some(a), to: Some(b), grip: None };
        s.step_radar(1);
        assert!(s.site.id != "KICT" && s.section_ends() == Some((a, b)));
    }

    fn order(s: &State) -> Vec<&'static str> {
        s.nearby.as_ref().unwrap().radars.iter().map(|r| r.site.id).collect()
    }

    fn scan(minute: i64) -> Scan {
        let format = Format { rows: 360, gates: 1, first_gate_m: 0.0, gate_m: 250.0, scale: 2.0, offset: 66.0, interval: 0.0 };
        let sweep = Some(Arc::new(Sweep::new(Moment::Reflectivity, format)));
        Scan { id: (minute as u64, 0), tilt: 0.5, start_ms: minute * 60_000, sweeps: [sweep, None, None, None, None] }
    }

    #[test]
    fn radars_come_nearest_first_and_only_those_that_see_the_spot() {
        let radars = around(Point::from_lat_lon(37.69, -97.34));
        assert_eq!(radars[0].site.id, "KICT");
        assert!(radars.len() > 2 && radars.len() <= MOST);
        assert!(radars.windows(2).all(|r| r[0].metres <= r[1].metres));
        assert!(radars.iter().all(|r| r.metres < REACH_M && r.beam_m > r.site.elevation_m as f64));
        assert!(around(Point::from_lat_lon(35.0, -50.0)).is_empty(), "the middle of the Atlantic");
    }

    #[test]
    fn an_airports_radar_counts_only_as_far_as_it_sees() {
        let airport = geo::site("TTPA").unwrap();
        let has = |metres| around(geo::destination(airport.at, metres, 90.0)).iter().any(|r| std::ptr::eq(r.site, airport));
        assert!(has(80_000.0) && !has(95_000.0));
    }

    #[test]
    fn the_beams_height_agrees_with_a_sweeps() {
        let mut sweep =
            Sweep::new(Moment::Reflectivity, Format { rows: 360, gates: 1, first_gate_m: 0.0, gate_m: 250.0, scale: 2.0, offset: 66.0, interval: 0.0 });
        sweep.elevation_deg = LOWEST_TILT;
        for metres in [0.0, 80_000.0, 290_000.0] {
            assert!((beam_height_m(metres) - sweep.beam_height_m(metres)).abs() < 1.0);
        }
    }

    #[test]
    fn stepping_goes_through_every_radar_and_wraps_round_either_way() {
        let mut s = wichita();
        let camera = s.camera;
        s.step_radar(1);
        let order = order(&s);
        let mut seen = vec![s.site.id];
        for _ in 1..order.len() {
            s.step_radar(1);
            seen.push(s.site.id);
        }
        assert_eq!(seen[..seen.len() - 1], order[1..]);
        assert_eq!(s.site.id, "KICT", "round again");
        s.step_radar(-1);
        assert_eq!(s.site.id, *order.last().unwrap());
        assert!(s.camera == camera && s.moving.flight.is_none());
    }

    #[test]
    fn a_radar_that_does_not_see_the_spot_gives_way_to_the_nearest_or_the_farthest() {
        let radars = around(Point::from_lat_lon(37.69, -97.34));
        let far = geo::site("KAMX").unwrap();
        assert_eq!(next(&radars, far, 1).unwrap().id, "KICT");
        assert_eq!(next(&radars, far, -1).unwrap().id, radars.last().unwrap().site.id);
        assert!(next(&radars[..1], radars[0].site, 1).is_none(), "itself is no other");
        assert!(next(&[], far, 1).is_none() && next(&[], far, -1).is_none());
    }

    #[test]
    fn the_ground_holds_through_a_nudge_and_a_pan_starts_afresh() {
        let mut s = wichita();
        s.step_radar(1);
        let ground = s.nearby.as_ref().unwrap().ground;
        s.camera.pan(2.0, -1.0);
        s.check_nearby();
        s.step_radar(1);
        assert_eq!(s.nearby.as_ref().unwrap().ground, ground);
        s.camera.pan(300.0, 0.0);
        s.check_nearby();
        assert!(s.nearby.is_none());
        s.step_radar(1);
        assert_eq!(s.nearby.as_ref().unwrap().ground, s.camera.center);
    }

    #[test]
    fn nothing_else_in_reach_says_so_and_keeps_the_radar() {
        let mut s = wichita();
        s.site = geo::site("PHKI").unwrap();
        s.camera.center = Point::from_lat_lon(35.0, -50.0);
        s.step_radar(1);
        assert_eq!(s.site.id, "PHKI");
        assert!(s.nearby.is_none() && s.notice().is_some());
    }

    #[test]
    fn the_product_and_the_time_on_show_stay() {
        let mut s = wichita();
        s.product = Product::Reflectivity;
        s.hear_radar(s.site, feed::Update::Scans(vec![scan(80), scan(90), scan(100)]));
        s.step(-1);
        s.step_radar(1);
        assert!(s.scan().is_none() && s.radar.link == Link::Connecting, "the old radar's echoes are gone");
        s.hear_radar(s.site, feed::Update::Scans(vec![scan(103)]));
        assert_eq!(s.shown_ms(), Some(103 * 60_000), "its own time until the past is in");
        s.hear_radar(s.site, feed::Update::Past(vec![scan(82), scan(92)]));
        assert_eq!(s.shown_ms(), Some(92 * 60_000));
        assert!(!s.is_at_newest() && s.product == Product::Reflectivity);
    }

    #[test]
    fn going_back_shows_that_radars_last_scan_while_it_catches_up() {
        let mut s = wichita();
        s.hear_radar(s.site, feed::Update::Scans(vec![scan(100)]));
        s.step_radar(1);
        assert!(s.scan().is_none());
        s.step_radar(-1);
        assert_eq!((s.site.id, s.shown_ms()), ("KICT", Some(100 * 60_000)));
        assert!(!s.is_live(), "until it has been heard from again");
    }

    #[test]
    fn the_radar_chosen_survives_a_look_at_the_whole_country() {
        let mut s = wichita();
        let home = s.camera;
        s.step_radar(-1);
        let chosen = s.site.id;
        assert!(s.nearby.as_ref().unwrap().radars.last().unwrap().metres > 200_000.0, "far enough to be switched from");
        for camera in [geo::country(s.size), home] {
            s.camera = camera;
            s.update_view();
        }
        assert_eq!(s.site.id, chosen);
        s.camera = geo::country(s.size);
        s.update_view();
        s.camera = Camera::around(geo::site("KAMX").unwrap().at, 120_000.0, s.size);
        s.update_view();
        assert_eq!(s.site.id, "KAMX", "elsewhere it was not chosen for");
    }

    #[test]
    fn the_card_goes_away_by_itself_or_when_closed_but_the_order_stays() {
        let mut s = wichita();
        s.step_radar(1);
        assert!(s.nearby_card().is_some());
        s.close_nearby_card();
        assert!(s.nearby_card().is_none() && s.nearby.is_some());
        s.step_radar(1);
        s.now += CARD_SECONDS;
        assert!(s.nearby_card().is_none());
    }
}
