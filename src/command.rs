//! Everything the user can tell Doppler to do. Keys, the menu bar and the layers panel all read this.

use rune::Tx;

use crate::State;
use crate::forecast::MODELS;
use crate::palette::Product;
use crate::rainfall::Period;
use crate::recovery::now_ms;
use crate::satellite::kind::Kind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Show(Product),
    Rainfall(Period),
    Forecast,
    NextModel,
    NextField,
    Values,
    Play,
    StepBack,
    StepForward,
    HigherTilt,
    LowerTilt,
    Dealias,
    Smooth,
    Compare,
    Cells,
    Satellite,
    Clouds(Kind),
    NextClouds,
    Stations,
    Sun,
    SunCard,
    SunRing,
    Names,
    Measure,
    Rotation,
    Section,
    FindRadar,
    NextRadar,
    PreviousRadar,
    Locate,
    National,
    Recentre,
    ZoomIn,
    ZoomOut,
    Places,
    Warnings,
    Layers,
    NextMap,
    Theme,
    Settings,
}

impl Command {
    /// In the order the menus list them.
    pub const ALL: &[Command] = &[
        Command::Show(Product::Reflectivity),
        Command::Show(Product::Velocity),
        Command::Show(Product::StormRelative),
        Command::Show(Product::Correlation),
        Command::Show(Product::SpectrumWidth),
        Command::Show(Product::DifferentialReflectivity),
        Command::Rainfall(Period::Day),
        Command::Rainfall(Period::TwoDays),
        Command::Rainfall(Period::ThreeDays),
        Command::Forecast,
        Command::NextModel,
        Command::NextField,
        Command::Values,
        Command::Play,
        Command::StepBack,
        Command::StepForward,
        Command::HigherTilt,
        Command::LowerTilt,
        Command::Dealias,
        Command::Smooth,
        Command::Compare,
        Command::Cells,
        Command::Satellite,
        Command::Clouds(Kind::Infrared),
        Command::Clouds(Kind::WaterVapor),
        Command::Clouds(Kind::StormTops),
        Command::Clouds(Kind::TrueColor),
        Command::Clouds(Kind::Visible),
        Command::NextClouds,
        Command::Stations,
        Command::Sun,
        Command::SunCard,
        Command::SunRing,
        Command::Names,
        Command::Measure,
        Command::Rotation,
        Command::Section,
        Command::FindRadar,
        Command::NextRadar,
        Command::PreviousRadar,
        Command::Locate,
        Command::National,
        Command::Recentre,
        Command::ZoomIn,
        Command::ZoomOut,
        Command::Places,
        Command::Warnings,
        Command::Layers,
        Command::NextMap,
        Command::Theme,
        Command::Settings,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Command::Show(product) => product.name(),
            Command::Rainfall(period) => period.name(),
            Command::Forecast => "Forecast",
            Command::NextModel => "Next forecast model",
            Command::NextField => "Next forecast field",
            Command::Values => "Values on the map",
            Command::Play => "Play",
            Command::StepBack => "Step back",
            Command::StepForward => "Step forward",
            Command::HigherTilt => "Higher tilt",
            Command::LowerTilt => "Lower tilt",
            Command::Dealias => "Dealias velocities",
            Command::Smooth => "Smooth radar bins",
            Command::Compare => "Side by side",
            Command::Cells => "Storm cells",
            Command::Satellite => "Satellite clouds",
            Command::Clouds(kind) => kind.name(),
            Command::NextClouds => "Next cloud picture",
            Command::Stations => "Weather stations",
            Command::Sun => "Sunrise and sunset",
            Command::SunCard => "Sun times card",
            Command::SunRing => "Sun direction ring",
            Command::Names => "Road and county names",
            Command::Measure => "Measure a distance",
            Command::Rotation => "Measure rotation",
            Command::Section => "Cross-section",
            Command::FindRadar => "Find a radar",
            Command::NextRadar => "Next radar here",
            Command::PreviousRadar => "Previous radar here",
            Command::Locate => "Go to my location",
            Command::National => "The whole country",
            Command::Recentre => "Recentre on the radar",
            Command::ZoomIn => "Zoom in",
            Command::ZoomOut => "Zoom out",
            Command::Places => "Your places",
            Command::Warnings => "Warnings",
            Command::Layers => "Layers",
            Command::NextMap => "Next map style",
            Command::Theme => "White map",
            Command::Settings => "Settings",
        }
    }

    /// The key that runs it, as typed with nothing but Shift held.
    pub fn key(self) -> Option<&'static str> {
        Some(match self {
            Command::Show(Product::Reflectivity) => "1",
            Command::Show(Product::Velocity) => "2",
            Command::Show(Product::StormRelative) => "3",
            Command::Show(Product::Correlation) => "4",
            Command::Show(Product::SpectrumWidth) => "5",
            Command::Show(Product::DifferentialReflectivity) => "6",
            Command::Rainfall(Period::Day) => "7",
            Command::Rainfall(Period::TwoDays) => "8",
            Command::Rainfall(Period::ThreeDays) => "9",
            Command::Forecast => "f",
            Command::NextModel => "k",
            Command::NextField => "q",
            Command::Values => "z",
            Command::Play => " ",
            Command::Dealias => "d",
            Command::Smooth => "s",
            Command::Compare => "v",
            Command::Cells => "c",
            Command::Satellite => "i",
            Command::NextClouds => "e",
            Command::Stations => "o",
            Command::Sun => "u",
            Command::Names => "h",
            Command::Measure => "m",
            Command::Rotation => "r",
            Command::Section => "x",
            Command::NextRadar => "b",
            Command::PreviousRadar => "B",
            Command::Locate => "l",
            Command::National => "n",
            Command::Recentre => "0",
            Command::ZoomIn => "=",
            Command::ZoomOut => "-",
            Command::Places => "p",
            Command::Warnings => "w",
            Command::Layers => "y",
            Command::NextMap => "g",
            Command::Theme => "t",
            // Arrows and shortcuts with ⌘ have no text of their own.
            Command::StepBack | Command::StepForward | Command::HigherTilt | Command::LowerTilt | Command::FindRadar | Command::Settings => return None,
            // `NextClouds` goes through these.
            Command::Clouds(_) => return None,
            Command::SunCard | Command::SunRing => return None,
        })
    }

    pub fn for_key(text: &str) -> Option<Self> {
        let text = if text == "+" { "=" } else { text };
        Self::ALL.iter().copied().find(|c| c.key() == Some(text))
    }
}

impl State {
    pub fn run(&mut self, command: Command, tx: &mut Tx) {
        if !self.can(command) {
            return;
        }
        match command {
            Command::Show(product) => self.choose(product),
            Command::Rainfall(period) => self.toggle_rainfall(period),
            Command::Forecast => self.toggle_forecast(),
            Command::NextModel => self.next_model(),
            Command::NextField => self.next_field(),
            Command::Values => self.layers.values = !self.layers.values,
            Command::Play if self.forecast.on => self.play_forecast(),
            Command::StepBack if self.forecast.on => self.step_forecast(-1),
            Command::StepForward if self.forecast.on => self.step_forecast(1),
            Command::Play => self.toggle_play(tx),
            Command::StepBack => self.step(-1),
            Command::StepForward => self.step(1),
            Command::HigherTilt => self.step_tilt(1),
            Command::LowerTilt => self.step_tilt(-1),
            Command::Dealias => self.unfold = !self.unfold,
            Command::Smooth => self.smooth = !self.smooth,
            Command::Compare => self.toggle_compare(),
            Command::Cells => self.toggle_cells(),
            Command::Satellite => self.toggle_satellite(),
            Command::Clouds(kind) => self.show_clouds(kind),
            Command::NextClouds => self.next_clouds(),
            Command::Stations => self.toggle_stations(),
            Command::Sun => self.layers.sun = !self.layers.sun,
            Command::SunCard => self.layers.sun_card = !self.layers.sun_card,
            Command::SunRing => self.layers.sun_ring = !self.layers.sun_ring,
            Command::Names => self.layers.names = !self.layers.names,
            Command::Measure => self.toggle_measure(),
            Command::Rotation => self.toggle_rotation(),
            Command::Section => {
                self.show_radar_for_tool();
                self.toggle_section();
            }
            Command::FindRadar => self.open_picker(tx),
            Command::NextRadar => self.step_radar(1),
            Command::PreviousRadar => self.step_radar(-1),
            Command::Locate => self.locate(),
            Command::National => self.toggle_national(),
            Command::Recentre => self.recentre(),
            Command::ZoomIn => self.zoom_by(0.7),
            Command::ZoomOut => self.zoom_by(-0.7),
            Command::Places => self.toggle_places(),
            Command::Warnings => self.list_open = !self.list_open,
            Command::Layers => self.toggle_layers(),
            Command::NextMap => self.next_map(),
            Command::Theme => self.toggle_theme(),
            Command::Settings => self.open_settings(tx),
        }
    }

    /// Whether a command that turns something on has. `None` for one that only does something.
    pub fn is_on(&self, command: Command) -> Option<bool> {
        Some(match command {
            Command::Show(product) => !self.radar_hidden() && self.shown_product() == product,
            Command::Rainfall(period) => self.rainfall.shown == Some(period),
            Command::Forecast => self.forecast.on,
            Command::Values => self.layers.values,
            Command::Play => self.is_playing() || self.forecast.is_playing(),
            Command::Dealias => self.unfold,
            Command::Smooth => self.smooth,
            Command::Compare => self.is_split(),
            Command::Cells => self.layers.cells,
            Command::Satellite => self.layers.satellite,
            Command::Clouds(kind) => self.layers.satellite && self.layers.clouds == kind,
            Command::Stations => self.layers.stations,
            Command::Sun => self.layers.sun,
            Command::SunCard => self.layers.sun && self.layers.sun_card,
            Command::SunRing => self.layers.sun && self.layers.sun_ring,
            Command::Names => self.layers.names,
            Command::Measure => self.measure.is_some(),
            Command::Rotation => self.metering().is_some(),
            Command::Section => self.sectioning().is_some(),
            Command::National => self.national,
            Command::Places => self.places_open,
            Command::Warnings => self.list_open,
            Command::Layers => self.layers_open,
            Command::Theme => self.theme == crate::Theme::Light,
            _ => return None,
        })
    }

    /// Whether a command would do anything now.
    pub fn can(&self, command: Command) -> bool {
        match command {
            Command::NextModel => self.forecast.on && MODELS.len() > 1,
            Command::NextField | Command::Values => self.forecast.on,
            // These are of now, or of the past.
            Command::Cells | Command::Satellite | Command::Clouds(_) | Command::NextClouds | Command::Stations if self.forecast.on => false,
            Command::Play | Command::StepBack | Command::StepForward if self.forecast.on => self.forecast.steps(now_ms()).len() > 1,
            // The radar and its loop are out of sight.
            Command::Play | Command::StepBack | Command::StepForward | Command::HigherTilt | Command::LowerTilt | Command::NextRadar | Command::PreviousRadar
                if self.radar_hidden() => false,
            Command::HigherTilt => !self.national && self.tilt_index().is_some_and(|i| i + 1 < self.tilts.len()),
            Command::LowerTilt => !self.national && self.tilt_index().is_some_and(|i| i > 0),
            Command::Play => self.is_playing() || self.times().len() > 1,
            Command::StepBack | Command::StepForward => self.times().len() > 1,
            Command::NextRadar | Command::PreviousRadar => !self.national,
            // They're of one radar, but can be turned off anywhere.
            Command::Cells => !self.national || self.layers.cells,
            // They add to what the sun's layer shows.
            Command::SunCard | Command::SunRing => self.layers.sun,
            // The national picture has no heights.
            Command::Section => !self.national,
            // From the national picture this goes to a radar that has it.
            Command::Show(product) => self.national || self.site.measures(product.moment()),
            // An airport's velocities come unfolded.
            Command::Dealias => self.national || !self.site.is_airport(),
            _ => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_is_listed_once_and_no_two_share_a_key() {
        for (i, command) in Command::ALL.iter().enumerate() {
            assert!(!Command::ALL[..i].contains(command), "{command:?} is listed twice");
            let Some(key) = command.key() else { continue };
            assert_eq!(Command::for_key(key), Some(*command), "{key:?} runs another");
        }
        for product in Product::ALL {
            assert!(Command::ALL.contains(&Command::Show(product)));
        }
        assert_eq!(Command::for_key("+"), Some(Command::ZoomIn));
        assert_eq!(Command::for_key("j"), None);
    }
}
