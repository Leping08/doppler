//! What NOAA's models share: buckets on Amazon's servers, and the list of contents beside each file.

use super::field::{Field, Kind};
use super::{Earlier, Found, Lead, Part, Piece, Run};
use crate::net::Result;

/// The largest message worth fetching, several times any here, so that a bad list can't ask for a whole file.
const MOST_BYTES: u64 = 24 << 20;

pub const GROUND: &str = "surface";
pub const TWO_M: &str = "2 m above ground";
pub const TEN_M: &str = "10 m above ground";
pub const SEA_LEVEL: &str = "mean sea level";
/// The depth of the air, as lists have it.
pub const SKY: &str = "entire atmosphere (considered as a single layer)";

pub const AS_IS: Part = Part::Value(|value| value);
pub const CELSIUS: Part = Part::Value(|kelvin| kelvin - 273.15);
pub const HECTOPASCALS: Part = Part::Value(|pascals| pascals / 100.0);
pub const MILLIMETRES: Part = Part::Value(|metres| metres * 1000.0);
const MICROGRAMS: Part = Part::Value(|kilograms| kilograms * 1e9);
const MILLIGRAMS: Part = Part::Value(|kilograms| kilograms * 1e6);

/// A field's name, level and time as a list has them, and what it's for.
pub type Wanted<'a> = (&'a str, &'a str, Time<'a>, Part);

/// What reaches the ground at a time. Each kind is 1 where it falls.
pub fn falling(at: Time<'_>) -> [Wanted<'_>; 4] {
    [
        ("CRAIN", GROUND, at, Part::Falling(|on| (on > 0.5).then_some(Kind::Rain))),
        ("CSNOW", GROUND, at, Part::Falling(|on| (on > 0.5).then_some(Kind::Snow))),
        ("CICEP", GROUND, at, Part::Falling(|on| (on > 0.5).then_some(Kind::Mix))),
        ("CFRZR", GROUND, at, Part::Falling(|on| (on > 0.5).then_some(Kind::Mix))),
    ]
}

/// Simulated radar, and what falls below it. The strongest echo at any height, `REFC`, is there too, but it smears storms with
/// rain and ice far above the ground.
pub fn radar(at: Time<'_>) -> [Wanted<'_>; 5] {
    let [rain, snow, pellets, freezing] = falling(at);
    [("REFD", "1000 m above ground", at, AS_IS), rain, snow, pellets, freezing]
}

/// What's higher up, or in all of the air, which every model here that has it gives alike. Nothing for other fields.
pub fn aloft(field: Field, at: Time<'_>) -> Vec<Wanted<'_>> {
    match field {
        Field::JetStream => vec![("UGRD", "250 mb", at, Part::East), ("VGRD", "250 mb", at, Part::North)],
        Field::Spin => vec![("HGT", "500 mb", at, Part::Height), ("ABSV", "500 mb", at, Part::AbsoluteSpin)],
        Field::TemperatureAloft => vec![("TMP", "850 mb", at, CELSIUS), ("UGRD", "850 mb", at, Part::East), ("VGRD", "850 mb", at, Part::North)],
        // Kilograms on a square metre are millimetres.
        Field::Moisture => vec![("PWAT", SKY, at, AS_IS)],
        _ => Vec::new(),
    }
}

/// Goes before a field on a level that may be under the ground.
pub fn ground(at: Time<'_>) -> Wanted<'_> {
    ("PRES", GROUND, at, Part::GroundPressure)
}

/// The same as [`aloft`] for a field that needs to know where the ground is, from a file that says.
pub fn aloft_and_ground(field: Field, at: Time<'_>) -> Vec<Wanted<'_>> {
    [vec![ground(at)], aloft(field, at)].concat()
}

/// The mark before a time that its totals count from, if they start again every so many hours.
pub fn mark_before(lead: Lead, every_hours: u16) -> Lead {
    Lead::hours(lead.in_hours().saturating_sub(1) / every_hours * every_hours)
}

/// The rest of a total that only counts since a time. There's none before the run starts.
pub fn rest(since: Lead) -> Option<Earlier> {
    (since > Lead::START).then_some(Earlier::Rest(since))
}

/// What the two models that work out single storms have, HRRR and RRFS.
pub const STORM_FIELDS: &[Field] = {
    use Field::*;
    &[
        Radar,
        Precipitation,
        Snowfall,
        Temperature,
        DewPoint,
        Wind,
        Gusts,
        Pressure,
        Cape,
        Helicity,
        Smoke,
        SmokeOverhead,
        JetStream,
        Spin,
        TemperatureAloft,
        Moisture,
    ]
};

/// What sets some of those apart, in both.
pub fn storm_note(field: Field) -> Option<&'static str> {
    match field {
        Field::Helicity => Some("The strongest in the hour before"),
        // See `spin.rs`.
        Field::Spin => Some("Averaged over 27 km"),
        _ => None,
    }
}

/// How one of the two names what the other names differently.
pub struct Names {
    pub pressure: &'static str,
    /// What sets smoke apart from other things in the air, if there are any.
    pub smoke: &'static str,
}

/// How far ahead the two have files for every 15 minutes, in hours.
pub const QUARTER_HOURS: u16 = 18;

/// Finds one of [`STORM_FIELDS`].
pub fn storm_field(contents: &str, run: Run, lead: Lead, field: Field, names: &Names) -> Result<Found> {
    let now = Time::At(lead);
    let past_hour = Time::Over { from: Lead::hours(lead.in_hours().saturating_sub(1)), to: lead, what: "max" };
    let wanted = match field {
        // Simulated radar shows where rain and snow are in more detail.
        Field::Rate => return Err("this model has simulated radar instead".into()),
        Field::Radar => &radar(now),
        Field::Precipitation => &[("APCP", GROUND, Time::total(Lead::START, lead), AS_IS)][..],
        Field::Snowfall => &[("ASNOW", GROUND, Time::total(Lead::START, lead), MILLIMETRES)],
        Field::Temperature => &[("TMP", TWO_M, now, CELSIUS)],
        Field::DewPoint => &[("DPT", TWO_M, now, CELSIUS)],
        Field::Wind => &[("UGRD", TEN_M, now, Part::East), ("VGRD", TEN_M, now, Part::North)],
        Field::Gusts => &[("GUST", GROUND, now, AS_IS)],
        Field::Pressure => &[(names.pressure, SEA_LEVEL, now, HECTOPASCALS)],
        Field::Cape => &[("CAPE", GROUND, now, AS_IS)],
        Field::Helicity => &[("MXUPHL", "5000-2000 m above ground", past_hour, AS_IS)],
        Field::Smoke => &[("MASSDEN", "8 m above ground", now, MICROGRAMS)],
        Field::SmokeOverhead => &[("COLMD", SKY, now, MILLIGRAMS)],
        Field::JetStream | Field::Spin | Field::TemperatureAloft | Field::Moisture => &aloft(field, now),
        Field::Spread(_) | Field::Chance(_) => return Err("one forecast says nothing of others".into()),
    };
    let of = if matches!(field, Field::Smoke | Field::SmokeOverhead) { names.smoke } else { "" };
    Ok(Found { pieces: pieces_of(contents, run, wanted, of)?, earlier: None })
}

/// Where each of these lies, from a list of contents.
pub fn pieces(contents: &str, run: Run, wanted: &[Wanted<'_>]) -> Result<Vec<Piece>> {
    pieces_of(contents, run, wanted, "")
}

/// The same for lines that end in these words, which say what the values are of.
fn pieces_of(contents: &str, run: Run, wanted: &[Wanted<'_>], of: &str) -> Result<Vec<Piece>> {
    pieces_where(contents, run, wanted, |more| more == of)
}

/// The same for lines whose last words are the right ones. An ensemble's say whether it's an average, a spread or a chance, and
/// the names before them are the same in all three.
pub fn pieces_where(contents: &str, run: Run, wanted: &[Wanted<'_>], is_meant: impl Fn(&str) -> bool) -> Result<Vec<Piece>> {
    let lines = lines(contents, run)?;
    let find = |(name, level, time, part): &Wanted<'_>| {
        let line = lines.iter().find(|line| line.is(name, level, *time) && is_meant(line.more)).ok_or_else(|| format!("no {name} at {level} for {time:?}"))?;
        Ok(line.piece(*part))
    };
    wanted.iter().map(find).collect()
}

/// A line of an `.idx` file, such as `84:51943:d=2026122615:APCP:surface:0-6 hour acc fcst:`.
#[derive(Debug)]
pub struct Line<'a> {
    from: u64,
    to: Option<u64>,
    nth: usize,
    name: &'a str,
    level: &'a str,
    time: Time<'a>,
    /// What more there is to say of it, such as which aerosol it's for. Or it's a chance, a spread or one of a range of outcomes,
    /// rather than the forecast itself.
    more: &'a str,
}

/// When a line's values are for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Time<'a> {
    At(Lead),
    /// A total (`acc`), extreme (`max` or `min`) or average (`ave`).
    Over {
        from: Lead,
        to: Lead,
        what: &'a str,
    },
    /// Something this doesn't read, such as a range of outcomes.
    Other,
}

impl Time<'_> {
    pub fn total(from: Lead, to: Lead) -> Self {
        Time::Over { from, to, what: "acc" }
    }

    pub fn average(from: Lead, to: Lead) -> Self {
        Time::Over { from, to, what: "ave" }
    }
}

impl Line<'_> {
    fn is(&self, name: &str, level: &str, time: Time<'_>) -> bool {
        (self.name, self.level, self.time) == (name, level, time)
    }

    fn piece(&self, part: Part) -> Piece {
        Piece { from: self.from, to: self.to, nth: self.nth, part }
    }
}

/// Reads a list of contents, which must be whole and for this run.
fn lines(contents: &str, run: Run) -> Result<Vec<Line<'_>>> {
    const DAMAGED: &str = "the list of contents is damaged";
    if !contents.ends_with('\n') {
        return Err("the list of contents was cut off".into());
    }
    let date = run.stamp("d=%Y%m%d%H");
    let mut lines: Vec<Line<'_>> = Vec::new();
    for text in contents.lines() {
        let mut parts = text.splitn(7, ':');
        let mut next = || parts.next().ok_or(DAMAGED);
        let (_, from, when, name, level, time) = (next()?, next()?.parse::<u64>()?, next()?, next()?, next()?, next()?);
        if when != date {
            return Err("the list of contents is for another run".into());
        }
        // Two fields may share a message, and so its place.
        let nth = lines.iter().rev().take_while(|line| line.from == from).count();
        if lines.last().is_some_and(|last| last.from > from) {
            return Err(DAMAGED.into());
        }
        for before in lines.iter_mut().rev().take_while(|line| line.to.is_none() && line.from != from) {
            before.to = Some(from);
        }
        let more = parts.next().unwrap_or_default().trim_matches(':');
        lines.push(Line { from, to: None, nth, name, level, time: read_time(time), more });
    }
    let is_too_long = |line: &Line<'_>| line.to.is_some_and(|to| to - line.from > MOST_BYTES);
    if lines.is_empty() || lines.iter().any(is_too_long) { Err(DAMAGED.into()) } else { Ok(lines) }
}

/// Such as "anl", "6 hour fcst", "375 min fcst", "0-6 hour acc fcst" or "0-2 day acc fcst".
fn read_time(text: &str) -> Time<'_> {
    let read = || {
        let mut words = text.split(' ');
        let (span, unit) = (words.next()?, words.next()?);
        let minutes = match unit {
            "min" => 1,
            "hour" => 60,
            "day" => 24 * 60,
            _ => return None,
        };
        let lead = |count: &str| count.parse::<u16>().ok()?.checked_mul(minutes).map(Lead::minutes);
        Some(match (span.split_once('-'), words.next()?, words.next()) {
            (None, "fcst", None) => Time::At(lead(span)?),
            (Some((from, to)), what, Some("fcst")) => Time::Over { from: lead(from)?, to: lead(to)?, what },
            _ => return None,
        })
    };
    if text == "anl" { Time::At(Lead::START) } else { read().unwrap_or(Time::Other) }
}

/// Where a field's pieces start, for the models' tests.
#[cfg(test)]
pub fn places(found: &Found) -> Vec<u64> {
    found.pieces.iter().map(|piece| piece.from).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forecast::HOUR_MS;

    /// 2026-12-26 15:00 UTC.
    const RUN: Run = Run::new(1_798_297_200_000);

    #[test]
    fn times_are_read_in_minutes_hours_and_days() {
        assert_eq!(RUN.stamp("d=%Y%m%d%H"), "d=2026122615");
        let over = |from, to, what| Time::Over { from: Lead::hours(from), to: Lead::hours(to), what };
        let known = [
            ("anl", Time::At(Lead::hours(0))),
            ("6 hour fcst", Time::At(Lead::hours(6))),
            ("375 min fcst", Time::At(Lead::minutes(375))),
            ("360-375 min acc fcst", Time::Over { from: Lead::hours(6), to: Lead::minutes(375), what: "acc" }),
            ("5-6 hour max fcst", over(5, 6, "max")),
            ("0-0 day acc fcst", over(0, 0, "acc")),
            ("0-2 day acc fcst", over(0, 48, "acc")),
            ("15 sec fcst", Time::Other),
            ("0-99999 day acc fcst", Time::Other),
            ("", Time::Other),
        ];
        for (text, time) in known {
            assert_eq!(read_time(text), time, "{text}");
        }
    }

    #[test]
    fn each_line_ends_where_the_next_message_starts() {
        let contents = "1:0:d=2026122615:REFC:entire atmosphere:6 hour fcst:\n2.1:500:d=2026122615:UGRD:10 m above ground:6 hour fcst:\n2.2:500:d=2026122615:VGRD:10 m above ground:6 hour fcst:\n3:900:d=2026122615:CAPE:surface:6 hour fcst:\n";
        let places: Vec<_> = lines(contents, RUN).unwrap().iter().map(|line| (line.from, line.to, line.nth)).collect();
        assert_eq!(places, [(0, Some(500), 0), (500, Some(900), 0), (500, Some(900), 1), (900, None, 0)]);
    }

    #[test]
    fn chances_and_spreads_are_not_the_forecast() {
        let list = |more: &str| format!("1:0:d=2026122615:TMP:2 m above ground:6 hour fcst:{more}\n");
        let find = |list: &str| pieces(list, RUN, &[("TMP", TWO_M, Time::At(Lead::hours(6)), CELSIUS)]);
        assert!(find(&list("")).is_ok() && find(list("").trim_end().trim_end_matches(':')).is_err());
        for odds in ["ens std dev", "50% level", "prob >273:prob fcst 255/255"] {
            assert!(find(&list(odds)).is_err(), "{odds}");
        }
    }

    #[test]
    fn a_bad_list_is_refused() {
        let good = "1:0:d=2026122615:REFC:entire atmosphere:6 hour fcst:\n2:500:d=2026122615:CAPE:surface:6 hour fcst:\n";
        assert!(lines(good, RUN).is_ok());
        assert!(lines(good, Run::new(RUN.ms + 1 + HOUR_MS)).is_err(), "another run");
        assert!(lines(&good[..good.len() - 9], RUN).is_err(), "cut off");
        assert!(lines(&good.replace(":500:", ":99999999999:"), RUN).is_err(), "too long to be a field");
        assert!(lines(&good.replace(":0:", ":501:"), RUN).is_err(), "out of order");
        assert!(lines("<html>\n", RUN).is_err() && lines("", RUN).is_err() && lines("\n", RUN).is_err());
    }

    /// Fetches every field of NOAA's models as the feed does, and writes it to `$OUT` for comparing with another decoder. `MODEL`
    /// and `HOURS`, such as "6,120" or "6.25" for a quarter past, and `FIELD`, such as "Radar", pick what to fetch.
    #[test]
    #[ignore = "asks NOAA"]
    fn noaa_answers() {
        use crate::forecast::{MODELS, feed, grib, picture};
        use crate::geo::Point;
        let client = crate::net::Client::new();
        let leads: Vec<Lead> =
            std::env::var("HOURS").unwrap_or("6,6.25,18".into()).split(',').map(|hours| Lead::minutes((hours.parse::<f64>().unwrap() * 60.0) as u16)).collect();
        let wanted = std::env::var("MODEL").unwrap_or("hrrr,rrfs,nbm,gfs".into());
        let only = std::env::var("FIELD").ok();
        for model in MODELS.iter().filter(|model| wanted.split(',').any(|id| id == model.id())) {
            // These servers sometimes ask callers to slow down.
            let get = |path: &str, range: Option<(u64, u64)>| {
                let ask = |host: &&str| match range {
                    Some((from, to)) => client.range(&format!("{host}/{path}"), from, (to - from) as usize),
                    None => client.bytes(&format!("{host}/{path}")),
                };
                (0..4).flat_map(|_| model.hosts()).find_map(|host| ask(host).ok()).unwrap_or_else(|| panic!("nothing at {path}"))
            };
            let text = |path: &str| String::from_utf8(get(path, None)).unwrap();
            let whole = |run: &Run| {
                let pages = feed::pages(&model.listing(*run), |page| Ok(text(page))).unwrap();
                let keys = pages.iter().flat_map(|page| crate::feed::tags(page, "Key"));
                let out: std::collections::BTreeSet<Lead> = keys.flat_map(|key| feed::leads(*model, *run, key)).collect();
                model.leads(*run).iter().all(|lead| out.contains(lead))
                    && leads.iter().all(|lead| lead.in_hours() <= model.hours(*run).last().copied().unwrap_or(0))
            };
            let now = jiff::Timestamp::now().as_millisecond().div_euclid(HOUR_MS);
            let runs = (0..30).map(|back| Run::new((now - back) * HOUR_MS)).filter(|run| model.runs().contains(&run.hour()));
            let run = { runs }.find(whole).expect("a whole run");
            let jobs: Vec<(Lead, Field)> = leads
                .iter()
                .flat_map(|lead| model.fields().iter().map(|field| (*lead, *field)))
                .filter(|(_, field)| only.as_ref().is_none_or(|only| *only == format!("{field:?}")))
                .filter(|(lead, field)| model.leads(run).contains(lead) && model.has(run, *lead, *field))
                .collect();
            let next = std::sync::atomic::AtomicUsize::new(0);
            let work = || {
                while let Some((lead, field)) = jobs.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)).copied() {
                    let mut messages = Vec::new();
                    let mut at = Some(lead);
                    while let Some(lead) = at {
                        let found =
                            model.find(&text(&model.contents(run, lead, field)), run, lead, field).unwrap_or_else(|e| panic!("{} {field:?}: {e}", model.id()));
                        let path = model.file(run, lead, field);
                        messages.extend(found.pieces.iter().map(|piece| (*piece, get(&path, Some((piece.from, piece.to.expect("an end")))))));
                        at = found.earlier.map(Earlier::lead);
                    }
                    let bytes: usize = messages.iter().map(|m| m.1.len()).sum();
                    let start = std::time::Instant::now();
                    let pieces = messages.iter().map(|(piece, bytes)| Ok((piece.part, grib::read(bytes)?.swap_remove(piece.nth))));
                    let picture = picture::assemble_each(field, run, lead, pieces).unwrap_or_else(|e| panic!("{} {field:?} +{lead}: {e}", model.id()));
                    let took = start.elapsed();
                    let boston = picture.at(Point::from_lat_lon(42.36, -71.06)).unwrap();
                    println!(
                        "{} {} +{lead} {field:?}: {} kB in {}, {took:.0?}, {boston:?} in Boston",
                        model.id(),
                        run.stamp("%Y%m%d%H"),
                        bytes / 1000,
                        messages.len()
                    );
                    if let Ok(out) = std::env::var("OUT") {
                        let read = |(i, code): (usize, &u16)| {
                            let (value, kind) =
                                field.read(*code).map_or((f32::NAN, 0.0), |(value, kind)| (value, kind.map_or(0.0, |kind| kind as u8 as f32 + 1.0)));
                            [value, picture.bearings.get(i).map_or(kind, |bearing| *bearing as f32 / 256.0 * 360.0)]
                        };
                        let bytes: Vec<u8> = picture.codes.iter().enumerate().flat_map(read).flat_map(f32::to_le_bytes).collect();
                        std::fs::write(format!("{out}/{}-{}-{}-{field:?}.f32", model.id(), run.stamp("%Y%m%d%H"), lead.to_string().replace(':', "")), bytes)
                            .unwrap();
                    }
                }
            };
            std::thread::scope(|scope| (0..5).for_each(|_| drop(scope.spawn(work))));
        }
    }
}
