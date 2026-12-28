//! What the map shows, all but the warnings that stand out.

use rune::AppHandle;
use serde::{Deserialize, Serialize};

use crate::polling::Show;
use crate::satellite::kind::Kind;
use crate::{State, cells, fires, hurricanes, satellite, stations};

/// Something to turn on or off. A new one starts here: every `match` in this file covers them all, so the compiler
/// asks for the rest, and tests ask for its place in the menus and the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Warnings,
    Cells,
    Satellite,
    Stations,
    Fires,
    Hurricanes,
    Sun,
    SunCard,
    SunRing,
    Names,
    Values,
}

impl Layer {
    pub const ALL: [Layer; 11] = [
        Layer::Warnings,
        Layer::Cells,
        Layer::Satellite,
        Layer::Stations,
        Layer::Fires,
        Layer::Hurricanes,
        Layer::Sun,
        Layer::SunCard,
        Layer::SunRing,
        Layer::Names,
        Layer::Values,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Layer::Warnings => "Winter, wind and other warnings",
            Layer::Cells => "Storm cells",
            Layer::Satellite => "Satellite clouds",
            Layer::Stations => "Weather stations",
            Layer::Fires => "Wildfires",
            Layer::Hurricanes => "Hurricane tracks",
            Layer::Sun => "Sunrise and sunset",
            Layer::SunCard => "Sun times card",
            Layer::SunRing => "Sun direction ring",
            Layer::Names => "Road and county names",
            Layer::Values => "Values on the map",
        }
    }

    pub fn key(self) -> Option<&'static str> {
        match self {
            Layer::Cells => Some("c"),
            Layer::Satellite => Some("i"),
            Layer::Stations => Some("o"),
            Layer::Fires => Some("a"),
            Layer::Hurricanes => Some("j"),
            Layer::Sun => Some("u"),
            Layer::Names => Some("h"),
            Layer::Values => Some("z"),
            Layer::Warnings | Layer::SunCard | Layer::SunRing => None,
        }
    }

    /// Starts its feed, if it has one of its own.
    pub fn start(self, app: &AppHandle<State>) {
        match self {
            Layer::Cells => cells::start(app),
            Layer::Satellite => satellite::feed::start(app),
            Layer::Stations => stations::start(app),
            Layer::Fires => fires::start(app),
            Layer::Hurricanes => hurricanes::start(app),
            // The warnings' feed is always there.
            Layer::Warnings | Layer::Sun | Layer::SunCard | Layer::SunRing | Layer::Names | Layer::Values => {}
        }
    }
}

/// How solid clouds can be, in percent, from the least. That still shows some, so that a map without any never comes from this.
pub const CLOUD_SOLIDITY: std::ops::RangeInclusive<u8> = 20..=100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layers {
    /// The radar's view, or the satellite's. Rainfall and forecasts take the place of either, and leave this as it was.
    pub radar: bool,
    /// Every warning but those for tornadoes, severe thunderstorms and flash floods, which always show. The list has them
    /// all the same.
    pub warnings: bool,
    pub cells: bool,
    /// Clouds under the radar or rainfall. The satellite's own view has them either way.
    pub satellite: bool,
    /// The kind of picture, in both.
    pub clouds: Kind,
    /// How much of the map they hide, for every kind, within [`CLOUD_SOLIDITY`].
    pub cloud_solidity: u8,
    pub stations: bool,
    /// Wildfires burning now, and the ground they've burned.
    pub fires: bool,
    /// Tropical storms, and where they're expected to go.
    pub hurricanes: bool,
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
        Self {
            radar: true,
            warnings: true,
            cells: false,
            satellite: false,
            clouds: Kind::Infrared,
            cloud_solidity: *CLOUD_SOLIDITY.end(),
            stations: false,
            fires: false,
            hurricanes: false,
            sun: false,
            sun_card: false,
            sun_ring: false,
            names: true,
            values: false,
        }
    }
}

impl Layers {
    fn switch(&mut self, layer: Layer) -> &mut bool {
        match layer {
            Layer::Warnings => &mut self.warnings,
            Layer::Cells => &mut self.cells,
            Layer::Satellite => &mut self.satellite,
            Layer::Stations => &mut self.stations,
            Layer::Fires => &mut self.fires,
            Layer::Hurricanes => &mut self.hurricanes,
            Layer::Sun => &mut self.sun,
            Layer::SunCard => &mut self.sun_card,
            Layer::SunRing => &mut self.sun_ring,
            Layer::Names => &mut self.names,
            Layer::Values => &mut self.values,
        }
    }

    fn has(mut self, layer: Layer) -> bool {
        *self.switch(layer)
    }

    pub fn cloud_opacity(&self) -> f32 {
        self.cloud_solidity as f32 / 100.0
    }

    /// Where that is on its slider, from 0 to 1.
    pub fn cloud_share(&self) -> f32 {
        let (least, most) = (*CLOUD_SOLIDITY.start() as f32, *CLOUD_SOLIDITY.end() as f32);
        (self.cloud_solidity as f32 - least) / (most - least)
    }

    pub fn set_cloud_share(&mut self, share: f32) {
        let (least, most) = (*CLOUD_SOLIDITY.start() as f32, *CLOUD_SOLIDITY.end() as f32);
        self.cloud_solidity = (least + share.clamp(0.0, 1.0) * (most - least)).round() as u8;
    }
}

impl State {
    pub fn toggle_layer(&mut self, layer: Layer) {
        let on = self.layers.switch(layer);
        *on = !*on;
        match layer {
            Layer::Cells => {
                self.cells.selected = None;
                self.follow_cells(false);
            }
            Layer::Satellite => {
                self.steer_satellite();
            }
            Layer::Stations => self.tend_stations(),
            Layer::Fires => {
                self.fires.selected = None;
                self.tend_fires();
            }
            Layer::Hurricanes => {
                self.hurricanes.selected = None;
                self.tend_hurricanes();
            }
            Layer::Warnings | Layer::Sun | Layer::SunCard | Layer::SunRing | Layer::Names | Layer::Values => {}
        }
    }

    pub fn is_layer_on(&self, layer: Layer) -> bool {
        match layer {
            Layer::SunCard | Layer::SunRing => self.layers.sun && self.layers.has(layer),
            Layer::Satellite => self.is_satellite_view() || self.layers.satellite,
            Layer::Warnings | Layer::Cells | Layer::Stations | Layer::Fires | Layer::Hurricanes | Layer::Sun | Layer::Names | Layer::Values => {
                self.layers.has(layer)
            }
        }
    }

    pub fn can_toggle_layer(&self, layer: Layer) -> bool {
        match layer {
            // These are of now, or of the past. Cells are of one radar too, but can be turned off anywhere it's on.
            Layer::Cells => !self.forecast.on && !self.is_satellite_view() && (!self.national || self.layers.cells),
            // By themselves the clouds are what's on show, not a layer over it.
            Layer::Satellite => !self.forecast.on && !self.is_satellite_view(),
            Layer::Stations => !self.forecast.on,
            // They add to what the sun's layer shows.
            Layer::SunCard | Layer::SunRing => self.layers.sun,
            Layer::Values => self.forecast.on,
            // Smoke is worth seeing beside the fires it's from, and hurricanes have a forecast of their own.
            Layer::Warnings | Layer::Fires | Layer::Hurricanes | Layer::Sun | Layer::Names => true,
        }
    }

    /// Has its feed try now, after time or the network was lost.
    pub fn retry_layer(&mut self, layer: Layer) {
        match layer {
            Layer::Cells => self.retry_cells(),
            Layer::Satellite => self.retry_satellite(),
            Layer::Stations => self.stations.tell(Show::Again),
            Layer::Fires => self.fires.tell(Show::Again),
            Layer::Hurricanes => self.hurricanes.tell(Show::Again),
            Layer::Warnings | Layer::Sun | Layer::SunCard | Layer::SunRing | Layer::Names | Layer::Values => {}
        }
    }

    /// There's nothing more of it to wait for, for a snapshot.
    pub fn is_layer_settled(&self, layer: Layer) -> bool {
        match layer {
            Layer::Cells => self.is_cells_settled(),
            Layer::Satellite => self.is_satellite_settled(),
            Layer::Stations => !self.layers.stations || self.stations.is_settled(),
            Layer::Fires => !self.layers.fires || self.fires.is_settled(),
            Layer::Hurricanes => !self.layers.hurricanes || self.hurricanes.is_settled(),
            Layer::Warnings | Layer::Sun | Layer::SunCard | Layer::SunRing | Layer::Names | Layer::Values => true,
        }
    }

    /// The fire with its card open, while fires are on the map.
    pub fn selected_fire(&self) -> Option<&fires::Fire> {
        self.fires.selected().filter(|_| self.layers.fires)
    }
}
