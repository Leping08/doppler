//! Weather models: what may come, rather than what the radar sees.
//!
//! # Adding a model
//!
//! Write one file here that implements [`Model`], and add it to [`MODELS`]. `hrrr.rs` is the example to follow.
//! Nothing else needs to know about it: the feed, the timeline, the map and the menus work from the list.
//!
//! - **Fields** ([`field::Field`]) mean the same in every model, in the same units and colours. List those the
//!   model has, and turn its units into the field's in each [`Piece`]. If its idea of a field differs, such as snow
//!   worked out from a fixed ratio, say so in [`Model::note`].
//! - **Hours** are counted from the start of the run, and may be any distance apart. A run's list may depend on when
//!   it starts. If a field comes less often than the rest, say which hours have it in [`Model::has`].
//! - **Finding a field** takes two requests: the list of contents published beside each file ([`Model::contents`]),
//!   then only the bytes [`Model::find`] picks from it. A server that ignores the range is refused.
//! - **Totals** always run from the start of the run. If the file only has what fell since an earlier hour, return
//!   that with [`Earlier::Rest`] naming the hour, and the feed fetches the hours before it and adds them up.
//! - **Rain and snow** ([`field::Field::Rate`]) is for models without simulated radar. Return the water that fell, and the
//!   snow in it as a [`Part::Snow`], both as totals. If they run from the start of the run, name the hour to take away with
//!   [`Earlier::Before`].
//!   Hand [`picture::assemble_each`] one piece at a time, since a late total can have dozens.
//! - **Wind** may follow the grid's own rows and columns. The file says so, and [`picture::assemble`] turns it to
//!   true north.
//! - **Credit** goes in [`Model::credit`] if the licence asks for one.
//! - **What falls** colours simulated radar. A model that says gives each kind as a [`Part::Falling`].
//!   Where two apply it's a mix. Without any, every echo looks like rain, which a note should mention.
//! - **Pressure** needs nothing more: its lines, highs and lows are worked out in `isobars.rs`.
//! - **Look at it** with `--scene forecast-live`, and scenes like it in `ui.rs`, which wait for a model's own files. Set its
//!   numbers against another decoder's too, such as `eccodes`.
//! - **Finer files** beside the rest are the same run with [`Run::fine`] set. Say when they're usually out in
//!   [`Model::fine_minutes`], and give their addresses and cell size for such a run, and in [`Model::has`] which fields they
//!   lack. The feed looks for both and shows the finer once it's there. Everything in one picture comes from one of the two, a total or a rate included.
//! - **NOAA's files** share a list of contents and a kind of bucket: see `noaa.rs`.
//! - **GRIB2** is read by `grib.rs`, which refuses what it doesn't know. A new projection goes in `grid.rs` and in the
//!   shader. Check every new grid and packing against eccodes: `cargo test forecast_dump -- --ignored` writes out what
//!   Doppler makes of any file.
//!
//! Files come from the network, so nothing in them is trusted: lengths are checked and times must match what was asked.

mod aec;
mod ecmwf;
pub mod feed;
pub mod field;
mod gfs;
mod grib;
pub mod grid;
mod hrrr;
pub mod isobars;
mod nbm;
mod noaa;
pub mod picture;
mod rrfs;
pub mod view;

use crate::net::Result;
use field::{Field, Kind};

pub const HOUR_MS: i64 = 3600 * 1000;

/// Every model, in the order they're offered.
pub const MODELS: &[&dyn Model] = &[&hrrr::Hrrr, &rrfs::Rrfs, &nbm::Nbm, &gfs::Gfs, &ecmwf::Ecmwf::Ifs, &ecmwf::Ecmwf::Aifs];

/// One run of a model, known by when it starts and which of its files are meant. Later ones come after earlier ones, and finer
/// after coarser, so the greatest is the best.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Run {
    /// In Unix milliseconds, on the hour.
    pub ms: i64,
    /// From the model's finer files, if it has any. See [`Model::fine_minutes`].
    pub fine: bool,
}

impl Run {
    /// The run that starts then, from the files every model has.
    pub const fn new(ms: i64) -> Self {
        Self { ms, fine: false }
    }

    pub fn finer(self) -> Self {
        Self { fine: true, ..self }
    }

    /// The hour of the day it starts, in UTC.
    pub fn hour(self) -> u8 {
        (self.ms.div_euclid(HOUR_MS)).rem_euclid(24) as u8
    }

    /// When an hour of it is for, in Unix milliseconds.
    pub fn at(self, hour: u16) -> i64 {
        self.ms + hour as i64 * HOUR_MS
    }

    /// Its start in UTC, as addresses have it, such as `%Y%m%d`.
    pub fn stamp(self, format: &str) -> String {
        jiff::Timestamp::from_millisecond(self.ms).unwrap_or_default().strftime(format).to_string()
    }
}

/// What the feed and the map need to know about a model.
pub trait Model: Sync {
    /// What settings remember it by. Never change it.
    fn id(&self) -> &'static str;

    /// Its short name, such as "HRRR".
    fn name(&self) -> &'static str;

    fn full_name(&self) -> &'static str;

    /// Where it covers, such as "Lower 48 states".
    fn covers(&self) -> &'static str;

    /// From one cell to the next, in kilometres, in the finest files it has.
    fn cell_km(&self) -> f64;

    /// The same for one run's files.
    fn run_km(&self, _: Run) -> f64 {
        self.cell_km()
    }

    /// The words its licence needs on show.
    fn credit(&self) -> Option<Credit> {
        None
    }

    /// What it has, in the order of [`Field::ALL`].
    fn fields(&self) -> &'static [Field];

    /// What sets one of its fields apart from other models', in a few words.
    fn note(&self, _: Field) -> Option<&'static str> {
        None
    }

    /// The hours of the day its runs start, in UTC, in order.
    fn runs(&self) -> &'static [u8];

    /// The hours a run forecasts, counted from its start, in order. Leave out the start itself.
    fn hours(&self, run: Run) -> Vec<u16>;

    /// The last hour its longest runs forecast.
    fn furthest(&self) -> u16 {
        self.runs().iter().filter_map(|hour| self.hours(Run::new(*hour as i64 * HOUR_MS)).last().copied()).max().unwrap_or_default()
    }

    /// Whether one run's files have a field at one of its hours. Some come less often than others.
    fn has(&self, _: Run, _hour: u16, _: Field) -> bool {
        true
    }

    /// From one cell to the next in the finest files that have a field, in kilometres.
    fn field_km(&self, field: Field) -> f64 {
        let run = Run::new(0);
        let is_fine = self.fine_minutes(run).is_some() && self.hours(run).iter().any(|hour| self.has(run.finer(), *hour, field));
        self.run_km(if is_fine { run.finer() } else { run })
    }

    /// How long after a run's start all of it is usually out, in minutes. A run is late well after that.
    fn ready_minutes(&self, run: Run) -> i64;

    /// How long after a run's start its finer files are usually out, in minutes, if there are any. No later than the rest means
    /// that each hour of both comes out together.
    fn fine_minutes(&self, _: Run) -> Option<i64> {
        None
    }

    /// Where its files are. Each has all of them, and is tried in turn. None ends in a slash.
    fn hosts(&self) -> &'static [&'static str];

    /// The address of a list of a run's files, after the host. A long list comes in pages, so ask for the next until there
    /// are no more.
    fn listing(&self, run: Run) -> String;

    /// The hour a listed file shows is ready to read.
    fn listed(&self, run: Run, key: &str) -> Option<u16>;

    /// The address of the file with an hour's field, after the host.
    fn file(&self, run: Run, hour: u16, field: Field) -> String;

    /// The address of that file's list of contents, after the host.
    fn contents(&self, run: Run, hour: u16, field: Field) -> String;

    /// Where a field lies in its file, from the list of contents. An error if the list is damaged or for another run.
    fn find(&self, contents: &str, run: Run, hour: u16, field: Field) -> Result<Found>;
}

/// Whose work a model is.
#[derive(Clone, Copy, Debug)]
pub struct Credit {
    /// Always on show with the forecast, in a few words.
    pub short: &'static str,
    /// Everything the licence asks for, one press away.
    pub full: &'static str,
}

/// Everything in one file that makes up a field.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub pieces: Vec<Piece>,
    /// Another hour's file that the field needs too.
    pub earlier: Option<Earlier>,
}

/// An earlier hour of the same run, whose pieces go to [`picture::assemble`] with this hour's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Earlier {
    /// This is a total since that hour. The rest is the total up to it, which may need earlier hours in turn.
    Rest(u16),
    /// What the field was at that hour, to see how it changed. It needs no hours before that.
    Before(u16),
}

impl Earlier {
    pub fn hour(self) -> u16 {
        match self {
            Earlier::Rest(hour) | Earlier::Before(hour) => hour,
        }
    }
}

/// One field of one GRIB2 message.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    /// Its message's first byte, and the one after its last unless it ends the file.
    pub from: u64,
    pub to: Option<u64>,
    /// Which of the message's fields it is. Most have only one.
    pub nth: usize,
    pub part: Part,
}

/// What a piece says of the field, and how to turn its values into the field's units.
#[derive(Clone, Copy, Debug)]
pub enum Part {
    Value(fn(f32) -> f32),
    /// The wind toward the east or north, in m/s.
    East,
    North,
    /// What reaches the ground, if anything.
    Falling(fn(f32) -> Option<Kind>),
    /// Where the wind blows from, in degrees clockwise from north. Its speed is a value.
    Bearing,
    /// How much of a total counts, from nought to one, such as whether it snowed. It comes just before the total's value for
    /// the same period.
    Share(fn(f32) -> f32),
    /// How much of a [`Field::Rate`]'s value is snow, in millimetres of water.
    Snow(fn(f32) -> f32),
    /// The share of the air's weight that is water, and the air pressure at the ground in pascals, for a dew point worked out
    /// here.
    Humidity,
    GroundPressure,
}

impl PartialEq for Part {
    /// Whether they're the same part, whatever their sums.
    fn eq(&self, other: &Self) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_model_keeps_its_word() {
        for (i, model) in MODELS.iter().enumerate() {
            let id = model.id();
            assert!(MODELS[..i].iter().all(|other| other.id() != id && other.name() != model.name()), "{id} is listed twice");
            assert!(id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'), "{id}");
            let order: Vec<Field> = Field::ALL.into_iter().filter(|field| model.fields().contains(field)).collect();
            assert!(order == model.fields() && !order.is_empty(), "{id} lists its fields out of order");
            assert!(model.runs().is_sorted() && model.runs().iter().all(|hour| *hour < 24));
            for hour in model.runs() {
                let run = Run::new(1_798_243_200_000 + *hour as i64 * HOUR_MS);
                assert_eq!(run.hour(), *hour);
                let hours = model.hours(run);
                assert!(model.run_km(run) >= model.cell_km());
                if let Some(minutes) = model.fine_minutes(run) {
                    assert!(minutes >= model.ready_minutes(run) && model.run_km(run.finer()) == model.cell_km());
                    assert!(model.file(run, hours[0], order[0]) != model.file(run.finer(), hours[0], order[0]) && model.listing(run) != model.listing(run.finer()));
                    assert_eq!(model.hours(run.finer()), hours);
                    // What they lack, the others fill in.
                    assert!(order.iter().all(|field| hours.iter().all(|hour| model.has(run, *hour, *field) || !model.has(run.finer(), *hour, *field))));
                }
                assert!(hours.first().is_some_and(|first| *first > 0) && hours.is_sorted_by(|a, b| a < b), "{id} has hours out of order");
            }
            assert!(model.hosts().iter().all(|host| host.starts_with("https://") && !host.ends_with('/')));
        }
    }
}
