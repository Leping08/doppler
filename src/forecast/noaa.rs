//! What NOAA's models share: buckets on Amazon's servers, and the list of contents beside each file.

use super::{Part, Piece, Run};
use crate::net::Result;

/// The largest message worth fetching, several times any here, so that a bad list can't ask for a whole file.
const MOST_BYTES: u64 = 24 << 20;

/// A line of an `.idx` file, such as `84:51943:d=2026122615:APCP:surface:0-6 hour acc fcst:`.
#[derive(Debug)]
pub struct Line<'a> {
    from: u64,
    to: Option<u64>,
    nth: usize,
    pub name: &'a str,
    pub level: &'a str,
    pub time: Time<'a>,
}

/// When a line's values are for, in hours from the start of the run.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Time<'a> {
    At(u16),
    /// A total (`acc`), extreme (`max` or `min`) or average (`ave`).
    Over { from: u16, to: u16, what: &'a str },
    /// Something this doesn't read, such as minutes.
    Other,
}

impl Line<'_> {
    pub fn is(&self, name: &str, level: &str, time: Time<'_>) -> bool {
        (self.name, self.level, self.time) == (name, level, time)
    }

    pub fn piece(&self, part: Part) -> Piece {
        Piece { from: self.from, to: self.to, nth: self.nth, part }
    }
}

/// Reads a list of contents, which must be whole and for this run.
pub fn lines(contents: &str, run: Run) -> Result<Vec<Line<'_>>> {
    const DAMAGED: &str = "the list of contents is damaged";
    if !contents.ends_with('\n') {
        return Err("the list of contents was cut off".into());
    }
    let date = run.stamp("d=%Y%m%d%H");
    let mut lines: Vec<Line<'_>> = Vec::new();
    for text in contents.lines() {
        let mut parts = text.split(':');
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
        lines.push(Line { from, to: None, nth, name, level, time: read_time(time) });
    }
    if lines.is_empty() || lines.iter().any(|line| line.to.is_some_and(|to| to - line.from > MOST_BYTES)) { Err(DAMAGED.into()) } else { Ok(lines) }
}

/// Such as "anl", "6 hour fcst", "0-6 hour acc fcst" or "0-2 day acc fcst".
fn read_time(text: &str) -> Time<'_> {
    let read = || {
        let mut words = text.split(' ');
        let (span, unit) = (words.next()?, words.next()?);
        let hours = match unit {
            "hour" => 1,
            "day" => 24,
            _ => return None,
        };
        let count = |n: &str| n.parse::<u16>().ok()?.checked_mul(hours);
        Some(match (span.split_once('-'), words.next()?, words.next()) {
            (None, "fcst", None) => Time::At(count(span)?),
            (Some((from, to)), what, Some("fcst")) => Time::Over { from: count(from)?, to: count(to)?, what },
            _ => return None,
        })
    };
    if text == "anl" { Time::At(0) } else { read().unwrap_or(Time::Other) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUN: Run = Run { ms: 1_798_297_200_000 };

    #[test]
    fn times_are_read_in_hours_and_days() {
        assert_eq!(RUN.stamp("d=%Y%m%d%H"), "d=2026122615");
        let over = |from, to, what| Time::Over { from, to, what };
        let known = [
            ("anl", Time::At(0)),
            ("6 hour fcst", Time::At(6)),
            ("5-6 hour max fcst", over(5, 6, "max")),
            ("0-0 day acc fcst", over(0, 0, "acc")),
            ("0-2 day acc fcst", over(0, 48, "acc")),
            ("15 min fcst", Time::Other),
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
    fn a_bad_list_is_refused() {
        let good = "1:0:d=2026122615:REFC:entire atmosphere:6 hour fcst:\n2:500:d=2026122615:CAPE:surface:6 hour fcst:\n";
        assert!(lines(good, RUN).is_ok());
        assert!(lines(good, Run { ms: RUN.ms + 1 + super::super::HOUR_MS }).is_err(), "another run");
        assert!(lines(&good[..good.len() - 9], RUN).is_err(), "cut off");
        assert!(lines(&good.replace(":500:", ":99999999999:"), RUN).is_err(), "too long to be a field");
        assert!(lines(&good.replace(":0:", ":501:"), RUN).is_err(), "out of order");
        assert!(lines("<html>\n", RUN).is_err() && lines("", RUN).is_err() && lines("\n", RUN).is_err());
    }
}
