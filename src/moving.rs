//! Moving the map: by hand, with the wheel or the trackpad, and what carries it on by itself.

use rune::{Drag, MagnifyEvent, Phase, Tx, WheelEvent};

use crate::State;
use crate::compare::Side;
use crate::geo::{Camera, Flight};

/// What the map is doing by itself, and the drag that may set it going.
#[derive(Default)]
pub struct Moving {
    pub flight: Option<Flight>,
    /// Where a mouse-wheel zoom is heading: doublings left, and the point it holds still.
    pub zooming: Option<(f64, [f32; 2])>,
    /// Points per second the map keeps drifting after a throw.
    pub drift: Option<[f32; 2]>,
    pub drag: Option<Track>,
}

impl Moving {
    /// Leaves the map where it is. A drag goes on.
    pub fn stop(&mut self) {
        (self.flight, self.zooming, self.drift) = (None, None, None);
    }

    fn zoom_left(&self) -> f64 {
        self.zooming.map_or(0.0, |z| z.0)
    }

    /// Moves the camera on by a frame of `dt` seconds, and says whether anything was moving it.
    pub fn step(&mut self, camera: &mut Camera, size: [f32; 2], now: f64, dt: f64) -> bool {
        let moving = self.flight.is_some() || self.zooming.is_some() || self.drift.is_some();
        if let Some(flight) = self.flight {
            let (there, landed) = flight.at(now);
            *camera = there;
            self.flight = (!landed).then_some(flight);
        }
        if let Some((left, at)) = self.zooming {
            let step = if left.abs() < 0.002 { left } else { left * (1.0 - (-dt / 0.07).exp()) };
            camera.zoom_about(step, at, size);
            self.zooming = (left != step).then_some((left - step, at));
        }
        if let Some(v) = self.drift {
            camera.pan(v[0] * dt as f32, v[1] * dt as f32);
            let keep = (-dt / 0.28).exp() as f32;
            let v = v.map(|v| v * keep);
            self.drift = (v[0].hypot(v[1]) > 8.0).then_some(v);
        }
        moving
    }
}

/// How the hand is dragging the map.
pub struct Track {
    last: [f32; 2],
    /// When it was there.
    last_at: f64,
    velocity: [f32; 2],
}

impl Track {
    /// Goes along with the hand, and says how far it moved.
    fn follow(&mut self, at: [f32; 2], now: f64) -> [f32; 2] {
        let (moved, dt) = ([at[0] - self.last[0], at[1] - self.last[1]], (now - self.last_at) as f32);
        if dt > 0.0 {
            let blend = 1.0 - (-dt / 0.04).exp();
            for (velocity, moved) in self.velocity.iter_mut().zip(moved) {
                *velocity += (moved / dt - *velocity) * blend;
            }
        }
        (self.last, self.last_at) = (at, now);
        moved
    }

    /// The speed the map was let go at, if the hand was still moving.
    fn thrown(&self, now: f64) -> Option<[f32; 2]> {
        Some(self.velocity).filter(|v| now - self.last_at < 0.05 && v[0].hypot(v[1]) > 60.0)
    }
}

impl State {
    /// Where the map is heading, or where it is.
    pub fn bound_for(&self) -> Camera {
        self.moving.flight.map_or(self.camera, |f| f.to)
    }

    pub fn fly(&mut self, to: Camera) {
        self.moving.stop();
        self.moving.flight = Some(Flight::new(self.camera, to, self.now));
    }

    pub fn recentre(&mut self) {
        let home = self.home();
        self.fly(home);
    }

    /// Zooms smoothly about the middle of the view, by so many doublings.
    pub fn zoom_by(&mut self, doublings: f64) {
        self.moving.zooming = Some((self.moving.zoom_left() + doublings, [self.size[0] / 2.0, self.size[1] / 2.0]));
    }

    /// A drag that began in one half of the map; the whole of it is a left half.
    pub fn on_drag(&mut self, side: Side, d: &mut Drag, tx: &mut Tx) {
        tx.instant();
        if d.phase == Phase::Down && self.is_split() {
            self.focus_half(side);
        }
        // Panning goes by the hand's own movement, and everything else by the ground under it.
        let at = [d.x, d.y];
        let over = self.dragged_to(side, at);
        if d.cancelled() {
            self.drop_drag();
            return;
        }
        if self.drag_measure(d.phase, over) {
            if d.phase == Phase::Up {
                self.focus_on_pointer();
                self.show_ruled();
            }
            self.moving.stop();
            return;
        }
        let fingers = crate::ui::on_a_phone();
        match d.phase {
            Phase::Down => {
                self.moving.stop();
                self.moving.drag = Some(Track { last: at, last_at: tx.clock(), velocity: [0.0; 2] });
            }
            Phase::Move => {
                let Some(track) = &mut self.moving.drag else { return };
                let [dx, dy] = track.follow(at, tx.clock());
                self.camera.pan(dx, dy);
                // A finger points at nothing until it's held still.
                self.pointer = (!fingers).then_some(over);
            }
            Phase::Up => {
                let Some(track) = self.moving.drag.take() else { return };
                let slop = if fingers { 10.0 } else { 4.0 };
                if d.dx.hypot(d.dy) < slop {
                    self.tap(over, d.clicks, fingers);
                } else {
                    self.moving.drift = track.thrown(tx.clock());
                }
            }
        }
        tx.request_poll();
    }

    /// A press that hardly moved is a click.
    fn tap(&mut self, at: [f32; 2], clicks: u32, fingers: bool) {
        self.click(at, clicks);
        if fingers {
            self.pointer = None;
        }
        self.show_ruled();
    }

    /// Two fingers on a trackpad pan, as in Maps. A mouse wheel, or a scroll with ⌘ held, zooms.
    pub fn on_wheel(&mut self, e: WheelEvent, tx: &mut Tx) -> bool {
        tx.instant();
        tx.request_poll();
        (self.moving.flight, self.moving.drift) = (None, None);
        let at = [e.x, e.y];
        if e.precise && !e.mods.cmd {
            self.camera.pan(e.dx, e.dy);
        } else if e.precise {
            self.camera.zoom_about(e.dy as f64 / 160.0, at, self.size);
        } else {
            let left = self.moving.zoom_left();
            self.moving.zooming = Some(((left + e.dy as f64 / 110.0).clamp(-3.0, 3.0), at));
        }
        true
    }

    pub fn on_magnify(&mut self, e: MagnifyEvent, tx: &mut Tx) -> bool {
        tx.instant();
        tx.request_poll();
        self.moving.stop();
        self.camera.zoom_about((1.0 + e.delta as f64).max(0.2).log2(), [e.x, e.y], self.size);
        true
    }
}
