//! States of a forecast for headless snapshots.

use super::*;

/// A made-up winter storm over the middle of the country, on its way for nine hours.
pub fn scene(s: &mut State, field: Field) {
    scene_run(s, field, 0, 2);
}

/// From a model's run that started so many hours ago.
pub fn scene_run(s: &mut State, field: Field, model: usize, hours_ago: i64) {
    let run = Run::new((now_ms() / HOUR_MS - hours_ago) * HOUR_MS);
    let leads: Vec<Lead> = MODELS[model].leads(Run::new(0)).into_iter().filter(|lead| MODELS[model].has(run, *lead, field)).collect();
    let from = Lead::hours(hours_ago as u16 + 7);
    let pictures = leads.iter().filter(|lead| **lead >= from).take(4).map(|lead| Picture::example(field, run, *lead)).collect();
    s.size = [1280.0, 820.0];
    s.camera = geo::Camera::around(geo::Point::from_lat_lon(39.5, -94.5), 900_000.0, s.size);
    s.put_radar_aside();
    s.show_example_forecast(model, run, leads, pictures);
    s.warnings.stage(Vec::new());
    s.pointer = Some([700.0, 390.0]);
}

/// Smoke from a made-up fire on the plains, with the pointer in the thick of it.
pub fn scene_smoke(s: &mut State, field: Field) {
    scene(s, field);
    s.pointer = Some([590.0, 450.0]);
}

/// Higher up, as a model of the whole world has it.
pub fn scene_aloft(s: &mut State, field: Field) {
    scene_run(s, field, model("gfs"), 2);
}

pub fn scene_warned(s: &mut State) {
    scenes::stage_storm(s, &[(-28.0, -6.0)]);
    let camera = geo::Camera::around(s.site.at, 260_000.0, s.size);
    let warnings = s.warnings.list.clone();
    scene(s, Field::Radar);
    s.warnings.stage(warnings.to_vec());
    (s.camera, s.list_open) = (camera, true);
}

pub fn scene_late(s: &mut State) {
    scene_run(s, Field::Temperature, 0, 9);
}

pub fn scene_world(s: &mut State) {
    scene_run(s, Field::Rate, model("ifs"), 8);
    s.forecast.credit_open = true;
}

pub fn scene_loading(s: &mut State) {
    scene(s, Field::Radar);
    s.step_forecast(6);
}

pub fn scene_offline(s: &mut State) {
    scene_loading(s);
    crate::recovery::outage(s);
    s.forecast.links.fill(Link::Offline);
}

pub fn model(id: &str) -> usize {
    MODELS.iter().position(|model| model.id() == id).expect("it's in the list")
}

/// Two models' storms side by side, with the pointer over the left one.
pub fn scene_beside(s: &mut State, field: Field) {
    scene_pair(s, "gfs", field);
}

/// The HRRR's storm, and another model's beside it.
fn scene_pair(s: &mut State, beside: &str, field: Field) {
    scene_run(s, field, model("hrrr"), 7);
    s.show_example_beside(model(beside));
    s.enter(Side::Left);
    s.pointer = Some([330.0, 390.0]);
}

/// An average of many forecasts, how far they disagree, or a chance.
pub fn scene_many(s: &mut State, id: &str, field: Field) {
    scene_run(s, field, model(id), 6);
}

/// One forecast beside an average of many, which looks just as sure of itself.
pub fn scene_beside_average(s: &mut State, field: Field) {
    scene_pair(s, "refs", field);
}

/// Past the last hour of the one on the left.
pub fn scene_beside_ended(s: &mut State) {
    scene_beside(s, Field::Temperature);
    s.show_forecast_at(now_ms() + 50 * HOUR_MS);
}

/// The feed's own, over the country.
pub fn scene_live(s: &mut State, id: &str, field: Field, hours: i64) {
    (s.national, s.camera) = (true, geo::country(s.size));
    s.show_forecast();
    s.choose_model(model(id));
    s.choose_field(field);
    s.show_forecast_at(now_ms() + hours * HOUR_MS);
}

pub fn scene_live_beside(s: &mut State, [left, right]: [&str; 2], field: Field, hours: i64) {
    scene_live(s, left, field, hours);
    s.toggle_compare();
    s.focus_half(Side::Right);
    s.choose_model(model(right));
}
