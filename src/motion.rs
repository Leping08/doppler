//! How storms here are moving, which storm-relative velocity takes off.

use crate::State;
use crate::alerts::Warning;
use crate::geo;
use crate::palette::{Moment, Product};

/// Warnings further from the radar than this say nothing of the storms here.
const NEAR_M: f64 = 230_000.0;

/// What storm-relative velocity takes off, in metres per second east and north.
#[derive(Clone, Copy)]
pub enum Motion {
    /// The storm's own, from the selected warning.
    Storm([f32; 2]),
    /// That of the nearest storm with a warning, which others here roughly share.
    Nearest([f32; 2]),
    /// A storm cell's, as the radar tracks it.
    Cell([f32; 2]),
    /// The wind the radar measures at storm height, which storms roughly follow.
    Wind([f32; 2]),
}

impl Motion {
    pub fn velocity(self) -> [f32; 2] {
        match self {
            Motion::Storm(v) | Motion::Nearest(v) | Motion::Cell(v) | Motion::Wind(v) => v,
        }
    }
}

impl State {
    /// How storms here are moving: as the selected cell is, if the radar is sure of it, else as the
    /// selected warning says, else the nearest one, else with the wind.
    pub fn storm_motion(&self) -> Option<Motion> {
        self.cell_motion().or_else(|| self.warned_motion()).or_else(|| self.nearest_motion()).or_else(|| self.wind_motion())
    }

    fn cell_motion(&self) -> Option<Motion> {
        self.selected_cell().filter(|c| c.steady)?.motion.map(Motion::Cell)
    }

    fn warned_motion(&self) -> Option<Motion> {
        self.selected_warning().filter(|w| self.metres_to(w).is_some_and(|m| m < NEAR_M))?.motion.map(Motion::Storm)
    }

    fn nearest_motion(&self) -> Option<Motion> {
        let moving = self.warnings.list.iter().filter_map(|w| Some((self.metres_to(w)?, w.motion?)));
        moving.filter(|(m, _)| *m < NEAR_M).min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, motion)| Motion::Nearest(motion))
    }

    fn wind_motion(&self) -> Option<Motion> {
        let winds = self.radar.scans.iter().filter_map(|s| s.sweeps[Moment::Velocity as usize].as_ref()?.wind);
        winds.max_by(|a, b| a.gates.total_cmp(&b.gates)).map(|w| Motion::Wind([w.east, w.north]))
    }

    /// How far a warning is from the radar.
    fn metres_to(&self, warning: &Warning) -> Option<f64> {
        warning.center().map(|at| geo::distance_bearing(self.site.at, at).0)
    }

    /// The motion taken off a product's velocities.
    pub fn motion_removed(&self, product: Product) -> [f32; 2] {
        self.storm_motion().filter(|_| product == Product::StormRelative).map_or([0.0; 2], Motion::velocity)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::alerts;

    #[test]
    fn storm_motion_comes_only_from_an_alert_that_has_one() {
        let mut s = State::new();
        s.site = geo::site("KJAX").unwrap();
        let motion = |s: &State| {
            s.storm_motion().map(|m| match m {
                Motion::Storm(v) | Motion::Nearest(v) => v,
                Motion::Cell(_) | Motion::Wind(_) => panic!("no radar data"),
            })
        };
        let all = alerts::examples();
        s.warnings.list = Arc::new(all.iter().filter(|w| w.motion.is_none()).cloned().collect());
        assert_eq!(s.warnings.list.len(), 4);
        assert_eq!(motion(&s), None);
        s.warnings.list = Arc::new(all.clone());
        // The flash flood and the watch are nearby but still: the nearest storm's motion stands in.
        for still in all.iter().filter(|w| w.motion.is_none()) {
            s.selected = Some(still.key.clone());
            assert_eq!(motion(&s), all[0].motion);
            assert!(matches!(s.storm_motion(), Some(Motion::Nearest(_))), "said to be another storm's");
        }
    }
}
