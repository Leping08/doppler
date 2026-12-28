//! The layers menu: what's drawn on the map besides the radar and the warnings that stand out.

use super::menus::{divider, toggle};
use super::*;
use crate::layers::Layer;

const WEATHER: [Layer; 6] = [Layer::Warnings, Layer::Cells, Layer::Satellite, Layer::Stations, Layer::Hurricanes, Layer::Fires];
const ON_THE_MAP: [Layer; 3] = [Layer::Names, Layer::Sun, Layer::Values];
/// What adds to the sun's layer, listed under it.
const SUN: [Layer; 2] = [Layer::SunCard, Layer::SunRing];

/// How many of the layers are on the map now, besides the radar or the clouds that the view is of.
pub fn how_many_on(s: &State) -> usize {
    WEATHER.into_iter().chain(ON_THE_MAP).filter(|layer| s.is_layer_on(*layer) && s.can_toggle_layer(*layer)).count()
}

pub fn rows(s: &State) -> El {
    let t = s.theme;
    let mut rows = col().w_full().child(heading(t, "Weather"));
    for layer in WEATHER {
        rows = rows.child(layer_row(s, layer)).children((layer == Layer::Warnings && !s.layers.warnings).then(|| without_the_others(t)));
        rows = rows.children((layer == Layer::Satellite && has_options_open(s, layer)).then(|| satellite::kinds(s)));
    }
    rows = rows.child(divider(t)).child(heading(t, "On the map"));
    // A forecast's values are only listed over one.
    for layer in ON_THE_MAP.into_iter().filter(|layer| *layer != Layer::Values || s.can_toggle_layer(*layer)) {
        rows = rows.child(layer_row(s, layer));
        if layer == Layer::Sun && has_options_open(s, layer) {
            rows = rows.children(SUN.map(|part| layer_row(s, part).pl(32.0)));
        }
    }
    rows
}

/// What else goes with the other warnings.
fn without_the_others(t: Theme) -> El {
    text(crate::panel::switch_note(false)).font(SMALL).color(t.soft()).wrap().w_full().pl(32.0).pr(9.0).pb(5.0)
}

/// Whether a layer has choices of its own that apply now.
fn has_options(s: &State, layer: Layer) -> bool {
    matches!(layer, Layer::Satellite | Layer::Sun) && s.is_layer_on(layer) && s.can_toggle_layer(layer)
}

fn has_options_open(s: &State, layer: Layer) -> bool {
    s.options_of == Some(layer) && has_options(s, layer)
}

fn layer_row(s: &State, layer: Layer) -> El {
    let command = Command::Layer(layer);
    let why_not = match layer {
        Layer::Satellite if s.is_satellite_view() => "In this view",
        _ if s.is_satellite_view() => "Needs the radar",
        _ if s.forecast.on => "Live only",
        _ => "Zoom in to use",
    };
    let row = toggle(s, command, (!s.can(command)).then_some(why_not)).on_press(move |s: &mut State, tx: &mut Tx| s.run(command, tx));
    row.children(has_options(s, layer).then(|| options_button(s, layer)))
}

/// Shows a layer's own choices under it, and says which picture the clouds are.
fn options_button(s: &State, layer: Layer) -> El {
    let (t, open) = (s.theme, has_options_open(s, layer));
    let (name, spoken) =
        if layer == Layer::Satellite { (s.layers.clouds.name(), "Choose the cloud picture") } else { ("Options", "Sunrise and sunset options") };
    row()
        .key("options")
        .role("button")
        .label(spoken)
        .h(22.0)
        .px(8.0)
        .gap(6.0)
        .items_center()
        .radius(6.5)
        .fill(t.tint(0.07))
        .hover(t.tint(0.05))
        .press(t.tint(0.09))
        .focusable(true)
        .on_press(move |s: &mut State| s.options_of = (!open).then_some(layer))
        .child(text(name).font(CONTROL).color(t.ink()))
        .child(if open { chevron_up(t) } else { chevron(t) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_layer_has_its_place_in_the_menu() {
        for layer in Layer::ALL {
            let places = WEATHER.iter().chain(&ON_THE_MAP).chain(&SUN).filter(|listed| **listed == layer).count();
            assert_eq!(places, 1, "{layer:?}");
        }
    }

    #[test]
    fn the_count_leaves_out_layers_that_a_forecast_hides() {
        let mut s = State::new();
        for layer in Layer::ALL {
            if s.is_layer_on(layer) {
                s.toggle_layer(layer);
            }
        }
        assert_eq!(how_many_on(&s), 0);
        s.show_satellite();
        assert_eq!(how_many_on(&s), 0, "the clouds are the view, not something on it");
        s.show_radar();
        (s.layers.stations, s.layers.names) = (true, true);
        assert_eq!(how_many_on(&s), 2);
        s.show_forecast();
        assert_eq!(how_many_on(&s), 1);
    }
}
