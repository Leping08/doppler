//! Readings from weather stations.

use rune::AppHandle;

use crate::State;

#[derive(Default)]
pub struct Stations {}

impl State {
    pub fn toggle_stations(&mut self) {
        self.layers.stations = !self.layers.stations;
    }
}

pub fn start(_app: &AppHandle<State>) {}
