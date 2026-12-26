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
//! - **What falls** colours simulated radar. A model that says gives each kind as a [`Part::Falling`].
//!   Where two apply it's a mix. Without any, every echo looks like rain, which a note should mention.
//! - **NOAA's files** share a list of contents and a kind of bucket: see `noaa.rs`.
//! - **GRIB2** is read by `grib.rs`, which refuses what it doesn't know. A new projection goes in `grid.rs` and in the
//!   shader. Check every new grid and packing against eccodes: `cargo test forecast_dump -- --ignored` writes out what
//!   Doppler makes of any file.
//!
//! Files come from the network, so nothing in them is trusted: lengths are checked and times must match what was asked.

mod aec;
#[allow(dead_code, reason = "the forecast view uses these once it lands")]
mod ecmwf;
#[allow(dead_code, reason = "the forecast view uses these once it lands")]
pub mod field;
#[allow(dead_code, reason = "the forecast view uses these once it lands")]
mod gfs;
#[allow(dead_code, reason = "the forecast view uses these once it lands")]
pub mod grib;
#[allow(dead_code, reason = "the forecast view uses these once it lands")]
pub mod grid;
#[allow(dead_code, reason = "the forecast view uses these once it lands")]
mod hrrr;
#[allow(dead_code, reason = "the forecast view uses these once it lands")]
mod nbm;
#[allow(dead_code, reason = "the forecast view uses these once it lands")]
mod noaa;
#[allow(dead_code, reason = "the forecast view uses these once it lands")]
pub mod picture;
#[allow(dead_code, reason = "the forecast view uses these once it lands")]
mod rrfs;

use crate::net::Result;
use field::{Field, Kind};

pub const HOUR_MS: i64 = 3600 * 1000;

/// Every model, in the order they're offered.
#[allow(dead_code, reason = "the forecast view uses these once it lands")]
pub const MODELS: &[&dyn Model] = &[&hrrr::Hrrr, &rrfs::Rrfs, &nbm::Nbm, &gfs::Gfs, &ecmwf::Ecmwf::Ifs, &ecmwf::Ecmwf::Aifs];

/// One run of a model, known by when it starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Run {
    /// In Unix milliseconds, on the hour.
    pub ms: i64,
}

#[allow(dead_code, reason = "the forecast view uses these once it lands")]
impl Run {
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
#[allow(dead_code, reason = "the forecast view uses these once it lands")]
pub trait Model: Sync {
    /// What settings remember it by. Never change it.
    fn id(&self) -> &'static str;

    /// Its short name, such as "HRRR".
    fn name(&self) -> &'static str;

    fn full_name(&self) -> &'static str;

    /// Where it covers, such as "Lower 48 states".
    fn covers(&self) -> &'static str;

    /// From one cell to the next, in kilometres.
    fn cell_km(&self) -> f64;

    /// The words its license needs on show.
    fn credit(&self) -> Option<&'static str> {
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

    /// Whether it has a field at one of its hours. Some come less often than others.
    fn has(&self, _hour: u16, _: Field) -> bool {
        true
    }

    /// How long after a run's start all of it is usually out, in minutes. A run is late well after that.
    fn ready_minutes(&self, run: Run) -> i64;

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

/// Everything in one file that makes up a field.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub pieces: Vec<Piece>,
    /// Another hour's file that the field needs too.
    pub earlier: Option<Earlier>,
}

/// An earlier hour of the same run, whose pieces go to [`picture::assemble`] with this hour's.
#[allow(dead_code, reason = "HRRR needs neither, but other models will")]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Earlier {
    /// This is a total since that hour. The rest is the total up to it, which may need earlier hours in turn.
    Rest(u16),
    /// What the field was at that hour, to see how it changed. It needs no hours before that.
    Before(u16),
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
                let run = Run { ms: 1_798_243_200_000 + *hour as i64 * HOUR_MS };
                assert_eq!(run.hour(), *hour);
                let hours = model.hours(run);
                assert!(hours.first().is_some_and(|first| *first > 0) && hours.is_sorted_by(|a, b| a < b), "{id} has hours out of order");
            }
            assert!(model.hosts().iter().all(|host| host.starts_with("https://") && !host.ends_with('/')));
        }
    }
}
