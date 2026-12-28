//! The next seven days somewhere, a row for each, which opens where it is: a panel on a computer and a sheet on a phone.

pub mod hours;
pub mod pictures;
pub mod scenes;

use jiff::Timestamp;

use super::*;
use crate::week::read::{Day, Kind, Nowhere, Period};
use crate::week::{Of, On, Trouble};

use pictures::picture;

/// Words are read from further off on a phone, and as large as its owner has them.
fn face(size: f32, weight: f32) -> TextStyle {
    if phone::is_on() { phone::font(size * 1.17, weight) } else { TextStyle::new(size, weight).features("\"tnum\"") }
}

/// How much more room things take on a phone.
fn grow(points: f32) -> f32 {
    if phone::is_on() { points * 1.17 * phone::words() } else { points }
}

/// Everything there is to show, worked out once.
struct Told<'a> {
    on: &'a On,
    now: Timestamp,
    today: jiff::civil::Date,
    days: Vec<Day<'a>>,
    hours: &'a [Period],
}

fn told(s: &State) -> Option<Told<'_>> {
    let (on, now) = (s.week.on.as_ref()?, s.week_now());
    let today = on.halves.as_ref().map_or_else(|| now.to_zoned(jiff::tz::TimeZone::system()).date(), |halves| halves.there(now).date());
    Some(Told { on, now, today, days: on.days(now), hours: on.hours.as_ref().map_or(&[], |hours| hours.as_slice()) })
}

impl Told<'_> {
    /// Its day of the week. What's left of today once the day is over is only the night.
    fn name(&self, day: &Day, long: bool) -> String {
        match () {
            _ if day.date < self.today || day.date == self.today && day.day.is_none() => "Tonight".into(),
            _ if day.date == self.today => "Today".into(),
            _ => day.date.strftime(if long { "%A" } else { "%a" }).to_string(),
        }
    }

    /// Such as "3 PM", on the clock there.
    fn hour(&self, at: Timestamp) -> String {
        self.on.halves.as_ref().map_or_else(String::new, |halves| halves.there(at).strftime("%-I %p").to_string())
    }

    /// The least and the greatest of its temperatures.
    fn range(&self) -> Option<[f64; 2]> {
        let all = self.days.iter().flat_map(|day| [day.high(), day.low()]).flatten();
        all.fold(None, |range, one| Some(range.map_or([one, one], |[low, high]: [f64; 2]| [low.min(one), high.max(one)])))
    }
}

pub fn title(s: &State) -> String {
    match s.week.on.as_ref().map(|on| (&on.of, on.at)) {
        Some((Of::Place(name), _)) => name.clone(),
        Some((Of::Spot, Some(at))) => forecast::whereabouts(at),
        Some((Of::Spot, None)) => "Another spot".into(),
        _ => "Your location".into(),
    }
}

/// To the nearest ten, as the service itself says it.
pub fn chance(percent: Option<u8>) -> Option<String> {
    percent.map(|percent| format!("{}%", (percent + 5) / 10 * 10))
}

pub fn is_dry(percent: Option<u8>) -> bool {
    percent.is_none_or(|percent| percent < 15)
}

/// When it was made and by whom, or what's wrong with it, and whether that needs to stand out.
fn made(s: &State, told: &Told) -> Option<(String, bool)> {
    let halves = told.on.halves.as_ref()?;
    let (there, here) = (halves.there(told.now), jiff::tz::TimeZone::system());
    let zone = if there.offset() == here.to_offset(told.now) { "" } else { " there" };
    let is_today = halves.made.to_zoned(there.time_zone().clone()).date() == there.date();
    let when = format!("made {}{}{zone}", if is_today { "at " } else { "" }, units::clock(halves.made, &there));
    Some(match () {
        _ if told.on.trouble == Some(Trouble::Offline) || !s.is_online() && s.week.staged.is_none() => {
            (format!("Can\u{2019}t update this forecast. It was {when}."), true)
        }
        _ if told.on.is_old(told.now) => (format!("This is an old forecast, {when}."), true),
        _ => (format!("National Weather Service, {when}"), false),
    })
}

/// What to say in place of the days when there are none.
fn instead(s: &State, told: &Told) -> Option<(&'static str, bool)> {
    if !told.days.is_empty() {
        return None;
    }
    Some(match told.on.trouble {
        _ if s.is_picking_week() => ("Click the map where you want the next 7 days.", false),
        _ if told.on.at.is_none() && s.location.asking => ("Finding your location", false),
        _ if told.on.at.is_none() => (s.location.why.unwrap_or(crate::location::UNASKED), false),
        Some(Trouble::Nowhere(Nowhere::Abroad)) => ("The National Weather Service has forecasts only for the United States and its territories.", false),
        Some(Trouble::Nowhere(Nowhere::AtSea)) => ("There\u{2019}s no seven-day forecast out at sea.", false),
        Some(Trouble::Nowhere(Nowhere::Missing)) => ("The National Weather Service has no forecast for this spot.", false),
        Some(Trouble::Offline) => ("Can\u{2019}t reach the National Weather Service. Trying again.", true),
        None if !s.is_online() && s.week.staged.is_none() => ("You\u{2019}re offline. This will load when you\u{2019}re back.", true),
        None if told.on.halves.is_some() => ("This forecast has run out. Waiting for a new one.", true),
        None => ("Getting the forecast", false),
    })
}

fn say(s: &State, (words, stands_out): (impl Into<String>, bool)) -> El {
    let t = s.theme;
    text(words.into()).role("status").font(face(12.0, 460.0)).color(if stands_out { t.amber() } else { t.soft() }).wrap().w_full()
}

// ---- a day in words

/// Such as "Wind from the south, 5 to 9 mph, gusts to 25 mph".
fn wind(s: &State, period: &Period) -> Option<String> {
    let (wind, units) = (period.wind?, s.units.everyday());
    if wind.most < 0.5 {
        return Some("Hardly any wind".into());
    }
    let from = period.from.as_deref().map_or_else(|| "Wind".to_owned(), |from| format!("Wind from the {}", compass_words(from)));
    let gusts = period.gusts.map_or_else(String::new, |gusts| format!(", gusts to {}", units.wind(gusts)));
    Some(format!("{from}, {}{gusts}", units.wind_range(wind.least, wind.most)))
}

/// "NNW" as "north" would be said, to the nearest eighth of the way round.
fn compass_words(from: &str) -> &'static str {
    match from {
        "N" | "NNE" => "north",
        "NE" | "ENE" => "northeast",
        "E" | "ESE" => "east",
        "SE" | "SSE" => "southeast",
        "S" | "SSW" => "south",
        "SW" | "WSW" => "southwest",
        "W" | "WNW" => "west",
        _ => "northwest",
    }
}

/// The day and the night in words, with their wind and their chance of rain.
fn halves(s: &State, told: &Told, day: &Day) -> Vec<El> {
    let t = s.theme;
    let today = day.date <= told.today;
    let half = |period: &Period| {
        let (name, extreme) = match (period.by_day, today) {
            (true, true) => ("Today", "High"),
            (true, false) => ("Day", "High"),
            (false, true) => ("Tonight", "Low"),
            (false, false) => ("Night", "Low"),
        };
        let degrees = period.temperature.map(|celsius| text(format!("{extreme} {}", s.units.temperature(celsius))).font(face(13.0, 560.0)).color(t.ink()));
        let head = row()
            .w_full()
            .gap(8.0)
            .items_center()
            .child(picture(t, period.kind, period.by_day, grow(18.0)))
            .child(text(name).font(face(13.0, 620.0)).color(t.ink()))
            .child(spacer())
            .children(degrees);
        let words = if period.words.is_empty() { &period.short } else { &period.words };
        let mut half = col().key(name).w_full().gap(3.0).child(head).child(text(unbroken(words)).font(face(12.5, 450.0)).color(t.prose()).wrap().w_full());
        let chance = period.chance.filter(|chance| *chance >= 5).and_then(|percent| chance(Some(percent)));
        for line in [chance.map(|chance| format!("{chance} chance of {}", falls(period))), wind(s, period)].into_iter().flatten() {
            half = half.child(text(line).font(face(12.0, 450.0)).color(t.soft()).wrap().w_full());
        }
        half
    };
    [day.day, day.night].into_iter().flatten().map(half).collect()
}

/// Keeps a last short word such as "39." from having a line to itself.
fn unbroken(words: &str) -> String {
    words.rsplit_once(' ').map_or_else(|| words.to_owned(), |(rest, last)| format!("{rest}\u{a0}{last}"))
}

fn falls(period: &Period) -> &'static str {
    let words = period.words.to_lowercase();
    match period.kind {
        Kind::Snow if !words.contains("rain") => "snow",
        Kind::Snow | Kind::Mixed => "rain or snow",
        Kind::FreezingRain => "freezing rain",
        Kind::Storms => "storms",
        _ if words.contains("snow") => {
            if words.contains("rain") {
                "rain or snow"
            } else {
                "snow"
            }
        }
        _ => "rain",
    }
}

// ---- the days

/// What's under the heading, this wide.
pub fn body(s: &State, w: f32) -> El {
    let Some(told) = told(s) else { return el() };
    let t = s.theme;
    let mut all = col().w_full().gap(2.0).child(others(s, w));
    if let Some(words) = instead(s, &told) {
        let lost = told.on.at.is_none() && !s.location.asking && !s.is_picking_week();
        let find = lost.then(|| row().child(pill(t, "find-me".into(), "Use my location".into()).role("button").on_press(|s: &mut State| s.open_week_here())));
        return all.child(col().px(6.0).py(10.0).gap(10.0).w_full().child(say(s, words)).children(find));
    }
    let (doubt, credit) = match made(s, &told) {
        Some(made) if made.1 => (Some(made), None),
        made => (None, made),
    };
    // Whoever reads the days has to have read that first.
    all = all.children(doubt.map(|made| el().px(6.0).pb(4.0).w_full().child(say(s, made))));
    let range = told.range();
    for day in &told.days {
        let open = told.on.day == Some(day.date);
        let mut part = col().key(part(day.date)).w_full().radius(grow(11.0)).fill(t.tint(if open { 0.05 } else { 0.0 })).child(line(s, &told, day, range, w));
        if open {
            let more = col().w_full().px(grow(8.0)).pt(2.0).pb(12.0).gap(12.0).child(hours::chart(s, &told, day, w - grow(16.0)));
            part = part.child(more.children(halves(s, &told, day)));
        }
        all = all.child(part);
    }
    all.children(credit.map(|made| el().px(6.0).pt(6.0).w_full().child(say(s, made))))
}

fn part(date: jiff::civil::Date) -> String {
    format!("part-{date}")
}

fn line(s: &State, told: &Told, day: &Day, range: Option<[f64; 2]>, w: f32) -> El {
    let (t, date, main) = (s.theme, day.date, day.main());
    let degrees = |celsius: Option<f64>| celsius.map(|celsius| s.units.temperature(celsius)).unwrap_or_default();
    let (low, high) = (degrees(day.low()), degrees(day.high()));
    let percent = chance(day.chance()).unwrap_or_default();
    let said = [("high ", &high, ""), ("low ", &low, ""), ("", &percent, " chance of rain or snow")].into_iter().filter(|(_, number, _)| !number.is_empty());
    let spoken = said.fold(format!("{}, {}", told.name(day, true), main.kind.words(main.by_day)), |spoken, (before, number, after)| {
        format!("{spoken}, {before}{number}{after}")
    });
    // The columns of words grow with the words, and then a small screen may not have room for them all.
    let fit = (w / (grow(46.0) + 166.0 * face(1.0, 0.0).size)).min(1.0);
    let column = |points: f32| row().w(points * face(1.0, 0.0).size * fit);
    let word = |words: String, size: f32, weight: f32, color: Color| text(words).font(face(size * fit, weight)).color(color);
    let number = |words: String, weight: f32, color: Color| column(34.0).justify_end().child(word(words, 14.0, weight, color));
    // Where the day lies between the week's coldest and its warmest, if there's room to tell.
    let bar_w = w - grow(60.0) - 166.0 * face(1.0, 0.0).size;
    let bar = if bar_w < 30.0 { spacer() } else { el().px(grow(7.0)).child(bar(t, day, range, bar_w)) };
    row()
        .key(format!("day-{date}"))
        .role("button")
        .label(spoken)
        .w_full()
        .min_h(if phone::is_on() { 48.0 } else { 38.0 })
        .px(grow(6.0) * fit)
        .items_center()
        .radius(grow(11.0))
        .hover(t.tint(0.05))
        .press(t.tint(0.09))
        .focusable(true)
        .on_press(move |s: &mut State, tx: &mut Tx| {
            s.toggle_day(date);
            // What it opens can be under the foot of the list.
            tx.scroll_into_view(part(date));
        })
        .child(column(58.0).child(word(told.name(day, false), 14.0, 580.0, t.ink())))
        .child(picture(t, main.kind, main.by_day, grow(24.0) * fit))
        .child(column(40.0).justify_end().child(word(percent, 12.0, 560.0, if is_dry(day.chance()) { t.soft().alpha(0.7) } else { t.accent() })))
        .child(el().w(grow(10.0) * fit))
        .child(number(low, 500.0, t.soft()))
        .child(bar)
        .child(number(high, 620.0, t.ink()))
}

/// The day's low to its high, as a stretch of the week's. With only one of them it's a dot: there's no telling where the other was.
fn bar(t: Theme, day: &Day, range: Option<[f64; 2]>, w: f32) -> El {
    const H: f32 = 4.0;
    const DOT: f32 = 8.0;
    let track = el().w(w).h(H).radius(H / 2.0).fill(t.tint(0.09));
    let Some([least, most]) = range else { return track };
    let along = |celsius: f64| ((celsius - least) / (most - least).max(1.0)) as f32 * w;
    match (day.low(), day.high()) {
        (Some(low), Some(high)) => {
            track.child(el().absolute(along(low.min(high)).min(w - H), 0.0).w((along(high) - along(low)).abs().max(H)).h(H).radius(H / 2.0).fill(t.soft()))
        }
        (Some(one), None) | (None, Some(one)) => track.child(dot(DOT, t.soft()).absolute((along(one) - DOT / 2.0).clamp(0.0, w - DOT), (H - DOT) / 2.0)),
        (None, None) => track,
    }
}

// ---- where it goes

/// The panel on a computer, where the saved places have theirs.
pub fn panel(s: &State) -> El {
    let t = s.theme;
    let close = row()
        .key("close-week")
        .role("button")
        .label("Close")
        .size(26.0, 26.0)
        .items_center()
        .justify_center()
        .radius(8.0)
        .hover(t.tint(0.08))
        .press(t.tint(0.12))
        .focusable(true)
        .on_press(|s: &mut State| s.close_week())
        .child(canvas(Shape::new().stroke_svg("M2.5 2.5L9.5 9.5M9.5 2.5L2.5 9.5", 1.3, LineCap::Round, t.soft())).size(12.0, 12.0));
    let name = text(title(s)).key("week-of").role("heading").font(TextStyle::new(15.0, 640.0)).color(t.ink()).shrink().min_w(0.0).truncate();
    let next = text("Next 7 days").font(BODY).color(t.soft());
    let head = row().w_full().pl(14.0).pr(8.0).pt(9.0).pb(3.0).gap(8.0).items_center().child(name).child(next).child(spacer()).child(close);
    let list = col().key("week-list").w_full().shrink().min_h(0.0).px(8.0).pb(10.0).scroll(ScrollSpec::default()).child(body(s, PANEL_W - 16.0));
    let surface = solid(glass(t, col().child(head).child(list))).key("week-panel").w(PANEL_W).max_h(side_h(s)).clip_rounded(13.0);
    el().key("week-place").absolute((beside_list(s) - PANEL_W).max(MARGIN), 52.0).frame_motion(Anim::INSTANT).child(surface)
}

/// The picture on whatever opens it.
pub fn sign(t: Theme, size: f32) -> El {
    picture(t, Kind::PartlyCloudy, true, size)
}

fn pill(t: Theme, key: String, name: String) -> El {
    let phone = phone::is_on();
    row()
        .key(key)
        .label(name.clone())
        .min_h(if phone { 40.0 } else { 26.0 })
        .px(if phone { 14.0 } else { 10.0 })
        .items_center()
        .radius(if phone { 20.0 } else { 13.0 })
        .fill(t.tint(0.07))
        .hover(t.tint(0.05))
        .press(t.tint(0.1))
        .focusable(true)
        .child(text(name).font(face(12.0, 560.0)).color(t.ink()))
}

/// Opens a saved place's week, with its button in sight.
pub fn show_place(s: &mut State, tx: &mut Tx, i: usize) {
    s.open_week_of(&s.places[i].clone());
    tx.scroll_into_view(format!("week-of-{i}"));
}

/// Other places to look at. On a phone they're a row that slides, which an ordinary mouse can't do.
fn others(s: &State, w: f32) -> El {
    let t = s.theme;
    let (of, at) = s.week.on.as_ref().map(|on| (on.of.clone(), on.at)).unzip();
    let at = at.flatten();
    let one = |key: String, name: String, on: bool| {
        let pill = pill(t, key, name).role("radio").checked(on);
        if on { pill.fill(t.tint(0.17)) } else { pill }
    };
    let here = one("week-here".into(), "Your location".into(), of == Some(Of::Here)).on_press(|s: &mut State| s.show_week_here());
    let all = row().key("week-places").role("radiogroup").label("Where").w(w).px(4.0).pb(6.0).gap(6.0);
    let mut all = if phone::is_on() { all.scroll_x() } else { all.flex_wrap() }.child(here);
    for (i, place) in s.places.iter().enumerate() {
        // Two places can have the same name.
        let on = of == Some(Of::Place(place.name.clone())) && at == Some(place.at());
        all = all.child(one(format!("week-of-{i}"), place.name.clone(), on).on_press(move |s: &mut State, tx: &mut Tx| show_place(s, tx, i)));
    }
    all.child(one("week-spot".into(), "Pick on the map".into(), of == Some(Of::Spot)).on_press(|s: &mut State| s.pick_week()))
}
