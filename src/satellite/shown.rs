//! The clouds on show: the picture nearest to a time, or on the way from one picture to the next.

use std::sync::Arc;

use super::kind::{DARK, Kind, NO_DATA};
use super::{Area, Drift, Layer, Origin, Picture, Plan, Satellite, drift, fits};
use crate::State;
use crate::geo::Point;

/// How long the clouds of a paused loop take to come to rest, and of one that begins to play to be with it.
const REST_SECONDS: f64 = 0.35;

/// The clouds on show: a picture, or somewhere on the way from one to the next.
#[derive(Clone, Copy)]
pub struct Shown<'a> {
    pub picture: &'a Arc<Picture>,
    pub onward: Option<Onward<'a>>,
}

/// The way from a picture to the one after it.
#[derive(Clone, Copy)]
pub struct Onward<'a> {
    pub to: &'a Arc<Picture>,
    pub drift: &'a Arc<Drift>,
    /// How far along it is, from 0 to 1.
    pub share: f32,
}

impl Shown<'_> {
    /// The code at a place, or [`NO_DATA`]. On the way between two pictures it's a blend of the cloud each has that would be
    /// over the place by then, as the shader draws it, but for the sun's going down meanwhile.
    pub(super) fn layer(&self, layer: Layer, p: Point) -> u16 {
        let Some(Onward { to, drift, share }) = self.onward else { return self.picture.layer(layer, p) };
        let part = |(i, flow): (usize, &drift::Flow)| {
            let spot = flow.ground.spot(p)?;
            let moved = flow.at(spot);
            let code = |picture: &Picture, along: f64| {
                let sheet = picture.sheet(layer, i)?;
                sheet.at_spot([spot[0] + moved[0] * along, spot[1] + moved[1] * along])
            };
            match (code(self.picture, -share as f64), code(to, 1.0 - share as f64)) {
                (Some(a), Some(b)) if a > DARK && b > DARK => Some((a as f32 + (b as f32 - a as f32) * faded(share)).round() as u16),
                (a, b) => a.max(b),
            }
        };
        drift.flows.iter().enumerate().find_map(part).unwrap_or(NO_DATA)
    }

    /// The code at a place in the scale of the kind's key, or [`NO_DATA`].
    fn on_key(&self, p: Point) -> u16 {
        self.layer(if self.picture.plan.kind == Kind::StormTops { Layer::Tops } else { Layer::Main }, p)
    }
}

impl State {
    /// The clouds to draw under what's on show. A playing loop has them glide from picture to picture along with the radar.
    pub fn shown_clouds(&self) -> Option<Shown<'_>> {
        let picture = self.clouds()?;
        let ms = match self.satellite.rest {
            _ if self.is_playing() => self.played_ms(),
            Some((from, since)) => eased(from, picture.ms, since.map_or(0.0, |since| self.now - since)),
            None => return Some(Shown { picture, onward: None }),
        };
        Some(on_the_way(&self.satellite, picture, ms))
    }

    /// The time a playing loop has the clouds at.
    fn played_ms(&self) -> i64 {
        let ms = self.gliding_ms().unwrap_or_else(|| self.clouds_ms());
        match self.satellite.set_off {
            // Unless it starts over from the other end of the hour.
            Some((from, since)) if (ms - from).abs() <= drift::MOST_GAP_MS => eased(from, ms, self.now - since),
            _ => ms,
        }
    }

    /// Has the clouds of a loop that's about to play set off from the picture on show, with no jump.
    pub fn set_off_clouds(&mut self) {
        self.satellite.set_off = self.clouds().map(|picture| (picture.ms, self.now));
    }

    /// Has the clouds of a loop that was just paused come to rest on the nearest picture. Says whether they're moving.
    pub fn rest_clouds(&mut self) -> bool {
        if self.is_playing() {
            self.satellite.set_off = self.satellite.set_off.filter(|(_, since)| self.now - since < REST_SECONDS);
            self.satellite.rest = Some((self.played_ms(), None));
            // With the radar, they move on with its scans.
            return (self.gliding_ms().is_some() || self.satellite.set_off.is_some()) && self.is_in_sight();
        }
        let Some((from, since)) = self.satellite.rest else { return false };
        let since = since.unwrap_or(self.now);
        // The frame on show may have been left for one long before or after.
        let near = self.clouds().is_some_and(|p| (p.ms - from).abs() <= drift::MOST_GAP_MS);
        self.satellite.rest = (near && self.now - since < REST_SECONDS).then_some((from, Some(since)));
        true
    }

    /// The real picture nearest to what's on show.
    pub(super) fn clouds(&self) -> Option<&Arc<Picture>> {
        if !self.wants_clouds() {
            return None;
        }
        choose(&self.satellite.pictures, self.layers.clouds, self.clouds_ms(), Area::of(self.camera, self.size), self.satellite_plan())
    }

    /// How cloudy it is at the pointer, as a code, if it's over a picture.
    pub fn cloud_at_pointer(&self) -> Option<u16> {
        let at = self.camera.unproject(self.pointer?, self.size);
        Some(self.shown_clouds()?.on_key(at)).filter(|&code| code != NO_DATA)
    }
}

/// The picture for a time: one made for this view if there is one, then the nearest in time, then the
/// satellites' own.
fn choose<'a>(pictures: &'a [Arc<Picture>], kind: Kind, ms: i64, view: Area, plan: Option<&Plan>) -> Option<&'a Arc<Picture>> {
    let near = pictures.iter().filter(|p| p.plan.kind == kind && fits(p.ms, ms));
    let rank = |p: &Picture| (Some(&p.plan) != plan, (p.ms - ms).abs(), p.origin != Origin::Files);
    let mut near: Vec<_> = near.collect();
    near.sort_by_key(|p| rank(p));
    // One made for another view may show none of this one.
    near.into_iter().find(|p| Some(&p.plan) == plan || view.sample(5).any(|at| p.at(at) != NO_DATA))
}

/// The clouds as they'd be at a time: on their way between the pictures before it and after it that go with one of them, or
/// that one itself if it's not known how they moved. Past the last picture nothing is known.
fn on_the_way<'a>(satellite: &'a Satellite, picture: &'a Arc<Picture>, ms: i64) -> Shown<'a> {
    let like = || satellite.pictures.iter().filter(|p| p.plan == picture.plan && p.origin == picture.origin);
    // The two aren't always neighbours: pictures left from a while ago can lie between those that are needed now.
    let joined = |drift: &'a Arc<Drift>| {
        let from = like().filter(|p| p.ms <= ms).find(|p| like().any(|to| to.ms > ms && drift.joins(p, to)))?;
        Some((from, like().find(|p| drift.joins(from, p))?, drift))
    };
    let way = || {
        let (from, to, drift) = satellite.drifts.iter().filter_map(joined).min_by_key(|(from, to, drift)| (to.ms - from.ms, drift.rough))?;
        let share = (ms - from.ms) as f32 / (to.ms - from.ms) as f32;
        Some(Shown { picture: from, onward: (share > 0.0).then_some(Onward { to, drift, share }) })
    };
    way().unwrap_or(Shown { picture, onward: None })
}

/// The time between two that clouds are at, some seconds after they left the one for the other.
fn eased(from: i64, to: i64, seconds: f64) -> i64 {
    let t = (seconds / REST_SECONDS).clamp(0.0, 1.0);
    from + ((to - from) as f64 * t * t * (3.0 - 2.0 * t)) as i64
}

/// How much of the next picture shows some share of the way to it. Each has the clouds to itself for most of the way, since a
/// blend is softer than either.
fn faded(share: f32) -> f32 {
    let t = ((share - 0.3) / 0.4).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo::Camera;
    use crate::recovery::now_ms;
    use crate::satellite::Status;
    use crate::satellite::goes;
    use crate::satellite::tests::{MINUTE, SIZE, norman, over, picture, plan, wanted, watching};

    fn pick(pictures: &[Arc<Picture>], minute: i64, camera: Camera, plan: Option<&Plan>) -> Option<i64> {
        choose(pictures, Kind::Infrared, minute * MINUTE, Area::of(camera, SIZE), plan).map(|p| p.ms / MINUTE)
    }

    #[test]
    fn the_nearest_picture_shows_and_never_one_from_well_after_the_scan() {
        let plan = plan(norman());
        let pictures: Vec<_> = [100, 105, 110].map(|m| picture(m, &plan)).into();
        let at = |minute: i64| pick(&pictures, minute, norman(), Some(&plan));
        assert_eq!(at(104), Some(105));
        assert_eq!(at(122), Some(110), "the satellite runs behind the radar");
        assert_eq!(at(130), Some(110));
        assert_eq!(at(131), None, "too old to stand for now");
        assert_eq!(at(95), Some(100));
        assert_eq!(at(94), None, "now must not show over then");
        assert!(choose(&pictures, Kind::Visible, 105 * MINUTE, Area::of(norman(), SIZE), None).is_none(), "one kind must not pass for another");
    }

    #[test]
    fn a_picture_made_for_the_view_comes_before_a_nearer_one_that_was_not() {
        let (here, beside) = (plan(norman()), plan(over(35.3, -91.0, 16.0)));
        let pictures = [picture(100, &here), picture(105, &beside)];
        assert_eq!(pick(&pictures, 105, norman(), Some(&here)), Some(100));
        assert_eq!(pick(&pictures[1..], 105, norman(), Some(&here)), Some(105), "part of the view is better than none");
        assert_eq!(pick(&pictures, 105, over(45.0, -120.0, 16.0), None), None);
    }

    #[test]
    fn clouds_are_carried_only_between_two_pictures_and_never_past_the_newest() {
        let plan = plan(norman());
        let pictures = vec![picture(0, &plan), picture(10, &plan)];
        let drifts = vec![Arc::new(Drift::between(&pictures[0], &pictures[1]).unwrap())];
        let satellite = Satellite { pictures, drifts, ..Satellite::default() };
        let shown = |minute: i64| {
            let shown = on_the_way(&satellite, &satellite.pictures[if minute < 5 { 0 } else { 1 }], minute * MINUTE);
            (shown.picture.ms / MINUTE, shown.onward.map(|on| (on.to.ms / MINUTE, on.share)))
        };
        assert_eq!(shown(6), (0, Some((10, 0.6))));
        assert_eq!([-2, 0, 10, 14].map(shown), [(0, None), (0, None), (10, None), (10, None)]);
        // As when an hour was thinned out after this one had come.
        let left = Satellite {
            pictures: vec![satellite.pictures[0].clone(), picture(5, &plan), satellite.pictures[1].clone()],
            drifts: satellite.drifts.clone(),
            ..Satellite::default()
        };
        for minute in [3, 6] {
            let way = on_the_way(&left, &left.pictures[1], minute * MINUTE).onward.expect("one between them doesn't stop them");
            assert!(way.to.ms == 10 * MINUTE && (way.share - minute as f32 / 10.0).abs() < 1e-6);
        }
        let unknown = Satellite { pictures: satellite.pictures.clone(), ..Satellite::default() };
        assert!(on_the_way(&unknown, &unknown.pictures[1], 6 * MINUTE).onward.is_none(), "the nearest one, if it's not known how they moved");
    }

    #[test]
    fn a_paused_loop_comes_to_rest_on_a_real_picture_with_its_own_time() {
        let mut s = watching();
        let plan = wanted(&s).unwrap().plan;
        let pictures = vec![picture(94, &plan), picture(104, &plan)];
        s.satellite.drifts = vec![Arc::new(Drift::between(&pictures[0], &pictures[1]).unwrap())];
        s.satellite.pictures = pictures;
        s.set_off_clouds();
        s.playback.next_frame = Some(s.now + 1.0);
        assert!(s.rest_clouds() && s.shown_clouds().unwrap().onward.is_none(), "they set off from the real picture");
        s.now += REST_SECONDS * 1.01;
        assert!(!s.rest_clouds(), "they move on with the radar's scans");
        assert!((s.shown_clouds().unwrap().onward.unwrap().share - 0.6).abs() < 1e-6);
        s.playback.next_frame = None;
        assert!(s.rest_clouds() && (s.shown_clouds().unwrap().onward.unwrap().share - 0.6).abs() < 1e-6, "with no jump");
        s.now += REST_SECONDS / 2.0;
        assert!(s.rest_clouds() && (0.7..0.9).contains(&s.shown_clouds().unwrap().onward.unwrap().share));
        s.now += REST_SECONDS;
        s.rest_clouds();
        assert!(!s.rest_clouds() && s.shown_clouds().unwrap().onward.is_none());
        assert!(matches!(s.satellite_status(), Some(Status::Shown { ms, between: false, .. }) if ms == 104 * MINUTE));
    }

    /// Sets the clouds halfway between two pictures ten minutes apart beside the real picture from then, by day, at dusk and by
    /// night: `KIND=true_color cargo test satellite_halfway -- --ignored --nocapture`.
    #[test]
    #[ignore = "asks NOAA's buckets"]
    fn satellite_halfway() {
        const HOUR: i64 = 60 * MINUTE;
        let client = crate::net::Client::patient();
        let kind: Kind = serde_json::from_value(std::env::var("KIND").expect("KIND is set").into()).unwrap();
        let day = (now_ms() - 23 * HOUR).div_euclid(24 * HOUR) * 24 * HOUR;
        let views = [("Tampa", over(27.7, -82.4, 16.6)), ("country", crate::geo::country(SIZE))];
        for (name, camera) in views {
            for (when, ms) in [("night", day + 6 * HOUR), ("day", day + 17 * HOUR), ("dusk", day + 22 * HOUR + 30 * MINUTE)] {
                let plan = Plan::around(camera, SIZE, kind, true, &[]).unwrap();
                let taken = |back: usize| {
                    let sheets = plan.windows.iter().flat_map(|w| {
                        let lists: Vec<_> =
                            goes::sources(kind, w.grain).into_iter().map(|s| goes::list(&client, &goes::listing(*w, s, ms).unwrap()).unwrap()).collect();
                        let first = lists[0].iter().min_by_key(|e| (e.start_ms - ms - (5 * back as i64 + 6) * MINUTE).abs()).unwrap();
                        let scan: Vec<_> = lists.iter().map(|l| goes::alongside(l, first).unwrap()).collect();
                        goes::fetch(&client, &scan, *w, kind, &goes::Squares::default(), &|| true).unwrap().unwrap()
                    });
                    Arc::new(Picture { ms: ms + 5 * back as i64 * MINUTE, plan: plan.clone(), origin: Origin::Files, rough: false, sheets: sheets.collect() })
                };
                let pictures = crate::feed::parallel(&[0, 1, 2], |&back| Ok(taken(back)));
                let [from, middle, to] = <[_; 3]>::try_from(pictures.into_iter().map(|p| p.unwrap()).collect::<Vec<_>>()).ok().unwrap();
                let start = std::time::Instant::now();
                let drift = Arc::new(Drift::between(&from, &to).unwrap());
                let took = start.elapsed().as_millis();
                let half = Shown { picture: &from, onward: Some(Onward { to: &to, drift: &drift, share: 0.5 }) };
                for layer in [Layer::Main, Layer::Tops] {
                    let (mut off, mut count) = ([0.0f64; 3], 0);
                    for p in Area::of(camera, SIZE).sample(400) {
                        let [real, a, b, glide] = [middle.layer(layer, p), from.layer(layer, p), to.layer(layer, p), half.layer(layer, p)].map(f64::from);
                        if [real, a, b, glide].iter().all(|c| *c > DARK as f64) {
                            count += 1;
                            for (off, guess) in off.iter_mut().zip([glide, (a + b) / 2.0, a]) {
                                *off += (guess - real).powi(2);
                            }
                        }
                    }
                    if count > 0 {
                        let [glide, fade, hold] = off.map(|o| (o / count as f64).sqrt());
                        println!(
                            "{:<11} {name:<8} {when:<6} {layer:?}: off by {glide:.1} gliding, {fade:.1} fading, {hold:.1} standing still; {:.0}% seen, worked out in {took} ms",
                            kind.name(),
                            count as f64 / 1600.0
                        );
                    }
                }
            }
        }
    }
}
