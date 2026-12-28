//! Blocking HTTPS for the feed threads.

use std::io::Read;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::platform;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// The server was reached, and won't give what was asked for: asking again soon won't help.
pub fn is_refusal(error: &(dyn std::error::Error + Send + Sync + 'static)) -> bool {
    matches!(error.downcast_ref(), Some(ureq::Error::StatusCode(400..500)))
}

/// The network or the server is in trouble, so the same request may well work in a while. Anything else that goes wrong
/// is wrong with the file.
pub fn is_passing(error: &(dyn std::error::Error + Send + Sync + 'static)) -> bool {
    match error.downcast_ref::<ureq::Error>() {
        Some(ureq::Error::StatusCode(code)) => matches!(code, 408 | 429 | 500..),
        Some(_) => true,
        None => error.is::<std::io::Error>(),
    }
}

/// The server was reached, and has nothing there.
pub fn is_missing(error: &(dyn std::error::Error + Send + Sync + 'static)) -> bool {
    matches!(error.downcast_ref(), Some(ureq::Error::StatusCode(404 | 410)))
}

/// A file, and how it may be kept.
pub struct Answer {
    /// `None` if it's still the one tagged.
    pub bytes: Option<Vec<u8>>,
    pub tag: Option<String>,
    /// How long it's good for without asking again.
    pub fresh_seconds: Option<u64>,
    /// It mustn't be kept at all.
    pub private: bool,
}

/// Requests under way that nothing may hold up.
static PRESSING: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone)]
pub struct Client {
    agent: ureq::Agent,
    /// Lets every other feed's requests go first.
    patient: bool,
    /// What it calls itself.
    name: &'static str,
}

const NAME: &str = if platform::IS_PHONE {
    concat!("Doppler/", env!("CARGO_PKG_VERSION"), " (phone radar viewer)")
} else {
    concat!("Doppler/", env!("CARGO_PKG_VERSION"), " (desktop radar viewer)")
};

/// Held while a request that others wait for is under way.
struct Turn(bool);

impl Drop for Turn {
    fn drop(&mut self) {
        PRESSING.fetch_sub(self.0 as usize, Ordering::Relaxed);
    }
}

impl Client {
    pub fn new() -> Self {
        Self::called(NAME)
    }

    /// For a service that has no need to know which app is asking.
    pub fn unnamed() -> Self {
        Self::called(if platform::IS_PHONE { "phone weather map" } else { "desktop weather map" })
    }

    fn called(name: &'static str) -> Self {
        let config = ureq::Agent::config_builder()
            // Without a way through, find out well before giving up on a slow answer.
            .timeout_resolve(Some(Duration::from_secs(5)))
            .timeout_connect(Some(Duration::from_secs(8)))
            .timeout_global(Some(Duration::from_secs(20)))
            .user_agent(name)
            .max_idle_connections_per_host(16)
            .build();
        Self { agent: config.into(), patient: false, name }
    }

    /// For pictures under the radar, which are large and can wait for it.
    pub fn patient() -> Self {
        Self { patient: true, ..Self::new() }
    }

    /// Both: it lets the radar go first, and doesn't say which app is asking.
    pub fn patient_unnamed() -> Self {
        Self { patient: true, ..Self::unnamed() }
    }

    /// One just like it with no connections open yet.
    pub fn renewed(&self) -> Self {
        Self { patient: self.patient, ..Self::called(self.name) }
    }

    /// Waits while more pressing requests are under way, though never for long: on a slow connection
    /// there may always be one.
    fn turn(&self) -> Turn {
        const LONGEST: Duration = Duration::from_secs(1);
        if !self.patient {
            PRESSING.fetch_add(1, Ordering::Relaxed);
            return Turn(true);
        }
        let start = Instant::now();
        while PRESSING.load(Ordering::Relaxed) > 0 && start.elapsed() < LONGEST {
            std::thread::sleep(Duration::from_millis(10));
        }
        Turn(false)
    }

    /// Part of a file: `len` bytes from a place in it, or fewer if it ends first.
    pub fn range(&self, url: &str, from: u64, len: usize) -> Result<Vec<u8>> {
        let _turn = self.turn();
        let last = from + (len as u64).max(1) - 1;
        let mut answer = self.agent.get(url).header("Range", format!("bytes={from}-{last}")).call()?;
        let place = answer.headers().get("Content-Range").and_then(|v| v.to_str().ok()).unwrap_or_default();
        // A server may ignore the range and send the whole file.
        if answer.status().as_u16() != 206 || !place.starts_with(&format!("bytes {from}-")) {
            return Err("the server didn't send the part asked for".into());
        }
        Ok(answer.body_mut().with_config().limit(len as u64 + 1).read_to_vec()?)
    }

    /// Part of a file, from one byte up to another or to its end, of at most `most` bytes. It's given up as soon as
    /// `wanted` says no.
    pub fn range_while(&self, url: &str, from: u64, to: Option<u64>, most: u64, mut wanted: impl FnMut() -> bool) -> Result<Option<Vec<u8>>> {
        let _turn = self.turn();
        let to_end = from.saturating_add(most);
        let last = to.unwrap_or(to_end).saturating_sub(1);
        if last < from || last >= to_end {
            return Err(format!("a part of a file from {from} to {last}").into());
        }
        let mut answer =
            self.agent.get(url).header("Range", format!("bytes={from}-{last}")).config().timeout_global(Some(Duration::from_secs(60))).build().call()?;
        let place = answer.headers().get("Content-Range").and_then(|v| v.to_str().ok()).unwrap_or_default();
        // A server may ignore the range and send the whole file.
        if answer.status().as_u16() != 206 || !place.starts_with(&format!("bytes {from}-")) {
            return Err("the server didn't send the part asked for".into());
        }
        let mut body = answer.body_mut().with_config().limit(most + 1).reader();
        let (mut bytes, mut chunk) = (Vec::with_capacity(to.map_or(0, |to| (to - from) as usize)), vec![0; 64 << 10]);
        while wanted() {
            match body.read(&mut chunk)? {
                0 if to.is_some_and(|to| bytes.len() as u64 != to - from) => return Err("a part of a file that was cut off".into()),
                0 => return Ok(Some(bytes)),
                n => bytes.extend_from_slice(&chunk[..n]),
            }
        }
        Ok(None)
    }

    pub fn bytes(&self, url: &str) -> Result<Vec<u8>> {
        let _turn = self.turn();
        Ok(self.agent.get(url).call()?.body_mut().with_config().limit(32 << 20).read_to_vec()?)
    }

    /// An answer of at most `most` bytes, with its headers.
    pub fn answer(&self, url: &str, most: u64) -> Result<(ureq::http::HeaderMap, Vec<u8>)> {
        let _turn = self.turn();
        let mut answer = self.agent.get(url).call()?;
        let body = answer.body_mut().with_config().limit(most).read_to_vec()?;
        Ok((answer.headers().clone(), body))
    }

    /// The file and its tag, or `None` if it's still the one tagged.
    pub fn bytes_unless(&self, url: &str, tag: Option<&str>) -> Result<Option<(Vec<u8>, Option<String>)>> {
        let _turn = self.turn();
        let mut ask = self.agent.get(url);
        if let Some(tag) = tag {
            ask = ask.header("If-None-Match", tag);
        }
        let mut answer = ask.call()?;
        if answer.status().as_u16() == 304 {
            return Ok(None);
        }
        let tag = answer.headers().get("ETag").and_then(|t| t.to_str().ok()).map(str::to_owned);
        Ok(Some((answer.body_mut().with_config().limit(32 << 20).read_to_vec()?, tag)))
    }

    /// As [`Self::bytes_unless`], with what the server says about keeping it.
    pub fn fetch(&self, url: &str, tag: Option<&str>) -> Result<Answer> {
        self.fetch_at_most(url, tag, 32 << 20)
    }

    /// The same for a file that's never larger than this many bytes.
    pub fn fetch_at_most(&self, url: &str, tag: Option<&str>, most: u64) -> Result<Answer> {
        let _turn = self.turn();
        let mut ask = self.agent.get(url);
        if let Some(tag) = tag {
            ask = ask.header("If-None-Match", tag);
        }
        let mut answer = ask.call()?;
        let header = |name: &str| answer.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_owned);
        let (tag, (fresh_seconds, private)) = (header("ETag"), keeping(&header("Cache-Control").unwrap_or_default()));
        let bytes = match answer.status().as_u16() {
            304 => None,
            _ => Some(answer.body_mut().with_config().limit(most).read_to_vec()?),
        };
        Ok(Answer { bytes, tag, fresh_seconds, private })
    }

    pub fn post(&self, url: &str, json: &str) -> Result<Vec<u8>> {
        let _turn = self.turn();
        Ok(self.agent.post(url).header("Content-Type", "application/json").send(json)?.body_mut().with_config().limit(1 << 20).read_to_vec()?)
    }

    /// A large file, which may take a minute, given up as soon as `wanted` says no.
    pub fn bytes_while(&self, url: &str, mut wanted: impl FnMut() -> bool) -> Result<Option<Vec<u8>>> {
        let _turn = self.turn();
        let mut response = self.agent.get(url).config().timeout_global(Some(Duration::from_secs(60))).build().call()?;
        let mut body = response.body_mut().with_config().limit(32 << 20).reader();
        let (mut bytes, mut chunk) = (Vec::new(), vec![0; 64 << 10]);
        while wanted() {
            match body.read(&mut chunk)? {
                0 => return Ok(Some(bytes)),
                n => bytes.extend_from_slice(&chunk[..n]),
            }
        }
        Ok(None)
    }

    /// The status and what came with it, for a service that explains itself on a page. It takes at most `most` bytes, and gives up
    /// as soon as `wanted` says no.
    pub fn reply_while(&self, url: &str, most: u64, mut wanted: impl FnMut() -> bool) -> Result<Option<(u16, Vec<u8>)>> {
        let _turn = self.turn();
        let mut response = self.agent.get(url).config().http_status_as_error(false).timeout_global(Some(Duration::from_secs(45))).build().call()?;
        let status = response.status().as_u16();
        let mut body = response.body_mut().with_config().limit(most).reader();
        let (mut bytes, mut chunk) = (Vec::new(), vec![0; 16 << 10]);
        while wanted() {
            match body.read(&mut chunk)? {
                0 => return Ok(Some((status, bytes))),
                n => bytes.extend_from_slice(&chunk[..n]),
            }
        }
        Ok(None)
    }

    pub fn text(&self, url: &str) -> Result<String> {
        Ok(String::from_utf8(self.bytes(url)?)?)
    }
}

/// How long a Cache-Control header lets a file be used without asking again, and whether it forbids
/// keeping it.
fn keeping(header: &str) -> (Option<u64>, bool) {
    let mut words = header.split(',').map(|w| w.trim().to_ascii_lowercase());
    let private = header.to_ascii_lowercase().contains("no-store");
    (words.find_map(|w| w.strip_prefix("max-age=")?.parse().ok()), private)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_patient_request_waits_for_the_others_but_not_for_ever() {
        let (radar, clouds) = (Client::new(), Client::patient());
        let under_way = radar.turn();
        let start = Instant::now();
        std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(100));
                drop(under_way);
            });
            clouds.turn();
        });
        assert!(start.elapsed() >= Duration::from_millis(90));
        let _stuck = radar.turn();
        let start = Instant::now();
        clouds.turn();
        assert!(start.elapsed() < Duration::from_secs(5));
        let start = Instant::now();
        radar.turn();
        assert!(start.elapsed() < Duration::from_millis(90), "the radar waits for no one");
    }

    #[test]
    fn a_server_says_how_long_its_files_keep() {
        assert_eq!(keeping("public, max-age=86400"), (Some(86400), false));
        assert_eq!(keeping("max-age=60, no-store"), (Some(60), true));
        assert_eq!(keeping(""), (None, false));
    }

    #[test]
    fn an_answer_is_asked_for_compressed_and_without_the_apps_name() {
        use std::io::{BufRead, BufReader, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", server.local_addr().unwrap());
        let heard = std::thread::spawn(move || {
            let (mut stream, _) = server.accept().unwrap();
            let asked: Vec<String> =
                BufReader::new(stream.try_clone().unwrap()).lines().map(|line| line.unwrap().to_lowercase()).take_while(|line| !line.is_empty()).collect();
            let mut body = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            body.write_all(b"warnings").unwrap();
            let body = body.finish().unwrap();
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n", body.len()).unwrap();
            stream.write_all(&body).unwrap();
            asked
        });
        assert_eq!(Client::patient_unnamed().bytes_while(&url, || true).unwrap().unwrap(), b"warnings");
        let asked = heard.join().unwrap();
        assert!(asked.iter().any(|line| line.starts_with("accept-encoding:") && line.contains("gzip")), "{asked:?}");
        assert!(!asked.iter().any(|line| line.contains("doppler")), "{asked:?}");
    }
}
