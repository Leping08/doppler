//! Two products side by side, over the same ground.

use crate::State;

#[derive(Default)]
pub struct Compare {}

impl State {
    pub fn toggle_compare(&mut self) {
        self.compare = if self.compare.is_some() { None } else { Some(Compare::default()) };
    }
}
