//! Connects the state with the window, the scanner and the sensors.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use sysmon_scan::ScanHandle;
use sysmon_sensors::Snapshot;

use crate::drives::DriveInfo;
use crate::picker;
use crate::state::{Action, Effect, Generation, State};
use crate::ui::{self, Cache};

/// How often the numbers of a running scan change on the screen.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(50);

pub(crate) struct App {
    pub(crate) state: State,
    cache: Cache,
    scan: Option<(Generation, ScanHandle)>,
    samples: Option<Receiver<Snapshot>>,
    drives: Option<Receiver<Vec<DriveInfo>>>,
    /// The open window for choosing a folder.
    picker: Option<Receiver<Option<PathBuf>>>,
    ctx: egui::Context,
}

impl App {
    pub(crate) fn new(ctx: &egui::Context) -> Self {
        ui::set_style(ctx);
        let home = std::env::var_os("HOME").map(PathBuf::from);
        Self {
            state: State::new(home.filter(|home| home.is_absolute())),
            cache: Cache::default(),
            scan: None,
            samples: None,
            drives: None,
            picker: None,
            ctx: ctx.clone(),
        }
    }

    /// Shows the samples that arrive here.
    pub(crate) fn watch(&mut self, samples: Receiver<Snapshot>) {
        self.samples = Some(samples);
    }

    /// Shows the drives that arrive here.
    pub(crate) fn watch_drives(&mut self, drives: Receiver<Vec<DriveInfo>>) {
        self.drives = Some(drives);
    }

    /// Draws one frame and does what the user wants.
    pub(crate) fn ui(&mut self, ui: &mut egui::Ui) {
        self.news();
        for action in ui::show(&self.state, &mut self.cache, ui) {
            self.act(action);
            ui.ctx().request_repaint();
        }
        if self.scan.is_some() {
            ui.ctx().request_repaint_after(PROGRESS_INTERVAL);
        }
    }

    pub(crate) fn act(&mut self, action: Action) {
        if let Some(effect) = self.state.apply(action) {
            self.run(effect);
        }
    }

    pub(crate) fn scan(&mut self, folder: &Path) {
        let effect = self.state.start_scan(folder.into());
        self.run(effect);
    }

    fn run(&mut self, effect: Effect) {
        match effect {
            // Dropping the handle of an old scan cancels it.
            Effect::StartScan(generation, path) => {
                self.scan = Some((generation, sysmon_scan::start(path)));
            }
            Effect::CancelScan => self.scan = None,
            Effect::PickFolder => {
                // Only one window at a time.
                if self.picker.is_none() {
                    self.picker = Some(picker::open(self.ctx.clone()));
                }
            }
        }
    }

    /// Takes over what the background threads have found out.
    pub(crate) fn news(&mut self) {
        while let Some(sample) = self.samples.as_ref().and_then(|s| s.try_recv().ok()) {
            self.act(Action::Sample(sample));
        }
        while let Some(drives) = self.drives.as_ref().and_then(|d| d.try_recv().ok()) {
            self.act(Action::Drives(drives));
        }
        match self.picker.as_ref().map(Receiver::try_recv) {
            None | Some(Err(TryRecvError::Empty)) => {}
            Some(answer) => {
                self.picker = None;
                if let Ok(Some(folder)) = answer {
                    self.act(Action::ScanFolder(folder));
                }
            }
        }
        let Some((generation, scan)) = &self.scan else {
            return;
        };
        let (generation, progress) = (*generation, scan.progress());
        if let Some(result) = scan.try_result() {
            self.scan = None;
            self.act(Action::ScanFinished(generation, result));
        } else {
            self.act(Action::ScanProgress(progress));
        }
    }

    /// Waits for the running scan.
    pub(crate) fn finish_scan(&mut self) {
        if let Some((generation, scan)) = self.scan.take() {
            self.act(Action::ScanFinished(generation, scan.wait()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chosen_folder_is_scanned() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = App::new(&egui::Context::default());
        let (sender, receiver) = std::sync::mpsc::channel();
        app.picker = Some(receiver);
        app.news();
        assert!(app.picker.is_some(), "still open");
        sender.send(Some(dir.path().into())).unwrap();
        app.news();
        assert!(app.picker.is_none() && app.scan.is_some());
        assert_eq!(app.state.path, dir.path().to_string_lossy());
    }

    #[test]
    fn closing_the_folder_window_changes_nothing() {
        let mut app = App::new(&egui::Context::default());
        let (sender, receiver) = std::sync::mpsc::channel();
        app.picker = Some(receiver);
        sender.send(None).unwrap();
        app.news();
        assert!(app.picker.is_none() && app.scan.is_none());
    }

    #[test]
    fn cancelling_drops_the_running_scan() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = App::new(&egui::Context::default());
        app.scan(dir.path());
        assert!(app.scan.is_some());
        app.act(Action::CancelScan);
        assert!(app.scan.is_none() && app.state.scanning.is_none());
    }
}
