//! Everything the user can tell Doppler to do. Keys, the menu bar and the menus on the map all read this.

use rune::Tx;

use crate::State;
use crate::forecast::MODELS;
use crate::layers::Layer;
use crate::menus::Open;
use crate::palette::Product;
use crate::playback::{Ending, Speed};
use crate::rainfall::Period;
use crate::recovery::now_ms;
use crate::satellite::kind::Kind;
use crate::theme::Theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Show(Product),
    Rainfall(Period),
    Forecast,
    NextModel,
    NextField,
    Play,
    StepBack,
    StepForward,
    PlayRuns,
    OlderRun,
    NewerRun,
    NewestRun,
    Speed(Speed),
    Ending(Ending),
    HigherTilt,
    LowerTilt,
    Dealias,
    Smooth,
    Compare,
    Layer(Layer),
    Satellite,
    Clouds(Kind),
    NextClouds,
    Measure,
    Rotation,
    Section,
    Sounding,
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
        Command::Layer(Layer::Values),
        Command::Play,
        Command::StepBack,
        Command::StepForward,
        Command::PlayRuns,
        Command::OlderRun,
        Command::NewerRun,
        Command::NewestRun,
        Command::Speed(Speed::Half),
        Command::Speed(Speed::Normal),
        Command::Speed(Speed::Double),
        Command::Speed(Speed::Quadruple),
        Command::Ending(Ending::Stop),
        Command::Ending(Ending::StartOver),
        Command::Ending(Ending::Rock),
        Command::HigherTilt,
        Command::LowerTilt,
        Command::Dealias,
        Command::Smooth,
        Command::Compare,
        Command::Layer(Layer::Warnings),
        Command::Layer(Layer::Cells),
        Command::Layer(Layer::Satellite),
        Command::Satellite,
        Command::Clouds(Kind::Infrared),
        Command::Clouds(Kind::WaterVapor),
        Command::Clouds(Kind::StormTops),
        Command::Clouds(Kind::TrueColor),
        Command::Clouds(Kind::Visible),
        Command::NextClouds,
        Command::Layer(Layer::Stations),
        Command::Layer(Layer::Fires),
        Command::Layer(Layer::Hurricanes),
        Command::Layer(Layer::Sun),
        Command::Layer(Layer::SunCard),
        Command::Layer(Layer::SunRing),
        Command::Layer(Layer::Names),
        Command::Measure,
        Command::Rotation,
        Command::Section,
        Command::Sounding,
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
            Command::Play => "Play",
            Command::StepBack => "Step back",
            Command::StepForward => "Step forward",
            Command::PlayRuns => "Play the forecast's runs",
            Command::OlderRun => "The run before, for the same time",
            Command::NewerRun => "The run after, for the same time",
            Command::NewestRun => "Back to the newest run",
            Command::Speed(speed) => speed.name(),
            Command::Ending(ending) => ending.name(),
            Command::HigherTilt => "Higher tilt",
            Command::LowerTilt => "Lower tilt",
            Command::Dealias => "Dealias velocities",
            Command::Smooth => "Smooth the picture",
            Command::Compare => "Two maps side by side",
            Command::Layer(layer) => layer.name(),
            // The clouds under the radar are a layer.
            Command::Satellite => "Satellite view",
            Command::Clouds(kind) => kind.name(),
            Command::NextClouds => "Next cloud picture",
            Command::Measure => "Measure a distance",
            Command::Rotation => "Measure rotation",
            Command::Section => "Cross-section",
            Command::Sounding => "Sounding",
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
            Command::Play => " ",
            Command::Dealias => "d",
            Command::Smooth => "s",
            Command::Compare => "v",
            Command::Layer(layer) => return layer.key(),
            Command::NextClouds => "e",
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
            // The card that chooses a run has buttons for them.
            Command::PlayRuns | Command::OlderRun | Command::NewerRun | Command::NewestRun => return None,
            // It's one of the views at the top.
            Command::Satellite => return None,
            // `NextClouds` goes through the kinds, and the menus and bars have the rest.
            Command::Clouds(_) | Command::Speed(_) | Command::Ending(_) | Command::Sounding => return None,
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
            Command::Play if self.forecast.on => self.play_forecast(),
            Command::StepBack if self.forecast.on => self.step_forecast(-1),
            Command::StepForward if self.forecast.on => self.step_forecast(1),
            Command::Play => self.toggle_play(tx),
            Command::StepBack => self.step(-1),
            Command::StepForward => self.step(1),
            Command::PlayRuns => self.play_runs(),
            Command::OlderRun => self.step_run(-1),
            Command::NewerRun => self.step_run(1),
            Command::NewestRun => self.show_newest_run(),
            Command::Speed(speed) => self.set_speed(speed),
            Command::Ending(ending) => self.set_ending(ending),
            Command::HigherTilt => self.step_tilt(1),
            Command::LowerTilt => self.step_tilt(-1),
            Command::Dealias => self.unfold = !self.unfold,
            Command::Smooth => self.smooth = !self.smooth,
            Command::Compare => self.toggle_compare(),
            Command::Layer(layer) => self.toggle_layer(layer),
            Command::Satellite => self.toggle_satellite(),
            Command::Clouds(kind) => self.show_clouds(kind),
            Command::NextClouds => self.next_clouds(),
            Command::Measure => self.toggle_measure(),
            Command::Rotation => self.toggle_rotation(),
            Command::Section => {
                self.show_radar_for_tool();
                // The national picture has no heights, and one drawn before it comes back with the radar.
                if self.national {
                    self.leave_national();
                    if self.section.is_some() {
                        return;
                    }
                }
                self.toggle_section();
            }
            Command::Sounding => {
                // Only a forecast has the air at every height.
                if !self.forecast.on {
                    self.show_forecast();
                }
                self.toggle_sounding();
            }
            Command::FindRadar => self.open_picker(tx),
            Command::NextRadar | Command::PreviousRadar => {
                self.turn_radar_on();
                self.step_radar(if command == Command::NextRadar { 1 } else { -1 });
            }
            Command::Locate => self.locate(),
            Command::National => self.toggle_national(),
            Command::Recentre => self.recentre(),
            Command::ZoomIn => self.zoom_by(0.7),
            Command::ZoomOut => self.zoom_by(-0.7),
            Command::Places => self.toggle(Open::Places),
            Command::Warnings => self.list_open = !self.list_open,
            Command::Layers => self.toggle(Open::Layers),
            Command::NextMap => self.next_map(),
            Command::Theme => self.toggle_theme(),
            // They're with the tools, and stay if they're open already.
            Command::Settings if self.is_open(Open::More) => {}
            Command::Settings => self.toggle(Open::More),
        }
    }

    /// Runs a command from its key. One that the satellite's view has no use for says so instead: a menu shows it's dim, but
    /// a key shows nothing.
    pub fn run_or_explain(&mut self, command: Command, tx: &mut Tx) {
        if !self.is_satellite_view() {
            return self.run(command, tx);
        }
        match command {
            Command::HigherTilt | Command::LowerTilt | Command::Dealias | Command::Smooth | Command::Layer(Layer::Cells) => {
                self.say("That needs the radar. Choose Radar first")
            }
            Command::Layer(Layer::Satellite) => self.say("This view is the clouds. Choose Radar to leave it"),
            _ => self.run(command, tx),
        }
    }

    /// Whether a command that turns something on has. `None` for one that only does something.
    pub fn is_on(&self, command: Command) -> Option<bool> {
        Some(match command {
            Command::Show(product) => !self.is_radar_hidden() && self.shown_product() == product,
            Command::Rainfall(period) => self.rainfall.shown == Some(period),
            Command::Forecast => self.forecast.on,
            Command::Play => self.is_playing() || self.forecast.is_playing(),
            Command::PlayRuns => self.forecast.plays_runs(),
            Command::Speed(speed) => self.playback.pace.speed == speed,
            Command::Ending(ending) => self.playback.pace.ending == ending,
            Command::Dealias => self.unfold,
            Command::Smooth => self.smooth,
            Command::Compare => self.is_split(),
            Command::Layer(layer) => self.is_layer_on(layer),
            Command::Satellite => self.is_satellite_view(),
            Command::Clouds(kind) => (self.layers.satellite || self.is_satellite_view()) && self.layers.clouds == kind,
            Command::Measure => self.measure.is_some(),
            Command::Rotation => self.metering().is_some(),
            Command::Section => self.sectioning().is_some(),
            Command::Sounding => self.soundings.on.is_some(),
            Command::National => self.national,
            Command::Places => self.is_open(Open::Places),
            Command::Warnings => self.list_open,
            Command::Layers => self.is_open(Open::Layers),
            Command::Theme => self.theme == Theme::Light,
            _ => return None,
        })
    }

    /// Whether a command would do anything now.
    pub fn can(&self, command: Command) -> bool {
        match command {
            Command::NextModel => self.forecast.on && MODELS.len() > 1,
            Command::NextField => self.forecast.on,
            // These are of now, or of the past.
            Command::Clouds(_) | Command::NextClouds if self.forecast.on => false,
            Command::Play | Command::StepBack | Command::StepForward if self.forecast.on => self.forecast.steps(now_ms()).len() > 1,
            Command::PlayRuns => self.can_change_run(),
            Command::OlderRun => self.can_change_run() && self.forecast.may_have_older(now_ms()),
            Command::NewerRun => self.can_change_run() && self.forecast.older_run(now_ms()).is_some(),
            Command::NewestRun => self.forecast.chosen_run().is_some(),
            // The radar and its loop are out of sight.
            Command::Play | Command::StepBack | Command::StepForward | Command::NextRadar | Command::PreviousRadar if self.is_replaced() => false,
            Command::HigherTilt | Command::LowerTilt if self.is_radar_hidden() => false,
            Command::HigherTilt => !self.national && self.tilt_index().is_some_and(|i| i + 1 < self.radar.tilts.len()),
            Command::LowerTilt => !self.national && self.tilt_index().is_some_and(|i| i > 0),
            Command::Play if self.is_playing() => true,
            // The clouds' own hour is fetched once it's asked for.
            Command::Play | Command::StepBack | Command::StepForward => self.times().len() > if self.layers.radar { 1 } else { 0 },
            Command::NextRadar | Command::PreviousRadar => !self.national,
            Command::Layer(layer) => self.can_toggle_layer(layer),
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
        for layer in Layer::ALL {
            assert!(Command::ALL.contains(&Command::Layer(layer)));
        }
        assert!(Speed::ALL.iter().all(|speed| Command::ALL.contains(&Command::Speed(*speed))));
        assert!(Ending::ALL.iter().all(|ending| Command::ALL.contains(&Command::Ending(*ending))));
        assert_eq!(Command::for_key("+"), Some(Command::ZoomIn));
        assert_eq!(Command::for_key("?"), None);
    }
}
