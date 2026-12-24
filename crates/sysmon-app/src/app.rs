//! Connects the state with the window, the scanner and the sensors.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::thread;
use std::time::Duration;

use sysmon_scan::ScanHandle;
use sysmon_sensors::Snapshot;

use crate::drives::DriveInfo;
use crate::picker;
use crate::state::{Action, Effect, Generation, Installed, State};
use crate::ui::{self, Cache};
use crate::update::{self, Source};
use crate::{files, trash};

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
    /// What short tasks in the background have found out.
    results: (Sender<Option<Action>>, Receiver<Option<Action>>),
    /// How many of them are running.
    jobs: usize,
    pub(crate) trash_command: Vec<OsString>,
    pub(crate) updates: Source,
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
            results: channel(),
            jobs: 0,
            trash_command: trash::command(),
            updates: Source::github(),
        }
    }

    /// Looks for a new version, unless this program was built by hand.
    pub(crate) fn start_updates(&mut self) {
        let Some(build) = update::own_build() else {
            return;
        };
        if self.updates.clean_up(build) {
            let message = "The last update was not installed. You can try it again.";
            self.act(Action::Problem(message.into()));
        }
        let program = std::env::current_exe().unwrap_or_default();
        let package = update::is_package(&program, Path::new("/"));
        self.act(Action::Installed(Installed { build, package }));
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
        self.act(Action::ScanFolder(folder.into()));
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
            Effect::CopyText(text) => self.ctx.copy_text(text),
            Effect::ShowInFileManager(path) => {
                self.start_job(move || files::show(&path).err().map(Action::Problem));
            }
            Effect::CheckTrash(target, path, folder) => {
                let home = self.state.home().map(Path::to_path_buf);
                self.start_job(move || {
                    let result = trash::check(&path, folder, home.as_deref());
                    Some(Action::TrashChecked(target, result))
                });
            }
            Effect::CheckUpdate(build) => {
                let source = self.updates.clone();
                self.start_job(move || {
                    let result = source.newer(build);
                    Some(Action::UpdateChecked(result.map_err(|e| format!("{e:#}"))))
                });
            }
            Effect::DownloadUpdate(release) => {
                let source = self.updates.clone();
                self.start_job(move || {
                    let program = std::env::current_exe().map_err(anyhow::Error::from);
                    let result = program.and_then(|program| {
                        let package = source.download(&release)?;
                        update::install(&package, &program)
                    });
                    Some(match result {
                        Ok(()) => Action::UpdateReady,
                        Err(error) => Action::UpdateFailed(format!("{error:#}")),
                    })
                });
            }
            Effect::OpenDownloadPage => {
                self.start_job(|| files::open_page(update::PAGE).err().map(Action::Problem));
            }
            Effect::Close => {
                let window = egui::ViewportId::ROOT;
                self.ctx
                    .send_viewport_cmd_to(window, egui::ViewportCommand::Close);
            }
            Effect::MoveToTrash(target, checked) => {
                let command = self.trash_command.clone();
                self.start_job(move || {
                    let outcome = trash::move_there(&checked, &command);
                    Some(Action::TrashDone(target, outcome))
                });
            }
        }
    }

    /// Runs something slow in the background.
    fn start_job(&mut self, job: impl FnOnce() -> Option<Action> + Send + 'static) {
        self.jobs += 1;
        let (sender, ctx) = (self.results.0.clone(), self.ctx.clone());
        thread::spawn(move || {
            // Nobody listens any more if the program was closed.
            let _ = sender.send(job());
            ctx.request_repaint();
        });
    }

    fn finish_job(&mut self, news: Option<Action>) {
        self.jobs -= 1;
        if let Some(action) = news {
            self.act(action);
        }
    }

    /// Waits for everything in the background except the scan.
    #[cfg(test)]
    pub(crate) fn finish_jobs(&mut self) {
        while self.jobs > 0 {
            let news = self.results.1.recv().ok().flatten();
            self.finish_job(news);
        }
    }

    /// Takes over what the background threads have found out.
    pub(crate) fn news(&mut self) {
        while let Some(sample) = self.samples.as_ref().and_then(|s| s.try_recv().ok()) {
            self.act(Action::Sample(sample));
        }
        while let Ok(news) = self.results.1.try_recv() {
            self.finish_job(news);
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
