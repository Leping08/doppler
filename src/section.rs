//! A slice through the storm along a line, from every tilt at hand.

use crate::State;

#[derive(Default)]
pub struct Section {}

impl State {
    pub fn toggle_section(&mut self) {
        let on = self.section.is_some();
        self.end_tools();
        self.section = (!on).then(Section::default);
    }
}
