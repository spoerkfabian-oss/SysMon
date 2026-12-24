//! Watches which drives there are and how full they are, in the background.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use sysmon_scan::{Drive, Space};

const INTERVAL: Duration = Duration::from_secs(5);

/// A drive with what is known about it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DriveInfo {
    pub(crate) drive: Drive,
    /// `None` as long as it has not answered.
    pub(crate) space: Option<Space>,
}

/// Starts to watch. A list arrives whenever something has changed.
pub(crate) fn start(ctx: egui::Context) -> Receiver<Vec<DriveInfo>> {
    let (sender, receiver) = channel();
    thread::spawn(move || {
        let (answers, answered) = channel();
        let mut watcher = Watcher::new(answers, |point| sysmon_scan::space(point).ok());
        let mut before = None;
        loop {
            let mountinfo = std::fs::read("/proc/self/mountinfo").unwrap_or_default();
            watcher.refresh(sysmon_scan::drives(&mountinfo));
            let next = Instant::now() + INTERVAL;
            loop {
                let list = watcher.list();
                if before.as_ref() != Some(&list) {
                    before = Some(list.clone());
                    if sender.send(list).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
                match answered.recv_timeout(next.saturating_duration_since(Instant::now())) {
                    Ok(answer) => watcher.answer(answer),
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        }
    });
    receiver
}

/// The list for a picture. Waits a moment for the drives to answer.
pub(crate) fn once() -> Vec<DriveInfo> {
    const PATIENCE: Duration = Duration::from_secs(1);
    let receiver = start(egui::Context::default());
    let end = Instant::now() + PATIENCE;
    let mut list = Vec::new();
    while let Ok(new) = receiver.recv_timeout(end.saturating_duration_since(Instant::now())) {
        list = new;
        if list.iter().all(|info| info.space.is_some()) {
            break;
        }
    }
    list
}

type Answer = (Drive, Option<Space>);

/// Asks every drive on its own thread, because a dead network drive may never answer.
struct Watcher<F> {
    drives: Vec<Drive>,
    spaces: HashMap<Drive, Space>,
    /// Drives that have not answered yet. They are not asked again.
    waiting: HashSet<Drive>,
    answers: Sender<Answer>,
    ask: F,
}

impl<F: Fn(&Path) -> Option<Space> + Clone + Send + 'static> Watcher<F> {
    fn new(answers: Sender<Answer>, ask: F) -> Self {
        Self {
            drives: Vec::new(),
            spaces: HashMap::new(),
            waiting: HashSet::new(),
            answers,
            ask,
        }
    }

    fn refresh(&mut self, drives: Vec<Drive>) {
        self.spaces.retain(|drive, _| drives.contains(drive));
        for drive in &drives {
            if self.waiting.insert(drive.clone()) {
                let (drive, ask) = (drive.clone(), self.ask.clone());
                let answers = self.answers.clone();
                thread::spawn(move || {
                    let space = ask(&drive.point);
                    // Nobody listens any more if the program ends.
                    let _ = answers.send((drive, space));
                });
            }
        }
        self.drives = drives;
    }

    fn answer(&mut self, (drive, space): Answer) {
        self.waiting.remove(&drive);
        match space {
            Some(space) => self.spaces.insert(drive, space),
            None => self.spaces.remove(&drive),
        };
    }

    fn list(&self) -> Vec<DriveInfo> {
        let info = |drive: &Drive| DriveInfo {
            drive: drive.clone(),
            space: self.spaces.get(drive).copied(),
        };
        self.drives.iter().map(info).collect()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    #[test]
    fn a_drive_that_hangs_delays_no_other_and_is_asked_only_once() {
        let drive = |point: &str| Drive {
            point: point.into(),
            kind: "ext4".into(),
            source: point.into(),
        };
        let space = Space {
            total: 10,
            used: 4,
            available: 6,
            read_only: false,
        };
        let (release, released) = channel::<()>();
        let released = Arc::new(Mutex::new(released));
        let (asked, questions) = channel();
        let (answers, answered) = channel();
        let mut watcher = Watcher::new(answers, move |point: &Path| {
            asked.send(point.to_path_buf()).unwrap();
            if point == Path::new("/dead") {
                let _ = released.lock().unwrap().recv();
            }
            Some(space)
        });
        let drives = vec![drive("/dead"), drive("/good")];
        for _ in 0..2 {
            watcher.refresh(drives.clone());
            let answer = answered.recv().unwrap();
            assert_eq!(answer.0, drives[1]);
            watcher.answer(answer);
        }
        let list = watcher.list();
        assert_eq!((list[0].space, list[1].space), (None, Some(space)));

        drop(release);
        let answer = answered.recv().unwrap();
        watcher.answer(answer);
        assert_eq!(watcher.list()[0].space, Some(space));
        let dead = questions.try_iter().filter(|p| p == Path::new("/dead"));
        assert_eq!(dead.count(), 1);
        watcher.refresh(Vec::new());
        assert!(watcher.list().is_empty());
    }
}
