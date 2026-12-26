//! The panel that chooses the map and turns its layers and tools on and off.

use super::*;
use crate::layers::Layer;
use crate::theme::Appearance;

const LAYERS: [Command; 9] = [
    Command::Layer(Layer::Cells),
    Command::Layer(Layer::Satellite),
    Command::Layer(Layer::Stations),
    Command::Layer(Layer::Fires),
    Command::Layer(Layer::Hurricanes),
    Command::Layer(Layer::Sun),
    Command::Layer(Layer::SunCard),
    Command::Layer(Layer::SunRing),
    Command::Layer(Layer::Names),
];
const FORECAST: [Command; 2] = [Command::Forecast, Command::Layer(Layer::Values)];
const RAINFALL: [Command; 3] = [Command::Rainfall(Period::Day), Command::Rainfall(Period::TwoDays), Command::Rainfall(Period::ThreeDays)];
const VIEWS: [Command; 2] = [Command::Compare, Command::Section];

pub fn button(s: &State) -> El {
    let sheets = "M7 1.6L12.6 4.8L7 8L1.4 4.8ZM1.4 7.4L7 10.6L12.6 7.4M1.4 10L7 13.2L12.6 10";
    let name = if s.layers_open { "Hide layers" } else { "Layers" };
    round_button(s.theme, "layers", name, icon(s.theme, sheets, s.layers_open), |s, _| s.toggle_layers())
}

pub fn panel(s: &State, cx: &Cx<State>) -> El {
    let t = s.theme;
    // What adds to something else is only listed with that.
    let applies = |c: &&Command| match c {
        Command::Layer(layer @ (Layer::SunCard | Layer::SunRing | Layer::Values)) => s.can_toggle_layer(*layer),
        _ => true,
    };
    let rows = |commands: &[Command]| commands.iter().filter(applies).fold(col().w_full().padding(6.0).gap(1.0), |rows, c| rows.child(command_row(s, *c)));
    let list = col().key("layers-list").w_full().shrink().min_h(0.0).scroll(ScrollSpec::default());
    // Under the clouds' own row, which comes second.
    let layers = rows(&LAYERS[..2]).pb(0.0).children((!s.forecast.on).then(|| satellite::kinds(s)));
    let list = list.child(col().w_full().padding(6.0).child(map(s))).child(rule(t)).child(layers).child(rows(&LAYERS[2..]).pt(0.0)).child(rule(t)).child(rows(&FORECAST)).child(rule(t)).child(rows(&RAINFALL)).child(rule(t)).child(rows(&VIEWS));
    let panel = solid(glass(t, col().child(list))).key("layers-panel").w(LAYERS_W).max_h(side_h(s)).clip_rounded(13.0);
    el().key("layers-place").absolute(lead(cx), 52.0).frame_motion(Anim::INSTANT).child(panel)
}

fn map(s: &State) -> El {
    let maps = [(Appearance::Dark, "Dark", "Dark"), (Appearance::Light, "White", "White"), (Appearance::Satellite, "Satellite", "Satellite")];
    let now = match s.theme {
        Theme::Dark => Appearance::Dark,
        Theme::Light => Appearance::Light,
        Theme::Satellite => Appearance::Satellite,
    };
    settings::choice(s.theme, "Map", &maps, now, State::set_appearance)
}

/// A command that turns something on, with its key and whether it is.
pub fn command_row(s: &State, command: Command) -> El {
    let (t, on, can) = (s.theme, s.is_on(command) == Some(true), s.can(command));
    let key = command.key().unwrap_or_default().to_uppercase();
    let (track, knob) = (if on { t.accent() } else { t.tint(0.16) }, if on { 14.0 } else { 2.0 });
    let toggle = el().size(28.0, 16.0).radius(8.0).fill(track).child(el().absolute(knob, 2.0).size(12.0, 12.0).radius(6.0).fill(Color::srgb(0xffffff)));
    row()
        .key(command.name())
        .role("switch")
        .label(command.name())
        .checked(on)
        .disabled(!can)
        .w_full()
        .h(34.0)
        .px(10.0)
        .gap(8.0)
        .items_center()
        .radius(8.0)
        .hover(t.tint(0.05))
        .focusable(true)
        .on_press(move |s: &mut State, tx: &mut Tx| s.run(command, tx))
        .child(text(command.name()).font(STRONG).color(if can { t.ink() } else { t.soft().alpha(0.5) }))
        .child(spacer())
        // Nothing here is ever off for another reason. A section would bring the radar back.
        .child(text(if can { key } else if s.forecast.on && command != Command::Section { "Live only".to_owned() } else { "Zoom in to use".to_owned() }).font(SMALL).color(t.soft()))
        .child(toggle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_layer_has_its_place_in_the_panel() {
        for layer in Layer::ALL {
            let places = LAYERS.iter().chain(&FORECAST).filter(|c| **c == Command::Layer(layer)).count();
            assert_eq!(places, 1, "{layer:?}");
        }
    }
}
