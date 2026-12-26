//! Blocking HTTPS for the feed threads.

use std::io::Read;
use std::time::Duration;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// The server was reached, and won't give what was asked for: asking again soon won't help.
pub fn is_refusal(error: &(dyn std::error::Error + Send + Sync + 'static)) -> bool {
    matches!(error.downcast_ref(), Some(ureq::Error::StatusCode(400..500)))
}

#[derive(Clone)]
pub struct Client(ureq::Agent);

impl Client {
    pub fn new() -> Self {
        let config = ureq::Agent::config_builder()
            // Without a way through, find out well before giving up on a slow answer.
            .timeout_resolve(Some(Duration::from_secs(5)))
            .timeout_connect(Some(Duration::from_secs(8)))
            .timeout_global(Some(Duration::from_secs(20)))
            .user_agent(concat!("Doppler/", env!("CARGO_PKG_VERSION"), " (desktop radar viewer)"))
            .max_idle_connections_per_host(16)
            .build();
        Self(config.into())
    }

    pub fn bytes(&self, url: &str) -> Result<Vec<u8>> {
        Ok(self.0.get(url).call()?.body_mut().with_config().limit(32 << 20).read_to_vec()?)
    }

    /// An answer of at most `most` bytes, with its headers.
    pub fn answer(&self, url: &str, most: u64) -> Result<(ureq::http::HeaderMap, Vec<u8>)> {
        let mut answer = self.0.get(url).call()?;
        let body = answer.body_mut().with_config().limit(most).read_to_vec()?;
        Ok((answer.headers().clone(), body))
    }

    /// The file and its tag, or `None` if it's still the one tagged.
    pub fn bytes_unless(&self, url: &str, tag: Option<&str>) -> Result<Option<(Vec<u8>, Option<String>)>> {
        let mut ask = self.0.get(url);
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

    /// A large file, which may take a minute, given up as soon as `wanted` says no.
    pub fn bytes_while(&self, url: &str, mut wanted: impl FnMut() -> bool) -> Result<Option<Vec<u8>>> {
        let mut response = self.0.get(url).config().timeout_global(Some(Duration::from_secs(60))).build().call()?;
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

    pub fn text(&self, url: &str) -> Result<String> {
        Ok(String::from_utf8(self.bytes(url)?)?)
    }
}
