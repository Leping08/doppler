//! What Doppler's widgets on a phone's home screen show: today, the next days, the next 24 hours as a chart, and a radar picture,
//! each for one saved place.
//!
//! They're drawn here and only put on the screen by Android, whose half is in `android/src`. So every phone has the same, and they
//! can be looked at on a computer: `--scene widgets --window widgets`.
//!
//! None of them speaks of warnings. They're looked at while the app is closed and nothing is watching, so whatever they said of
//! warnings, or left out, could be hours behind.

// Only a phone asks for them outside of tests and scenes.
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

mod chart;
mod days;
pub mod example;
mod layout;
pub mod picture;
pub mod radar;
mod today;

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

use crate::geo::Point;
use crate::menus::Open;
use crate::net::Client;
use crate::places::{self, Place};
use crate::recovery::now_ms;
use crate::theme::Theme;
use crate::units::Units;
use crate::week::feed::{Shelf, Want};
use crate::week::read::{Day, Forecast, Nowhere, Period, Spot};
use crate::week::{OLD_HOURS, Of, On};
use crate::{State, files, prefs, ui, zones};
use layout::{Look, MOST_WORDS, say};
use picture::Picture;

const MINUTE_MS: i64 = 60_000;
const HOUR_MS: i64 = 60 * MINUTE_MS;
/// Android lets a forecast be looked for about once an hour. After this long without one getting through, it's shown as old.
const LATE_MS: i64 = 3 * HOUR_MS;
/// And after this long it isn't shown.
const GONE_MS: i64 = OLD_HOURS * HOUR_MS;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Today,
    Days,
    Chart,
    Radar,
}

// ---- what Android asks

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
enum Ask {
    /// The saved places, to pick one from.
    Places,
    /// Fetch what these widgets show.
    Renew { widgets: Vec<Widget> },
    Draw {
        widget: Widget,
        size: [f32; 2],
        words: f32,
        dark: bool,
        density: f32,
        /// The home screen has no picture of it from before.
        #[serde(default)]
        is_blank: bool,
    },
}

#[derive(Clone, Deserialize)]
struct Widget {
    kind: Kind,
    place: Place,
}

/// A widget's picture, and what's read out to someone who can't see it.
pub struct Drawn {
    /// Without a mark in it, the one on the screen is still the best there is, and a new one is worth fetching.
    pub picture: Picture,
    pub spoken: String,
    /// When it should be drawn again even if nothing new has come.
    pub again_ms: Option<i64>,
}

impl Drawn {
    /// As `Picture.kt` reads it.
    fn bytes(&self) -> Vec<u8> {
        let mut out = self.again_ms.unwrap_or(0).to_be_bytes().to_vec();
        picture::text(&mut out, &self.spoken);
        self.picture.bytes(&mut out);
        out
    }
}

/// Answers `Widgets.kt`, which waits for it on a thread of its own.
pub fn answer(ask: &[u8]) -> Vec<u8> {
    match serde_json::from_slice(ask) {
        Ok(Ask::Places) => serde_json::to_vec(&saved_places()).expect("places are plain data"),
        Ok(Ask::Renew { widgets }) => vec![renew(&widgets).into()],
        Ok(Ask::Draw { widget, size, words, dark, density, is_blank }) => {
            let theme = if dark { Theme::Dark } else { Theme::Light };
            let look = Look { size: size.map(|side| side.clamp(40.0, 2000.0)), words: words.clamp(0.8, MOST_WORDS), theme, density };
            draw(&widget, &look, is_blank).bytes()
        }
        Err(error) => {
            eprintln!("widget: {error}");
            Vec::new()
        }
    }
}

fn saved_places() -> Vec<Place> {
    places::file().map(|file| places::load(&file).0).unwrap_or_default()
}

fn renew(widgets: &[Widget]) -> bool {
    let of = |is_radar: bool| widgets.iter().filter(|w| (w.kind == Kind::Radar) == is_radar).map(|w| w.place.clone()).collect::<Vec<_>>();
    let (radars, forecasts) = (of(true), of(false));
    // One going wrong doesn't keep the other from being fetched.
    let radars_went_well = radars.is_empty() || radar::renew(&radars);
    let forecasts_went_well = forecasts.is_empty() || kept_file().is_some_and(|file| renew_forecasts(&forecasts, &file, &Client::unnamed()));
    radars_went_well && forecasts_went_well
}

fn draw(widget: &Widget, look: &Look, is_blank: bool) -> Drawn {
    // It may have been given another name since.
    let place = saved_places().into_iter().find(|p| is_at(p, widget.place.at())).unwrap_or_else(|| widget.place.clone());
    if widget.kind == Kind::Radar {
        return radar::draw(look, &place, is_blank, now_ms());
    }
    let (kept, want) = (kept_file().map(|file| kept(&file)).unwrap_or_default(), want(&place));
    let units = prefs::Kept::load().saved.units;
    draw_forecast(widget.kind, look, &place, kept.iter().find(|one| one.shelf.want == want), units, now_ms())
}

/// A widget with only words on it: whose it is, and what there is to say.
fn only_words(look: &Look, place: &Place, words: &str) -> Drawn {
    let mut picture = look.blank();
    say(&mut picture, look, &place.name, words);
    Drawn { picture, spoken: format!("{}. {}", place.name, words.replace("\n\n", " ")), again_ms: None }
}

fn is_at(place: &Place, at: Point) -> bool {
    (place.lat - at.lat()).abs() < 1e-6 && (place.lon - at.lon()).abs() < 1e-6
}

// ---- forecasts

/// A place's forecast, kept between looks: Android stops the widgets whenever it likes.
#[derive(Serialize, Deserialize)]
pub struct Kept {
    pub shelf: Shelf,
    /// When all of it was last as new as the Weather Service has.
    pub checked_ms: Option<i64>,
}

impl Kept {
    /// Fetches what's missing or too old, and says whether that went well.
    fn renew(&mut self, client: &Client) -> bool {
        if let Err(error) = self.shelf.renew(client) {
            eprintln!("widget: {error}");
            return false;
        }
        self.checked_ms = Some(now_ms());
        true
    }
}

static RENEWING: Mutex<()> = Mutex::new(());

fn kept_file() -> Option<PathBuf> {
    Some(files::cache()?.join("widget-forecasts.json"))
}

/// One that can't be read is only fetched again.
fn kept(file: &Path) -> Vec<Kept> {
    std::fs::read(file).ok().and_then(|json| serde_json::from_slice(&json).ok()).unwrap_or_default()
}

/// Temperatures are in the user's units only once they're drawn, so one forecast does for both.
fn want(place: &Place) -> Want {
    Want { at: zones::coordinates(place.at()), celsius: false }
}

/// Fetches whatever of these places' forecasts is missing or too old, and forgets other places'. It says whether all went well.
fn renew_forecasts(places: &[Place], file: &Path, client: &Client) -> bool {
    let _turn = RENEWING.lock().unwrap_or_else(PoisonError::into_inner);
    let (mut had, mut now, mut went_well) = (kept(file), Vec::<Kept>::new(), true);
    for place in places {
        let want = want(place);
        if now.iter().any(|one| one.shelf.want == want) {
            continue;
        }
        let mut one = match had.iter().position(|one| one.shelf.want == want) {
            Some(at) => had.swap_remove(at),
            None => Kept { shelf: Shelf::new(want), checked_ms: None },
        };
        went_well &= one.renew(client);
        now.push(one);
    }
    let json = serde_json::to_string(&now).expect("forecasts are plain data");
    files::replace(file, &json, false).inspect_err(|error| eprintln!("widget: {error}")).is_ok() && went_well
}

/// All that a forecast's widget has to go by.
struct Told<'a> {
    name: &'a str,
    forecast: &'a Forecast,
    days: Vec<Day<'a>>,
    /// Those that aren't over.
    hours: &'a [Period],
    units: Units,
    is_old: bool,
    /// When the Weather Service made it, and when it was last looked for with success.
    made: String,
    when: String,
    /// When it's older, a day or a night is over, or an hour is.
    again_ms: Option<i64>,
}

impl Told<'_> {
    /// A temperature in the user's units, or a dash where there's none.
    fn degrees(&self, celsius: Option<f64>) -> String {
        celsius.map_or_else(|| "\u{2013}".into(), |celsius| degrees(self.units, celsius))
    }
}

fn draw_forecast(kind: Kind, look: &Look, place: &Place, kept: Option<&Kept>, units: Units, now_ms: i64) -> Drawn {
    let told = match told(kind, place, kept, units, now_ms) {
        Ok(told) => told,
        Err(words) => return only_words(look, place, words),
    };
    let mut picture = look.blank();
    match kind {
        Kind::Days => days::draw(&mut picture, look, &told),
        Kind::Chart => chart::draw(&mut picture, look, &told),
        Kind::Today | Kind::Radar => today::draw(&mut picture, look, &told),
    }
    Drawn { picture, spoken: spoken(kind, &told), again_ms: told.again_ms }
}

/// What there is to draw, or what to say when there's nothing.
fn told<'a>(kind: Kind, place: &'a Place, kept: Option<&'a Kept>, units: Units, now_ms: i64) -> Result<Told<'a>, &'static str> {
    const WAITING: &str = "Waiting for the forecast.\n\nTap to open Doppler.";
    let now = Timestamp::from_millisecond(now_ms).unwrap_or_default();
    let shelf = &kept.ok_or(WAITING)?.shelf;
    if let Some(Spot::None(why)) = shelf.spot.as_ref().map(|spot| &spot.is) {
        return Err(why_none(*why));
    }
    let checked_ms = kept.and_then(|one| one.checked_ms).ok_or(WAITING)?;
    let forecast = &*shelf.halves.as_ref().ok_or(WAITING)?.is;

    // A service that goes on giving an old forecast leaves it just as old.
    let made_ms = forecast.made.as_millisecond();
    let gone_ms = checked_ms.min(made_ms) + GONE_MS;
    let days = forecast.days(now);
    // A clock that has been set back would keep it for too long.
    if now_ms >= gone_ms || now_ms < checked_ms - HOUR_MS || days.is_empty() {
        return Err("The last forecast is too old to show.\n\nTap to open Doppler and get a new one.");
    }
    let hours = shelf.hours.as_ref().map_or(&[][..], |hours| &hours.is);
    let hours = &hours[hours.partition_point(|hour| hour.ends <= now)..];
    if kind == Kind::Chart && hours.len() < 6 {
        return Err("There are no temperatures by the hour for this place now.\n\nTap to see its forecast in Doppler.");
    }
    let next = if kind == Kind::Chart { hours[0].ends } else { days[0].main().ends };
    let again_ms = [checked_ms + LATE_MS, gone_ms, next.as_millisecond()].into_iter().filter(|ms| *ms > now_ms).min();
    let is_old = now_ms - checked_ms >= LATE_MS;
    Ok(Told { name: &place.name, forecast, days, hours, units, is_old, made: clock(made_ms), when: clock(checked_ms), again_ms })
}

fn why_none(why: Nowhere) -> &'static str {
    match why {
        Nowhere::Abroad => "The National Weather Service has forecasts only for the United States and its territories.",
        Nowhere::AtSea => "There\u{2019}s no forecast like this out at sea.",
        Nowhere::Missing => "The National Weather Service has no forecast for this place.",
    }
}

/// What a screen reader says of it.
fn spoken(kind: Kind, told: &Told) -> String {
    let figure = |name: &str, celsius: Option<f64>| celsius.map(|c| format!("{name} {}", degrees(told.units, c)));
    let day = |day: &Day| {
        let figures = [figure("high", day.high()), figure("low", day.low()), day.chance().map(|_| format!("chance of rain or snow {}", share(day.chance())))];
        format!("{}: {}.", day.date.strftime("%A"), figures.into_iter().flatten().collect::<Vec<_>>().join(", "))
    };
    let body = match kind {
        Kind::Chart => {
            let told_hour = |hour: &Period| {
                let time = told.forecast.there(hour.starts).strftime("%-I %p").to_string();
                let degrees = hour.temperature.map_or_else(String::new, |c| format!("{}, ", degrees(told.units, c)));
                format!("{time}: {degrees}{} chance of rain or snow.", share(hour.chance))
            };
            told.hours.iter().take(24).step_by(3).map(told_hour).collect::<Vec<_>>().join(" ")
        }
        Kind::Days => told.days.iter().map(day).collect::<Vec<_>>().join(" "),
        _ => day(&told.days[0]),
    };
    let when = if told.is_old { format!("Not updated since {}.", told.when) } else { format!("From {}.", told.made) };
    format!("{}. {when} {body}", told.name)
}

/// When a forecast was made and by whom, or that it's old, on one line.
fn foot(p: &mut Picture, look: &Look, told: &Told, area: picture::Area) {
    let (t, size, room) = (look.theme, look.sized(12.0), area[2] - area[0]);
    if told.is_old {
        return layout::line(p, format!("Not updated since {}", told.when), area, picture::Align::Left, size, 600, t.amber());
    }
    let words = layout::that_fits(
        [format!("National Weather Service, made {}", told.made), format!("Weather Service, {}", told.made), format!("From {}", told.made)],
        room,
        size,
    );
    layout::line(p, words, area, picture::Align::Left, size, 400, t.soft());
}

fn degrees(units: Units, celsius: f64) -> String {
    units.temperature(celsius)
}

/// A chance of rain, to the nearest ten as the service itself says it.
fn share(chance: Option<u8>) -> String {
    ui::week::chance(chance).unwrap_or_else(|| "\u{2013}".into())
}

/// A time on the phone's clock, always with its day: a widget may be looked at long after it was drawn.
fn clock(ms: i64) -> String {
    let time = Timestamp::from_millisecond(ms).unwrap_or_default().to_zoned(TimeZone::system());
    time.strftime("%a %-I:%M %p").to_string()
}

// ---- a tap

/// Where a tapped widget leads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Headed {
    at: Point,
    /// To its forecast, or only to the radar there.
    to_week: bool,
}

/// Reads the link `Widgets.kt` makes, such as `doppler:week?40.7608,-111.891`. Other apps can send one too, so nothing in it is
/// taken on trust.
fn headed(link: &str) -> Option<Headed> {
    let (what, at) = link.strip_prefix("doppler:")?.split_once('?')?;
    let to_week = match what {
        "week" => true,
        "radar" => false,
        _ => return None,
    };
    let (lat, lon) = at.split_once(',')?;
    let (lat, lon) = (lat.parse::<f64>().ok()?, lon.parse::<f64>().ok()?);
    ((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon)).then(|| Headed { at: Point::from_lat_lon(lat, lon), to_week })
}

impl State {
    pub fn hear_link(&mut self, link: &str) {
        self.headed = headed(link);
        self.go_where_headed();
    }

    /// Goes where a tapped widget leads, once the map is laid out.
    pub fn go_where_headed(&mut self) {
        if self.size[0] == 0.0 {
            return;
        }
        let Some(Headed { at, to_week }) = self.headed.take() else { return };
        self.end_tools();
        self.close_cards();
        // The places' panel may be saying that they can't be read.
        self.open.take_if(|open| *open != Open::Places);
        let place = self.places.iter().find(|place| is_at(place, at)).cloned();
        self.show_radar();
        self.show_newest();
        self.visit_at(at);
        if to_week {
            self.open_week(On::new(place.map_or(Of::Spot, |place| Of::Place(place.name)), Some(at)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use layout::PAD;
    use picture::{Align, Area, Mark, Words, height, width};

    const KINDS: [Kind; 3] = [Kind::Today, Kind::Days, Kind::Chart];

    fn look(size: [f32; 2], words: f32) -> Look {
        Look { size, words, theme: Theme::Dark, density: 1.0 }
    }

    fn all_words(drawn: &Drawn) -> Vec<&Words> {
        drawn.picture.marks.iter().filter_map(|mark| if let Mark::Words(words) = mark { Some(words) } else { None }).collect()
    }

    pub(super) fn text(drawn: &Drawn) -> String {
        all_words(drawn).iter().map(|words| words.text.as_str()).collect::<Vec<_>>().join(" | ")
    }

    /// Where a line's letters are, as near as can be told without the phone's own.
    fn letters(words: &Words) -> Area {
        let [left, top] = words.at;
        let wide = width(&words.text, words.size).min(words.wide);
        let left = match words.align {
            Align::Left => left,
            Align::Middle => left + (words.wide - wide) / 2.0,
            Align::Right => left + words.wide - wide,
        };
        // Letters don't fill the height of their line.
        let spare = words.size * 0.15;
        [left, top + spare, left + wide, top + height(words.size) * words.lines as f32 - spare]
    }

    #[test]
    fn at_any_size_and_with_any_size_of_words_they_stay_inside_and_off_each_other() {
        let sizes = [
            [130.0, 76.0],
            [130.0, 100.0],
            [168.0, 104.0],
            [168.0, 228.0],
            [230.0, 228.0],
            [280.0, 160.0],
            [348.0, 160.0],
            [348.0, 228.0],
            [348.0, 350.0],
            [560.0, 170.0],
            [700.0, 500.0],
        ];
        for kind in KINDS {
            // As small as Android lets each be made.
            for size in sizes.into_iter().filter(|size| kind == Kind::Today || size[0] >= 230.0 && size[1] >= 160.0) {
                for words in [0.8, 1.0, 1.15, 1.3, MOST_WORDS] {
                    for after in [0, 4 * HOUR_MS] {
                        let drawn = example::salt_lake(kind, &look(size, words), after);
                        let what = format!("{kind:?} {size:?} {words} {after}: {}", text(&drawn));
                        let all: Vec<Area> = all_words(&drawn).into_iter().map(letters).collect();
                        for (i, a) in all.iter().enumerate() {
                            assert!(a[0] >= 2.0 && a[1] >= 2.0 && a[2] <= size[0] - 2.0 && a[3] <= size[1] - 2.0, "{a:?} is outside of {what}");
                            for b in &all[i + 1..] {
                                let deep = |low: usize, high: usize| a[high].min(b[high]) - a[low].max(b[low]);
                                assert!(deep(0, 2) <= 1.0 || deep(1, 3) <= 0.5, "{a:?} and {b:?} overlap in {what}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn none_of_them_speaks_of_warnings_whatever_state_it_is_in() {
        let look = look([348.0, 228.0], 1.0);
        let hours = [0, 4, 30].map(|hours| hours * HOUR_MS);
        let mut all: Vec<Drawn> = KINDS.iter().flat_map(|kind| hours.map(|after| example::salt_lake(*kind, &look, after))).collect();
        all.extend([0, 19, 60].map(|minutes| example::seattle(&look, minutes * 60_000)));
        all.extend(KINDS.map(|kind| draw_forecast(kind, &look, &example::city(), None, Units::default(), 0)));
        for drawn in &all {
            let said = format!("{} {}", text(drawn), drawn.spoken).to_lowercase();
            assert!(["warn", "alert", "watch", "safe", "clear"].iter().all(|word| !said.contains(word)), "{said}");
        }
    }

    #[test]
    fn a_forecast_says_when_it_is_from_then_that_it_is_old_and_then_goes() {
        for kind in KINDS {
            let at = |after| example::salt_lake(kind, &look([348.0, 228.0], 1.0), after);
            let (new, late, gone) = (at(0), at(3 * HOUR_MS), at(24 * HOUR_MS));
            let made = clock(crate::week::example::forecast().made.as_millisecond() + if kind == Kind::Chart { 5 * 24 * HOUR_MS } else { 0 });
            assert!(text(&new).contains(&made) && new.spoken.contains(&format!("From {made}")) && !text(&new).contains("Not updated"), "{}", text(&new));
            assert!(text(&late).contains("Not updated") && late.spoken.contains("Not updated since"), "{}", text(&late));
            assert!(text(&gone).contains("too old to show") && !text(&gone).contains('\u{b0}') && gone.again_ms.is_none(), "{}", text(&gone));
        }
    }

    #[test]
    fn it_is_drawn_again_when_it_turns_old_even_if_nothing_new_comes() {
        let now = crate::week::example::now().as_millisecond();
        let kept = example::forecast(0);
        let checked = kept.checked_ms.unwrap();
        let made = kept.shelf.halves.as_ref().unwrap().is.made.as_millisecond();
        let again = |now| draw_forecast(Kind::Days, &look([348.0, 228.0], 1.0), &example::city(), Some(&kept), Units::default(), now).again_ms;
        // Ten past three. The day is over at six.
        assert_eq!(again(now), Some(checked + LATE_MS).min(Some(crate::week::example::forecast().halves[0].ends.as_millisecond())));
        assert_eq!(again(now + 16 * HOUR_MS), Some((checked.min(made) + GONE_MS).min(kept.shelf.halves.as_ref().unwrap().is.halves[2].ends.as_millisecond())));
        assert!(again(checked + LATE_MS).is_some_and(|at| at > checked + LATE_MS));
    }

    #[test]
    fn a_forecast_the_service_no_longer_renews_goes_though_every_check_gets_through() {
        let mut kept = example::forecast(0);
        let made = kept.shelf.halves.as_ref().unwrap().is.made.as_millisecond();
        kept.checked_ms = Some(made + GONE_MS - 1);
        let at = |now| text(&draw_forecast(Kind::Today, &look([168.0, 228.0], 1.0), &example::city(), Some(&kept), Units::default(), now));
        assert!(at(made + GONE_MS - 1).contains('\u{b0}'));
        assert!(at(made + GONE_MS).contains("too old to show"));
        assert!(at(made).contains("too old to show"), "with the clock set back there's no telling how old it is");
    }

    #[test]
    fn forecasts_are_the_same_after_being_saved() {
        let file = std::env::temp_dir().join(format!("doppler-widgets-{}.json", std::process::id()));
        std::fs::write(&file, serde_json::to_string(&[example::forecast(0)]).unwrap()).unwrap();
        let read = kept(&file);
        let look = look([348.0, 350.0], 1.0);
        let now = crate::week::example::now().as_millisecond();
        for kind in KINDS {
            let drawn = |kept: &Kept| draw_forecast(kind, &look, &example::city(), Some(kept), Units::default(), now);
            let (before, after) = (drawn(&example::forecast(0)), drawn(&read[0]));
            assert!(before.picture == after.picture && before.spoken == after.spoken, "{kind:?}");
        }
        std::fs::write(&file, "{").unwrap();
        assert!(kept(&file).is_empty(), "a damaged one is only fetched again");
        std::fs::remove_file(&file).ok();
    }

    #[test]
    fn the_chart_has_both_lines_on_one_clock_with_their_figures() {
        let drawn = example::salt_lake(Kind::Chart, &look([348.0, 228.0], 1.0), 0);
        let said = text(&drawn);
        for words in ["Temperature", "Chance of rain or snow", "46\u{b0}", "40\u{b0}", "60%", "80%", "6 PM", "12 PM", "Sat"] {
            assert!(said.contains(words), "{words} in {said}");
        }
        assert!(drawn.spoken.contains("6 PM: 46\u{b0}, 30% chance of rain or snow."), "{}", drawn.spoken);
        let t = Theme::Dark;
        let line = |color| {
            drawn
                .picture
                .marks
                .iter()
                .rev()
                .find_map(|mark| if let Mark::Line { runs, color: c, .. } = mark { (*c == color).then(|| runs[0].clone()) } else { None })
                .unwrap()
        };
        let (warmth, rain) = (line(t.warmth()), line(t.accent()));
        let ends = |run: &[[f32; 2]]| [run[0][0], run[run.len() - 1][0]];
        assert_eq!(ends(&warmth), ends(&rain));
        let lowest = warmth.iter().map(|[_, y]| *y).fold(0.0, f32::max);
        assert!(rain.iter().all(|[_, y]| *y > lowest), "they never cross");
        assert!(warmth.iter().chain(&rain).all(|[x, _]| (PAD..=348.0 - PAD).contains(x)));
    }

    #[test]
    fn a_place_without_hours_says_so_in_the_chart_and_keeps_its_days() {
        let mut kept = example::forecast(0);
        kept.shelf.hours = None;
        let now = crate::week::example::now().as_millisecond();
        let at = |kind| text(&draw_forecast(kind, &look([348.0, 228.0], 1.0), &example::city(), Some(&kept), Units::default(), now));
        assert!(at(Kind::Chart).contains("no temperatures by the hour") && at(Kind::Days).contains("44\u{b0}"));
    }

    #[test]
    fn one_that_never_came_waits_and_shows_no_figures() {
        let drawn = draw_forecast(Kind::Today, &look([168.0, 228.0], 1.0), &example::city(), None, Units::default(), 0);
        assert!(text(&drawn).contains("Waiting for the forecast") && !text(&drawn).contains(['%', '\u{b0}']));
    }

    #[test]
    fn a_question_that_makes_no_sense_gets_no_answer() {
        for ask in ["", "{}", r#"{"do":"erase"}"#, r#"{"do":"draw","widget":{"kind":"clock"}}"#] {
            assert!(answer(ask.as_bytes()).is_empty(), "{ask}");
        }
        assert_eq!(answer(br#"{"do":"places"}"#), b"[]");
        assert_eq!(answer(br#"{"do":"renew","widgets":[]}"#), [1]);
    }

    #[test]
    fn a_question_from_the_phone_is_answered_with_a_picture() {
        let ask = r#"{"do":"draw","widget":{"kind":"today","place":{"name":"Home","lat":35.18,"lon":-97.44}},"size":[168,228],"words":1.0,"dark":true,"density":2.75,"files":"/a","cache":"/b"}"#;
        let bytes = answer(ask.as_bytes());
        assert_eq!(bytes[..8], [0; 8], "it needn't be drawn again");
        let spoken = "Home. Waiting for the forecast. Tap to open Doppler.";
        assert_eq!(bytes[8..12], (spoken.len() as i32).to_be_bytes());
        assert_eq!(&bytes[12..12 + spoken.len()], spoken.as_bytes());
        assert_eq!(bytes[12 + spoken.len()], 3, "the ground comes first");
    }

    #[test]
    fn a_tap_leads_to_its_place_and_nonsense_from_another_app_nowhere() {
        let at = Point::from_lat_lon(40.7608, -111.891);
        assert_eq!(headed("doppler:week?40.7608,-111.891"), Some(Headed { at, to_week: true }));
        assert_eq!(headed("doppler:radar?40.7608,-111.891"), Some(Headed { at, to_week: false }));
        for link in [
            "",
            "doppler:",
            "doppler:week",
            "doppler:week?",
            "doppler:week?1",
            "doppler:erase?1,2",
            "https://week?1,2",
            "doppler:week?NaN,2",
            "doppler:week?inf,2",
            "doppler:week?95,2",
            "doppler:week?1,2,3",
        ] {
            assert_eq!(headed(link), None, "{link}");
        }
    }

    #[test]
    fn a_tap_opens_that_place_s_week_once_the_map_is_laid_out() {
        let mut s = State::new();
        s.places = vec![example::city()];
        s.size = [0.0, 0.0];
        let link = "doppler:week?40.7608,-111.8910";
        s.hear_link(link);
        assert!(s.open.is_none() && s.headed.is_some(), "the map has no size yet");
        s.size = [411.0, 918.0];
        s.go_where_headed();
        assert!(s.open == Some(Open::Week) && s.headed.is_none());
        assert_eq!(s.week.on.as_ref().map(|on| on.of.clone()), Some(Of::Place("Salt Lake City".into())));
        s.close_week();
        s.hear_link(&link.replace("week", "radar"));
        assert!(s.open.is_none());
    }
}
