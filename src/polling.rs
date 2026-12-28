//! Asking a service the same thing every so often, and only while someone is looking.

use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

use crate::net::{Client, Result};
use crate::recovery::{Connection, Woke};
use crate::threads;

/// What a feed should do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Show {
    On,
    /// The view has left. What it held may be dropped after a while.
    Off,
    /// No one is looking. Keep what's held, but fetch no more.
    Paused,
    /// Time or the network was lost: try now, if it's on.
    Again,
}

impl Show {
    pub fn of(on: bool) -> Self {
        if on { Show::On } else { Show::Off }
    }

    pub fn hear(&mut self, ask: Self) {
        if ask != Show::Again {
            *self = ask;
        }
    }
}

/// A service to poll, and what's been had from it so far.
pub trait Poll: Default + 'static {
    type Update;

    /// What its thread and its trouble are called in the log.
    const NAME: &'static str;
    const EVERY: Duration;
    /// How many times longer than the warnings it waits after a failure. Nothing is as pressing as they are.
    const PATIENCE: u32;

    fn connect() -> Connection;

    /// Asks once and publishes what's new, or that nothing can be had. Says whether everything came: what didn't is
    /// worth trying again for sooner.
    fn poll(&mut self, client: &Client, publish: &impl Fn(Self::Update)) -> Result<bool>;
}

/// Starts polling once it's told to show.
pub fn start<P: Poll>(publish: impl Fn(P::Update) + Send + 'static) -> Sender<Show> {
    threads::listen(P::NAME, move |asks| Polling::<P>::new().run(&asks, &publish))
}

struct Polling<P> {
    service: P,
    connection: Connection,
    show: Show,
    /// When everything last came.
    answered: Option<Instant>,
}

impl<P: Poll> Polling<P> {
    fn new() -> Self {
        Self { service: P::default(), connection: P::connect(), show: Show::Off, answered: None }
    }

    fn run(mut self, asks: &Receiver<Show>, publish: &impl Fn(P::Update)) {
        loop {
            let pause = self.step(publish);
            match self.connection.wait(asks, pause) {
                Woke::Asked(asked) => asked.into_iter().for_each(|ask| self.hear(ask)),
                Woke::Slept => self.answered = None,
                Woke::Due => {}
                Woke::Quit => return,
            }
        }
    }

    /// Polls if it's time to, and says how long to wait before the next step.
    fn step(&mut self, publish: &impl Fn(P::Update)) -> Duration {
        if self.show != Show::On {
            return P::EVERY;
        }
        // Turning a layer off and on again doesn't ask any sooner.
        let left = self.left();
        if left.is_zero() { self.poll(publish) } else { left }
    }

    fn left(&self) -> Duration {
        self.answered.map_or(Duration::ZERO, |at| P::EVERY.saturating_sub(at.elapsed()))
    }

    fn poll(&mut self, publish: &impl Fn(P::Update)) -> Duration {
        let whole = self.service.poll(&self.connection.client, publish).unwrap_or_else(|error| {
            eprintln!("{}: {error}", P::NAME);
            false
        });
        if !whole {
            return self.connection.failed() * P::PATIENCE;
        }
        self.answered = Some(Instant::now());
        self.connection.worked();
        P::EVERY
    }

    fn hear(&mut self, ask: Show) {
        if ask == Show::Again {
            self.connection.reconnect();
            self.answered = None;
        }
        self.show.hear(ask);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    /// Answers from a script, one for each time it's asked.
    #[derive(Default)]
    struct Scripted(Vec<Result<bool>>);

    impl Poll for Scripted {
        type Update = ();
        const NAME: &'static str = "scripted";
        const EVERY: Duration = Duration::from_secs(600);
        const PATIENCE: u32 = 4;

        fn connect() -> Connection {
            Connection::new()
        }

        fn poll(&mut self, _: &Client, publish: &impl Fn(())) -> Result<bool> {
            publish(());
            self.0.remove(0)
        }
    }

    fn polling(answers: Vec<Result<bool>>) -> Polling<Scripted> {
        Polling { service: Scripted(answers), show: Show::On, ..Polling::new() }
    }

    #[test]
    fn nothing_is_asked_for_until_it_shows() {
        let mut polling = Polling { show: Show::Paused, ..polling(Vec::new()) };
        assert_eq!(polling.step(&|()| panic!("asked while paused")), Scripted::EVERY);
    }

    #[test]
    fn off_and_on_again_asks_no_sooner() {
        let asked = Cell::new(0);
        let mut polling = polling(vec![Ok(true), Ok(true)]);
        let count = |()| asked.set(asked.get() + 1);
        polling.step(&count);
        [Show::Off, Show::On].into_iter().for_each(|ask| polling.hear(ask));
        assert!(polling.step(&count) > Duration::ZERO && asked.get() == 1);
        polling.hear(Show::Again);
        polling.step(&count);
        assert_eq!(asked.get(), 2, "a lost network is worth asking again for");
    }

    #[test]
    fn a_failure_or_a_missing_part_is_tried_again_sooner_and_then_less_often() {
        let mut polling = polling(vec![Err("no network".into()), Ok(false), Ok(true)]);
        let first = polling.step(&|()| {});
        let second = polling.step(&|()| {});
        assert!(first < second && second < Scripted::EVERY);
        assert_eq!(polling.step(&|()| {}), Scripted::EVERY);
    }
}
