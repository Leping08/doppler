//! Two products side by side, over the same ground.
//!
//! The halves share the camera, radar, tilt and time. One of them has the focus: `State::product` is
//! the product there, so the dock and the keys act on it, and the other half's is kept here. A forecast
//! has halves of its own, for two models, in `forecast/view.rs`. What moves the map is here for both.

use std::sync::Arc;

use crate::State;
use crate::geo::{Camera, MAX_ZOOM, MIN_ZOOM};
use crate::palette::{Moment, Product};
use crate::sweep::Sweep;
use crate::ui::{LAYERS_W, MARGIN, PANEL_W};

/// The least room a half needs, in points. It holds a half's header.
const NARROWEST: f32 = 240.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    pub const BOTH: [Side; 2] = [Side::Left, Side::Right];

    pub fn pick<T>(self, left: T, right: T) -> T {
        match self {
            Side::Left => left,
            Side::Right => right,
        }
    }

    pub fn word(self) -> &'static str {
        self.pick("left", "right")
    }

    pub fn across(self) -> Self {
        self.pick(Side::Right, Side::Left)
    }
}

pub struct Compare {
    /// The half whose product is `State::product`.
    focus: Side,
    /// The other half's product, never the same one.
    other: Product,
}

impl Compare {
    /// Echoes on the left and what they're compared with on the right, with the focus on the product
    /// that was on show.
    fn with(product: Product) -> Self {
        let (focus, other) = match product {
            Product::Reflectivity => (Side::Left, Product::StormRelative),
            _ => (Side::Right, Product::Reflectivity),
        };
        Self { focus, other }
    }
}

/// Where the map goes in a window split in two: its left edge, and the size of a half. `left` and
/// `right` are what open panels take. One there's no room beside lies over the map instead.
fn halves([w, h]: [f32; 2], left: f32, right: f32) -> (f32, [f32; 2]) {
    let fits = |taken: f32| w - taken >= 2.0 * NARROWEST;
    let right = if fits(right) { right } else { 0.0 };
    let left = if fits(left + right) { left } else { 0.0 };
    (left, [(w - left - right) / 2.0, h])
}

/// The camera that shows the same ground in a map of another size: whatever fits in a circle.
fn refit(camera: Camera, from: [f32; 2], to: [f32; 2]) -> Camera {
    let across = |size: [f32; 2]| size[0].min(size[1]).max(1.0) as f64;
    Camera { zoom: (camera.zoom + (across(to) / across(from)).log2()).clamp(MIN_ZOOM, MAX_ZOOM), ..camera }
}

/// The half a drag has reached, and where in it. Its points stay local to the half it began in.
fn reach(from: Side, [x, y]: [f32; 2], width: f32) -> (Side, [f32; 2]) {
    match from {
        Side::Left if x >= width => (Side::Right, [x - width, y]),
        Side::Right if x < 0.0 => (Side::Left, [x + width, y]),
        _ => (from, [x, y]),
    }
}

impl State {
    /// Splits the map, going to a radar from the national picture, which has only one product. Or
    /// goes back to one map, of the product in focus. Over a forecast it's for two models instead.
    pub fn toggle_compare(&mut self) {
        if self.forecast.on {
            self.toggle_beside();
            return;
        }
        self.put_away = None;
        if self.is_split() {
            self.compare = None;
            return;
        }
        self.show_radar();
        self.compare.get_or_insert(Compare::with(self.product));
        if self.national {
            self.leave_national();
        }
    }

    /// The map is in two halves. Over the national picture they wait for a radar to come back, or
    /// to be on its way. Under rainfall or a forecast, which may have halves of its own, they wait for
    /// the echoes.
    pub fn is_split(&self) -> bool {
        self.forecast.is_split() || self.compare.is_some() && !self.radar_hidden() && !(self.national && self.mosaics.wanted)
    }

    /// The product in each half, left first. They're the same without a split.
    pub fn products(&self) -> [Product; 2] {
        match &self.compare {
            Some(c) => c.focus.pick([self.product, c.other], [c.other, self.product]),
            None => [self.product; 2],
        }
    }

    /// What a half of the map shows.
    pub fn product_in(&self, side: Side) -> Product {
        let [left, right] = self.products();
        if self.national { Product::Reflectivity } else { side.pick(left, right) }
    }

    /// The sweep a half shows of the scan on show, if the scan has one.
    pub fn sweep_in(&self, side: Side) -> Option<&Arc<Sweep>> {
        let [left, right] = self.products();
        self.scan()?.sweeps[side.pick(left, right).moment() as usize].as_ref()
    }

    /// The half of the radar's that the dock and the keys act on. An unsplit map is a left half.
    pub fn focus(&self) -> Side {
        self.compare.as_ref().map_or(Side::Left, |c| c.focus)
    }

    pub fn focus_on(&mut self, side: Side) {
        if let Some(c) = self.compare.as_mut().filter(|c| c.focus != side) {
            c.focus = side;
            std::mem::swap(&mut c.other, &mut self.product);
        }
    }

    /// The half that has the focus, of the radar's or a forecast's, whichever is on show.
    fn focused_half(&self) -> Side {
        if self.forecast.on { self.forecast.focus() } else { self.focus() }
    }

    pub fn focus_half(&mut self, side: Side) {
        if self.forecast.on { self.forecast.focus_on(side) } else { self.focus_on(side) }
    }

    /// Moves the focus to the half the pointer is in: a measurement dragged there is read there.
    pub fn focus_on_pointer(&mut self) {
        if let Some(side) = self.over.filter(|_| self.is_split()) {
            self.focus_half(side);
        }
    }

    /// Puts away products the radar doesn't measure, and brings back those the last one lacked.
    pub fn fit_products(&mut self) {
        let wanted = self.put_away.take().unwrap_or(self.products());
        let measured = |p: Product| self.site.measures(p.moment());
        let beside = |other: Product| if other == Product::Reflectivity { Product::Velocity } else { Product::Reflectivity };
        let [left, right] = wanted;
        let shown = match wanted.map(measured) {
            [true, true] => wanted,
            [true, false] => [left, beside(left)],
            [false, true] => [beside(right), right],
            [false, false] if self.compare.is_some() => [Product::Reflectivity, Product::Velocity],
            [false, false] => [Product::Reflectivity; 2],
        };
        self.product = self.focus().pick(shown[0], shown[1]);
        if let Some(c) = &mut self.compare {
            c.other = c.focus.pick(shown[1], shown[0]);
        }
        if shown != wanted {
            self.put_away = Some(wanted);
            self.say("Airport radars measure only reflectivity and velocity");
        }
    }

    /// Puts a product in the half in focus. One the other half has changes places with it.
    pub fn put(&mut self, product: Product) {
        if let Some(c) = self.compare.as_mut().filter(|c| c.other == product) {
            c.other = self.product;
        }
        self.product = product;
        self.put_away = None;
    }

    /// Moves the focus to a half that shows velocity, or puts storm-relative velocity in one:
    /// beside reflectivity if that's there, since a storm is read from both.
    pub fn show_velocity(&mut self) {
        let is_velocity = |p: Product| p.moment() == Moment::Velocity;
        let [left, right] = self.products();
        let beside = |p: Product| if left == p { Some(Side::Right) } else if right == p { Some(Side::Left) } else { None };
        let side = match self.focus() {
            focus if is_velocity(self.product) => focus,
            focus if is_velocity(focus.pick(right, left)) => focus.across(),
            focus => beside(Product::Reflectivity).unwrap_or(focus),
        };
        self.focus_on(side);
        self.choose(if is_velocity(self.product) { self.product } else { Product::StormRelative });
    }

    // ---- the pointer

    pub fn enter(&mut self, side: Side) {
        self.over = Some(side);
    }

    /// The pointer has left a half, perhaps for the other, which may have said so first.
    pub fn leave(&mut self, side: Side) {
        if self.over.is_some_and(|over| over != side) {
            return;
        }
        self.forget_pointer();
    }

    pub fn forget_pointer(&mut self) {
        (self.pointer, self.hovered_site, self.over) = (None, None, None);
    }

    /// Where a drag that began in `from` has the pointer, in the half it's now over.
    pub fn dragged_to(&mut self, from: Side, at: [f32; 2]) -> [f32; 2] {
        if !self.is_split() {
            return at;
        }
        let (side, at) = reach(from, at, self.size[0]);
        self.enter(side);
        at
    }

    /// Where to mark the pointer in a half it isn't in.
    pub fn mirrored(&self, side: Side) -> Option<[f32; 2]> {
        let over = self.over.filter(|_| self.is_split())?;
        self.pointer.filter(|_| over != side)
    }

    /// Whether a half carries what's said once, such as a measurement: the one with the focus, or
    /// with the pointer while a measurement follows it.
    pub fn speaks(&self, side: Side) -> bool {
        let following = self.measure.as_ref().is_some_and(|m| m.to.is_none() || m.grip.is_some());
        let over = self.over.filter(|_| following);
        !self.is_split() || over.unwrap_or(self.focused_half()) == side
    }

    // ---- room in the window

    /// Where the map goes in the window: its left edge, and the size of a half, or of all of it
    /// while it's whole. Halves make room for open panels, which would hide most of one.
    pub fn map_place(&self) -> (f32, [f32; 2]) {
        if !self.is_split() {
            return (0.0, self.window);
        }
        let panel = [(self.places_open, PANEL_W), (self.layers_open, LAYERS_W)].into_iter().filter(|p| p.0).map(|p| p.1).fold(0.0, f32::max);
        let left = if panel > 0.0 { self.lead + panel + MARGIN } else { 0.0 };
        let right = if self.list_open { PANEL_W + 2.0 * MARGIN } else { 0.0 };
        halves(self.window, left, right)
    }

    /// Takes up a new layout of the map, keeping the ground that was in view, and says whether there
    /// was one. A flight in progress lands on the same ground too.
    pub fn fit(&mut self) -> bool {
        let (from, to) = (self.size, self.map_place().1);
        if self.window[0] == 0.0 || from[0] == 0.0 || from == to {
            return false;
        }
        let before = self.camera;
        self.camera = refit(before, from, to);
        if let Some(flight) = &mut self.moving.flight {
            (flight.from, flight.to) = (refit(flight.from, from, to), refit(flight.to, from, to));
        }
        self.moving.zooming = self.moving.zooming.map(|(left, at)| (left, self.camera.project(before.unproject(at, from), to)));
        self.size = to;
        // Both were in the old layout's points.
        self.moving.drag = None;
        self.forget_pointer();
        true
    }

    /// The camera for the whole country, which is never split, as it would be at today's size.
    pub fn country(&self) -> Camera {
        let whole = if self.is_split() { self.window } else { self.size };
        refit(crate::geo::country(whole), whole, self.size)
    }
}

#[cfg(test)]
mod tests {
    use rune::Phase;

    use super::*;
    use crate::command::Command;
    use crate::geo::{self, Flight, Point};
    use crate::measuring::Measure;

    fn split() -> State {
        let mut s = State::new();
        s.site = geo::site("KTLX").unwrap();
        s.on_resize([0.0, 0.0, 1280.0, 820.0]);
        s.toggle_compare();
        s.fit();
        s
    }

    /// The products in the halves, and the one the dock is on.
    fn shown(s: &State) -> ([Product; 2], Product) {
        (Side::BOTH.map(|side| s.product_in(side)), s.shown_product())
    }

    use Product::{Correlation, Reflectivity, StormRelative, Velocity};

    #[test]
    fn splitting_sets_the_product_on_show_beside_another() {
        assert_eq!(shown(&split()), ([Reflectivity, StormRelative], Reflectivity));
        let mut s = State::new();
        s.product = Correlation;
        s.toggle_compare();
        assert_eq!(shown(&s), ([Reflectivity, Correlation], Correlation));
        s.toggle_compare();
        assert_eq!(shown(&s), ([Correlation; 2], Correlation), "the one in focus stays");
    }

    #[test]
    fn a_product_goes_to_the_half_in_focus_and_never_to_both() {
        let mut s = split();
        s.choose(Velocity);
        assert_eq!(shown(&s), ([Velocity, StormRelative], Velocity));
        s.focus_on(Side::Right);
        assert_eq!(shown(&s), ([Velocity, StormRelative], StormRelative));
        s.choose(Velocity);
        assert_eq!(shown(&s), ([StormRelative, Velocity], Velocity), "they change places");
    }

    #[test]
    fn the_rotation_meter_finds_or_makes_a_half_with_velocity() {
        let mut s = split();
        s.toggle_rotation();
        assert_eq!(shown(&s), ([Reflectivity, StormRelative], StormRelative));
        s.toggle_rotation();
        s.choose(Correlation);
        s.focus_on(Side::Left);
        s.toggle_rotation();
        assert_eq!(shown(&s), ([Reflectivity, StormRelative], StormRelative), "reflectivity stays beside it");
        s.toggle_rotation();
        s.choose(Velocity);
        s.focus_on(Side::Left);
        s.choose(Correlation);
        s.toggle_rotation();
        assert_eq!(shown(&s), ([Correlation, Velocity], Velocity), "either velocity will do");
    }

    #[test]
    fn splitting_and_panels_keep_the_same_ground_in_view() {
        let mut s = split();
        s.toggle_compare();
        s.fit();
        // As far as the nearest edge, in metres.
        let reach = |s: &State| s.size[0].min(s.size[1]) as f64 / 2.0 / s.camera.scale() / s.camera.center.per_metre();
        let (before, whole) = (s.camera, reach(&s));
        let changes: [fn(&mut State); 5] = [State::toggle_compare, |s| s.list_open = true, |s| s.places_open = true, |s| s.list_open = false, |s| s.places_open = false];
        for change in changes {
            change(&mut s);
            assert!(s.fit() && !s.fit(), "it settles at once");
            assert_eq!(s.camera.center, before.center);
            assert!((reach(&s) / whole - 1.0).abs() < 1e-6);
        }
        assert_eq!(s.size, [640.0, 820.0]);
        s.toggle_compare();
        s.fit();
        assert!((s.camera.zoom - before.zoom).abs() < 1e-9 && s.size == [1280.0, 820.0]);
    }

    #[test]
    fn a_flight_under_way_lands_on_the_same_ground() {
        let mut s = split();
        s.toggle_compare();
        s.fit();
        let at = geo::site("KFWS").unwrap().at;
        s.moving.flight = Some(Flight::new(s.camera, Camera::around(at, 90_000.0, s.size), 0.0));
        s.toggle_compare();
        s.fit();
        let (to, want) = (s.bound_for(), Camera::around(at, 90_000.0, s.size));
        assert!(to.center == want.center && (to.zoom - want.zoom).abs() < 1e-6);
    }

    #[test]
    fn resizing_the_window_keeps_the_centre_and_the_scale() {
        let mut s = split();
        let before = s.camera;
        s.on_resize([0.0, 0.0, 920.0, 560.0]);
        assert_eq!((s.size, s.camera), ([460.0, 560.0], before));
        assert!(!s.fit());
    }

    #[test]
    fn halves_make_room_for_panels_that_leave_enough() {
        let small = [920.0, 560.0];
        assert_eq!(halves(small, 0.0, 348.0), (0.0, [286.0, 560.0]));
        assert_eq!(halves(small, 426.0, 0.0), (426.0, [247.0, 560.0]));
        assert_eq!(halves(small, 426.0, 348.0), (0.0, [286.0, 560.0]), "with both open, one lies over the map");
        assert_eq!(halves([1280.0, 820.0], 426.0, 348.0), (426.0, [253.0, 820.0]));
    }

    #[test]
    fn a_drag_over_the_divider_goes_on_in_the_other_half() {
        assert_eq!(reach(Side::Left, [650.0, 9.0], 640.0), (Side::Right, [10.0, 9.0]));
        assert_eq!(reach(Side::Right, [-10.0, 9.0], 640.0), (Side::Left, [630.0, 9.0]));
        assert_eq!(reach(Side::Left, [-10.0, 9.0], 640.0), (Side::Left, [-10.0, 9.0]), "off the map is not the other half");
        assert_eq!(reach(Side::Right, [650.0, 9.0], 640.0), (Side::Right, [650.0, 9.0]));

        let mut s = split();
        s.toggle_measure();
        for (phase, x) in [(Phase::Down, 600.0), (Phase::Move, 700.0), (Phase::Up, 700.0)] {
            let at = s.dragged_to(Side::Left, [x, 300.0]);
            s.drag_measure(phase, at);
        }
        let Some(Measure { to: Some(to), .. }) = s.measure else { panic!("nothing measured") };
        assert_eq!(s.camera.project(to, s.size).map(f32::round), [60.0, 300.0]);
        assert!(s.speaks(Side::Left), "the pointer isn't what the finished one goes by");
        s.focus_on_pointer();
        assert!(s.speaks(Side::Right) && !s.speaks(Side::Left));
    }

    #[test]
    fn products_an_airport_radar_lacks_come_back_with_one_that_has_them() {
        let (tampa, ruskin) = (geo::site("TTPA").unwrap(), geo::site("KTBW").unwrap());
        let mut s = State::new();
        s.compare = None;
        s.site = ruskin;
        s.product = Product::Correlation;
        s.open_site(tampa);
        assert_eq!((s.product, s.prefs().product), (Reflectivity, Product::Correlation));
        assert!(s.notice.is_some() && !s.can(Command::Show(Product::Correlation)) && !s.can(Command::Dealias));
        s.open_site(ruskin);
        assert_eq!(s.product, Product::Correlation);

        s.open_site(tampa);
        s.choose(Product::Velocity);
        s.open_site(ruskin);
        assert_eq!(s.product, Product::Velocity, "chosen since");
    }

    #[test]
    fn halves_stay_different_on_an_airport_radar() {
        let (tampa, ruskin) = (geo::site("TTPA").unwrap(), geo::site("KTBW").unwrap());
        for (chosen, stand_in) in [
            ([Product::Correlation, StormRelative], [Reflectivity, StormRelative]),
            ([Reflectivity, Product::SpectrumWidth], [Reflectivity, Product::Velocity]),
            ([Product::SpectrumWidth, Product::Correlation], [Reflectivity, Product::Velocity]),
            ([StormRelative, Reflectivity], [StormRelative, Reflectivity]),
        ] {
            for focus in Side::BOTH {
                let mut s = split();
                s.site = ruskin;
                s.product = focus.pick(chosen[0], chosen[1]);
                s.compare = Some(Compare { focus, other: focus.pick(chosen[1], chosen[0]) });
                s.open_site(tampa);
                assert_eq!((s.products(), s.focus()), (stand_in, focus));
                s.focus_on(focus.across());
                s.open_site(ruskin);
                assert_eq!(s.products(), chosen);
            }
        }
    }

    #[test]
    fn the_pointer_is_mirrored_and_survives_crossing_over() {
        let mut s = split();
        s.enter(Side::Left);
        s.pointer = Some([20.0, 30.0]);
        assert_eq!((s.mirrored(Side::Left), s.mirrored(Side::Right)), (None, Some([20.0, 30.0])));
        s.enter(Side::Right);
        s.leave(Side::Left);
        assert_eq!((s.mirrored(Side::Left), s.mirrored(Side::Right)), (Some([20.0, 30.0]), None));
        s.leave(Side::Right);
        assert_eq!((s.pointer, s.mirrored(Side::Left)), (None, None));
    }

    #[test]
    fn the_national_picture_is_whole_and_the_halves_come_back_with_a_radar() {
        let mut s = split();
        let settle = |s: &mut State| {
            s.camera = s.moving.flight.take().map_or(s.camera, |f| f.to);
            s.update_view();
            s.fit();
        };
        s.toggle_national();
        s.update_view();
        s.fit();
        assert!(s.is_split(), "until it gets there");
        settle(&mut s);
        assert!(s.national && !s.is_split());
        let country = geo::country(s.window);
        assert!(s.size == s.window && s.camera.center == country.center && (s.camera.zoom - country.zoom).abs() < 1e-6);
        assert_eq!(shown(&s).1, Reflectivity);

        s.toggle_compare();
        s.update_view();
        s.fit();
        assert!(s.national && s.is_split(), "on its way to a radar");
        settle(&mut s);
        assert!(!s.national && s.is_split());
        assert_eq!(shown(&s), ([Reflectivity, StormRelative], Reflectivity));
    }

    #[test]
    fn a_wheel_zoom_into_a_radar_keeps_its_ground_as_the_map_splits() {
        let mut s = split();
        let at = [900.0, 200.0];
        (s.national, s.mosaics.wanted) = (true, true);
        s.fit();
        let ground = s.camera.unproject(at, s.size);
        s.moving.zooming = Some((1.0, at));
        (s.national, s.mosaics.wanted) = (false, false);
        s.fit();
        let held: Point = s.camera.unproject(s.moving.zooming.unwrap().1, s.size);
        assert!((held.x - ground.x).abs() < 1e-9 && (held.y - ground.y).abs() < 1e-9);
    }
}
