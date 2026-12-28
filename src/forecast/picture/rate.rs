//! How fast rain and snow fall, worked out from what has fallen in all.

use super::{Picture, add_up, converted};
use crate::forecast::field::{DRY_RATE, Field, Kind};
use crate::forecast::grib::Message;
use crate::forecast::{HOUR_MS, Lead, Part, Run};
use crate::net::Result;

/// A cell with more than this much of one kind is that kind.
const MOSTLY: f32 = 0.8;

/// How much water falls each hour and how much of it is snow, from totals up to the hour. If they started before the step
/// did, the same totals up to its start are taken away.
pub fn assemble(run: Run, lead: Lead, pieces: impl Iterator<Item = Result<(Part, Message)>>) -> Result<Picture> {
    let valid = run.at(lead);
    let mut grid = None;
    let mut totals = Totals::default();
    for piece in pieces {
        let (part, message) = piece?;
        grid.get_or_insert(message.grid);
        totals.add(part, message, valid)?;
    }
    let grid = grid.ok_or("a field with nothing in it")?;
    Ok(Picture::new(Field::Rate, run, lead, grid, totals.codes(valid)?, Vec::new()))
}

/// What the pieces so far come to.
#[derive(Default)]
struct Totals {
    /// What fell, and then how much of it was snow: up to the hour, less what's taken away.
    fell: [Option<Vec<f32>>; 2],
    /// Which of those are in, for the hour and then for the one before.
    have: [[bool; 2]; 2],
    /// From when to when they are, for the hour and then for the one before.
    periods: [Option<[i64; 2]>; 2],
    ice: Vec<Option<Kind>>,
}

impl Totals {
    fn add(&mut self, part: Part, message: Message, valid: i64) -> Result<()> {
        let is_earlier = message.to_ms != valid;
        let (which, convert) = match part {
            Part::Value(convert) => (0, convert),
            Part::Snow(convert) => (1, convert),
            // What falls at the end of the step before says nothing of this one.
            Part::Falling(_) if is_earlier => return Ok(()),
            Part::Falling(what) => {
                self.ice = message.values.into_iter().map(what).collect();
                return Ok(());
            }
            _ => return Err("something else in a rate".into()),
        };
        // The water and the snow must be for the same time.
        let period = [message.from_ms, message.to_ms];
        if *self.periods[is_earlier as usize].get_or_insert(period) != period {
            return Err("a rate in pieces that don't fit together".into());
        }
        if std::mem::replace(&mut self.have[is_earlier as usize][which], true) {
            return Err("a rate with a piece twice".into());
        }
        let sign = if is_earlier { -1.0 } else { 1.0 };
        add_up(&mut self.fell[which], converted(message.values, |value| convert(value) * sign));
        Ok(())
    }

    /// When what's left of the totals begins.
    fn since(&self, valid: i64) -> Result<i64> {
        match self.periods {
            [Some([from, _]), None] => Ok(from),
            [Some([from, _]), Some([same, to])] if from == same && to > from && to < valid => Ok(to),
            _ => Err("a rate without the time it covers".into()),
        }
    }

    fn codes(self, valid: i64) -> Result<Vec<u16>> {
        let hours = (valid - self.since(valid)?) as f32 / HOUR_MS as f32;
        let ([Some(water), Some(snow)], [[true, true], [true, true] | [false, false]]) = (self.fell, self.have) else {
            return Err("a rate with a piece missing".into());
        };
        if hours <= 0.0 {
            return Err("a rate over no time".into());
        }
        let code = |(i, (all, frozen)): (usize, (f32, f32))| {
            let rate = all / hours;
            if rate < DRY_RATE {
                return Field::Rate.code(0.0, None);
            }
            let kind = self.ice.get(i).copied().flatten().unwrap_or_else(|| mostly(frozen / all));
            Field::Rate.code(rate, Some(kind))
        };
        Ok(water.into_iter().zip(snow).enumerate().map(code).collect())
    }
}

/// What falls, going by the share of it that's snow.
fn mostly(snow: f32) -> Kind {
    match snow {
        share if share >= MOSTLY => Kind::Snow,
        share if share > 1.0 - MOSTLY => Kind::Mix,
        _ => Kind::Rain,
    }
}
