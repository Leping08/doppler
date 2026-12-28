//! Starting the threads that work beside the window.

use std::sync::mpsc::{self, Receiver, Sender};

/// Starts a thread, which the system's own tools show by this name.
pub fn start(name: impl Into<String>, work: impl FnOnce() + Send + 'static) {
    let name = name.into();
    std::thread::Builder::new().name(name.clone()).spawn(work).unwrap_or_else(|error| panic!("couldn't start the {name} thread: {error}"));
}

/// Starts one that works through what it's asked, and gives what to ask it with.
pub fn listen<T: Send + 'static>(name: impl Into<String>, work: impl FnOnce(Receiver<T>) + Send + 'static) -> Sender<T> {
    let (feed, asks) = mpsc::channel();
    start(name, move || work(asks));
    feed
}
