//! What the map shows besides the radar and warnings.

use serde::{Deserialize, Serialize};

use crate::State;
use crate::satellite::kind::Kind;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layers {
    pub cells: bool,
    pub satellite: bool,
    /// The kind of picture the satellite layer shows.
    pub clouds: Kind,
    pub stations: bool,
    /// Day and night, and the sun at a place.
    pub sun: bool,
    /// The card with the sun's times at a place, while the sun is on show.
    pub sun_card: bool,
    /// The ring around that place.
    pub sun_ring: bool,
    /// County names and highway shields, once the map is close enough for them.
    pub names: bool,
    /// A forecast's values, written across the map.
    pub values: bool,
}

impl Default for Layers {
    fn default() -> Self {
        Self { cells: false, satellite: false, clouds: Kind::Infrared, stations: false, sun: false, sun_card: false, sun_ring: false, names: true, values: false }
    }
}

impl State {
    pub fn toggle_layers(&mut self) {
        (self.picker, self.editing, self.places_open) = (None, None, false);
        self.layers_open = !self.layers_open;
    }
}
