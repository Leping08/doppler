//! The interface over the map: the radar's name, the warnings, and one bar of controls.

mod card;
mod cells;
mod compare;
mod dock;
mod fires;
mod forecast;
mod ground;
mod hurricanes;
mod icons;
mod labels;
mod measured;
mod menus;
mod names;
mod nearby;
mod notes;
mod phone;
mod picker;
mod pieces;
mod places;
mod playing;
mod rainfall;
mod rows;
mod satellite;
mod scenes;
mod section;
mod side;
mod sounding;
mod stations;
mod streets;
mod sun;
mod top_bar;
mod warnings;
pub mod week;
mod widgets;

pub use cells::cell_at;
#[cfg(feature = "check")]
pub use compare::maps as map_alone;
#[cfg(test)]
pub use dock::beam_m;
pub use fires::{burned_at, fire_at};
pub use hurricanes::{cone_at, hurricane_at};
pub use phone::{go_back, is_on as on_a_phone, show_clear};
pub use places::place_at;
#[cfg(test)]
pub use satellite::about as about_clouds;
pub use scenes::SCENES;
pub use side::BUTTON;

use ground::{clear_top, covered, ground};
use labels::{is_crossed, is_free, is_in_sight, name_room, overlap};
use notes::{NOTES_W, layer_notes, notes, notes_h};
use pieces::*;

use rune::tok::TextStyle;
use rune::{Anim, Color, Cursor, Cx, El, LineCap, ScrollSpec, Shape, Transition, Tx, canvas, col, effect, el, row, spacer, text, text_input};

use crate::alerts::{Kind, Warning};
use crate::command::Command;
use crate::compare::Side;
use crate::forecast::field::Field;
use crate::geo::{self, PLACES, RANGE_M, Site};
use crate::menus::Open;
use crate::motion::Motion;
use crate::palette::{Moment, Product};
use crate::places::Place;
use crate::rainfall::{Period, Source};
use crate::rotation;
use crate::satellite::kind::Kind as Clouds;
use crate::theme::Theme;
use crate::track::{self, arrival_text};
use crate::units::{self, Distance, Height, Temperature, Units, Wind};
use crate::{History, Link, State, gpu, platform};

pub const MARGIN: f32 = 14.0;
pub const PANEL_W: f32 = 320.0;
/// The room between panels side by side.
pub const BESIDE: f32 = 8.0;
const DOCK_W: f32 = 806.0;
const DOCK_H: f32 = 76.0;
const DOCK_PAD: f32 = 8.0;
const LEGEND_W: f32 = 190.0;
/// How far down the top bar's buttons reach.
const TOP_H: f32 = 44.0;
/// The narrowest the window goes, where the bar at the bottom just fits.
pub const LEAST_W: f32 = 836.0 + platform::BUTTONS_W;

/// How tall the bar at the bottom is.
fn dock_h(s: &State) -> f32 {
    if phone::is_on() {
        phone::bottom_h(s)
    } else if s.forecast.on {
        forecast::H
    } else {
        DOCK_H
    }
}

/// What to ask for on the map, by mouse or by finger.
pub fn press(click: &'static str, tap: &'static str) -> &'static str {
    if phone::is_on() { tap } else { click }
}

/// How near to a mark counts as on it. A fingertip hides what it's aimed at.
pub fn reach(points: f32) -> f32 {
    if phone::is_on() { points.max(24.0) } else { points }
}

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    crate::prefs::follow_system(s, cx);
    platform::hear_drawing(cx.render_tier());
    if phone::is_on() {
        return phone::view(s, cx);
    }
    backdrop(s)
        .child(streets::credits(s))
        .children(layer_notes(s))
        .child(top_bar::view(s, cx))
        .child(dock::view(s))
        .children(forecast::run_header(s))
        .children(section::panel(s))
        .children(sounding::panel(s))
        .children(s.list_open.then(|| warnings::panel(s)))
        .child(side::column(s))
        .children(side::open(s))
        .children(forecast::credit_card(s))
        .children(sun::card(s))
        .children(s.nearby_card().and_then(|nearby| nearby::card(s, nearby)))
        .children(side::card(s))
        .children(s.notice().map(|notice| notice_pill(s, notice)))
        .children(s.picker.as_ref().map(|picker| picker::panel(s, picker, cx)))
}

/// The maps, under all the rest.
fn backdrop(s: &State) -> El {
    let maps = el().w_full().h_full().fill(s.theme.water()).on_layout(State::on_resize).child(compare::maps(s));
    // Coming back from the system's settings, say.
    maps.on_window_focus(|s: &mut State, focused, _: &mut Tx| {
        if focused {
            s.check_alerts()
        }
    })
}

// ---- where things go

/// Where a stack of cards `height` tall goes above the dock at the left.
fn above_dock(s: &State, height: f32) -> f32 {
    (s.window[1] - dock_h(s) - 2.0 * MARGIN - 2.0 - height).max(56.0)
}

/// How tall a panel beside the buttons may be: down to the dock.
fn side_h(s: &State) -> f32 {
    s.window[1] - side::TOP - dock_h(s) - 2.0 * MARGIN
}

/// How far to move the map so that a warning chosen in the list is in the part the list leaves clear.
pub fn clear_of_list(s: &State) -> [f32; 2] {
    if phone::is_on() { phone::clear_of_sheet(s) } else { [(side::left(s) - BESIDE - PANEL_W - s.window[0]) / 2.0, 0.0] }
}

/// The right edge of what opens beside the warnings list.
fn beside_list(s: &State) -> f32 {
    // A phone's buttons are out of the way of what opens.
    let edge = if phone::is_on() { s.window[0] - MARGIN } else { side::left(s) - BESIDE };
    edge - if s.list_open { PANEL_W + BESIDE } else { 0.0 }
}

/// The right edge of what goes beside the warnings list, the saved places or a week, and a sounding.
fn beside_panels(s: &State) -> f32 {
    let right = beside_list(s) - if s.has_side_panel() { PANEL_W + BESIDE } else { 0.0 };
    sounding::left(s).map_or(right, |left| right.min(left - BESIDE))
}

/// Where the panels at the right start, if there are any.
fn panels_from(s: &State) -> Option<f32> {
    Some(beside_panels(s)).filter(|from| !phone::is_on() && *from < side::left(s) - BESIDE)
}

fn dock_left(s: &State) -> f32 {
    ((s.window[0] - DOCK_W) / 2.0).max(MARGIN)
}

/// Where the top bar's content starts, clear of the window's own buttons.
fn lead(cx: &Cx<State>) -> f32 {
    cx.titlebar_inset().max(0.0) + MARGIN
}

/// What just happened, or what to do next, in the middle of the top.
fn notice_pill(s: &State, notice: &'static str) -> El {
    let t = s.theme;
    let words = text(notice).font(sized(BODY)).color(t.ink());
    // A phone's screen is narrower than some of these.
    let words = if phone::is_on() { row().px(15.0).py(8.0).max_w(s.window[0] - 2.0 * MARGIN).child(words.wrap()) } else { row().px(15.0).h(34.0).child(words) };
    let pill = glass(t, words.role("status").items_center()).radius(17.0);
    row().key("notice").absolute(0.0, clear_top(s) + 2.0 + forecast::run_header_h(s)).w_full().justify_center().inert().child(pill)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The app laid out with no window, and where each element with a key is.
    fn placed(size: [f32; 2], set: impl FnOnce(&mut State) + 'static) -> (rune::Runtime<State>, Vec<(String, [f32; 4])>) {
        let spec = rune::AppSpec::new("Doppler", (size[0], size[1]), State::new, view);
        let mut rt = rune::App::new(spec).keep_running().headless_runtime((size[0], size[1]), rune::Env::new(true, 1.0));
        rt.frame(0.0);
        rt.update(move |s, _| {
            set(s);
            s.size = size;
        });
        (1..6).for_each(|i| {
            rt.frame(i as f64 / 60.0);
        });
        let found = rt.elements().into_iter().filter_map(|e| Some((e.key?.to_string(), e.rect))).collect();
        (rt, found)
    }

    fn bounds(found: &[(String, [f32; 4])], key: &str) -> [f32; 4] {
        found.iter().find(|(k, _)| k == key).unwrap_or_else(|| panic!("no {key}")).1
    }

    /// A spot so far along what sets how solid the clouds are.
    fn along(rt: &rune::Runtime<State>, share: f32) -> [f32; 2] {
        let found: Vec<_> = rt.elements().into_iter().filter_map(|e| Some((e.key?.to_string(), e.rect))).collect();
        let [x, y, w, h] = bounds(&found, "cloud-solidity");
        [x + w * share, y + h / 2.0]
    }

    #[test]
    fn clouds_thin_as_the_mouse_drags_and_stay_the_same_picture() {
        for under_radar in [false, true] {
            let (mut rt, _) = placed([1280.0, 820.0], move |s| {
                crate::satellite::example(s);
                if !under_radar {
                    s.show_satellite();
                }
                s.open = Some(if under_radar { Open::Layers } else { Open::Fields });
            });
            let picture = std::sync::Arc::as_ptr(rt.state.shown_clouds().unwrap().picture);
            assert_eq!(rt.state.layers.cloud_solidity, 100);
            let [[x, y], [middle, _], [left, _]] = [1.0, 0.5, 0.0].map(|share| along(&rt, share));
            rt.pointer_move(x - 2.0, y);
            rt.pointer_down(x - 2.0, y);
            assert_eq!(rt.state.layers.cloud_solidity, 100);
            for (to, solidity) in [(middle, 60), (left - 300.0, 20)] {
                rt.pointer_move(to, y);
                rt.frame(0.2);
                assert_eq!(rt.state.layers.cloud_solidity, solidity, "while it's still held");
            }
            rt.pointer_up(left - 300.0, y);
            rt.frame(0.3);
            assert!(!rt.state.clouds_held);
            assert_eq!(std::sync::Arc::as_ptr(rt.state.shown_clouds().unwrap().picture), picture);
        }
    }

    /// The phone's layout for as long as a test runs, whether or not it passes.
    struct Phone;

    impl Drop for Phone {
        fn drop(&mut self) {
            phone::PRETEND.set(false);
        }
    }

    /// Words and pictures as much as the buttons, and never the map behind.
    #[test]
    fn a_finger_anywhere_on_a_sheet_scrolls_it() {
        use rune::TouchPhase::{Cancelled, Moved, Started};
        phone::PRETEND.set(true);
        let _phone = Phone;
        let (mut scrolled, mut stuck) = (Vec::new(), Vec::new());
        for (name, set) in phone::SCENES {
            let (mut rt, found) = placed([411.0, 918.0], *set);
            // Some have room for everything.
            let far = |rt: &rune::Runtime<State>| rt.scroll_offset_f64("sheet-list").map(|(_, down)| down);
            if rt.scroll_max_f64("sheet-list").is_none_or(|(_, most)| most < 40.0) {
                continue;
            }
            scrolled.push(*name);
            let ([x, y, w, h], map) = (bounds(&found, "sheet-list"), rt.state.camera.center);
            let spots = [0.06, 0.2, 0.35, 0.5, 0.65, 0.8, 0.94].into_iter().flat_map(|down| [0.1, 0.5, 0.9].map(|across| [x + w * across, y + h * down]));
            // These two are read by sliding a finger over them, and have room beside them to scroll by.
            let reads = |[x, y]: [f32; 2]| {
                found.iter().any(|(key, [left, top, w, h])| {
                    ["scrubber", "sounding-diagram"].contains(&key.as_str()) && (*left..left + w).contains(&x) && (*top..top + h).contains(&y)
                })
            };
            for (i, [x, y]) in spots.filter(|spot| !reads(*spot)).enumerate() {
                let now = 1.0 + i as f64;
                rt.touch(1, Started, x, y, now);
                for step in 1..=4 {
                    rt.touch(1, Moved, x, y - 10.0 * step as f32, now + step as f64 / 60.0);
                    rt.frame(now + step as f64 / 60.0);
                }
                if far(&rt) < Some(20.0) {
                    stuck.push(format!("{name} at {x:.0}, {y:.0}"));
                }
                // Back to where it was, for the next.
                rt.touch(1, Moved, x, y, now + 0.2);
                rt.frame(now + 0.2);
                rt.touch(1, Cancelled, x, y, now + 0.3);
                (0..30).for_each(|k| {
                    rt.frame(now + 0.3 + k as f64 / 60.0);
                });
                assert!(far(&rt) < Some(1.0), "{name}: {:?}", far(&rt));
            }
            assert_eq!(rt.state.camera.center, map, "{name}: the map stays where it is");
        }
        assert!(stuck.is_empty(), "{} stuck: {stuck:#?}", stuck.len());
        assert!(["phone-week-day", "phone-layers", "phone-warnings"].iter().all(|name| scrolled.contains(name)), "{scrolled:?}");
    }

    #[test]
    fn a_finger_sets_how_solid_the_clouds_are_and_the_sheet_gives_way_only_meanwhile() {
        use rune::TouchPhase::{Ended, Moved, Started};
        phone::PRETEND.set(true);
        let _phone = Phone;
        let shown = |rt: &rune::Runtime<State>, key: &str| rt.elements().iter().find(|e| e.key.as_deref() == Some(key)).unwrap().opacity;
        for (size, menu) in [([411.0, 918.0], Open::Fields), ([411.0, 918.0], Open::Layers), ([918.0, 411.0], Open::Fields), ([360.0, 780.0], Open::Layers)] {
            let opened = || {
                let set = move |s: &mut State| {
                    crate::satellite::example(s);
                    if menu == Open::Fields {
                        s.show_satellite();
                    }
                    s.open = Some(menu);
                };
                placed(size, set).0
            };
            // On its way up the list.
            let mut rt = opened();
            let [x, y] = along(&rt, 0.3);
            rt.touch(1, Started, x, y, 1.0);
            for (i, down) in [2.0, 5.0, 9.0, 16.0, 40.0].into_iter().enumerate() {
                let now = 1.01 + i as f64 / 60.0;
                rt.touch(1, Moved, x + down / 20.0, y - down, now);
                rt.frame(now);
            }
            assert_eq!((rt.state.layers.cloud_solidity, rt.state.clouds_held), (100, false), "a finger that scrolls changes nothing");
            rt.touch(1, Ended, x + 2.0, y - 40.0, 1.1);
            rt.frame(1.1);
            assert_eq!((rt.state.layers.cloud_solidity, rt.state.clouds_held), (100, false));

            let mut rt = opened();
            let ([x, y], [to, _]) = (along(&rt, 0.9), along(&rt, 0.5));
            rt.touch(3, Started, x, y, 3.0);
            assert_eq!((rt.state.layers.cloud_solidity, rt.state.clouds_held), (100, false));
            rt.touch(3, Moved, to, y + 3.0, 3.1);
            rt.frame(3.1);
            assert_eq!((rt.state.layers.cloud_solidity, rt.state.clouds_held), (60, true), "{size:?}");
            assert_eq!(along(&rt, 0.5), [to, y], "it stays under the finger");
            assert_eq!((shown(&rt, "close"), shown(&rt, "cloud-solidity")), (0.0, 1.0));
            rt.touch(3, Ended, to, y, 3.2);
            rt.frame(3.2);
            assert_eq!((rt.state.layers.cloud_solidity, rt.state.clouds_held, rt.state.open), (60, false, Some(menu)));
            assert_eq!(shown(&rt, "close"), 1.0);
            rt.update(|s, _| s.layers.cloud_solidity = 100);
            rt.frame(3.4);
            // A second finger, to pinch the map that now shows, ends the drag but not what it set.
            rt.touch(5, Started, x, y, 3.5);
            rt.touch(5, Moved, to, y, 3.6);
            rt.frame(3.6);
            let [there, up] = if size[0] > size[1] { [200.0, 230.0] } else { [120.0, 6.0] };
            rt.touch(6, Started, there, up, 3.7);
            rt.touch(6, Moved, there + 30.0, up + 4.0, 3.75);
            rt.frame(3.75);
            rt.touch(6, Ended, there + 30.0, up + 4.0, 3.8);
            rt.touch(5, Ended, to, y, 3.8);
            rt.frame(3.8);
            assert_eq!((rt.state.layers.cloud_solidity, rt.state.clouds_held), (60, false), "{size:?}");
            // Something else can put the sheet away meanwhile.
            rt.touch(4, Started, to, y, 4.0);
            rt.touch(4, Moved, x, y, 4.1);
            rt.frame(4.1);
            assert!(rt.state.clouds_held, "{size:?}");
            rt.update(|s, _| s.open = None);
            (0..3).for_each(|i| {
                rt.frame(4.2 + i as f64 / 60.0);
            });
            assert!(!rt.state.clouds_held, "the next sheet would be out of sight");
        }
    }

    #[test]
    fn the_scale_thins_as_the_clouds_do() {
        let mut s = State::new();
        let whole = satellite::shade(&s, -40.0);
        s.layers.set_cloud_share(0.0);
        let thin = satellite::shade(&s, -40.0);
        assert!((thin.a - whole.a * s.layers.cloud_opacity()).abs() < 1e-6 && thin.a > 0.0);
        assert_eq!((thin.r, thin.g, thin.b), (whole.r, whole.g, whole.b));
    }

    /// Every kind that stands out, and a windy day's others.
    fn many_warnings(s: &mut State) {
        scenes::watches(s);
        crate::recovery::outage(s);
        scenes::watches(s);
        let mut all: Vec<_> = s.warnings.list.to_vec();
        warnings::scene(s);
        let gale = s.warnings.list.iter().find(|w| w.event == "Gale Warning").unwrap().clone();
        all.extend((0..175).map(|i| crate::alerts::Warning { key: format!("KAKQ.GL.W.{i:04}"), ..gale.clone() }));
        s.warnings.stage(all);
    }

    #[test]
    fn the_warnings_button_stays_in_the_window() {
        let mut cut = Vec::new();
        for id in ["KTLX", "KJAX", "KDGX"] {
            let (_, found) = placed([920.0, 560.0], move |s| {
                many_warnings(s);
                (s.radar.link, s.site, s.national) = (Link::Connecting, geo::site(id).unwrap(), false);
            });
            let [x, _, w, _] = bounds(&found, "warnings");
            if x + w > 920.0 {
                cut.push(format!("{id}: {x:.0} to {:.0}", x + w));
            }
        }
        assert!(cut.is_empty(), "the window is 920 wide: {cut:?}");
    }

    /// The names of the views and the radar's as they're drawn, against the room they have.
    #[test]
    fn the_four_views_the_radar_and_the_warnings_fit_in_the_smallest_window() {
        // Where a Mac and Windows have the window's own buttons.
        fit_between(920.0, 84.0, 0.0);
        fit_between(974.0, 0.0, 138.0);
    }

    fn fit_between(width: f32, leading: f32, trailing: f32) {
        let views = [State::show_radar as fn(&mut State), State::show_satellite, |s| s.show_rainfall(crate::rainfall::Period::Day), State::show_forecast];
        for (view, show) in views.into_iter().enumerate() {
            for (radar, link) in [("KIND", Link::Live), ("TADW", Link::Live), ("TADW", Link::Offline)] {
                let (mut rt, _) = placed([width, 560.0], move |s| {
                    many_warnings(s);
                    s.follow(geo::site(radar).unwrap());
                    s.radar.link = link;
                    show(s);
                });
                rt.set_titlebar_inset(leading);
                let mut buttons = rune::ChromeInsets::default();
                (buttons.leading, buttons.trailing, buttons.height) = (leading, trailing, 52.0);
                rt.set_chrome_insets(buttons);
                (6..10).for_each(|i| {
                    rt.frame(i as f64 / 60.0);
                });
                let found: Vec<_> = rt.elements().into_iter().filter_map(|e| Some((e.key?.to_string(), e.rect))).collect();
                let across = |key: &str| {
                    let [x, _, w, _] = bounds(&found, key);
                    [x, x + w]
                };
                let seen = format!("{width} wide, view {view}, {radar}, {link:?}");
                let views = ["Radar", "Satellite", "Rainfall", "Forecast"].map(across);
                let radar = found.iter().any(|(key, _)| key == "site").then(|| across("site"));
                assert_eq!(radar.is_some(), view == 0 || view == 2, "{seen}: only these are of a radar");
                let line: Vec<_> = views.into_iter().chain(radar).chain([across("warnings")]).collect();
                assert!(
                    line[0][0] >= leading
                        && line.windows(2).all(|pair| pair[0][1] <= pair[1][0] + 0.5)
                        && line.last().unwrap()[1] <= width - trailing - MARGIN + 0.5,
                    "{seen}: {line:?}"
                );
                assert!(views.iter().all(|[from, to]| to - from >= 80.0), "{seen}: {views:?}");
                let side = bounds(&found, "side");
                assert!(
                    ["week", "layers", "go-to", "more"].map(across) == [[side[0], side[0] + side[2]]; 4] && side[0] + side[2] <= width - MARGIN,
                    "{seen}: {side:?}"
                );
                assert!(radar.is_none_or(|[from, to]| to - from >= 80.0), "{seen}: it can still be read, if not all of it. {radar:?}");
            }
        }
    }

    #[test]
    fn a_click_opens_whats_behind_each_button_and_another_puts_it_away() {
        for (key, what) in
            [("week", Open::Week), ("layers", Open::Layers), ("go-to", Open::GoTo), ("more", Open::More), ("shows", Open::Fields), ("time", Open::Pace)]
        {
            let (mut rt, _) = placed([920.0, 560.0], |s| {
                crate::satellite::example_of(s, Clouds::Infrared, false);
                s.show_satellite();
            });
            for (turn, open) in [(1.0, Some(what)), (2.0, None)] {
                rt.click(key);
                (0..4).for_each(|i| {
                    rt.frame(turn + i as f64 / 60.0);
                });
                assert_eq!(rt.state.open, open, "{key}");
            }
        }
    }

    #[test]
    fn everything_in_the_satellites_bar_fits_and_ends_at_its_right() {
        for kind in Clouds::ALL {
            let (_, found) = placed([920.0, 560.0], move |s| {
                crate::satellite::example_of(s, kind, false);
                s.show_satellite();
            });
            let edges = |key: &str| {
                let [x, y, w, h] = bounds(&found, key);
                [x, y, x + w, y + h]
            };
            let (bar, track, time, shows, about) = (edges("dock-surface"), edges("scrubber"), edges("time"), edges("shows"), edges("about-clouds"));
            assert!(time[2] <= track[0] && shows[2] <= about[0] && shows[0] == bar[0] + DOCK_PAD, "{kind:?}: {track:?} {time:?} {shows:?} {about:?}");
            assert!((bar[2] - track[2] - DOCK_PAD).abs() < 1.0 && about[2] <= track[2] + 0.5, "{kind:?}: {bar:?} {track:?} {about:?}");
            assert!(about[3] <= bar[3], "{kind:?}: {about:?}");
        }
    }

    /// Whatever is chosen from, the warnings' button and list stay in sight.
    #[test]
    fn nothing_that_opens_covers_the_warnings() {
        let sizes = [[920.0, 560.0], [1280.0, 820.0]];
        let opens = [Open::Layers, Open::GoTo, Open::More, Open::Places, Open::Week, Open::Pace, Open::Fields, Open::Models];
        let views = [State::show_radar as fn(&mut State), State::show_satellite, State::show_forecast];
        for ((size, open), show) in sizes.into_iter().flat_map(|size| opens.map(|open| (size, open))).flat_map(|open| views.map(|show| (open, show))) {
            let (rt, found) = placed(size, move |s| {
                scenes::watches(s);
                show(s);
                if open == Open::Week {
                    crate::week::example::show_day(s, 3);
                }
                s.open = Some(open);
            });
            let key = match open {
                Open::Layers => "layers-panel",
                Open::GoTo => "go-to-panel",
                Open::More => "more-panel",
                Open::Places => "places-panel",
                Open::Week => "week-panel",
                Open::Pace => "pace-card",
                Open::Fields => "shows-card",
                _ if !rt.state.forecast.on => continue,
                _ => "models-card",
            };
            let edges = |key: &str| {
                let [x, y, w, h] = bounds(&found, key);
                [x, y, x + w, y + h]
            };
            let (card, dock) = (edges(key), edges("dock-surface"));
            assert!(!overlap(card, edges("warnings")) && !overlap(card, edges("warning-panel")), "{open:?} at {card:?} in {size:?}");
            assert!(!overlap(card, edges("side")), "{open:?} at {card:?} in {size:?}: the way to the others stays in sight");
            assert!(card[0] >= 0.0 && card[1] >= 0.0 && card[2] <= size[0] && !overlap(card, dock), "{open:?} at {card:?} in {size:?}");
        }
    }

    #[test]
    fn choosing_a_run_fits_in_any_window_and_leaves_the_warnings_in_sight() {
        type Scene = (&'static str, fn(&mut State));
        let scenes: [Scene; 5] = [
            ("list", forecast::scene_list),
            ("older", forecast::scene_older),
            ("playing", forecast::scene_playing),
            ("missing", forecast::scene_missing),
            ("total", forecast::scene_total),
        ];
        for size in [[920.0, 560.0], [1280.0, 820.0]] {
            for (what, scene) in scenes {
                for warned in [false, true] {
                    let (rt, found) = placed(size, move |s| {
                        if warned {
                            scenes::watches(s);
                        }
                        scene(s);
                        s.list_open = warned;
                    });
                    let edges = |key: &str| {
                        let [x, y, w, h] = bounds(&found, key);
                        [x, y, x + w, y + h]
                    };
                    let seen = format!("{what} at {size:?}, warned: {warned}");
                    if rt.state.is_open(Open::Models) {
                        let (card, part) = (edges("models-card"), edges("run"));
                        assert!(
                            card[1] >= TOP_H && !overlap(card, edges("dock-surface")) && part[1] >= card[1] && part[2] <= card[2],
                            "{seen}: {part:?} in {card:?}"
                        );
                        assert!(!warned || !overlap(card, edges("warning-panel")) && edges("warning-panel")[3] - edges("warning-panel")[1] > 100.0, "{seen}");
                    }
                    if rt.state.forecast.chosen_run().is_some() {
                        let header = edges("run-header");
                        assert!(header[0] >= 0.0 && header[2] <= size[0] && !overlap(header, edges("warnings")), "{seen}: {header:?}");
                        assert!(!warned || !overlap(header, edges("warning-panel")), "{seen}: {header:?}");
                        let (model, time, back) = (edges("model"), edges("time"), edges("run-newest"));
                        assert!(
                            model[2] <= time[0] && time[2] <= back[0] && back[2] - back[0] > 60.0 && back[2] <= edges("strip")[2],
                            "{seen}: {model:?}, {time:?}, {back:?}"
                        );
                    }
                }
            }
        }
    }

    /// Rain and snow have the longest legend, which leaves the least room beside it.
    #[test]
    fn what_a_forecast_says_beside_its_colours_stays_clear_of_the_timeline_and_in_the_bar() {
        let mut out = Vec::new();
        for (model, field) in crate::forecast::MODELS.iter().flat_map(|model| model.fields().iter().map(|field| (model.id(), *field))) {
            let (_, found) = placed([1280.0, 820.0], move |s| forecast::scene_many(s, model, field));
            let edges = |key: &str| {
                let [x, y, w, h] = bounds(&found, key);
                [x, y, x + w, y + h]
            };
            let (notes, knob, bar) = (edges("forecast-notes"), edges("knob"), edges("dock-surface"));
            if notes[1] < knob[3] || notes[3] > bar[3] || notes[2] > edges("readout")[0] {
                out.push(format!("{model} {field:?}: {:.0} tall, {:.0} wide", notes[3] - notes[1], notes[2] - notes[0]));
            }
        }
        assert!(out.is_empty(), "{out:#?}");
    }

    /// That it's a forecast matters more than what follows, which gives way first.
    #[test]
    fn whose_forecast_it_is_never_gives_way_in_the_bar() {
        let scenes: [fn(&mut State); 5] = [
            |s| forecast::scene_older_of(s, "ifs_ens", Field::Temperature),
            |s| forecast::scene_older_of(s, "refs", Field::Precipitation),
            |s| forecast::scene_beside_average(s, Field::Temperature),
            |s| forecast::scene_many(s, "ifs_ens", Field::Spread(crate::forecast::ensemble::Spread::Pressure)),
            forecast::scene_offline,
        ];
        for (i, scene) in scenes.into_iter().enumerate() {
            let (_, found) = placed([920.0, 560.0], scene);
            let ([x, _, w, h], [left, _, room, _], [time, _, time_w, _]) = (bounds(&found, "whose"), bounds(&found, "model"), bounds(&found, "time"));
            assert!(
                x + w <= left + room && left + room < time && time_w > 90.0 && h < 20.0,
                "{i}: {w:.0} wide and {h:.0} tall, in {room:.0}, and {time_w:.0} for the time"
            );
        }
    }

    #[test]
    fn a_cells_card_leaves_its_rotation_in_view() {
        let (rt, found) = placed([1280.0, 820.0], scenes::cells);
        let cell = rt.state.selected_cell().expect("one is selected");
        let [x, y] = rt.state.camera.project(cell.rotation().expect("it rotates").at, rt.state.size);
        let [left, top, w, h] = bounds(&found, "cell-card");
        let hidden = (left..left + w).contains(&x) && (top..top + h).contains(&y);
        assert!(!hidden, "{}\u{2019}s rotation is at {x:.0},{y:.0}, under its card at {left:.0},{top:.0} {w:.0}x{h:.0}", cell.id);
    }

    /// A town has no dot, so its name is all that says which side of a warning it's on.
    #[test]
    fn a_towns_name_stays_on_its_side_of_a_warning() {
        let mut wrong = Vec::new();
        for (what, stations_on) in [("alone", false), ("with stations", true)] {
            for out in 0..12 {
                let (rt, found) = placed([1280.0, 820.0], move |s| {
                    if stations_on {
                        stations::scene(s);
                    }
                    scenes::stage_storm(s, &[(-28.0, -6.0)]);
                    (s.list_open, s.pointer) = (false, None);
                    s.camera.zoom -= out as f64 * 0.1;
                });
                let s = &rt.state;
                let warning = s.selected_warning().expect("it's selected");
                for (key, [_, y, _, h]) in &found {
                    let Some(place) = key.strip_prefix("place-").and_then(|i| PLACES.get(i.parse::<usize>().ok()?)) else { continue };
                    let [px, py] = s.camera.project(place.at, s.size);
                    let written = s.camera.unproject([px, y + h / 2.0], s.size);
                    if warning.contains(place.at) != warning.contains(written) {
                        let side = if warning.contains(place.at) { "inside, written outside" } else { "outside, written inside" };
                        wrong.push(format!("{what}, zoom -{:.1}: {} is {side}, {:.0} pt away", out as f64 * 0.1, place.name, y + h / 2.0 - py));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn a_sounding_leaves_the_middle_of_the_map_the_dock_and_the_warnings_clear() {
        use crate::sounding::example::Example;
        type Change = (&'static str, fn(&mut State));
        let changes: [Change; 5] = [
            ("alone", |_| {}),
            ("with places", |s| s.open = Some(Open::Places)),
            ("with warnings", |s| s.list_open = true),
            ("with both", |s| (s.open, s.list_open) = (Some(Open::Places), true)),
            ("side by side", |s| s.toggle_compare()),
        ];
        for size in [[920.0, 560.0], [1280.0, 820.0], [1920.0, 1080.0]] {
            for example in [Example::Stormy, Example::Capped, Example::Icy] {
                for (what, change) in changes {
                    let (_, found) = placed(size, move |s| {
                        sounding::scene(s, example);
                        change(s);
                    });
                    let [x, y, w, h] = bounds(&found, "sounding-panel");
                    let seen = format!("{what} at {size:?}: {w:.0}x{h:.0} at {x:.0},{y:.0}");
                    assert!(y >= 56.0 && y + h <= bounds(&found, "dock-surface")[1], "{seen}");
                    assert!(x >= MARGIN && x + w <= size[0] - MARGIN + 0.5 && h >= 200.0, "{seen}");
                    assert!(x + w < size[0] * 0.42 || x > size[0] * 0.58, "{seen}");
                    let [px, py, pw, ph] = bounds(&found, "sounding-diagram");
                    assert!(px > x && px + pw < x + w && py + ph < y + h, "the whole diagram shows. {seen}");
                }
            }
        }
    }

    #[test]
    fn a_soundings_legend_names_only_the_lines_on_the_diagram() {
        use crate::sounding::example::Example;
        for size in [[920.0, 560.0], [1280.0, 820.0]] {
            for (example, rises) in [(Example::Stormy, true), (Example::Capped, true), (Example::Icy, false)] {
                let (_, found) = placed(size, move |s| sounding::scene(s, example));
                assert_eq!(found.iter().any(|(key, _)| key == "sounding-rising"), rises, "{size:?}");
            }
        }
    }
}
