//! The menu bar: every command with its key, a tick while it's on, and grey while it can't run.

mod keys;

use rune::{AppHandle, MenuItem, Shortcut, Tx};

use crate::State;
use crate::command::Command;
use crate::layers::Layer;
use crate::palette::Product;
use crate::playback::{Ending, Speed};
use crate::rainfall::Period;
use crate::satellite::kind::Kind;

/// The menus between Edit and Window, each in groups with a line between them. Settings is in the
/// app menu, where Mac apps keep it.
const MENUS: &[(&str, &[&[Command]])] = &[
    (
        "View",
        &[
            &[
                Command::Layer(Layer::Warnings),
                Command::Layer(Layer::Cells),
                Command::Layer(Layer::Satellite),
                Command::Layer(Layer::Stations),
                Command::Layer(Layer::Fires),
                Command::Layer(Layer::Hurricanes),
                Command::Layer(Layer::Sun),
                Command::Layer(Layer::SunCard),
                Command::Layer(Layer::SunRing),
                Command::Layer(Layer::Names),
            ],
            &[
                Command::Satellite,
                Command::Clouds(Kind::Infrared),
                Command::Clouds(Kind::WaterVapor),
                Command::Clouds(Kind::StormTops),
                Command::Clouds(Kind::TrueColor),
                Command::Clouds(Kind::Visible),
                Command::NextClouds,
            ],
            &[Command::Rainfall(Period::Day), Command::Rainfall(Period::TwoDays), Command::Rainfall(Period::ThreeDays)],
            &[Command::Forecast, Command::NextModel, Command::NextField, Command::Layer(Layer::Values)],
            &[Command::Compare],
            &[Command::NextMap, Command::Theme],
            &[Command::ZoomIn, Command::ZoomOut, Command::Recentre, Command::National, Command::Locate],
            &[Command::Places, Command::Warnings, Command::Layers],
        ],
    ),
    (
        "Radar",
        &[
            &[Command::FindRadar, Command::NextRadar, Command::PreviousRadar],
            &[
                Command::Show(Product::Reflectivity),
                Command::Show(Product::Velocity),
                Command::Show(Product::StormRelative),
                Command::Show(Product::Correlation),
                Command::Show(Product::SpectrumWidth),
                Command::Show(Product::DifferentialReflectivity),
            ],
            &[Command::HigherTilt, Command::LowerTilt],
            &[Command::Dealias, Command::Smooth],
        ],
    ),
    (
        "Playback",
        &[
            &[Command::Play],
            &[Command::StepBack, Command::StepForward],
            &[Command::PlayRuns, Command::OlderRun, Command::NewerRun, Command::NewestRun],
            &[Command::Speed(Speed::Half), Command::Speed(Speed::Normal), Command::Speed(Speed::Double), Command::Speed(Speed::Quadruple)],
            &[Command::Ending(Ending::Stop), Command::Ending(Ending::StartOver), Command::Ending(Ending::Rock)],
        ],
    ),
    ("Tools", &[&[Command::Measure, Command::Rotation, Command::Section, Command::Sounding]]),
];

pub type Link = (&'static str, fn(&mut State, &mut Tx));

pub const LINKS: [Link; 2] = [
    ("Doppler on GitHub", |_, tx| _ = tx.open_url("https://github.com/Leping08/doppler")),
    ("National Weather Service alerts", |_, tx| _ = tx.open_url("https://www.weather.gov/alerts")),
];

/// What can change about an item: whether its command is on, if it can be, and whether it can run.
type Look = (Option<bool>, bool);

pub struct MenuBar {
    app: AppHandle<State>,
    shown: Vec<Look>,
}

/// Puts the menus up. The standard ones stay as they are.
pub fn start(app: AppHandle<State>) {
    if !rune::is_headless() {
        keys::leave_to_window();
    }
    let menus = app.clone();
    app.update(move |s, _| {
        s.menu = Some(MenuBar { app: menus, shown: Vec::new() });
        s.refresh_menu();
    });
}

impl State {
    /// Brings the menus up to date. Cheap when nothing in them has changed, so anything that may
    /// have changed them calls it: every poll, and what goes on while the window is closed.
    pub fn refresh_menu(&mut self) {
        let looks: Vec<Look> = Command::ALL.iter().map(|&c| (self.is_on(c), self.can(c))).collect();
        let Some(menu) = self.menu.as_mut().filter(|m| m.shown != looks) else { return };
        if let Err(error) = menu.app.set_menu(items(&looks)) {
            eprintln!("menu: {error}");
        }
        menu.shown = looks;
    }

    /// Runs a command picked from a menu. All but Settings, which has a window of its own, are
    /// about the map, so they bring its window back.
    fn pick(&mut self, command: Command, tx: &mut Tx) {
        if let Some(MenuBar { app, .. }) = self.menu.as_ref().filter(|_| command != Command::Settings)
            && (!app.is_visible() || app.is_minimized() == Some(true))
        {
            app.open();
        }
        self.run_or_explain(command, tx);
        // Without a window nothing polls.
        self.refresh_menu();
    }
}

/// Every item, given the looks of [`Command::ALL`].
fn items(looks: &[Look]) -> Vec<MenuItem<State>> {
    let command = |c: Command| {
        let look = Command::ALL.iter().position(|a| *a == c).map_or((None, false), |i| looks[i]);
        item(c, look)
    };
    let mut items = vec![MenuItem::separator(), command(Command::Settings)];
    for (menu, groups) in MENUS {
        for (i, group) in groups.iter().enumerate() {
            items.extend((i > 0).then(|| MenuItem::separator().menu(*menu)));
            items.extend(group.iter().map(|&c| command(c).menu(*menu)));
        }
    }
    items.extend(LINKS.map(|(title, open)| MenuItem::new(title_case(title), open).menu("Help")));
    items
}

fn item(command: Command, (on, can): Look) -> MenuItem<State> {
    let item = MenuItem::with_action(title(command, on), move |s: &mut State, tx| s.pick(command, tx)).id(format!("{command:?}")).enabled(can);
    let item = match shortcut(command) {
        Some(shortcut) => item.key_equivalent(shortcut),
        None => item,
    };
    match on.filter(|_| command != Command::Play) {
        Some(on) => item.checked(on),
        None => item,
    }
}

/// Titles say what picking them does, and end in an ellipsis when they ask for more.
fn title(command: Command, on: Option<bool>) -> String {
    match command {
        Command::Play if on == Some(true) => "Pause".to_owned(),
        Command::FindRadar | Command::Settings => format!("{}\u{2026}", title_case(command.name())),
        _ => title_case(command.name()),
    }
}

/// As Mac menus are written: every word but the small ones starts with a capital.
fn title_case(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for word in name.split_inclusive([' ', '-']) {
        let small = matches!(word.trim_end(), "a" | "and" | "at" | "of" | "on" | "the" | "to");
        let mut letters = word.chars();
        match letters.next().filter(|_| out.is_empty() || !small) {
            Some(first) => out.extend(first.to_uppercase().chain(letters)),
            None => out += word,
        }
    }
    out
}

fn shortcut(command: Command) -> Option<Shortcut> {
    let keys = match command {
        Command::StepBack => "left".to_owned(),
        Command::StepForward => "right".to_owned(),
        Command::HigherTilt => "up".to_owned(),
        Command::LowerTilt => "down".to_owned(),
        Command::FindRadar => "cmd+k".to_owned(),
        Command::Settings => "cmd+,".to_owned(),
        _ => match command.key()? {
            " " => "space".to_owned(),
            key if key.chars().all(|c| c.is_ascii_uppercase()) => format!("shift+{}", key.to_lowercase()),
            key => key.to_owned(),
        },
    };
    keys.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{App, AppSpec, Env, Key, KeyEvent, Mods, Runtime};

    fn listed() -> Vec<Command> {
        MENUS.iter().flat_map(|m| m.1.iter().copied().flatten().copied()).chain([Command::Settings]).collect()
    }

    fn find(items: &[MenuItem<State>], command: Command) -> &MenuItem<State> {
        items.iter().find(|i| i.item_id() == format!("{command:?}")).expect("it has an item")
    }

    fn looks(s: &State) -> Vec<Look> {
        Command::ALL.iter().map(|&c| (s.is_on(c), s.can(c))).collect()
    }

    #[test]
    fn every_command_is_in_the_menus_once_with_its_key() {
        let listed = listed();
        assert_eq!(listed.len(), Command::ALL.len());
        for &command in Command::ALL {
            assert!(listed.contains(&command), "{command:?} is in no menu");
            // Kinds of cloud picture share one that goes through them, and the rest are seldom changed.
            assert!(
                shortcut(command).is_some()
                    || matches!(
                        command,
                        Command::Satellite
                            | Command::Clouds(_)
                            | Command::Speed(_)
                            | Command::Ending(_)
                            | Command::PlayRuns
                            | Command::OlderRun
                            | Command::NewerRun
                            | Command::NewestRun
                            | Command::Sounding
                            | Command::Layer(Layer::Warnings | Layer::SunCard | Layer::SunRing)
                    ),
                "{command:?} shows no key"
            );
        }
        assert_eq!(shortcut(Command::PreviousRadar).unwrap().to_string(), "shift+b");
        assert_eq!(shortcut(Command::Play).unwrap().to_string(), "space");
    }

    #[test]
    fn titles_are_written_as_mac_menus_are() {
        let titles = [Command::Locate, Command::Recentre, Command::Section, Command::National, Command::FindRadar].map(|c| title(c, None));
        assert_eq!(titles, ["Go to My Location", "Recentre on the Radar", "Cross-Section", "The Whole Country", "Find a Radar\u{2026}"]);
        assert_eq!(title(Command::Play, Some(false)), "Play");
        assert_eq!(title(Command::Play, Some(true)), "Pause");
    }

    #[test]
    fn items_are_ticked_and_greyed_as_the_state_says() {
        let mut s = State::new();
        (s.smooth, s.national) = (true, false);
        let before = items(&looks(&s));
        assert_eq!(find(&before, Command::Smooth).checked_state(), Some(true));
        assert_eq!(find(&before, Command::Play).checked_state(), None, "its title says it");
        assert_eq!(find(&before, Command::ZoomIn).checked_state(), None);
        assert!(find(&before, Command::NextRadar).is_enabled());
        (s.smooth, s.national) = (false, true);
        let after = items(&looks(&s));
        assert_eq!(find(&after, Command::Smooth).checked_state(), Some(false));
        assert!(!find(&after, Command::NextRadar).is_enabled());
    }

    fn running() -> Runtime<State> {
        let spec = AppSpec { poll: Some(State::poll), on_key: Some(State::on_key), ..AppSpec::new("Doppler", (1280.0, 820.0), State::new, crate::ui::view) };
        let app = App::new(spec);
        let handle = app.handle();
        app.handle().update(move |s, _| s.menu = Some(MenuBar { app: handle, shown: Vec::new() }));
        let mut rt = app.headless_runtime((1280.0, 820.0), Env::default());
        rt.frame(0.0);
        rt.frame(0.1);
        rt
    }

    fn press(rt: &mut Runtime<State>, key: Key, mods: Mods) {
        rt.key(KeyEvent { key, mods });
        rt.frame(0.1);
        rt.frame(0.1);
    }

    /// The menus show what they would if they were made now.
    fn in_step(rt: &Runtime<State>) -> bool {
        rt.state.menu.as_ref().unwrap().shown == looks(&rt.state)
    }

    #[test]
    fn the_menus_keep_up_with_keys_and_with_changes_while_nothing_polls() {
        let mut rt = running();
        assert!(in_step(&rt));
        let smooth = rt.state.smooth;
        press(&mut rt, Key::Text("s".into()), Mods::default());
        assert!(rt.state.smooth != smooth && in_step(&rt));
        rt.update(|s, tx| s.pick(Command::Measure, tx));
        assert!(rt.state.measure.is_some() && in_step(&rt), "before any frame");
    }

    #[test]
    fn letters_and_spaces_typed_in_a_field_run_nothing() {
        let mut rt = running();
        let before = looks(&rt.state);
        press(&mut rt, Key::Command('k'), Mods { cmd: true, ..Mods::default() });
        for letter in ["d", "m", " ", "b", "B", "1"] {
            press(&mut rt, Key::Text(letter.into()), Mods::default());
        }
        assert_eq!(rt.state.picker.as_ref().expect("the search stays open").query.text, "dm bB1");
        assert_eq!(looks(&rt.state), before);
        rt.update(|s, _| (s.picker, s.places) = (None, Vec::new()));
        rt.update(|s, _| s.name_place(crate::geo::Point::from_lat_lon(35.2, -97.4)));
        rt.frame(0.1);
        for letter in ["m", " ", "d"] {
            press(&mut rt, Key::Text(letter.into()), Mods::default());
        }
        assert_eq!(rt.state.editing.as_ref().and_then(|e| e.name()).expect("still naming").text, "m d");
        assert!(rt.state.measure.is_none());
    }
}
