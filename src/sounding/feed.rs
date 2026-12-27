//! Fetches soundings from NOAA's NOMADS, one at a time and only while someone waits for one.
//!
//! NOMADS asks scripts to leave ten seconds between requests, and shuts out those that ask too often:
//! <https://nomads.ncep.noaa.gov/info.php?page=gribfilter>. A person who clicks around a map can ask as fast as a script.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use super::block::Block;
use super::source::Ask;
use crate::net::Result;
use crate::recovery::{Connection, Woke};

/// From the start of one request to the next.
const APART: Duration = Duration::from_secs(10);
/// How long to leave a server alone that turns requests away.
const SHUT_OUT: Duration = Duration::from_secs(5 * 60);
/// A patch takes about 100 kB. The whole of a model's grid would take 17 MB, and mean something went wrong.
const MOST_BYTES: u64 = 2 << 20;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tell {
    /// What to fetch. `None` ends whatever is under way.
    Want(Option<Ask>),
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
    Here(Ask, Arc<Block>),
    Gone(Ask, Gone),
    /// NOAA can't be reached, and will be tried again.
    Offline,
    /// It answers, but isn't taking requests from here for a while.
    ShutOut,
}

pub fn start(publish: impl Fn(Update) + Send + 'static) -> Sender<Tell> {
    let (tx, tells) = channel();
    std::thread::Builder::new().name("soundings".into()).spawn(move || run(&tells, publish)).expect("spawn the soundings thread");
    tx
}

/// What a reply comes to.
enum Reply {
    Here(Block),
    Gone(Gone),
    ShutOut,
}

/// Makes sense of a status and what came with it.
fn hear(ask: &Ask, status: u16, body: &[u8]) -> Result<Reply> {
    // NOMADS turns down a file that's yet to come with the same status as someone it has shut out. Only the page says which.
    let says = |words: &str| String::from_utf8_lossy(body).contains(words);
    Ok(match status {
        200 => match ask.read(body) {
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

fn run(tells: &Receiver<Tell>, publish: impl Fn(Update)) {
    let mut connection = Connection::unnamed();
    let mut wanted: Option<Ask> = None;
    let mut last: Option<Instant> = None;
    // A failure puts off the next try, whatever is asked for by then.
    let (mut put_off, mut shut_out) = (Instant::now(), Instant::now());
    loop {
        let next = last.map_or(put_off, |at| put_off.max(at + APART)).max(shut_out);
        let left = next.saturating_duration_since(Instant::now());
        let mut heard = Vec::new();
        if let Some(ask) = wanted.filter(|_| left.is_zero()) {
            last = Some(Instant::now());
            // One that's no longer the latest wanted still comes in, since most of the wait is over and it may be wanted again.
            // Closing the panel ends it.
            let reply = connection.client.reply_while(&ask.url(), MOST_BYTES, || {
                heard.extend(tells.try_iter());
                !heard.contains(&Tell::Want(None))
            });
            match reply.and_then(|reply| reply.map(|(status, body)| hear(&ask, status, &body)).transpose()) {
                Ok(Some(Reply::ShutOut)) => {
                    eprintln!("soundings: NOMADS turned a request away");
                    shut_out = Instant::now() + SHUT_OUT;
                    publish(Update::ShutOut);
                }
                Ok(reply) => {
                    connection.worked();
                    wanted = None;
                    match reply {
                        Some(Reply::Here(block)) => publish(Update::Here(ask, Arc::new(block))),
                        Some(Reply::Gone(why)) => publish(Update::Gone(ask, why)),
                        _ => {}
                    }
                }
                Err(error) => {
                    eprintln!("soundings: {error}");
                    put_off = Instant::now() + connection.failed();
                    publish(Update::Offline);
                }
            }
        } else {
            match connection.wait(tells, wanted.map(|_| left)) {
                Woke::Asked(tells) => heard = tells,
                Woke::Slept => heard = vec![Tell::Again],
                Woke::Due => {}
                Woke::Quit => return,
            }
        }
        for tell in heard {
            match tell {
                Tell::Want(ask) => wanted = ask,
                Tell::Again => {
                    connection.reconnect();
                    put_off = Instant::now();
                }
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
        let ask = Ask { maker: Maker::Rap, run: Run::new(0), hour: 3, corner: [34, -98] };
        let heard = |status, body: &str| match hear(&ask, status, body.as_bytes()) {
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
