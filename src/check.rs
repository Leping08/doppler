//! The map by itself, put through everything it can draw, to learn how a phone's graphics chip takes it. It writes what it
//! found to a report that's safe to pass on: about the phone and its driver, and never about where it is.
//!
//! Only in builds with the `check` feature. `tools/android-app.sh check` makes one for a phone.

use std::cell::RefCell;
use std::fmt::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use rune::compose::{Compositor, Frame};
use rune::tok::TextStyle;
use rune::{App, AppSpec, Color, Cx, El, ScrollSpec, Share, Tx, col, el, row, text};
use rune_gpu::{Device, ErrorFilter, Instance, InstanceDescriptor, RequestAdapterOptions, TextureFormat};

use crate::geo::Camera;
use crate::{State, files, gpu, ui};

struct Step {
    scene: &'static str,
    tries: &'static str,
    /// It waits for something to be fetched.
    fetches: bool,
    /// What must be on the map by its end.
    draws: &'static [&'static str],
}

const STEPS: &[Step] = &[
    Step { scene: "streets", tries: "Streets, borders and one radar's rain", fetches: true, draws: &["streets", "radar"] },
    Step { scene: "satellite-map", tries: "Photos of the ground", fetches: true, draws: &["photos", "radar"] },
    Step { scene: "national", tries: "The whole country's rain", fetches: true, draws: &["the country's rain"] },
    Step { scene: "rotation", tries: "Winds seen by radar, and an outline round them", fetches: false, draws: &["radar"] },
    Step { scene: "satellite-view", tries: "Clouds as a satellite sees them", fetches: false, draws: &["clouds"] },
    Step { scene: "clouds-color", tries: "Clouds in true colour", fetches: false, draws: &["clouds"] },
    Step { scene: "rainfall", tries: "Rainfall, with stripes where there's none measured", fetches: false, draws: &["rainfall"] },
    Step { scene: "forecast", tries: "A forecast's radar", fetches: false, draws: &["a forecast"] },
    Step { scene: "forecast-pressure", tries: "A forecast's pressure, with lines", fetches: false, draws: &["a forecast"] },
    Step { scene: "forecast-wind", tries: "A forecast's wind, with arrows", fetches: false, draws: &["a forecast"] },
    Step { scene: "compare", tries: "Two maps side by side", fetches: false, draws: &["radar"] },
    Step { scene: "warnings-many-closed", tries: "Many warnings at once", fetches: false, draws: &["warnings"] },
    Step { scene: "hurricanes", tries: "A hurricane's path", fetches: false, draws: &["hurricanes"] },
    Step { scene: "sun-national", tries: "Day and night", fetches: false, draws: &["night"] },
    // Frosted glass draws the map in two goes, and a Pixel 10's driver has been seen to lose the first.
    Step { scene: FROSTED, tries: "The map under frosted glass", fetches: false, draws: &["hurricanes"] },
];
const FROSTED: &str = "hurricanes-national";

/// Seconds to let a scene settle, then to move the map.
const SETTLE: f64 = 1.5;
const FETCH: f64 = 9.0;
const MOVE: f64 = 4.0;

#[derive(Default)]
struct Check {
    step: usize,
    /// When the step began, on the app's clock.
    began: Option<f64>,
    /// Where its scene put the map.
    home: Option<Camera>,
    frames: Vec<f64>,
    /// What handing the map to the driver took of each frame.
    drawing: Vec<f64>,
    last: Option<Instant>,
    errors: Vec<String>,
    /// Every layer that has been on the map in this step.
    drawn: Vec<&'static str>,
    report: String,
    about_graphics: String,
    is_done: bool,
    /// Its owner has put the report away to try the map by hand.
    is_free: bool,
}

thread_local! {
    static CHECK: RefCell<Check> = RefCell::default();
}

fn with<T>(f: impl FnOnce(&mut Check) -> T) -> T {
    CHECK.with_borrow_mut(f)
}

pub fn main() {
    let spec = AppSpec { poll: Some(poll), ..AppSpec::new("Doppler map check", (411.0, 918.0), State::new, view) };
    let app = App::new(spec).compositor(Watched::default());
    std::panic::set_hook(Box::new(|panic| {
        // The report may be what panicked.
        let so_far = CHECK.try_with(|c| c.try_borrow().map(|c| whole(&c)).unwrap_or_default()).unwrap_or_default();
        save(&format!("{so_far}\nIT STOPPED HERE: {panic}\n"));
        eprintln!("{panic}");
    }));
    with(|c| c.report = about_phone());
    crate::start_feeds(app.handle());
    app.run();
}

// ---- the steps

/// The one under way.
fn step() -> &'static Step {
    &STEPS[with(|c| c.step)]
}

fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    s.poll(now, tx);
    if s.window[0] == 0.0 || with(|c| c.is_done) {
        return true;
    }
    let Some(began) = with(|c| c.began) else {
        begin(s, now);
        tx.wake_after(Duration::ZERO);
        return true;
    };
    let settle = if step().fetches { FETCH } else { SETTLE };
    let moving = now - began - settle;
    if moving >= 0.0 {
        with(|c| {
            let home = *c.home.get_or_insert(s.camera);
            s.camera = sway(home, moving);
            let last = c.last.replace(Instant::now());
            c.frames.extend(last.map(|l| l.elapsed().as_secs_f64() * 1000.0));
        });
    }
    if moving >= MOVE {
        finish_step(s);
    }
    tx.instant();
    tx.wake_after(Duration::ZERO);
    true
}

/// Round in a circle, in and out: every frame draws the whole map again.
fn sway(home: Camera, seconds: f64) -> Camera {
    let mut camera = home;
    let turn = seconds / MOVE * std::f64::consts::TAU;
    camera.zoom += 0.7 * turn.sin();
    camera.pan((60.0 * (2.0 * turn).sin()) as f32, (60.0 * (1.0 - (2.0 * turn).cos())) as f32);
    camera
}

/// Sets a scene, as a picture's is set. What needs fetching comes first, while the feeds are there to do it.
fn begin(s: &mut State, now: f64) {
    let step = step();
    let window = s.window;
    if !step.fetches {
        *s = State::new();
    }
    (s.now, s.window) = (now, window);
    s.size = s.map_size();
    let scene = ui::SCENES.iter().find(|scene| scene.0 == step.scene).expect("every step is a scene").1;
    scene(s);
    s.size = s.map_size();
    s.pointer = None;
    with(|c| {
        (c.began, c.home, c.last) = (Some(now), None, None);
        (c.frames, c.drawing, c.drawn) = Default::default();
        // Whatever stops the app, the report says how far it came.
        c.report += &format!("\n{:>2}. {}: ", c.step + 1, step.tries);
        save(&whole(c));
    });
}

fn finish_step(s: &State) {
    let step = step();
    let loaded = s.is_radar_settled() && s.are_tiles_settled() || !step.fetches;
    with(|c| {
        let drawing = std::mem::take(&mut c.drawing);
        c.report += &format!("{}, drawing takes {}", timing(&mut c.frames), timing_of(drawing));
        if !loaded {
            c.report += ". Not everything had loaded";
        }
        c.report += &format!("\n    On the map: {}", if c.drawn.is_empty() { "only what's built in".to_owned() } else { c.drawn.join(", ") });
        for missing in step.draws.iter().filter(|layer| !c.drawn.contains(layer)) {
            c.report += &format!("\n    MISSING: {missing}, which this step is for");
        }
        for error in std::mem::take(&mut c.errors) {
            c.report += &format!("\n    ERROR: {error}");
        }
        c.step += 1;
        c.began = None;
        c.is_done = c.step == STEPS.len();
        if c.is_done {
            c.report += "\n\nFinished.\n";
        }
        save(&whole(c));
    });
}

fn timing(frames: &mut [f64]) -> String {
    let [middle, late, worst] = spread(frames);
    format!("{} frames, {middle:.1} ms apart, 1 in 20 over {late:.1} ms, worst {worst:.1} ms", frames.len())
}

fn timing_of(mut drawing: Vec<f64>) -> String {
    let [middle, late, _] = spread(&mut drawing);
    format!("{middle:.2} ms, 1 in 20 over {late:.2} ms")
}

/// The middle one, the one that 1 in 20 are over, and the greatest.
fn spread(times: &mut [f64]) -> [f64; 3] {
    times.sort_by(f64::total_cmp);
    let at = |share: f64| times.get(((times.len() as f64 * share) as usize).min(times.len().saturating_sub(1))).copied().unwrap_or(0.0);
    [at(0.5), at(0.95), at(1.0)]
}

// ---- the report

fn whole(c: &Check) -> String {
    format!("{}\n{}\n", c.report.replacen("\n\n", &format!("\n{}\n", c.about_graphics), 1), if c.is_done { "" } else { "(not finished)" })
}

fn report_file() -> Option<PathBuf> {
    Some(files::folder()?.join("map-check.txt"))
}

fn save(report: &str) {
    if let Some(file) = report_file() {
        file.parent().map(std::fs::create_dir_all);
        _ = std::fs::write(file, report);
    }
}

/// What Android says of itself. None of these name the phone's owner, its number or its place.
fn about_phone() -> String {
    const ASKED: &[(&str, &str)] = &[
        ("Phone", "ro.product.manufacturer"),
        ("Model", "ro.product.model"),
        ("Android", "ro.build.version.release"),
        ("API level", "ro.build.version.sdk"),
        ("Security update", "ro.build.version.security_patch"),
        ("Build", "ro.build.id"),
        ("Full build", "ro.build.fingerprint"),
        ("Chip", "ro.soc.model"),
        ("Vulkan driver", "ro.hardware.vulkan"),
        ("Vendor's part", "ro.vendor.build.security_patch"),
        ("Memory page", "ro.product.cpu.pagesize.max"),
    ];
    let mut about = format!("Doppler map check {}\n", env!("CARGO_PKG_VERSION"));
    for (what, name) in ASKED {
        let said = std::process::Command::new("getprop").arg(name).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned());
        _ = writeln!(about, "{what}: {}", said.ok().filter(|s| !s.is_empty()).as_deref().unwrap_or("not said"));
    }
    about + "\n"
}

/// The driver, and all it could do besides what Rune asked it for.
fn about_graphics(device: &Device) -> String {
    let info = device.adapter_info();
    let mut about = format!(
        "\nGraphics: {}\nDriver: {} {}\nVendor and device: {:#x} {:#x}\nThrough: {:?}\n",
        info.name, info.driver, info.driver_info, info.vendor, info.device, info.backend
    );
    _ = writeln!(about, "In use: {:?}\n{:#?}", device.features(), device.limits());
    let instance = Instance::new(InstanceDescriptor::new_without_display_handle());
    match instance.request_adapter(&RequestAdapterOptions::default()).into_inner() {
        Ok(adapter) => {
            _ = writeln!(about, "\nThe chip itself offers: {:?}\n{:#?}", adapter.features(), adapter.limits());
            for format in FORMATS {
                let can = adapter.get_texture_format_features(*format);
                _ = writeln!(about, "{format:?}: {:?}, {:?}", can.allowed_usages, can.flags);
            }
        }
        Err(why) => _ = writeln!(about, "\nWhat the chip offers couldn't be asked: {why:?}"),
    }
    about
}

/// Every kind of picture the map keeps.
const FORMATS: &[TextureFormat] = &[
    TextureFormat::Rgba8Unorm,
    TextureFormat::R8Uint,
    TextureFormat::R8Sint,
    TextureFormat::R16Uint,
    TextureFormat::R16Sint,
    TextureFormat::Rg8Uint,
    TextureFormat::R32Float,
    TextureFormat::Rg32Float,
];

/// Hears from the map each time it draws one of its layers.
pub fn drew(what: &'static str) {
    with(|c| {
        if !c.drawn.contains(&what) {
            c.drawn.push(what);
        }
    });
}

/// The map as the app draws it, with an ear out for what the driver objects to.
#[derive(Default)]
struct Watched {
    map: gpu::Map,
    asked: bool,
}

impl Compositor<State> for Watched {
    fn render(&mut self, f: &mut Frame<'_, State>) {
        let device = f.device;
        if !std::mem::replace(&mut self.asked, true) {
            let about = about_graphics(device);
            with(|c| {
                c.about_graphics = format!("Screen: {} by {}, as {:?}\n{about}", f.size.0, f.size.1, f.format);
                save(&whole(c));
            });
        }
        let scopes = [ErrorFilter::Validation, ErrorFilter::OutOfMemory, ErrorFilter::Internal].map(|filter| device.push_error_scope(filter));
        let started = Instant::now();
        self.map.render(f);
        let took = started.elapsed().as_secs_f64() * 1000.0;
        let errors = scopes.into_iter().rev().filter_map(|scope| scope.pop().into_inner());
        with(|c| {
            c.drawing.push(took);
            for error in errors.map(|e| e.to_string()).chain(device.is_lost().then(|| "The driver gave up".to_owned())) {
                if !c.errors.contains(&error) {
                    eprintln!("map check: {error}");
                    c.errors.push(error);
                }
            }
        });
    }

    fn release_gpu(&mut self) {
        self.map.release_gpu();
    }
}

// ---- what's on the screen

fn view(s: &State, cx: &mut Cx<State>) -> El {
    const WORDS: TextStyle = TextStyle::new(14.0, 500.0);
    const SMALL: TextStyle = TextStyle::new(11.0, 450.0);
    let (white, dark) = (Color::srgb(0xffffff), Color::srgb(0x12151c).alpha(0.94));
    let [top, _, bottom, _] = cx.safe_area();
    let map = el().w_full().h_full().on_layout(State::on_resize).child(ui::map_alone(s));
    let (at, done, free, report) = with(|c| (c.step, c.is_done, c.is_free, if c.is_done { whole(c) } else { String::new() }));
    if free {
        return map;
    }
    if !done {
        let says = format!("{} of {}: {}", at + 1, STEPS.len(), step().tries);
        let sign = row().absolute(12.0, top + 8.0).padding(12.0).radius(12.0).child(text(says).font(WORDS).color(white));
        return map.child(if step().scene == FROSTED { sign.fill(dark.alpha(0.5)).backdrop_blur(22.0) } else { sign.fill(dark) });
    }
    let button = |key: &'static str, says: &'static str| {
        row()
            .key(key)
            .role("button")
            .label(says)
            .focusable(true)
            .h(52.0)
            .px(18.0)
            .items_center()
            .radius(14.0)
            .fill(white.alpha(0.16))
            .child(text(says).font(WORDS).color(white))
    };
    let share = button("share", "Share the report").on_press(|_: &mut State, tx: &mut Tx| {
        let words = with(|c| whole(c));
        tx.share(Share::new().title("Doppler map check").text(words), "share", |_: &mut State, _, _| {});
    });
    let look = button("look", "Move the map").on_press(|_: &mut State| with(|c| c.is_free = true));
    let words = col().key("report").w_full().shrink().min_h(0.0).scroll(ScrollSpec::default()).child(text(report).font(SMALL).color(white).w_full());
    let panel = col().w_full().h_full().pt(top + 12.0).pb(bottom + 12.0).px(16.0).gap(12.0).fill(dark);
    map.child(panel.absolute(0.0, 0.0).child(row().gap(10.0).child(share).child(look)).child(words))
}
