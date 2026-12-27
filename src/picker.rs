//! The radar search: which radars match what's typed, and the keys that choose one.

use rune::{Key, KeyEvent, TextEdit, Tx};

use crate::State;
use crate::geo::{self, SITES, Site};

#[derive(Default)]
pub struct Picker {
    pub query: TextEdit,
    pub index: usize,
}

impl State {
    pub fn open_picker(&mut self, tx: &mut Tx) {
        self.close_menu();
        self.picker = Some(Picker::default());
        tx.focus_when_shown("search", false);
    }

    pub fn on_picker_key(&mut self, e: &KeyEvent) -> bool {
        let found = self.matches();
        let Some(picker) = &mut self.picker else { return false };
        match e.key {
            Key::Down => picker.index = (picker.index + 1).min(found.len().saturating_sub(1)),
            Key::Up => picker.index = picker.index.saturating_sub(1),
            Key::Escape => self.picker = None,
            Key::Enter => {
                if let Some(site) = found.get(picker.index).or(found.first()) {
                    self.open_site(site);
                }
            }
            _ => {
                picker.index = 0;
                return false;
            }
        }
        true
    }

    /// Radars for the picker: matches for the query, else the ones nearest the view.
    pub fn matches(&self) -> Vec<&'static Site> {
        const SHOWN: usize = 7;
        let query = self.picker.as_ref().map(|p| p.query.text.trim().to_lowercase()).unwrap_or_default();
        let from = self.camera.center;
        let rank = |s: &Site| {
            let (id, name) = (s.id.to_lowercase(), s.name.to_lowercase());
            if id == query || id.get(1..) == Some(&query) {
                Some(0)
            } else if name.starts_with(&query) {
                Some(1)
            } else if id.contains(&query) || name.contains(&query) {
                Some(2)
            } else {
                None
            }
        };
        let mut found: Vec<(i32, f64, &Site)> =
            SITES.iter().filter_map(|s| Some((rank(s)?, geo::distance_bearing(from, s.at).0, s))).collect();
        found.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        found.into_iter().take(SHOWN).map(|f| f.2).collect()
    }
}
