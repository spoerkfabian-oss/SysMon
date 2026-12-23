//! Connects the state with the window, the scanner and the sensors.

use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::Duration;

use sysmon_scan::ScanHandle;
use sysmon_sensors::Snapshot;

use crate::state::{Action, Effect, Generation, State};
use crate::ui::{self, Cache};

/// How often the numbers of a running scan change on the screen.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(50);

pub(crate) struct App {
    pub(crate) state: State,
    cache: Cache,
    scan: Option<(Generation, ScanHandle)>,
    samples: Option<Receiver<Snapshot>>,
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
        }
    }

    /// Shows the samples that arrive here.
    pub(crate) fn watch(&mut self, samples: Receiver<Snapshot>) {
        self.samples = Some(samples);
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
        // Dropping the handle of an old scan cancels it.
        self.scan = match effect {
            Effect::StartScan(generation, path) => Some((generation, sysmon_scan::start(path))),
            Effect::CancelScan => None,
        };
    }

    /// Takes over what the background threads have found out.
    pub(crate) fn news(&mut self) {
        while let Some(sample) = self.samples.as_ref().and_then(|s| s.try_recv().ok()) {
            self.act(Action::Sample(sample));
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
    fn cancelling_drops_the_running_scan() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = App::new(&egui::Context::default());
        app.scan(dir.path());
        assert!(app.scan.is_some());
        app.act(Action::CancelScan);
        assert!(app.scan.is_none() && app.state.scanning.is_none());
    }
}
