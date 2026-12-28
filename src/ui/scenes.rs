//! States to start from without a window, for pictures: `--scene NAME`. Each is one line of [`SCENES`], and a scene that takes
//! more is beside what it shows, or below if it shows several things.
//!
//! Every scene can be had on the white and satellite maps too, with the look in `settings.json`.

use super::*;
use crate::forecast::ensemble::{Chance, Spread};
use crate::sounding::Status;
use crate::sounding::example::Example;

pub const METRIC: Units = Units { distance: Distance::Kilometres, height: Height::Metres, wind: Wind::KilometresPerHour, temperature: Temperature::Celsius };

type Scene = (&'static str, fn(&mut State));

/// The Mac's, then the phone's.
pub const SCENES: &[Scene] = &{
    let mut all = [ON_A_MAC[0]; ON_A_MAC.len() + phone::SCENES.len()];
    let mut i = 1;
    while i < all.len() {
        all[i] = if i < ON_A_MAC.len() { ON_A_MAC[i] } else { phone::SCENES[i - ON_A_MAC.len()] };
        i += 1;
    }
    all
};

const ON_A_MAC: &[Scene] = &[
    ("velocity", |s| s.product = Product::Velocity),
    ("wrapped", |s| (s.product, s.unfold) = (Product::Velocity, false)),
    ("storm", |s| s.product = Product::StormRelative),
    ("correlation", |s| s.product = Product::Correlation),
    ("width", |s| s.product = Product::SpectrumWidth),
    ("zdr", |s| s.product = Product::DifferentialReflectivity),
    ("layers", |s| s.open = Some(Open::Layers)),
    ("tools", |s| s.open = Some(Open::Tools)),
    ("go-to", |s| {
        places::scene(s);
        (s.editing, s.open) = (None, Some(Open::GoTo));
    }),
    ("week-from", week::scenes::way_in),
    ("week", week::scenes::week),
    ("week-day", week::scenes::day),
    ("week-evening", week::scenes::evening),
    ("week-old", week::scenes::old),
    ("week-cut-off", week::scenes::cut_off),
    ("week-never-came", week::scenes::never_came),
    ("week-abroad", week::scenes::abroad),
    ("week-at-sea", week::scenes::at_sea),
    ("week-lost", week::scenes::lost),
    ("maps", |s| s.open = Some(Open::Map)),
    ("stations", stations::scene),
    ("stations-past", |s| {
        stations::scene(s);
        stations::scene_past(s);
    }),
    ("stations-live", |s| s.layers.stations = true),
    ("sun", sun::scene),
    ("sun-plain", sun::scene_plain),
    ("sun-ring", sun::scene_ring),
    ("sun-national", sun::scene_national),
    ("sun-rising", sun::scene_sunrise),
    ("sun-alaska", sun::scene_alaska),
    ("sun-winter", sun::scene_winter),
    ("sun-overhead", sun::scene_overhead),
    ("sun-compare", |s| {
        sun::scene(s);
        s.toggle_compare();
    }),
    ("sun-storm", sun::scene_storm),
    ("sun-crowded", sun::scene_crowded),
    ("tilt", |s| s.radar.tilt = 1.8),
    ("names", |s| {
        s.size = [1280.0, 820.0];
        s.camera = geo::Camera::around(s.site.at, 80_000.0, s.size);
    }),
    ("here", |s| s.location.at = Some(geo::Point::from_lat_lon(36.53, -87.36))),
    ("national", |s| (s.national, s.camera) = (true, geo::country(s.size))),
    ("light", |s| s.theme = Theme::Light),
    // Look at these two with `--window settings`.
    ("settings", |_| rune::scene_window(settings::window())),
    ("settings-light", |s| {
        s.set_appearance(crate::theme::Appearance::Light);
        s.units = METRIC;
        rune::scene_window(settings::window());
    }),
    // The phone's widgets. Look at these with `--window widgets`.
    ("widgets", |_| widgets::scene(widgets::usual)),
    ("widgets-large", |_| widgets::scene(widgets::large_words)),
    ("widgets-old", |_| widgets::scene(widgets::old)),
    ("widgets-sizes", |_| widgets::scene(widgets::other_sizes)),
    ("metric", |s| {
        example_rotation(s);
        (s.units, s.product) = (METRIC, Product::Velocity);
    }),
    ("measure", |s| {
        let to = geo::destination(s.site.at, 120_000.0, 118.0);
        s.measure = Some(crate::measuring::Measure { from: Some(s.site.at), to: Some(to), grip: None });
    }),
    ("streets", streets),
    ("streets-close", |s| {
        streets(s);
        (s.theme, s.camera.zoom) = (Theme::Satellite, 24.5);
    }),
    ("satellite-map", |s| s.theme = Theme::Satellite),
    ("track", |s| stage_storm(s, &[(-28.0, -6.0)])),
    ("track-line", |s| stage_storm(s, &[(-22.0, 34.0), (-14.0, 12.0), (-16.0, -8.0), (-25.0, -30.0)])),
    ("rotation", example_rotation),
    ("clouds", crate::satellite::example),
    ("clouds-visible", |s| crate::satellite::example_of(s, Clouds::Visible, false)),
    ("clouds-dusk", |s| crate::satellite::example_of(s, Clouds::Visible, true)),
    ("clouds-tops", |s| crate::satellite::example_of(s, Clouds::StormTops, true)),
    ("clouds-color", |s| crate::satellite::example_of(s, Clouds::TrueColor, true)),
    ("clouds-vapor", |s| {
        crate::satellite::example_of(s, Clouds::WaterVapor, false);
        (s.open, s.options_of) = (Some(Open::Layers), Some(crate::layers::Layer::Satellite));
    }),
    ("satellite-view", |s| satellite_view(s, Clouds::Infrared)),
    ("satellite-view-many", |s| {
        satellite_view(s, Clouds::Visible);
        let camera = s.camera;
        warnings::scene(s);
        (s.list_open, s.camera) = (false, camera);
    }),
    // The rest wait for the feed's own.
    ("satellite", |s| s.layers.satellite = true),
    ("satellite-view-live", |s| (s.layers.radar, s.layers.clouds) = (false, Clouds::Infrared)),
    ("satellite-view-live-visible", |s| (s.layers.radar, s.layers.clouds) = (false, Clouds::Visible)),
    ("satellite-view-live-color", |s| (s.layers.radar, s.layers.clouds) = (false, Clouds::TrueColor)),
    ("satellite-visible", |s| (s.layers.satellite, s.layers.clouds) = (true, Clouds::Visible)),
    ("satellite-vapor", |s| (s.layers.satellite, s.layers.clouds) = (true, Clouds::WaterVapor)),
    ("satellite-tops", |s| (s.layers.satellite, s.layers.clouds) = (true, Clouds::StormTops)),
    ("satellite-color", |s| (s.layers.satellite, s.layers.clouds) = (true, Clouds::TrueColor)),
    ("satellite-national", |s| (s.layers.satellite, s.national, s.camera) = (true, true, geo::country(s.size))),
    ("compare", compare::scene),
    ("compare-late", compare::scene_late),
    // Everything at once, which is where marks and cards would collide.
    ("busy", |s| {
        crate::satellite::example(s);
        section::scene(s);
        s.toggle_compare();
        s.layers.stations = true;
        s.show_example_cells();
    }),
    ("busy-rainfall", |s| {
        s.toggle_compare();
        s.site = geo::site("KJAX").expect("KJAX is embedded");
        stations::scene(s);
        crate::satellite::example(s);
        rainfall::scene(s, Source::Gauges, 1);
    }),
    ("nearby", nearby),
    ("nearby-none", |s| {
        s.camera.center = geo::Point::from_lat_lon(35.0, -60.0);
        s.size = [1280.0, 820.0];
        s.step_radar(1);
    }),
    ("fires", fires::scene),
    ("fires-smoke", fires::scene_smoke),
    ("fires-national", fires::scene_national),
    ("fires-old", |s| fires::scene_lost(s, Some(200))),
    ("fires-lost", |s| fires::scene_lost(s, None)),
    ("fires-live", |s| (s.layers.fires, s.national, s.camera) = (true, true, geo::country(s.size))),
    ("cells", cells),
    ("cells-none", State::show_no_cells),
    ("cells-live", |s| s.layers.cells = true),
    ("hurricanes", hurricanes::scene),
    ("hurricanes-national", |s| {
        s.show_two_hurricanes();
        (s.national, s.camera) = (true, geo::country([1280.0, 820.0]));
    }),
    ("hurricanes-far", |s| {
        s.show_two_hurricanes();
        hurricanes::scene_chosen(s, "al132024");
    }),
    ("hurricanes-dateline", |s| {
        s.show_hurricane_at_the_date_line();
        hurricanes::scene_chosen(s, "ep152026");
    }),
    ("hurricanes-ending", |s| {
        s.show_odd_hurricanes();
        hurricanes::scene_chosen(s, "al132023");
    }),
    ("hurricanes-unnamed", |s| {
        s.show_odd_hurricanes();
        hurricanes::scene_chosen(s, "ep192026");
    }),
    ("hurricanes-none", State::show_no_hurricanes),
    ("hurricanes-lost", |s| {
        s.show_no_hurricanes();
        s.lose_hurricanes(3);
    }),
    ("hurricanes-old", |s| {
        hurricanes::scene(s);
        s.lose_hurricanes(14);
    }),
    ("hurricanes-forecast", |s| {
        forecast::scene(s, Field::Wind);
        let camera = s.camera;
        hurricanes::scene(s);
        s.camera = geo::Camera { center: s.camera.center, ..camera };
    }),
    ("hurricanes-clouds", |s| {
        crate::satellite::example(s);
        hurricanes::scene(s);
    }),
    ("hurricanes-smoke", |s| {
        fires::scene_smoke(s);
        hurricanes::scene_wide(s);
    }),
    ("hurricanes-crowded", |s| {
        crate::satellite::example(s);
        fires::scene_national(s);
        (s.layers.stations, s.layers.cells) = (true, true);
        hurricanes::scene_wide(s);
    }),
    ("hurricanes-live", |s| s.layers.hurricanes = true),
    ("section", section::scene),
    ("section-light", |s| {
        section::scene(s);
        (s.theme, s.product, s.list_open) = (Theme::Light, Product::StormRelative, true);
    }),
    ("section-live", |s| {
        let [a, b] = [250.0, 70.0].map(|bearing| geo::destination(s.site.at, 90_000.0, bearing));
        s.section = Some(crate::section::Section::between(a, b));
    }),
    ("raw", |s| s.smooth = false),
    ("warnings", |s| s.list_open = true),
    ("warnings-national", |s| (s.national, s.camera, s.list_open) = (true, geo::country(s.size), true)),
    ("warnings-many", warnings::scene),
    ("warnings-many-closed", |s| {
        warnings::scene(s);
        s.list_open = false;
    }),
    ("warnings-many-chosen", |s| {
        warnings::scene(s);
        s.selected = Some("KLWX.WS.W.0004".into());
    }),
    ("warnings-many-off", |s| {
        warnings::scene(s);
        (s.layers.warnings, s.open) = (false, Some(Open::Layers));
    }),
    // Nothing in force but those that are turned off, and then a tornado with them.
    ("warnings-others-off", |s| {
        warnings::others_off(s, |_| false);
        s.list_open = false;
    }),
    ("warnings-others-off-list", |s| warnings::others_off(s, |_| false)),
    ("warnings-others-off-tornado", |s| {
        warnings::others_off(s, |kind| kind == Kind::Tornado);
        s.list_open = false;
    }),
    ("warnings-others-off-tornado-list", |s| warnings::others_off(s, |kind| kind == Kind::Tornado)),
    ("warnings-half", |s| {
        warnings::scene(s);
        s.warnings.others.link = Link::Offline;
    }),
    ("warnings-forecast", |s| {
        forecast::scene(s, Field::Radar);
        let camera = s.camera;
        warnings::scene(s);
        (s.camera, s.national) = (geo::Camera { zoom: camera.zoom, ..s.camera }, false);
    }),
    ("places", places::scene),
    ("places-off", |s| {
        places::scene(s);
        s.warnings.links().into_iter().for_each(|link| *link = Link::Offline);
        s.notifications.permission = Some(crate::notify::Permission::Denied);
        s.rename_place(1);
    }),
    ("places-empty", |s| (s.places, s.open, s.notifications.permission) = (Vec::new(), Some(Open::Places), Some(crate::notify::Permission::NotDetermined))),
    ("watches", watches),
    ("watches-unchecked", |s| {
        watches(s);
        s.places[0].zones.clear();
        s.elsewhere_open = true;
    }),
    ("airport", |s| s.site = geo::site("TTPA").expect("TTPA is embedded")),
    ("rainfall", |s| rainfall::scene(s, Source::Gauges, 1)),
    ("rainfall-old", |s| {
        rainfall::scene(s, Source::Radar, 9);
        (s.list_open, s.open) = (true, Some(Open::Layers));
    }),
    // These two wait for the feed's own.
    ("rainfall-24", |s| s.show_rainfall(Period::Day)),
    ("rainfall-72", |s| {
        (s.national, s.camera) = (true, geo::country(s.size));
        s.show_rainfall(Period::ThreeDays);
    }),
    ("forecast", |s| forecast::scene(s, Field::Radar)),
    ("forecast-pace", |s| {
        forecast::scene(s, Field::Radar);
        s.open = Some(Open::Pace);
        s.set_ending(crate::playback::Ending::Rock);
        s.play_forecast();
    }),
    ("forecast-fields", |s| {
        forecast::scene(s, Field::Radar);
        s.open = Some(Open::Fields);
    }),
    ("forecast-models", |s| {
        forecast::scene(s, Field::Radar);
        s.open = Some(Open::Models);
    }),
    ("forecast-beside-models", |s| {
        forecast::scene_beside(s, Field::Radar);
        s.open = Some(Open::Models);
    }),
    ("forecast-wind", |s| forecast::scene(s, Field::Wind)),
    ("forecast-pressure", |s| {
        forecast::scene(s, Field::Pressure);
        s.theme = Theme::Light;
    }),
    ("forecast-snow", |s| {
        forecast::scene(s, Field::Snowfall);
        s.open = Some(Open::Layers);
    }),
    ("forecast-smoke", |s| forecast::scene_smoke(s, Field::Smoke)),
    ("forecast-smoke-overhead", |s| forecast::scene_smoke(s, Field::SmokeOverhead)),
    ("forecast-jet", |s| forecast::scene_aloft(s, Field::JetStream)),
    ("forecast-spin", |s| forecast::scene_aloft(s, Field::Spin)),
    ("forecast-aloft", |s| forecast::scene_aloft(s, Field::TemperatureAloft)),
    ("forecast-moisture", |s| forecast::scene_aloft(s, Field::Moisture)),
    ("forecast-warned", forecast::scene_warned),
    ("forecast-late", forecast::scene_late),
    ("forecast-world", forecast::scene_world),
    ("forecast-loading", forecast::scene_loading),
    ("forecast-offline", forecast::scene_offline),
    ("forecast-beside", |s| forecast::scene_beside(s, Field::Temperature)),
    ("forecast-beside-light", |s| {
        forecast::scene_beside(s, Field::Radar);
        s.theme = Theme::Light;
    }),
    ("forecast-beside-ended", forecast::scene_beside_ended),
    ("forecast-average", |s| forecast::scene_many(s, "gefs", Field::Temperature)),
    ("forecast-spread", |s| forecast::scene_many(s, "gefs", Field::Spread(Spread::Temperature))),
    ("forecast-chance", |s| forecast::scene_many(s, "refs", Field::Chance(Chance::RainInch))),
    ("forecast-average-older", |s| forecast::scene_older_of(s, "refs", Field::Temperature)),
    ("forecast-many-models", |s| {
        forecast::scene_many(s, "refs", Field::Temperature);
        s.open = Some(Open::Models);
    }),
    ("forecast-many-fields", |s| {
        forecast::scene_many(s, "refs", Field::Chance(Chance::RainInch));
        s.open = Some(Open::Fields);
    }),
    ("forecast-beside-average", |s| forecast::scene_beside_average(s, Field::Temperature)),
    ("forecast-average-rain", |s| forecast::scene_many(s, "refs", Field::Precipitation)),
    ("forecast-beside-average-models", |s| {
        forecast::scene_beside_average(s, Field::Temperature);
        s.open = Some(Open::Models);
    }),
    ("sounding", |s| sounding::scene(s, Example::Stormy)),
    ("sounding-capped", |s| sounding::scene(s, Example::Capped)),
    ("sounding-winter", |s| sounding::scene(s, Example::Icy)),
    ("sounding-loading", |s| sounding::scene_standing(s, Status::Loading)),
    ("sounding-offline", |s| sounding::scene_standing(s, Status::Offline)),
    ("sounding-unplaced", |s| {
        forecast::scene(s, Field::Radar);
        s.toggle_sounding();
    }),
    // These two wait for the feed's own.
    ("sounding-live", |s| sounding::scene_live(s, "hrrr", 7)),
    ("sounding-live-gfs", |s| sounding::scene_live(s, "gfs", 60)),
    ("forecast-runs", forecast::scene_list),
    ("forecast-runs-older", forecast::scene_older),
    ("forecast-runs-playing", forecast::scene_playing),
    ("forecast-runs-missing", forecast::scene_missing),
    ("forecast-runs-total", forecast::scene_total),
    ("forecast-live-runs", forecast::scene_live_run),
    ("forecast-live", |s| forecast::scene_live(s, "hrrr", Field::Radar, 7)),
    ("forecast-live-wind", |s| forecast::scene_live(s, "hrrr", Field::Wind, 7)),
    ("forecast-live-temperature", |s| forecast::scene_live(s, "hrrr", Field::Temperature, 7)),
    ("forecast-live-pressure", |s| forecast::scene_live(s, "hrrr", Field::Pressure, 7)),
    ("forecast-live-rain", |s| forecast::scene_live(s, "hrrr", Field::Precipitation, 16)),
    ("forecast-live-snow", |s| forecast::scene_live(s, "hrrr", Field::Snowfall, 16)),
    ("forecast-live-energy", |s| forecast::scene_live(s, "hrrr", Field::Cape, 7)),
    ("forecast-live-smoke", |s| forecast::scene_live(s, "hrrr", Field::Smoke, 7)),
    ("forecast-live-smoke-rrfs", |s| forecast::scene_live(s, "rrfs", Field::Smoke, 7)),
    ("forecast-live-euro", |s| forecast::scene_live(s, "ifs", Field::Rate, 60)),
    ("forecast-live-gfs", |s| forecast::scene_live(s, "gfs", Field::Radar, 60)),
    ("forecast-live-rrfs", |s| forecast::scene_live(s, "rrfs", Field::Radar, 7)),
    ("forecast-live-jet", |s| forecast::scene_live(s, "gfs", Field::JetStream, 24)),
    ("forecast-live-spin", |s| forecast::scene_live(s, "gfs", Field::Spin, 24)),
    ("forecast-live-aloft", |s| forecast::scene_live(s, "gfs", Field::TemperatureAloft, 24)),
    ("forecast-live-moisture", |s| forecast::scene_live(s, "gfs", Field::Moisture, 24)),
    ("forecast-live-beside", |s| forecast::scene_live_beside(s, ["hrrr", "gfs"], Field::Radar, 7)),
    ("forecast-live-beside-snow", |s| forecast::scene_live_beside(s, ["nbm", "gfs"], Field::Snowfall, 60)),
    ("forecast-live-beside-euro", |s| forecast::scene_live_beside(s, ["gfs", "ifs"], Field::Temperature, 120)),
    ("forecast-live-beside-ended", |s| forecast::scene_live_beside(s, ["rrfs", "gfs"], Field::Precipitation, 120)),
    ("forecast-live-average", |s| forecast::scene_live(s, "gefs", Field::Temperature, 120)),
    ("forecast-live-average-rain", |s| forecast::scene_live(s, "refs", Field::Precipitation, 36)),
    ("forecast-live-average-pressure", |s| forecast::scene_live(s, "ifs_ens", Field::Pressure, 144)),
    ("forecast-live-spread", |s| forecast::scene_live(s, "gefs", Field::Spread(Spread::Temperature), 120)),
    ("forecast-live-spread-pressure", |s| forecast::scene_live(s, "ifs_ens", Field::Spread(Spread::Pressure), 144)),
    ("forecast-live-chance", |s| forecast::scene_live(s, "refs", Field::Chance(Chance::RainHalfInch), 36)),
    ("forecast-live-chance-freezing", |s| forecast::scene_live(s, "refs", Field::Chance(Chance::Freezing), 30)),
    ("forecast-live-chance-euro", |s| forecast::scene_live(s, "ifs_ens", Field::Chance(Chance::RainInch), 96)),
    ("forecast-live-beside-average", |s| forecast::scene_live_beside(s, ["hrrr", "refs"], Field::Temperature, 24)),
    ("forecast-live-beside-average-rain", |s| forecast::scene_live_beside(s, ["gfs", "gefs"], Field::Precipitation, 96)),
    ("forecast-live-beside-chances", |s| forecast::scene_live_beside(s, ["refs", "ifs_ens"], Field::Chance(Chance::RainInch), 48)),
    ("forecast-live-blend", |s| forecast::scene_live(s, "nbm", Field::Snowfall, 60)),
    ("offline", crate::recovery::outage),
    ("picker", |s| s.picker = Some(Default::default())),
];

/// A made-up warning for a storm seen 11 minutes ago near the radar, with places in its way.
pub fn stage_storm(s: &mut State, points: &[(f64, f64)]) {
    let now = jiff::Timestamp::now();
    let after = |minutes: i64| now + jiff::SignedDuration::from_mins(minutes);
    let from = s.site.at;
    let place = |east_km: f64, north_km: f64| geo::destination(from, east_km.hypot(north_km) * 1000.0, east_km.atan2(north_km).to_degrees());
    let lat_lon = |p: geo::Point| format!("{:.2},{:.2}", p.lat(), p.lon());
    let seen: Vec<String> = points.iter().map(|&(e, n)| lat_lon(place(e, n))).collect();
    let reach = points.iter().fold(12.0, |most: f64, p| most.max(p.1.abs() + 10.0));
    let corners = [(-35.0, -reach), (35.0, -reach * 0.8), (45.0, reach * 1.5), (-30.0, reach * 1.1), (-35.0, -reach)];
    let ring: Vec<[f64; 2]> = corners.iter().map(|&(e, n)| place(e, n)).map(|p| [p.lon(), p.lat()]).collect();
    let json = format!(
        r#"{{"features":[{{"geometry":{{"type":"Polygon","coordinates":[{ring:?}]}},"properties":{{"id":"made-up","areaDesc":"Made-up County","event":"Severe Thunderstorm Warning",
        "expires":"{}","description":"A made-up storm for a snapshot.","parameters":{{"maxWindGust":["60 MPH"],"eventMotionDescription":["{}...storm...255DEG...38KT...{}"]}}}}}}]}}"#,
        after(37),
        after(-11),
        seen.join(" "),
    );
    s.warnings.stage(crate::alerts::parse(&json).expect("made-up warnings are well formed"));
    s.staged = true;
    (s.selected, s.list_open) = (Some("made-up".into()), true);
    s.places = [("Home", 12.0, 4.0), ("School", 22.0, -7.0), ("Work", 90.0, 60.0)].map(|(name, e, n)| crate::places::Place::new(name, place(e, n))).into();
    s.size = [1280.0, 820.0];
    s.camera = geo::Camera::around(from, 60_000.0, s.size);
}

/// Two steps along the radars that see northern Oklahoma.
fn nearby(s: &mut State) {
    s.size = [1280.0, 820.0];
    s.camera = geo::Camera::around(geo::Point::from_lat_lon(36.4, -97.88), 150_000.0, s.size);
    s.step_radar(1);
    s.step_radar(1);
}

/// Every kind of alert, three of them at a saved place.
pub fn watches(s: &mut State) {
    let home = Place { zones: ["GAC069", "GAZ134", "fire/GAZ134"].map(str::to_owned).to_vec(), ..Place::new("Home", geo::Point::from_lat_lon(31.45, -82.885)) };
    s.site = geo::site("KJAX").expect("KJAX is embedded");
    s.warnings.stage(crate::alerts::examples());
    s.staged = true;
    (s.places, s.list_open) = (vec![home], true);
}

/// Storm cells from a real outbreak, with the card open on one that has a tornado signature.
pub fn cells(s: &mut State) {
    s.show_example_cells();
    s.warnings.stage(Vec::new());
    s.product = Product::StormRelative;
    s.cells.selected = Some("N0".into());
    s.size = [1280.0, 820.0];
    s.camera = geo::Camera::around(geo::destination(s.site.at, 60_000.0, 0.0), 160_000.0, s.size);
}

/// A made-up warned storm over a real town, close enough to read its streets.
fn streets(s: &mut State) {
    stage_storm(s, &[(-28.0, -6.0)]);
    let spot = rotation::Spot { ground_m: 28_000.0, bearing: 200.0 };
    let town = geo::destination(s.site.at, 35_000.0, 202.0);
    s.show_example(rotation::example(spot, jiff::Timestamp::now().as_millisecond()), geo::Camera { center: town, zoom: 22.6 });
    s.places = vec![Place::new("Home", geo::destination(town, 500.0, 60.0))];
    s.list_open = false;
}

/// Made-up clouds in their own view.
fn satellite_view(s: &mut State, kind: Clouds) {
    crate::satellite::example_of(s, kind, false);
    (s.layers.radar, s.layers.satellite) = (false, false);
}

/// A made-up storm southwest of the radar, with the rotation meter on its couplet.
pub fn example_rotation(s: &mut State) {
    let spot = rotation::Spot { ground_m: 62_000.0, bearing: 228.0 };
    let at = geo::destination(s.site.at, spot.ground_m, spot.bearing);
    s.show_example(rotation::example(spot, jiff::Timestamp::now().as_millisecond()), geo::Camera { center: at, zoom: 18.8 });
    s.product = Product::StormRelative;
    s.rotation = Some(rotation::Meter::at(at));
}
