//! What the colours on a phone's map mean, in one row above the tabs.

use super::super::top_bar::Showing;
use super::*;
use crate::forecast::field::Kind as Falls;
use crate::rainfall::{BANDS, MM_PER_INCH, Reading};

/// What the colours on the map mean: its bars, the marks along them, and the value under a finger.
pub struct Key {
    bars: Vec<Vec<Color>>,
    marks: Vec<(f32, String)>,
    at: Option<f32>,
}

/// How many shades a bar is drawn with.
const SHADES: usize = 48;

fn paint([r, g, b, a]: [u8; 4]) -> Color {
    rgb([r, g, b]).alpha(a as f32 / 255.0)
}

/// How far along a bar the middle of one of its shades is.
fn share(i: usize) -> f32 {
    (i as f32 + 0.5) / SHADES as f32
}

/// `None` where there are no colours to explain, as with visible clouds.
pub fn key(s: &State) -> Option<Key> {
    match Showing::now(s) {
        Showing::Forecast => Some(forecast_key(s)),
        Showing::Rainfall => Some(rainfall_key(s)),
        Showing::Satellite => clouds_key(s),
        Showing::Radar => Some(radar_key(s)),
    }
}

fn forecast_key(s: &State) -> Key {
    let field = s.forecast.field();
    let kinds: &[Option<Falls>] = if field.has_kinds() { &[Some(Falls::Rain), Some(Falls::Snow), Some(Falls::Mix)] } else { &[None] };
    let bar = |kind: &Option<Falls>| (0..SHADES).map(|i| paint(field.color(field.on_legend(share(i)), *kind))).collect();
    Key {
        bars: kinds.iter().map(bar).collect(),
        marks: field.ticks(s.units).into_iter().map(|(value, tick)| (field.along_legend(value), tick)).collect(),
        at: forecast::pointed(s, Side::Left).flatten().map(|reading| field.along_legend(reading.value)),
    }
}

fn rainfall_key(s: &State) -> Key {
    let each = 1.0 / BANDS.len() as f32;
    let depth = |inches: f64| rainfall::short(&s.units.rain(inches * MM_PER_INCH));
    let at = match finger::fallen(s) {
        Some(Reading::Rain(mm)) => crate::rainfall::band(mm).map(|band| (band as f32 + 0.5) * each),
        _ => None,
    };
    Key {
        bars: vec![BANDS.iter().map(|band| paint(band.1)).collect()],
        marks: BANDS.iter().enumerate().skip(1).step_by(2).map(|(i, (inches, _))| (i as f32 * each, depth(*inches))).collect(),
        at,
    }
}

fn clouds_key(s: &State) -> Option<Key> {
    let kind = s.layers.clouds;
    let (from, to) = kind.key()?;
    Some(Key {
        bars: vec![(0..SHADES).map(|i| satellite::shade(s, from + (to - from) * share(i))).collect()],
        marks: kind.marks(s.units).into_iter().map(|(at, mark)| ((at - from) / (to - from), mark)).collect(),
        at: s.cloud_at_pointer().and_then(|code| kind.along_key(code)),
    })
}

fn radar_key(s: &State) -> Key {
    let product = s.shown_product();
    let (lo, hi) = product.range();
    Key {
        bars: vec![(0..SHADES).map(|i| paint(product.color(lo + share(i) * (hi - lo)))).collect()],
        marks: product.ticks(s.units).into_iter().map(|(at, tick)| ((at - lo) / (hi - lo), tick)).collect(),
        at: dock::shown_value(s).map(|value| ((value - lo) / (hi - lo)).clamp(0.0, 1.0)),
    }
}

/// The colours along a row this wide.
pub fn across(s: &State, width: f32) -> Option<El> {
    let (t, key) = (s.theme, key(s)?);
    let tall = if key.bars.len() > 1 { 5.0 } else { 10.0 };
    let bars_h = key.bars.len() as f32 * (tall + 1.0);
    let mut scale = el().key("legend").inert().w(width).h(bars_h + 18.0 * bar_words());
    for (i, colors) in key.bars.iter().enumerate() {
        let each = width / colors.len() as f32;
        let bar = row().absolute(0.0, i as f32 * (tall + 1.0)).w(width).h(tall).clip_rounded(tall / 2.0);
        scale = scale.child(bar.children(colors.iter().map(|color| el().w(each).h(tall).fill(*color))));
    }
    // Every other one, where they'd run into each other.
    let every = if key.marks.len() as f32 * 23.0 * bar_words() > width { 2 } else { 1 };
    for (along, mark) in key.marks.into_iter().step_by(every) {
        // Those at the ends stay over the bar.
        let left = (along * width - 25.0).min(width - 36.0).max(-14.0);
        scale = scale.child(
            row()
                .key(format!("tick-{mark}"))
                .absolute(left, bars_h + 1.0)
                .w(50.0)
                .justify_center()
                .child(text(mark).font(bar_font(11.5, 520.0)).color(t.soft())),
        );
    }
    if let Some(along) = key.at {
        let marker = el().w(4.0).h(bars_h + 5.0).radius(2.0).fill(t.ink()).outline(2.0, 0.0, t.surface());
        scale = scale.child(marker.key("marker").absolute(along * width - 2.0, -3.0).frame_motion(Anim::INSTANT));
    }
    Some(scale)
}
