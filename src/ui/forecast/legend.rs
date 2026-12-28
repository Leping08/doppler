//! What a forecast's colours are worth.

use super::*;

/// The field's colours and what they're worth, with a mark at the pointer's value.
pub fn legend(s: &State) -> El {
    // Two marks would leave it unsaid which is whose.
    let reading = pointed(s, Side::Left).flatten().filter(|_| !s.forecast.is_split());
    match s.forecast.field() {
        Field::Precipitation => depths(s, &BANDS, |mm| s.units.rain(mm), reading.and_then(|reading| band(reading.value))),
        Field::Snowfall => depths(s, &SNOW_BANDS, |mm| s.units.snow(mm), reading.and_then(|reading| snow_band(reading.value))),
        field => scale(s, field, reading),
    }
}

/// Bands of depth, each with its shades up to the next, or up to twice its depth for the last.
fn depths(s: &State, bands: &[(f64, [u8; 4])], format: impl Fn(f64) -> String, marked: Option<usize>) -> El {
    const SHADES: usize = 6;
    let field = s.forecast.field();
    let unit = format(MM_PER_INCH).split(' ').next_back().unwrap_or_default().to_owned();
    let shades =
        |from: f64, to: f64| (0..SHADES).map(|i| field.color(((from + (to - from) * i as f64 / SHADES as f64) * MM_PER_INCH) as f32 + 1e-3, None)).collect();
    let next = |i: usize| bands.get(i + 1).map_or(bands[i].0 * 2.0, |band| band.0);
    let bands: Vec<_> = bands.iter().enumerate().map(|(i, (inches, _))| (format(inches * MM_PER_INCH), shades(*inches, next(i)))).collect();
    rainfall::bands(s.theme, &bands, unit, marked)
}

/// The colours along a scale, in a bar for each kind that has its own.
fn scale(s: &State, field: Field, reading: Option<Reading>) -> El {
    let t = s.theme;
    let edges = edges(field);
    let kinds: &[Option<Falls>] = if field.has_kinds() { &[Some(Falls::Rain), Some(Falls::Snow), Some(Falls::Mix)] } else { &[None] };
    let (top, tall, apart) = if field.has_kinds() { (1.0, 5.0, 6.0) } else { (8.0, 8.0, 0.0) };
    let mut scale = el().key("legend").inert().w(LEGEND_W).h(34.0);
    for (i, kind) in kinds.iter().enumerate() {
        let from = edges[0] * LEGEND_W;
        let mut bar = row().key(format!("bar-{i}")).absolute(from, top + i as f32 * apart).w(LEGEND_W - from).h(tall).clip_rounded(tall / 2.0);
        for edge in edges.windows(2) {
            let [r, g, b, a] = field.color(field.on_legend((edge[0] + edge[1]) / 2.0), *kind);
            bar = bar.child(el().w((edge[1] - edge[0]) * LEGEND_W).h(tall).fill(rgb([r, g, b]).alpha(a as f32 / 255.0)));
        }
        scale = scale.child(bar);
    }
    for (value, tick) in field.ticks(s.units) {
        let label = row().key(format!("tick-{tick}")).absolute(field.along_legend(value) * LEGEND_W - 16.0, 20.0).w(32.0).justify_center();
        scale = scale.child(label.child(text(tick).font(TICK).color(t.soft())));
    }
    if let Some(reading) = reading.filter(|r| says(field, r).is_some() && field.along_legend(r.value) >= edges[0]) {
        let marker = el().w(3.0).h(18.0).radius(1.5).fill(t.ink()).outline(1.5, 0.0, t.surface());
        scale = scale.child(marker.key("marker").absolute(field.along_legend(reading.value) * LEGEND_W - 1.5, 1.5).frame_motion(Anim::INSTANT));
    }
    scale
}

/// Where each colour begins along the legend, and where the last ends: the map's own steps, or shades too close to tell apart.
fn edges(field: Field) -> Vec<f32> {
    const SHADES: usize = 80;
    match field.steps() {
        [] => (0..=SHADES).map(|shade| shade as f32 / SHADES as f32).collect(),
        steps => steps.iter().map(|step| field.along_legend(*step)).take_while(|along| *along < 1.0).chain([1.0]).collect(),
    }
}

pub fn band(mm: f32) -> Option<usize> {
    crate::rainfall::band(mm as f64)
}

pub fn snow_band(mm: f32) -> Option<usize> {
    SNOW_BANDS.partition_point(|band| band.0 * MM_PER_INCH <= mm as f64).checked_sub(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_legend_has_marks_in_order_and_inside_it() {
        for units in [Units::default(), scenes::METRIC] {
            for field in Field::ALL.into_iter().filter(|field| field.legend().is_some()) {
                let ticks = field.ticks(units);
                let along: Vec<f32> = ticks.iter().map(|tick| field.along_legend(tick.0) * LEGEND_W).collect();
                assert!(ticks.len() >= 3 && along.windows(2).all(|w| w[1] - w[0] > 14.0), "{field:?}: {ticks:?} at {along:?}");
                assert!(along[0] >= 0.0 && along[along.len() - 1] < LEGEND_W, "{field:?}: {along:?}");
                for i in 0..=10 {
                    let there = i as f32 / 10.0;
                    assert!((field.along_legend(field.on_legend(there)) - there).abs() < 1e-3);
                }
            }
        }
    }

    #[test]
    fn a_legend_in_steps_has_its_marks_where_they_begin() {
        for field in [Field::Radar, Field::Rate] {
            for units in [Units::default(), scenes::METRIC] {
                let ticks = field.ticks(units);
                assert!(ticks.iter().all(|(value, _)| field.steps().iter().any(|step| (step - value).abs() < 1e-3)), "{field:?}: {ticks:?}");
            }
        }
    }
}
