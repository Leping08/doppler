//! Infrared satellite clouds, under the radar.

use rune::AppHandle;

use crate::State;

#[derive(Default)]
pub struct Satellite {}

impl State {
    pub fn toggle_satellite(&mut self) {
        self.layers.satellite = !self.layers.satellite;
    }
}

pub fn start(_app: &AppHandle<State>) {}
