//! What to fetch for a view of the clouds, and whether what was planned for another still does.

use super::goes::{self, Look, Sector, StormBox, Window};
use super::kind::Kind;
use super::nowcoast::{COVERAGE, Frame};
use super::{Area, MOST};
use crate::geo::Camera;
use crate::limits;

/// The most squares of the satellites' files for an hour's pictures. A view that would take more gets fewer pictures.
const MOST_SQUARES_IN_HOUR: usize = limits::HERE.squares_in_hour;
/// A picture of more squares than this shows coarse first.
const MANY_SQUARES: usize = 40;
/// Pixels per point on the displays a picture's detail is chosen for.
const DENSITY: f64 = 2.0;

/// What to fetch for a view: from the satellites' files, and from nowCOAST in case they can't be had.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub kind: Kind,
    pub(super) windows: Vec<Window>,
    pub(super) frame: Option<Frame>,
}

impl Plan {
    pub(super) fn around(camera: Camera, size: [f32; 2], kind: Kind, looping: bool, boxes: &[StormBox]) -> Option<Self> {
        let (windows, frame) = (goes::windows(&look(camera, size, kind, looping, boxes)), Frame::around(camera, size, kind));
        (!windows.is_empty() || frame.is_some()).then_some(Self { kind, windows, frame })
    }

    /// Whether it still does for a view, or another should be made.
    pub(super) fn serves(&self, camera: Camera, size: [f32; 2], kind: Kind, looping: bool, boxes: &[StormBox]) -> bool {
        self.kind == kind
            && self.frame.is_none_or(|f| f.serves(camera, size, kind))
            && self.frame.is_some() == Area::of(camera, size).meet(*COVERAGE).is_some()
            && goes::serve(&self.windows, &look(camera, size, kind, looping, boxes))
    }

    /// Whether to show the same ground coarse before its many squares have come.
    pub(super) fn starts_rough(&self, pictures: usize) -> bool {
        let squares: usize = self.windows.iter().filter(|w| w.grain < goes::COARSE).map(|w| w.squares()).sum();
        squares > if pictures > 1 { 0 } else { MANY_SQUARES }
    }

    /// How many pictures an hour of it may have, going by the squares that show something as it starts and ends.
    pub(super) fn most(&self, times: &[i64]) -> usize {
        (MOST_SQUARES_IN_HOUR / self.squares(times).max(1)).clamp(4, MOST)
    }

    /// The squares each picture of an hour takes.
    pub(super) fn squares(&self, times: &[i64]) -> usize {
        let ends = [times.first(), times.last()].into_iter().flatten();
        ends.map(|&ms| goes::shown(&self.windows, self.kind, ms)).max().unwrap_or(0)
    }

    /// Whether it's a loop's, of the states where one picture would be of the whole disk.
    pub(super) fn stands_in_for(&self, live: &Plan) -> bool {
        let of = |plan: &Plan, sector: Sector| plan.windows.first().is_some_and(|w| w.sector == sector);
        self.kind == live.kind && of(self, Sector::States) && of(live, Sector::Disk)
    }

    /// Whether it uses a box scanned every minute.
    pub(super) fn is_of_a_storm(&self) -> bool {
        self.windows.iter().any(|w| matches!(w.sector, Sector::Storm { .. }))
    }
}

fn look(camera: Camera, size: [f32; 2], kind: Kind, looping: bool, boxes: &[StormBox]) -> Look<'_> {
    let pixel_m = 1.0 / (camera.scale() * DENSITY) / camera.center.per_metre();
    Look { view: Area::of(camera, size), kind, pixel_m, looping, boxes }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::satellite::tests::{SIZE, norman, over, plan};

    #[test]
    fn a_small_move_keeps_the_plan() {
        let made = plan(norman());
        let mut moved = norman();
        moved.pan(100.0, -60.0);
        moved.zoom += 0.1;
        assert!(made.serves(norman(), SIZE, Kind::Infrared, false, &[]) && made.serves(moved, SIZE, Kind::Infrared, false, &[]));
        assert!(!made.serves(norman(), SIZE, Kind::WaterVapor, false, &[]));
        assert!(!made.serves(over(35.3, -85.0, 16.0), SIZE, Kind::Infrared, false, &[]));
    }

    #[test]
    fn a_loop_too_big_for_the_whole_disk_keeps_to_the_states_and_knows_the_live_picture_it_stands_in_for() {
        let of = |zoom: f64, kind: Kind, looping: bool| Plan::around(over(38.0, -97.0, zoom), [1280.0, 820.0], kind, looping, &[]).unwrap();
        let (live, hour) = (of(11.0, Kind::TrueColor, false), of(11.0, Kind::TrueColor, true));
        assert!(hour.stands_in_for(&live) && !live.stands_in_for(&hour) && !hour.stands_in_for(&hour));
        assert!(!hour.stands_in_for(&of(11.0, Kind::Infrared, false)), "never one of another kind");
        assert!(!of(16.0, Kind::TrueColor, true).stands_in_for(&of(16.0, Kind::TrueColor, false)));
    }
}
