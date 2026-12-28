//! The whole country at once, which takes over from the radar far enough out.

use std::sync::mpsc::Sender;

use crate::geo::{self, Camera};
use crate::mosaic::{self, Mosaic, Update};
use crate::polling::Show;
use crate::{FADE_SECONDS, History, Link, State};

/// The national pictures held, and what their feed is doing.
#[derive(Default)]
pub struct Mosaics {
    /// Oldest first.
    pub list: Vec<Mosaic>,
    pub link: Link,
    pub history: History,
    /// What the feed was last told.
    pub wanted: bool,
    /// How far they've faded in.
    mix: f32,
    pub feed: Option<Sender<Show>>,
}

impl State {
    /// The national picture on show.
    pub fn mosaic(&self) -> Option<&Mosaic> {
        self.playback.at.and_then(|at| self.mosaics.list.iter().find(|m| m.ms >= at)).or(self.mosaics.list.last())
    }

    /// Goes to the whole country, or back to the radar.
    pub fn toggle_national(&mut self) {
        self.picker = None;
        let to = if self.national { self.home() } else { self.country() };
        self.fly(to);
    }

    pub fn leave_national(&mut self) {
        let [x, y] = self.camera.project(self.site.at, self.size);
        let in_view = (0.0..self.size[0]).contains(&x) && (0.0..self.size[1]).contains(&y);
        let may_stay = in_view && self.products().iter().all(|p| self.site.measures(p.moment()));
        self.open_site(if may_stay { self.site } else { geo::nearest_site(self.camera.center) });
    }

    /// Far enough out that one radar no longer fills the view, the national picture takes over.
    /// Coming back in, the radar nearest to where the user is heading does.
    pub fn update_view(&mut self) {
        // Nothing is laid out yet.
        if self.size[0] == 0.0 {
            return;
        }
        const OUT_M: f64 = 430_000.0;
        const IN_M: f64 = 370_000.0;
        const SEES_WELL_M: f64 = 200_000.0;
        let across = |c: Camera| self.size[0].min(self.size[1]) as f64 / 2.0 / c.scale() / c.center.per_metre();
        let wide = |c: Camera| mosaic::covers(c.center) && across(c) > if self.national { IN_M } else { OUT_M };
        let national = wide(self.camera);
        let wanted = wide(self.bound_for());
        if self.national && !national {
            let pointed = self.pointer.map(|at| self.camera.unproject(at, self.size));
            let focus = self.moving.flight.map(|f| f.to.center).or(pointed).unwrap_or(self.camera.center);
            if geo::distance_bearing(self.site.at, focus).0 > SEES_WELL_M.min(self.site.reach_m()) && !self.is_chosen_for(focus) {
                self.follow(geo::nearest_site(focus));
            }
        }
        self.national = national;
        if wanted != self.mosaics.wanted {
            self.mosaics.wanted = wanted;
            self.tell_national(Show::of(wanted));
        }
    }

    /// How far the national picture has faded in. It stays until a radar's first sweep lands.
    fn national_target(&self) -> f32 {
        let waiting = self.radar.link == Link::Connecting && self.scan().is_none();
        if (self.national || waiting) && !self.mosaics.list.is_empty() { 1.0 } else { 0.0 }
    }

    pub fn national_opacity(&self) -> f32 {
        if rune::is_headless() { self.national_target() } else { self.mosaics.mix }
    }

    /// Fades it in or out by a frame of `dt` seconds, and says whether it was still changing.
    pub fn fade_national(&mut self, dt: f64) -> bool {
        let (target, step) = (self.national_target(), (dt / FADE_SECONDS) as f32);
        let mixing = self.mosaics.mix != target;
        self.mosaics.mix += (target - self.mosaics.mix).clamp(-step, step);
        mixing
    }

    pub fn hear_national(&mut self, update: Update) {
        match update {
            Update::Pictures(pictures, complete) => {
                if !pictures.is_empty() {
                    self.mosaics.link = Link::Live;
                }
                self.mosaics.history = if complete { History::Complete } else { History::Loading };
                let kept = self.mosaic().filter(|m| self.is_holding() && pictures.first().is_some_and(|first| m.ms < first.ms)).cloned();
                self.mosaics.list = kept.into_iter().chain(pictures).collect();
            }
            Update::Offline => {
                (self.mosaics.link, self.mosaics.history) = (Link::Offline, History::Failed);
                self.hold_frame();
            }
        }
    }

    pub fn tell_national(&self, show: Show) {
        // In the satellite's view it rests, and keeps what it has for when the radar is back.
        let show = if self.layers.radar || show == Show::Off { show } else { Show::Paused };
        if let Some(feed) = &self.mosaics.feed {
            feed.send(show).ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo::Point;

    #[test]
    fn the_national_picture_is_only_for_where_it_reaches() {
        let mut s = State::new();
        s.size = [1280.0, 820.0];
        s.camera = Camera::around(Point::from_lat_lon(61.2, -150.0), 900_000.0, s.size);
        s.update_view();
        assert!(!s.national, "Alaska has no national picture");
    }

    #[test]
    fn zooming_in_from_the_country_picks_the_radar_being_pointed_at() {
        let mut s = State::new();
        s.site = geo::site("KTLX").unwrap();
        s.size = [1280.0, 820.0];
        s.camera = geo::country(s.size);
        s.update_view();
        assert!(s.national);

        // Pointing away from the centre: the pointer says where the user is heading.
        let miami = geo::site("KAMX").unwrap();
        s.camera = Camera::around(Point::from_lat_lon(27.5, -82.0), 300_000.0, s.size);
        s.pointer = Some(s.camera.project(miami.at, s.size));
        s.update_view();
        assert!(!s.national);
        assert_eq!(s.site.id, "KAMX");
    }
}
