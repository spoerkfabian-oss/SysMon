//! Reads the hardware once per second in the background.

use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use sysmon_sensors::{NvidiaWatcher, Reader, Roots, Snapshot};

const INTERVAL: Duration = Duration::from_secs(1);

/// Starts reading. Ends when the receiver is dropped.
pub(crate) fn start(ctx: egui::Context) -> Receiver<Snapshot> {
    let (sender, receiver) = channel();
    thread::spawn(move || {
        let mut source = Source::new();
        while sender.send(source.sample()).is_ok() {
            ctx.request_repaint();
            thread::sleep(INTERVAL);
        }
    });
    receiver
}

/// Two samples for a picture. Loads and speeds need the time between them.
pub(crate) fn two_samples() -> [Snapshot; 2] {
    let mut source = Source::new();
    let first = source.sample();
    thread::sleep(INTERVAL);
    [first, source.sample()]
}

struct Source {
    start: Instant,
    reader: Reader,
    nvidia: NvidiaWatcher,
}

impl Source {
    fn new() -> Self {
        Self {
            start: Instant::now(),
            reader: Reader::new(Roots::default()),
            nvidia: NvidiaWatcher::start(),
        }
    }

    fn sample(&mut self) -> Snapshot {
        let mut snapshot = self.reader.sample(self.start.elapsed());
        snapshot.gpus.extend(self.nvidia.latest());
        snapshot
    }
}
