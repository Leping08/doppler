//! Measuring between two points, by clicks or a drag. A cross-section draws its line the same way.

use rune::{Cursor, Phase};

use crate::State;
use crate::geo::{self, Point};

/// Two points being measured between. The second follows the pointer until it's set.
#[derive(Default)]
pub struct Measure {
    pub from: Option<Point>,
    pub to: Option<Point>,
    /// The end being dragged.
    pub grip: Option<End>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum End {
    From,
    To,
}

impl State {
    pub fn toggle_measure(&mut self) {
        let on = self.measure.is_some();
        self.end_tools();
        self.measure = (!on).then(Measure::default);
    }

    /// The points being measured between.
    pub fn measured(&self) -> Option<(Point, Point)> {
        self.span(self.measure.as_ref()?)
    }

    pub fn span(&self, m: &Measure) -> Option<(Point, Point)> {
        Some((m.from?, m.to.or_else(|| self.pointer.map(|at| self.snap(at)))?))
    }

    /// The line that takes the map's clicks and drags: the cross-section's or the measurement.
    fn ruling(&self) -> Option<&Measure> {
        self.sectioning().map(|s| &s.line).or(self.measure.as_ref())
    }

    pub fn ruling_mut(&mut self) -> Option<&mut Measure> {
        match &mut self.section {
            Some(section) if !self.national => Some(&mut section.line),
            _ => self.measure.as_mut(),
        }
    }

    /// The ground at a point on the map, or the radar or user's location it's close to.
    pub fn snap(&self, at: [f32; 2]) -> Point {
        let here = self.location.at.filter(|&p| self.away(p, at) < 10.0);
        here.or_else(|| self.site_at(at).map(|s| s.at)).unwrap_or_else(|| self.camera.unproject(at, self.size))
    }

    pub fn away(&self, p: Point, at: [f32; 2]) -> f32 {
        let [x, y] = self.camera.project(p, self.size);
        (x - at[0]).hypot(y - at[1])
    }

    /// The end of the line close enough to `at` to take hold of.
    fn end_at(&self, at: [f32; 2]) -> Option<End> {
        let reach = crate::ui::reach(14.0);
        let m = self.ruling()?;
        let away = |p: Option<Point>| p.map_or(f32::INFINITY, |p| self.away(p, at));
        let (from, to) = (away(m.from), away(m.to));
        if from.min(to) > reach { None } else { Some(if to <= from { End::To } else { End::From }) }
    }

    pub fn measuring_cursor(&self) -> Option<Cursor> {
        if self.metering().is_some() {
            return Some(Cursor::Crosshair);
        }
        let gripping = self.ruling()?.grip.is_some();
        let over = self.pointer.and_then(|at| self.end_at(at)).is_some();
        Some(if gripping {
            Cursor::Grabbing
        } else if over {
            Cursor::Grab
        } else {
            Cursor::Crosshair
        })
    }

    /// Drags an end of the measurement or cross-section, or a new one out from the first point. Anything else is
    /// left to pan the map.
    pub fn drag_measure(&mut self, phase: Phase, at: [f32; 2]) -> bool {
        let (ground, end) = (self.snap(at), self.end_at(at));
        let together = self.ruling().and_then(|m| self.span(m)).is_some_and(|(from, to)| self.away(from, self.camera.project(to, self.size)) < 4.0);
        let Some(m) = self.ruling_mut() else { return false };
        match phase {
            Phase::Down if m.from.is_none() => *m = Measure { from: Some(ground), to: Some(ground), grip: Some(End::To) },
            Phase::Down => m.grip = end,
            Phase::Move => match m.grip {
                Some(End::From) => m.from = Some(ground),
                Some(End::To) => m.to = Some(ground),
                None => return false,
            },
            Phase::Up => {
                let gripped = m.grip.take().is_some();
                // A click rather than a drag: the second point is still to come.
                if gripped && together {
                    m.to = None;
                }
                return gripped;
            }
        }
        if m.grip.is_some() {
            self.pointer = Some(at);
        }
        self.ruling().is_some_and(|m| m.grip.is_some())
    }

    /// Keeps the middle of a finished cross-section in sight, where its panel covers half of the map.
    pub fn show_ruled(&mut self) {
        let Some((from, to)) = self.section_ends() else { return };
        let (metres, bearing) = geo::distance_bearing(from, to);
        crate::ui::show_clear(self, geo::destination(from, metres / 2.0, bearing));
    }

    /// Ends a drag that Escape or another window cut short: it isn't a click, and doesn't glide.
    pub fn drop_drag(&mut self) {
        self.moving.drag = None;
        let begun = |m: &Measure| m.grip.is_some() && self.span(m).is_some_and(|(from, to)| geo::distance_bearing(from, to).0 < 1.0);
        let begun = self.ruling().is_some_and(begun);
        if let Some(m) = self.ruling_mut() {
            if begun { *m = Measure::default() } else { m.grip = None }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo::Camera;

    #[test]
    fn measuring_takes_two_clicks_or_a_drag_and_its_ends_can_be_moved() {
        let mut s = State::new();
        s.size = [1280.0, 820.0];
        s.camera = Camera::around(Point::from_lat_lon(39.0, -98.0), 200_000.0, s.size);
        s.toggle_measure();
        let press = |s: &mut State, from: [f32; 2], to: [f32; 2]| {
            s.drag_measure(Phase::Down, from);
            s.drag_measure(Phase::Move, to);
            if !s.drag_measure(Phase::Up, to) {
                s.click(to, 1);
            }
        };
        let ends = |s: &State| {
            let m = s.measure.as_ref().unwrap();
            [m.from, m.to].map(|p| p.map(|p| s.camera.project(p, s.size).map(f32::round)))
        };

        // A hand moves a little during a click.
        press(&mut s, [500.0, 300.0], [502.0, 301.0]);
        assert_eq!(ends(&s), [Some([500.0, 300.0]), None]);
        press(&mut s, [800.0, 420.0], [800.0, 420.0]);
        assert_eq!(ends(&s), [Some([500.0, 300.0]), Some([800.0, 420.0])]);
        press(&mut s, [800.0, 420.0], [900.0, 240.0]);
        assert_eq!(ends(&s), [Some([500.0, 300.0]), Some([900.0, 240.0])]);

        press(&mut s, [400.0, 500.0], [400.0, 500.0]);
        assert_eq!(ends(&s), [Some([400.0, 500.0]), None], "a click starts over");
        s.measure = Some(Measure::default());
        press(&mut s, [400.0, 500.0], [600.0, 550.0]);
        assert_eq!(ends(&s), [Some([400.0, 500.0]), Some([600.0, 550.0])]);
    }

    #[test]
    fn a_press_cut_short_is_not_a_click() {
        let mut s = State::new();
        s.size = [1280.0, 820.0];
        s.toggle_measure();
        s.drag_measure(Phase::Down, [500.0, 300.0]);
        s.drop_drag();
        assert!(s.measure.as_ref().is_some_and(|m| m.from.is_none()), "still on, with nothing set");
        s.drag_measure(Phase::Down, [500.0, 300.0]);
        s.drag_measure(Phase::Move, [700.0, 300.0]);
        s.drop_drag();
        assert!(s.measured().is_some() && !s.drag_measure(Phase::Move, [100.0, 100.0]), "it has let go");
    }
}
