//! Fetches a radar's last hour at one tilt, newest first, and any part of it again when asked.

use std::time::Duration;

use super::{Ask, Bucket, Follow, Publish, Update, Want};
use crate::net::Result;

/// How the past hour of one kind of radar is found and loaded, and what has been loaded so far.
pub trait Past: Default {
    /// What the hour is made of: volumes, or single scans.
    type Part;

    /// How many of them to load in a step.
    const TOGETHER: usize;

    /// Finds those from `from` on that are still to load, the newest last.
    fn look(&self, ask: &Ask, from: u64, bucket: &Bucket) -> Result<Vec<Self::Part>>;

    fn load(&mut self, ask: &Ask, parts: &[Self::Part], bucket: &Bucket, publish: &Publish) -> Result<()>;

    /// Has those from this one on load again.
    fn forget(&mut self, from: u64);
}

pub struct History<P: Past> {
    ask: Ask,
    past: P,
    /// Parts from this one on are wanted.
    from: u64,
    /// Those still to load, the newest last, once they've been looked for.
    left: Option<Vec<P::Part>>,
    pub complete: bool,
    resting: bool,
}

impl<P: Past> History<P> {
    pub fn new(ask: Ask) -> Self {
        Self { ask, past: P::default(), from: 0, left: None, complete: false, resting: ask.want == Want::Nothing }
    }
}

impl<P: Past> Follow for History<P> {
    fn hear(&mut self, ask: Ask) {
        self.resting = ask.want == Want::Nothing;
        match ask.want {
            Want::All => *self = Self::new(ask),
            Want::Since(id) => {
                // An hour that was still loading is still wanted whole.
                self.from = if self.complete { id } else { self.from.min(id) };
                self.past.forget(id);
                (self.left, self.complete) = (None, false);
            }
            // Hearing it has already ended any wait to try again.
            Want::Newest | Want::Nothing => {}
        }
    }

    fn recheck(&mut self) {
        self.left = None;
    }

    fn step(&mut self, bucket: &Bucket, publish: &Publish) -> Result<Option<Duration>> {
        if self.complete || self.resting {
            return Ok(None);
        }
        let mut left = match self.left.take() {
            Some(left) => left,
            None => self.past.look(&self.ask, self.from, bucket)?,
        };
        if left.is_empty() {
            self.complete = true;
            publish(self.ask.site, Update::HistoryDone(self.ask.tilt));
            return Ok(None);
        }
        let newest = left.split_off(left.len().saturating_sub(P::TOGETHER));
        self.past.load(&self.ask, &newest, bucket, publish)?;
        self.left = Some(left);
        Ok(Some(Duration::ZERO))
    }

    fn is_caught_up(&self) -> bool {
        self.complete
    }

    fn failed(&self) -> Update {
        Update::HistoryFailed
    }
}
