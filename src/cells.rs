//! Storm cells and where they're heading, from the radars' own tracking.

use rune::AppHandle;

use crate::State;

#[derive(Default)]
pub struct Cells {}

impl State {
    pub fn toggle_cells(&mut self) {
        self.layers.cells = !self.layers.cells;
    }
}

pub fn start(_app: &AppHandle<State>) {}
