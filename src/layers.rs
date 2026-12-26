//! What the map shows besides the radar and warnings.

use serde::{Deserialize, Serialize};

use crate::State;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layers {
    pub cells: bool,
    pub satellite: bool,
    pub stations: bool,
    /// Day and night, and the sun at a place.
    pub sun: bool,
    /// County names and highway shields, once the map is close enough for them.
    pub names: bool,
}

impl Default for Layers {
    fn default() -> Self {
        Self { cells: false, satellite: false, stations: false, sun: false, names: true }
    }
}

impl State {
    pub fn toggle_layers(&mut self) {
        (self.picker, self.editing, self.places_open) = (None, None, false);
        self.layers_open = !self.layers_open;
    }
}
