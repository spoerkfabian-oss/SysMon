//! Reads the hardware in the background, usually once per second.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread;
use std::time::{Duration, Instant};

use rustix::time::{ClockId, clock_gettime};
use sysmon_sensors::{NvidiaWatcher, Reader, Roots, Snapshot};
use trace_client::{frame_mark, zone};

use crate::apps::Apps;
use crate::trace::Traced;

const INTERVAL: Duration = Duration::from_secs(1);
const NVIDIA: Duration = Duration::from_secs(2);
/// So often the processes are read while none are on the screen. Rarely, because it is the most work.
pub(crate) const RARELY: Duration = Duration::from_secs(10);

/// So many samples wait at most for a window that does not take them, for example while the desktop
/// does not draw it. Usually ten minutes.
const MOST_WAITING: usize = 600;

/// The samples that the window has not taken yet, the oldest first.
#[derive(Default)]
pub(crate) struct Samples(Arc<Queue>);

type Queue = Mutex<VecDeque<Snapshot>>;

impl Samples {
    /// The oldest one that waits.
    pub(crate) fn next(&self) -> Option<Snapshot> {
        lock(&self.0).pop_front()
    }

    /// The newest one that waits. All others are dropped.
    pub(crate) fn newest(&self) -> Option<Snapshot> {
        lock(&self.0).drain(..).next_back()
    }
}

fn lock(queue: &Queue) -> MutexGuard<'_, VecDeque<Snapshot>> {
    queue.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Adds a sample. Returns whether anybody still wants one.
fn send(queue: &Weak<Queue>, sample: Snapshot) -> bool {
    let Some(queue) = queue.upgrade() else {
        return false;
    };
    let mut queue = lock(&queue);
    if queue.len() == MOST_WAITING {
        queue.pop_front();
    }
    queue.push_back(sample);
    true
}

/// What the window wants to know, for the thread that reads.
pub(crate) struct Wishes {
    processes: AtomicBool,
    /// Whether they are read from time to time while they are not on the screen.
    rarely: AtomicBool,
    /// Milliseconds between two samples.
    interval: AtomicU16,
}

impl Default for Wishes {
    fn default() -> Self {
        Self {
            processes: AtomicBool::new(false),
            rarely: AtomicBool::new(false),
            interval: AtomicU16::new(1000),
        }
    }
}

impl Wishes {
    /// Whether the processes are read each time, or else from time to time, and the milliseconds between
    /// two samples.
    pub(crate) fn set(&self, processes: bool, rarely: bool, interval: u16) {
        self.rarely.store(rarely, Ordering::Relaxed);
        self.processes.store(processes, Ordering::Relaxed);
        self.interval.store(interval, Ordering::Relaxed);
    }
}

/// Starts reading. Ends when the samples are dropped.
pub(crate) fn start(ctx: egui::Context, wishes: Arc<Wishes>, mut traced: Traced) -> Samples {
    let samples = Samples::default();
    let queue = Arc::downgrade(&samples.0);
    thread::spawn(move || {
        let mut source = Source::new(NVIDIA);
        source.reader.watch_graphics();
        let mut last = None;
        loop {
            let always = wishes.processes.load(Ordering::Relaxed);
            let rarely = wishes.rarely.load(Ordering::Relaxed);
            let due = last.is_none_or(|last: Instant| last.elapsed() >= RARELY);
            source.reader.watch_processes(always || rarely);
            source.reader.skip_processes(!always && !due);
            if always || due {
                last = Some(Instant::now());
            }
            traced.follow();
            let sample = {
                zone!("Read the sensors");
                source.sample()
            };
            frame_mark!("Sensors");
            if !send(&queue, sample) {
                break;
            }
            ctx.request_repaint();
            let interval = wishes.interval.load(Ordering::Relaxed);
            thread::sleep(Duration::from_millis(interval.into()));
        }
    });
    samples
}

/// Two samples for a picture. Loads and speeds need the time between them.
pub(crate) fn two_samples() -> [Snapshot; 2] {
    let mut source = Source::new(NVIDIA);
    source.reader.watch_processes(true);
    source.reader.watch_graphics();
    let first = source.sample();
    thread::sleep(INTERVAL);
    [first, source.sample()]
}

/// Whether any process of this app runs right now.
pub(crate) fn runs(apps: &Apps, id: &str) -> bool {
    let mut reader = Reader::new(Roots::default());
    reader.watch_processes(true);
    let processes = reader.sample(now()).processes;
    processes.iter().any(|process| apps.of(process) == Some(id))
}

/// Time since the computer was started. Also counts standby, so that the graphs have a gap there.
pub(crate) fn now() -> Duration {
    clock_gettime(ClockId::Boottime)
        .try_into()
        .unwrap_or_default()
}

/// Everything that is measured.
pub(crate) struct Source {
    reader: Reader,
    nvidia: NvidiaWatcher,
}

impl Source {
    /// `nvidia` is the time between two questions to NVIDIA's tool.
    pub(crate) fn new(nvidia: Duration) -> Self {
        Self {
            reader: Reader::new(Roots::default()),
            nvidia: NvidiaWatcher::start(nvidia),
        }
    }

    /// For who takes samples less often than every few seconds: the longest time between two of them
    /// that was not standby.
    pub(crate) fn set_pause(&mut self, pause: Duration) {
        self.reader.set_pause(pause);
    }

    /// Whether the next samples have the running programs.
    pub(crate) fn watch_processes(&mut self, watch: bool) {
        self.reader.watch_processes(watch);
    }

    pub(crate) fn sample(&mut self) -> Snapshot {
        let mut snapshot = self.reader.sample(now());
        snapshot.gpus.extend(self.nvidia.latest());
        snapshot
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_very_old_samples_are_dropped_if_nobody_takes_them() {
        let samples = Samples::default();
        let queue = Arc::downgrade(&samples.0);
        let sample = |second: usize| Snapshot {
            time: Duration::from_secs(second as u64),
            ..Snapshot::default()
        };
        for second in 0..MOST_WAITING + 2 {
            assert!(send(&queue, sample(second)));
        }
        assert_eq!(samples.next(), Some(sample(2)));
        assert_eq!(samples.next(), Some(sample(3)));
        assert_eq!(samples.newest(), Some(sample(MOST_WAITING + 1)));
        assert_eq!(samples.next(), None);
        drop(samples);
        assert!(!send(&queue, sample(0)), "nobody wants it any more");
    }
}
