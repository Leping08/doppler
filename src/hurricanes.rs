//! Tropical storms and hurricanes: where each is, where it has been, and where the National Hurricane Center expects
//! its centre to go.
//!
//! The Center covers the Atlantic and the East Pacific, and the Central Pacific Hurricane Center the ocean around Hawaii.
//! Both put every storm on one list, which says where its files are. A full advisory comes every six hours, and one in
//! between while a coast is under a watch or warning.

mod advisory;
mod shapefile;

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use rune::AppHandle;

use crate::State;
use crate::geo::{Camera, Point};
use crate::mosaic::Show;
use crate::net::Result;
use crate::recovery::{Connection, Woke, now_ms};
use crate::stations::KNOT;
use advisory::Listed;

const LIST: &str = "https://www.nhc.noaa.gov/CurrentStorms.json";
/// The list is a few kilobytes, and is asked for only if it has changed.
const POLL: Duration = Duration::from_secs(10 * 60);
const HOUR_MS: i64 = 3_600_000;
/// With no answer for this long, there may be a new storm.
const OVERDUE_MS: i64 = 25 * 60_000;
/// Advisories come out up to about an hour late, and then the list takes a while.
const LATE_MS: i64 = 90 * 60_000;

/// How strong a storm's winds are, on the scale hurricanes are ranked by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Strength {
    Depression,
    Storm,
    /// Category 1 to 5.
    Hurricane(u8),
}

impl Strength {
    /// From the strongest steady wind, in metres per second.
    pub fn of(wind: f64) -> Self {
        // Winds are given to the nearest 5 knots.
        match (wind / KNOT).round() as i64 {
            ..34 => Self::Depression,
            34..64 => Self::Storm,
            64..83 => Self::Hurricane(1),
            83..96 => Self::Hurricane(2),
            96..113 => Self::Hurricane(3),
            113..137 => Self::Hurricane(4),
            137.. => Self::Hurricane(5),
        }
    }

    /// As the Hurricane Center marks it on a track.
    pub fn letter(self) -> &'static str {
        match self {
            Self::Depression => "D",
            Self::Storm => "S",
            Self::Hurricane(category) => ["1", "2", "3", "4", "5"][category.clamp(1, 5) as usize - 1],
        }
    }

    /// The same on every map. Dark letters are legible on all of them.
    pub fn color(self) -> [u8; 3] {
        match self {
            Self::Depression => [120, 190, 255],
            Self::Storm => [98, 226, 196],
            Self::Hurricane(1) => [255, 240, 140],
            Self::Hurricane(2) => [255, 200, 92],
            Self::Hurricane(3) => [255, 152, 84],
            Self::Hurricane(4) => [255, 112, 124],
            Self::Hurricane(_) => [238, 130, 255],
        }
    }
}

/// What the Hurricane Center calls a storm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Not yet a storm, but likely to reach land as one.
    Potential,
    Depression,
    Storm,
    SubtropicalDepression,
    SubtropicalStorm,
    Hurricane,
    Typhoon,
    /// It has lost what made it tropical. Its winds can still be a hurricane's.
    PostTropical,
    Unknown,
}

impl Kind {
    fn of(code: &str) -> Self {
        match code {
            "PC" => Self::Potential,
            "TD" => Self::Depression,
            "TS" => Self::Storm,
            "SD" | "STD" => Self::SubtropicalDepression,
            "SS" | "STS" => Self::SubtropicalStorm,
            "HU" | "MH" => Self::Hurricane,
            "TY" | "STY" => Self::Typhoon,
            "PTC" | "EX" | "LO" => Self::PostTropical,
            _ => Self::Unknown,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Potential => "Potential Tropical Cyclone",
            Self::Depression => "Tropical Depression",
            Self::Storm => "Tropical Storm",
            Self::SubtropicalDepression => "Subtropical Depression",
            Self::SubtropicalStorm => "Subtropical Storm",
            Self::Hurricane => "Hurricane",
            Self::Typhoon => "Typhoon",
            Self::PostTropical => "Post-Tropical Cyclone",
            Self::Unknown => "Storm",
        }
    }

    /// Where there's little room.
    pub fn short_name(self) -> &'static str {
        match self {
            Self::Potential => "Potential storm",
            Self::Depression => "Depression",
            Self::PostTropical => "Post-tropical",
            _ => self.name(),
        }
    }
}

/// What a stretch of coast is told to expect, the most pressing first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Coast {
    HurricaneWarning,
    StormWarning,
    HurricaneWatch,
    StormWatch,
}

impl Coast {
    fn of(code: &str) -> Option<Self> {
        Some(match code {
            "HWR" => Self::HurricaneWarning,
            "TWR" => Self::StormWarning,
            "HWA" => Self::HurricaneWatch,
            "TWA" => Self::StormWatch,
            _ => return None,
        })
    }

    pub fn is_watch(self) -> bool {
        matches!(self, Self::HurricaneWatch | Self::StormWatch)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::HurricaneWarning => "Hurricane warning",
            Self::StormWarning => "Tropical storm warning",
            Self::HurricaneWatch => "Hurricane watch",
            Self::StormWatch => "Tropical storm watch",
        }
    }

    /// The Hurricane Center's own, since its maps are everywhere when a storm is near.
    pub fn color(self) -> [u8; 3] {
        match self {
            Self::HurricaneWarning => [230, 32, 48],
            Self::StormWarning => [44, 92, 255],
            Self::HurricaneWatch => [255, 130, 190],
            Self::StormWatch => [255, 226, 64],
        }
    }
}

/// Where a storm is expected to be. Winds are in metres per second.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ahead {
    pub ms: i64,
    pub at: Point,
    pub wind: f64,
    pub tropical: bool,
}

/// Where a storm was.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Was {
    pub ms: i64,
    pub at: Point,
    pub wind: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Forecast {
    /// The storm's whole name, such as "Potential Tropical Cyclone Nine".
    title: String,
    pub advisory: String,
    pub issued_ms: i64,
    /// Where it is as the advisory is issued, then every 12 hours, and every 24 from the third day.
    pub points: Vec<Ahead>,
    /// The edge of where its centre may go.
    pub cone: Vec<Point>,
    /// Triangles that fill the cone, as places in its edge.
    pub inside: Vec<u32>,
    pub coasts: Vec<(Coast, Vec<Point>)>,
}

impl Forecast {
    /// What's in effect on any coast, the most pressing first.
    pub fn alerts(&self) -> Vec<Coast> {
        let mut alerts: Vec<Coast> = self.coasts.iter().map(|c| c.0).collect();
        alerts.sort();
        alerts.dedup();
        alerts
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hurricane {
    /// As its newest advisory has it.
    now: Listed,
    /// From that advisory, unless its files haven't come.
    pub forecast: Option<Arc<Forecast>>,
    past: Arc<Vec<Was>>,
}

impl std::ops::Deref for Hurricane {
    type Target = Listed;

    fn deref(&self) -> &Listed {
        &self.now
    }
}

impl Hurricane {
    /// The map shows its warnings along the coast.
    pub fn marks_warned_coasts(&self) -> bool {
        self.forecast.as_ref().is_some_and(|f| f.coasts.iter().any(|(coast, _)| !coast.is_watch()))
    }

    pub fn title(&self) -> String {
        match &self.forecast {
            // It words the odd ones best, such as "Remnants of Nineteen-E".
            Some(forecast) if forecast.advisory == self.advisory && !forecast.title.is_empty() => forecast.title.clone(),
            _ => format!("{} {}", self.kind.name(), self.name),
        }
    }

    /// It has a tropical storm's nature, or may be about to.
    pub fn is_tropical(&self) -> bool {
        self.kind != Kind::PostTropical
    }

    pub fn strength(&self) -> Strength {
        Strength::of(self.wind)
    }

    /// Categories are only for hurricanes. A post-tropical cyclone can have the winds, but isn't one.
    pub fn category(&self) -> Option<u8> {
        match (self.kind, self.strength()) {
            (Kind::Hurricane | Kind::Typhoon, Strength::Hurricane(category)) => Some(category),
            _ => None,
        }
    }

    /// Where it has been, oldest first, up to where it is now.
    pub fn trail(&self) -> impl Iterator<Item = &Was> {
        self.past.iter().take_while(|was| was.ms < self.issued_ms)
    }

    /// Where it's expected to be, without where it is now.
    pub fn ahead(&self) -> &[Ahead] {
        self.forecast.as_ref().and_then(|f| f.points.get(1..)).unwrap_or_default()
    }

    /// When the next advisory is due, in Unix milliseconds.
    pub fn next_ms(&self) -> i64 {
        const FIRST_MS: i64 = 3 * HOUR_MS;
        const EARLY_MS: i64 = HOUR_MS / 2;
        let watched = self.forecast.as_ref().is_some_and(|f| !f.coasts.is_empty());
        let every = if watched { 3 * HOUR_MS } else { 6 * HOUR_MS };
        ((self.issued_ms + EARLY_MS - FIRST_MS).div_euclid(every) + 1) * every + FIRST_MS
    }

    /// The next advisory should have been here by now.
    pub fn is_late(&self, now_ms: i64) -> bool {
        now_ms > self.next_ms() + LATE_MS
    }

    /// Everywhere it's drawn but where it has been.
    fn reach(&self) -> impl Iterator<Item = Point> {
        let cone = self.forecast.iter().flat_map(|f| f.cone.iter().copied());
        std::iter::once(self.at).chain(self.ahead().iter().map(|p| p.at)).chain(cone)
    }
}

/// What the layer has to say.
#[derive(Debug, PartialEq)]
pub enum News {
    Loading,
    Unavailable,
    /// There's no storm, as far as was known at a time if that isn't now.
    Quiet { since: Option<i64> },
    /// There are some, as of a time if that isn't now.
    Active { since: Option<i64> },
}

#[derive(Default)]
pub struct Hurricanes {
    /// The strongest first.
    pub list: Arc<Vec<Hurricane>>,
    /// How many more there are that couldn't be read.
    pub unread: usize,
    /// When the list last answered, in Unix milliseconds.
    heard_ms: Option<i64>,
    /// The last try failed.
    failed: bool,
    /// A snapshot's storms stand in for the feed's.
    staged: bool,
    feed: Option<Sender<Show>>,
    /// The ID of the storm whose card is open.
    pub selected: Option<String>,
}

impl Hurricanes {
    /// The list has answered, or won't soon.
    pub fn settled(&self) -> bool {
        self.heard_ms.is_some() || self.failed
    }

    fn overdue(&self, now_ms: i64) -> bool {
        self.heard_ms.is_some_and(|at| (now_ms - at).abs() > OVERDUE_MS)
    }

    pub fn tell(&mut self, show: Show) {
        // Silence while no one was asking isn't trouble.
        if matches!(show, Show::On | Show::Again) && self.overdue(now_ms()) && !self.staged {
            (self.heard_ms, self.failed) = (None, false);
        }
        if let Some(feed) = &self.feed {
            feed.send(show).ok();
        }
    }

    fn hear(&mut self, update: Update) {
        if self.staged {
            return;
        }
        self.failed = matches!(update, Update::Offline);
        if !self.failed {
            self.heard_ms = Some(now_ms());
        }
        if let Update::Storms(list, unread) = update {
            // The map keeps what it made of a list that hasn't changed.
            if *self.list != list {
                self.list = Arc::new(list);
            }
            self.unread = unread;
            if self.selected.as_ref().is_some_and(|id| self.list.iter().all(|h| h.id != *id)) {
                self.selected = None;
            }
        }
    }

    /// No storms and no word of them are never the same thing.
    fn news(&self, online: bool, now_ms: i64) -> News {
        let in_doubt = self.failed || !online || self.overdue(now_ms);
        match self.heard_ms {
            None if self.failed || !online => News::Unavailable,
            None => News::Loading,
            Some(at) if self.list.is_empty() && self.unread == 0 => News::Quiet { since: in_doubt.then_some(at) },
            Some(at) => News::Active { since: in_doubt.then_some(at) },
        }
    }
}

impl State {
    /// The storms on the map, the strongest first.
    pub fn shown_hurricanes(&self) -> &[Hurricane] {
        if self.layers.hurricanes { &self.hurricanes.list } else { &[] }
    }

    pub fn selected_hurricane(&self) -> Option<&Hurricane> {
        let id = self.hurricanes.selected.as_ref()?;
        self.shown_hurricanes().iter().find(|h| h.id == *id)
    }

    /// `None` while the layer is off.
    pub fn hurricane_news(&self) -> Option<News> {
        self.layers.hurricanes.then(|| self.hurricanes.news(self.online() || self.hurricanes.staged && !self.hurricanes.failed, now_ms()))
    }

    pub fn select_hurricane(&mut self, id: String) {
        self.close_cards();
        self.hurricanes.selected = Some(id);
    }

    /// Opens a storm's card and goes to it, with everywhere it may be going in view.
    pub fn go_to_hurricane(&mut self, id: &str) {
        let Some(storm) = self.shown_hurricanes().iter().find(|h| h.id == id) else { return };
        let to = around(storm, self.size);
        self.select_hurricane(id.to_owned());
        self.fly(to);
    }

    /// Runs the feed only while the storms are on the map and someone may be looking.
    pub fn tend_hurricanes(&mut self) {
        self.hurricanes.tell(match self.layers.hurricanes {
            true if self.resting() => Show::Paused,
            on => Show::of(on),
        });
    }

    /// Puts real storms on the map for a scene, as if their advisories came out half an hour ago.
    fn stage_hurricanes(&mut self, examples: &[Example]) {
        let mut list: Vec<Hurricane> = examples.iter().map(Example::read).collect();
        for storm in &mut list {
            let on = now_ms() - HOUR_MS / 2 - storm.issued_ms;
            storm.now.issued_ms += on;
            if let Some(forecast) = storm.forecast.as_mut().map(Arc::make_mut) {
                forecast.issued_ms += on;
                forecast.points.iter_mut().for_each(|p| p.ms += on);
            }
            Arc::make_mut(&mut storm.past).iter_mut().for_each(|p| p.ms += on);
        }
        self.layers.hurricanes = true;
        self.hurricanes = Hurricanes { list: Arc::new(sorted(list)), heard_ms: Some(now_ms()), staged: true, feed: self.hurricanes.feed.take(), ..Default::default() };
    }

    /// Two at once: Milton at its strongest, with watches and warnings on several coasts, and Leslie far out at sea.
    pub fn show_two_hurricanes(&mut self) {
        self.stage_hurricanes(&[MILTON, LESLIE]);
    }

    /// Nolo, about to cross 180 degrees.
    pub fn show_hurricane_at_the_date_line(&mut self) {
        self.stage_hurricanes(&[NOLO]);
    }

    /// Lee, no longer tropical but as strong as a hurricane, and a depression that never earned a name.
    pub fn show_odd_hurricanes(&mut self) {
        self.stage_hurricanes(&[LEE, NINETEEN]);
    }

    pub fn show_no_hurricanes(&mut self) {
        self.stage_hurricanes(&[]);
    }

    /// The last word is from so many hours ago, and nothing answers now.
    pub fn lose_hurricanes(&mut self, hours: i64) {
        let back = hours * HOUR_MS;
        for storm in Arc::make_mut(&mut self.hurricanes.list) {
            storm.now.issued_ms -= back;
            if let Some(forecast) = storm.forecast.as_mut().map(Arc::make_mut) {
                forecast.issued_ms -= back;
                forecast.points.iter_mut().for_each(|p| p.ms -= back);
            }
        }
        (self.hurricanes.failed, self.hurricanes.heard_ms) = (true, self.hurricanes.heard_ms.map(|ms| ms - back));
    }
}

/// The view of a storm and everywhere it may be going, clear of the bars above and below and the list in the corner.
fn around(storm: &Hurricane, size: [f32; 2]) -> Camera {
    const LEFT: f32 = 300.0;
    const RIGHT: f32 = 50.0;
    const TOP: f32 = 80.0;
    const BOTTOM: f32 = 185.0;
    /// Room for the coasts around a storm that's hardly moving.
    const LEAST_M: f64 = 350_000.0;
    let least = LEAST_M * storm.at.per_metre();
    let (mut lo, mut hi) = (Point { x: storm.at.x - least, y: storm.at.y - least }, Point { x: storm.at.x + least, y: storm.at.y + least });
    for p in storm.reach() {
        (lo, hi) = (Point { x: lo.x.min(p.x), y: lo.y.min(p.y) }, Point { x: hi.x.max(p.x), y: hi.y.max(p.y) });
    }
    let room = [(size[0] - LEFT - RIGHT).max(100.0) as f64, (size[1] - TOP - BOTTOM).max(100.0) as f64];
    let mut zoom = (room[0] / (hi.x - lo.x)).min(room[1] / (hi.y - lo.y)).log2();
    loop {
        // The middle of that room isn't the middle of the window.
        let off = |before: f32, after: f32| (before - after) as f64 / 2.0 / zoom.exp2();
        let mut camera = Camera { center: Point { x: (lo.x + hi.x) / 2.0 - off(LEFT, RIGHT), y: (lo.y + hi.y) / 2.0 - off(TOP, BOTTOM) }, zoom };
        camera.keep_in();
        // Near its edges the map can't be centred on it, so more of the map has to show.
        let ([left, top], [right, bottom]) = (camera.project(lo, size), camera.project(hi, size));
        let fits = left >= 0.0 && right <= size[0] && top >= 0.0 && bottom <= size[1] - BOTTOM + 25.0;
        if fits || camera.zoom > zoom {
            return camera;
        }
        zoom -= 0.1;
    }
}

fn sorted(mut storms: Vec<Hurricane>) -> Vec<Hurricane> {
    storms.sort_by(|a, b| b.wind.total_cmp(&a.wind).then_with(|| a.id.cmp(&b.id)));
    storms
}

// ---- the feed

enum Update {
    Storms(Vec<Hurricane>, usize),
    Offline,
}

pub fn start(app: &AppHandle<State>) {
    let (tx, asks) = mpsc::channel();
    let heard = app.clone();
    let publish = move |update| heard.update(move |s, _| s.hurricanes.hear(update));
    std::thread::Builder::new().name("hurricanes".into()).spawn(move || run(&asks, publish)).expect("spawn the hurricanes thread");
    app.update(move |s, _| {
        s.hurricanes.feed = Some(tx);
        s.tend_hurricanes();
    });
}

fn run(asks: &Receiver<Show>, publish: impl Fn(Update)) {
    let mut connection = Connection::patient();
    let (mut show, mut held) = (Show::Off, Held::default());
    let mut answered: Option<Instant> = None;
    loop {
        // Turning the layer off and on again doesn't ask any sooner.
        let left = answered.map_or(Duration::ZERO, |at| POLL.saturating_sub(at.elapsed()));
        let pause = match show {
            Show::On if left.is_zero() => match held.look(&|url, tag| connection.client.bytes_unless(url, tag)) {
                Ok(whole) => {
                    publish(Update::Storms(held.storms(), held.unread));
                    if whole {
                        answered = Some(Instant::now());
                        connection.worked();
                        POLL
                    } else {
                        connection.failed() * 4
                    }
                }
                Err(error) => {
                    eprintln!("hurricanes: {error}");
                    publish(Update::Offline);
                    // Advisories are hours apart.
                    connection.failed() * 4
                }
            },
            Show::On => left,
            _ => POLL,
        };
        match connection.wait(asks, pause) {
            Woke::Asked(asked) => {
                for ask in asked {
                    if ask == Show::Again {
                        connection.reconnect();
                        answered = None;
                    }
                    show.hear(ask);
                }
            }
            Woke::Slept => answered = None,
            Woke::Due => {}
            Woke::Quit => return,
        }
    }
}

/// A file and its tag, or nothing if it still has the tag it was asked for with.
type Answer = Result<Option<(Vec<u8>, Option<String>)>>;
type Get<'a> = &'a dyn Fn(&str, Option<&str>) -> Answer;

/// Where a past track is, and the stamp that changes with it.
type Source = (String, String);

/// The newest list, and what has been read of its storms' files, each with what it was read from.
#[derive(Default)]
struct Held {
    tag: Option<String>,
    listed: Vec<Listed>,
    unread: usize,
    forecasts: HashMap<String, (String, Arc<Forecast>)>,
    pasts: HashMap<String, (Source, Arc<Vec<Was>>)>,
}

impl Held {
    /// Asks for the list and any files on it that are new. Says whether every file came: one that didn't is worth
    /// trying again for sooner, and leaves the one before it on show.
    fn look(&mut self, get: Get<'_>) -> Result<bool> {
        if let Some((json, tag)) = get(LIST, self.tag.as_deref())? {
            (self.listed, self.unread) = advisory::list(&json)?;
            // Only now: a list that can't be read must be fetched again.
            self.tag = tag;
            let listed = |id: &String| self.listed.iter().any(|l| l.id == *id);
            self.forecasts.retain(|id, _| listed(id));
            self.pasts.retain(|id, _| listed(id));
        }
        let mut whole = true;
        let mut fetch = |url: &str| match get(url, None) {
            Ok(file) => file.map(|f| f.0),
            Err(error) => {
                eprintln!("hurricanes: {url}: {error}");
                // One that isn't there may be soon, but there's no hurry.
                whole &= !crate::net::is_passing(&*error);
                None
            }
        };
        for storm in &self.listed {
            let fresh = |held: &str| storm.forecast.as_deref().is_none_or(|url| url == held);
            if let Some(url) = storm.forecast.as_ref().filter(|_| !self.forecasts.get(&storm.id).is_some_and(|f| fresh(&f.0)))
                && let Some(zip) = fetch(url)
            {
                match advisory::forecast(&zip) {
                    Ok(forecast) => _ = self.forecasts.insert(storm.id.clone(), (url.clone(), Arc::new(forecast))),
                    Err(error) => eprintln!("hurricanes: {url}: {error}"),
                }
            }
            if let Some(from) = storm.past.as_ref().filter(|from| self.pasts.get(&storm.id).is_none_or(|p| p.0 != **from))
                && let Some(zip) = fetch(&from.0)
            {
                match advisory::past(&zip) {
                    Ok(past) => _ = self.pasts.insert(storm.id.clone(), (from.clone(), Arc::new(past))),
                    Err(error) => eprintln!("hurricanes: {}: {error}", from.0),
                }
            }
        }
        Ok(whole)
    }

    fn storms(&self) -> Vec<Hurricane> {
        let storm = |now: &Listed| Hurricane {
            forecast: now.forecast.as_ref().and_then(|_| self.forecasts.get(&now.id)).map(|f| f.1.clone()),
            past: self.pasts.get(&now.id).map(|p| p.1.clone()).unwrap_or_default(),
            now: now.clone(),
        };
        sorted(self.listed.iter().map(storm).collect())
    }
}

// ---- examples

/// A real advisory from the Center's archive, and what its list of storms said at the time.
struct Example {
    /// The ID, name, kind, latitude, longitude, wind in knots, pressure, and the way and speed it was moving.
    listed: (&'static str, &'static str, &'static str, f64, f64, u32, u32, u32, u32),
    issued: &'static str,
    forecast: &'static [u8],
    past: &'static [u8],
}

const MILTON: Example = Example {
    listed: ("al142024", "Milton", "HU", 21.8, -89.9, 145, 914, 90, 8),
    issued: "2024-10-08T03:00:00.000Z",
    forecast: include_bytes!("../assets/example-hurricanes/al142024-012.zip"),
    past: include_bytes!("../assets/example-hurricanes/al142024-past.zip"),
};
const LESLIE: Example = Example {
    listed: ("al132024", "Leslie", "HU", 18.4, -43.5, 65, 988, 310, 12),
    issued: "2024-10-08T03:00:00.000Z",
    forecast: include_bytes!("../assets/example-hurricanes/al132024-023.zip"),
    past: include_bytes!("../assets/example-hurricanes/al132024-past.zip"),
};
const NOLO: Example = Example {
    listed: ("ep152026", "Nolo", "HU", 24.2, -180.0, 100, 959, 280, 15),
    issued: "2026-10-04T21:00:00.000Z",
    forecast: include_bytes!("../assets/example-hurricanes/ep152026-057.zip"),
    past: include_bytes!("../assets/example-hurricanes/ep152026-past.zip"),
};
const LEE: Example = Example {
    listed: ("al132023", "Lee", "PTC", 43.5, -66.2, 65, 965, 350, 19),
    issued: "2023-09-16T15:00:00.000Z",
    forecast: include_bytes!("../assets/example-hurricanes/al132023-045.zip"),
    past: include_bytes!("../assets/example-hurricanes/al132023-past.zip"),
};
const NINETEEN: Example = Example {
    listed: ("ep192026", "Nineteen-E", "TD", 14.4, -131.6, 30, 1004, 90, 8),
    issued: "2026-09-29T15:00:00.000Z",
    forecast: include_bytes!("../assets/example-hurricanes/ep192026-001.zip"),
    past: include_bytes!("../assets/example-hurricanes/ep192026-past.zip"),
};

impl Example {
    /// The Center's list as it would have been, in its own form.
    fn json(&self) -> String {
        let (id, name, kind, lat, lon, wind, pressure, bearing, speed) = self.listed;
        let forecast = advisory::forecast(self.forecast).expect("the example is whole");
        format!(
            r#"{{"id": "{id}", "name": "{name}", "classification": "{kind}", "intensity": "{wind}", "pressure": "{pressure}", "latitudeNumeric": {lat}, "longitudeNumeric": {lon},
            "movementDir": {bearing}, "movementSpeed": {speed}, "lastUpdate": "{issued}", "publicAdvisory": {{"advNum": "{advisory:0>3}", "issuance": "{issued}"}},
            "forecastTrack": {{"zipFile": "https://www.nhc.noaa.gov/gis/forecast/archive/{id}_5day_{advisory:0>3}.zip"}},
            "bestTrackGIS": {{"issuance": "{issued}", "zipFile": "https://www.nhc.noaa.gov/gis/best_track/{id}_best_track.zip"}}}}"#,
            issued = self.issued,
            advisory = forecast.advisory,
        )
    }

    fn read(&self) -> Hurricane {
        let (mut listed, _) = advisory::list(format!(r#"{{"activeStorms": [{}]}}"#, self.json()).as_bytes()).expect("the example is whole");
        let forecast = advisory::forecast(self.forecast).expect("the example is whole");
        Hurricane { now: listed.remove(0), forecast: Some(Arc::new(forecast)), past: Arc::new(advisory::past(self.past).expect("the example is whole")) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::{Layer, Layers};

    fn ms(time: &str) -> i64 {
        time.parse::<jiff::Timestamp>().unwrap().as_millisecond()
    }

    fn list_of(examples: &[Example]) -> Vec<u8> {
        format!(r#"{{"activeStorms": [{}]}}"#, examples.iter().map(Example::json).collect::<Vec<_>>().join(",")).into_bytes()
    }

    #[test]
    fn categories_begin_at_the_centers_winds() {
        for (knots, letter) in [(0, "D"), (30, "D"), (35, "S"), (60, "S"), (65, "1"), (80, "1"), (85, "2"), (95, "2"), (100, "3"), (110, "3"), (115, "4"), (135, "4"), (140, "5"), (185, "5")] {
            assert_eq!(Strength::of(knots as f64 * crate::stations::KNOT).letter(), letter, "{knots} knots");
        }
    }

    #[test]
    fn a_post_tropical_storm_has_no_category_whatever_its_winds() {
        let (lee, milton) = (LEE.read(), MILTON.read());
        assert_eq!((lee.title().as_str(), lee.category(), lee.strength()), ("Post-Tropical Cyclone Lee", None, Strength::Hurricane(1)));
        assert_eq!((milton.title().as_str(), milton.category()), ("Hurricane Milton", Some(5)));
        assert_eq!(NINETEEN.read().title(), "Tropical Depression Nineteen-E");
    }

    #[test]
    fn a_trail_ends_where_the_storm_is_now() {
        let milton = MILTON.read();
        let last = milton.trail().last().unwrap();
        assert_eq!(last.ms, ms("2024-10-08T00:00:00Z"), "the archive's track goes on after this advisory");
        assert!(milton.trail().count() > 10);
    }

    #[test]
    fn advisories_come_every_six_hours_or_three_with_a_coast_at_risk() {
        let (milton, leslie) = (MILTON.read(), LESLIE.read());
        assert_eq!(milton.next_ms(), ms("2024-10-08T06:00:00Z"));
        assert_eq!(leslie.next_ms(), ms("2024-10-08T09:00:00Z"));
        let mut early = leslie.clone();
        early.now.issued_ms -= 10 * 60_000;
        assert_eq!(early.next_ms(), leslie.next_ms(), "one that's out a few minutes early");
        assert!(!leslie.is_late(ms("2024-10-08T09:30:00Z")));
        assert!(leslie.is_late(ms("2024-10-08T11:00:00Z")));
    }

    #[test]
    fn silence_is_never_read_as_no_storms() {
        let now = now_ms();
        let news = |heard_ms, failed, online| Hurricanes { heard_ms, failed, ..Default::default() }.news(online, now);
        assert_eq!(news(None, false, true), News::Loading);
        assert_eq!(news(None, true, true), News::Unavailable);
        assert_eq!(news(None, false, false), News::Unavailable);
        assert_eq!(news(Some(now), false, true), News::Quiet { since: None });
        assert_eq!(news(Some(now), true, true), News::Quiet { since: Some(now) });
        assert_eq!(news(Some(now), false, false), News::Quiet { since: Some(now) });
        assert_eq!(news(Some(now - 2 * OVERDUE_MS), false, true), News::Quiet { since: Some(now - 2 * OVERDUE_MS) });
        let unread = Hurricanes { heard_ms: Some(now), unread: 1, ..Default::default() };
        assert_eq!(unread.news(true, now), News::Active { since: None }, "one that can't be read is still a storm");
    }

    /// Answers for the Center: its list, and each file unless it's left out.
    fn center<'a>(list: &'a [u8], without: &'a str) -> impl Fn(&str, Option<&str>) -> Answer + 'a {
        move |url, _| {
            let file = [(LIST, list), ("al142024_5day_012", MILTON.forecast), ("al142024_best_track", MILTON.past), ("al132024_5day_023", LESLIE.forecast), ("al132024_best_track", LESLIE.past)];
            match file.iter().find(|f| url.contains(f.0)) {
                Some((name, _)) if !without.is_empty() && name.contains(without) => Err("the network went away".into()),
                Some((_, bytes)) => Ok(Some((bytes.to_vec(), Some("tag".into())))),
                None => Err(format!("asked for {url}").into()),
            }
        }
    }

    #[test]
    fn two_storms_come_with_their_files_and_the_strongest_first() {
        let list = list_of(&[LESLIE, MILTON]);
        let mut held = Held::default();
        held.look(&center(&list, "")).unwrap();
        let storms = held.storms();
        assert_eq!(storms.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Milton", "Leslie"]);
        assert!(storms.iter().all(|s| s.forecast.is_some() && s.trail().count() > 0));

        // Nothing has changed, so only the list is asked for again.
        let asked = std::cell::RefCell::new(Vec::new());
        held.look(&|url: &str, tag: Option<&str>| {
            asked.borrow_mut().push((url.to_owned(), tag.map(str::to_owned)));
            Ok(None)
        })
        .unwrap();
        assert_eq!(*asked.borrow(), [(LIST.to_owned(), Some("tag".to_owned()))]);
        assert_eq!(held.storms(), storms);
    }

    #[test]
    fn a_storm_whose_files_dont_come_is_still_shown() {
        let list = list_of(&[MILTON, LESLIE]);
        let mut held = Held::default();
        held.look(&center(&list, "al142024_5day")).unwrap();
        let storms = held.storms();
        assert_eq!(storms.len(), 2);
        assert!(storms[0].forecast.is_none() && storms[1].forecast.is_some());
        assert_eq!(storms[0].title(), "Hurricane Milton");
        // And once they do, they're there.
        held.look(&center(&list, "")).unwrap();
        assert!(held.storms()[0].forecast.is_some());
    }

    #[test]
    fn a_list_that_cant_be_read_leaves_the_storms_as_they_were() {
        let list = list_of(&[MILTON]);
        let mut held = Held::default();
        held.look(&center(&list, "")).unwrap();
        assert!(held.look(&|_, _| Ok(Some((b"<html>Down for maintenance</html>".to_vec(), Some("new".into()))))).is_err());
        assert_eq!((held.storms().len(), held.tag.as_deref()), (1, Some("tag")), "the bad one's tag would stop it being fetched again");
        assert!(held.look(&|_, _| Err("no network".into())).is_err());
        assert_eq!(held.storms().len(), 1);
    }

    #[test]
    fn the_layer_is_off_until_its_asked_for() {
        assert!(!Layers::default().hurricanes);
        let mut s = State::new();
        s.show_two_hurricanes();
        s.go_to_hurricane("al142024");
        assert!(s.selected_hurricane().is_some());
        s.layers.hurricanes = false;
        assert!(s.shown_hurricanes().is_empty() && s.selected_hurricane().is_none() && s.hurricane_news().is_none());
        assert_eq!(Layer::Hurricanes.key(), Some("j"));
    }

    #[test]
    fn only_one_card_is_open_at_a_time() {
        let mut s = State::new();
        s.show_two_hurricanes();
        (s.cells.selected, s.fires.selected) = (Some("A1".into()), Some("fire".into()));
        s.select_hurricane("al142024".into());
        assert_eq!((&s.cells.selected, &s.fires.selected, s.hurricanes.selected.as_deref()), (&None, &None, Some("al142024")));
    }

    #[test]
    fn going_to_a_storm_brings_it_and_its_track_into_view() {
        for size in [[1280.0, 820.0], [920.0, 560.0]] {
            for example in [MILTON, LESLIE, LEE, NINETEEN] {
                let storm = example.read();
                let camera = around(&storm, size);
                for at in std::iter::once(storm.at).chain(storm.ahead().iter().map(|p| p.at)) {
                    let [x, y] = camera.project(at, size);
                    assert!((0.0..=size[0]).contains(&x) && (50.0..=size[1] - 160.0).contains(&y), "{} is at {x:.0},{y:.0} of {size:?}", storm.name);
                }
            }
            // The map ends at 180 degrees, but where the storm is now still shows.
            let nolo = NOLO.read();
            let [x, y] = around(&nolo, size).project(nolo.at, size);
            assert!((0.0..=size[0]).contains(&x) && (0.0..=size[1]).contains(&y), "Nolo is at {x:.0},{y:.0} of {size:?}");
        }
    }
}
