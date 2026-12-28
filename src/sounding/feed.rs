//! Fetches soundings from NOAA's NOMADS, one at a time and only while someone waits for one.
//!
//! NOMADS asks scripts to leave ten seconds between requests, and shuts out those that ask too often:
//! <https://nomads.ncep.noaa.gov/info.php?page=gribfilter>. A person who clicks around a map can ask as fast as a script.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

use super::block::Block;
use super::source::Want;
use crate::net::Result;
use crate::recovery::{Connection, Woke};
use crate::threads;

/// From the start of one request to the next.
const APART: Duration = Duration::from_secs(10);
/// How long to leave a server alone that turns requests away.
const SHUT_OUT: Duration = Duration::from_secs(5 * 60);
/// A patch takes about 100 kB. The whole of a model's grid would take 17 MB, and mean something went wrong.
const MOST_BYTES: u64 = 2 << 20;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ask {
    /// What to fetch. `None` ends whatever is under way.
    Show(Option<Want>),
    /// The network is back.
    Again,
}

/// Why there's no sounding in an hour's file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gone {
    /// NOAA doesn't have the file: it isn't out yet, or no longer kept.
    Missing,
    Damaged,
}

#[derive(Debug)]
pub enum Update {
    Here(Want, Arc<Block>),
    Gone(Want, Gone),
    /// NOAA can't be reached, and will be tried again.
    Offline,
    /// It answers, but isn't taking requests from here for a while.
    ShutOut,
}

pub fn start(publish: impl Fn(Update) + Send + 'static) -> Sender<Ask> {
    threads::listen("soundings", move |asks| Feed::new().run(&asks, &publish))
}

/// What a reply comes to.
enum Reply {
    Here(Block),
    Gone(Gone),
    ShutOut,
}

/// Makes sense of a status and what came with it.
fn read_reply(want: &Want, status: u16, body: &[u8]) -> Result<Reply> {
    // NOMADS turns down a file that's yet to come with the same status as someone it has shut out. Only the page says which.
    let says = |words: &str| String::from_utf8_lossy(body).contains(words);
    Ok(match status {
        200 => match want.read(body) {
            Ok(block) => Reply::Here(block),
            Err(error) => {
                eprintln!("soundings: {error}");
                Reply::Gone(Gone::Damaged)
            }
        },
        404 | 410 => Reply::Gone(Gone::Missing),
        403 if says("Request for Future Data") || says("Request for Old Data") => Reply::Gone(Gone::Missing),
        403 | 429 => Reply::ShutOut,
        other => return Err(ureq::Error::StatusCode(other).into()),
    })
}

// ---- the feed

struct Feed {
    connection: Connection,
    wanted: Option<Want>,
    /// When the last request started.
    last: Option<Instant>,
    /// A failure puts off the next try until then, whatever is asked for by then.
    put_off: Instant,
    /// Until when to leave the server alone.
    shut_out: Instant,
}

impl Feed {
    fn new() -> Self {
        Self { connection: Connection::unnamed(), wanted: None, last: None, put_off: Instant::now(), shut_out: Instant::now() }
    }

    fn run(mut self, asks: &Receiver<Ask>, publish: &impl Fn(Update)) {
        while let Some(asked) = self.step(asks, publish) {
            asked.into_iter().for_each(|ask| self.hear(ask));
        }
    }

    /// Fetches what's wanted if it's time to, or else waits. Gives what was asked meanwhile, or `None` once no one is left to ask.
    fn step(&mut self, asks: &Receiver<Ask>, publish: &impl Fn(Update)) -> Option<Vec<Ask>> {
        let left = self.left();
        if let Some(want) = self.wanted.filter(|_| left.is_zero()) {
            return Some(self.fetch(want, asks, publish));
        }
        match self.connection.wait(asks, self.wanted.map(|_| left)) {
            Woke::Asked(asked) => Some(asked),
            Woke::Slept => Some(vec![Ask::Again]),
            Woke::Due => Some(Vec::new()),
            Woke::Quit => None,
        }
    }

    /// How long until the next request may start.
    fn left(&self) -> Duration {
        let next = self.last.map_or(self.put_off, |at| self.put_off.max(at + APART)).max(self.shut_out);
        next.saturating_duration_since(Instant::now())
    }

    fn fetch(&mut self, want: Want, asks: &Receiver<Ask>, publish: &impl Fn(Update)) -> Vec<Ask> {
        self.last = Some(Instant::now());
        let mut asked = Vec::new();
        // One that's no longer the latest wanted still comes in, since most of the wait is over and it may be wanted again.
        // Closing the panel ends it.
        let reply = self.connection.client.reply_while(&want.url(), MOST_BYTES, || {
            asked.extend(asks.try_iter());
            !asked.contains(&Ask::Show(None))
        });
        match reply.and_then(|reply| reply.map(|(status, body)| read_reply(&want, status, &body)).transpose()) {
            Ok(Some(Reply::ShutOut)) => self.rest(publish),
            Ok(reply) => self.settle(want, reply, publish),
            Err(error) => {
                eprintln!("soundings: {error}");
                self.put_off = Instant::now() + self.connection.failed();
                publish(Update::Offline);
            }
        }
        asked
    }

    fn rest(&mut self, publish: &impl Fn(Update)) {
        eprintln!("soundings: NOMADS turned a request away");
        self.shut_out = Instant::now() + SHUT_OUT;
        publish(Update::ShutOut);
    }

    /// Nothing more is wanted once there's a reply, or once it was ended before it had all come.
    fn settle(&mut self, want: Want, reply: Option<Reply>, publish: &impl Fn(Update)) {
        self.connection.worked();
        self.wanted = None;
        match reply {
            Some(Reply::Here(block)) => publish(Update::Here(want, Arc::new(block))),
            Some(Reply::Gone(why)) => publish(Update::Gone(want, why)),
            Some(Reply::ShutOut) | None => {}
        }
    }

    fn hear(&mut self, ask: Ask) {
        match ask {
            Ask::Show(wanted) => self.wanted = wanted,
            Ask::Again => {
                self.connection.reconnect();
                self.put_off = Instant::now();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forecast::Run;
    use crate::sounding::source::Maker;

    #[test]
    fn a_file_still_to_come_is_told_from_being_shut_out() {
        let want = Want { maker: Maker::Rap, run: Run::new(0), hour: 3, corner: [34, -98] };
        let heard = |status, body: &str| match read_reply(&want, status, body.as_bytes()) {
            Ok(Reply::Here(_)) => "here",
            Ok(Reply::Gone(Gone::Missing)) => "missing",
            Ok(Reply::Gone(Gone::Damaged)) => "damaged",
            Ok(Reply::ShutOut) => "shut out",
            Err(_) => "trouble",
        };
        // As NOMADS put it on 2026-12-27.
        assert_eq!(heard(403, "<title>Request for Future Data</title>"), "missing");
        assert_eq!(heard(403, "<title>Request for Old Data</title>"), "missing");
        assert_eq!(heard(404, "<title>data file is not present; rap.t05z.awp130pgrbf22.grib2</title>"), "missing");
        assert_eq!(heard(403, "<title>Access Denied</title>"), "shut out");
        assert_eq!(heard(429, ""), "shut out");
        assert_eq!(heard(500, "<title>Internal Server Error</title>"), "trouble");
        assert_eq!(heard(200, "<html>something else</html>"), "damaged");
    }
}
