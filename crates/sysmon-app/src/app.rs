//! Connects the state with the window, the scanner and the sensors.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::thread;
use std::time::Duration;

use sysmon_scan::{DuplicateSearch, ScanHandle, Work};
use sysmon_sensors::{Details, Insight, ProcessId, addresses, connections};
use trace_client::zone;

use crate::apps::{self, Apps};
use crate::drives::DriveInfo;
use crate::launch::{self, Launch};
use crate::monitor::{Samples, Wishes};
use crate::package::Source;
use crate::picker;
use crate::services::Service;
use crate::settings::{Settings, Store};
use crate::state::{Action, Connections, Effect, FromPackage, Generation, More, Recording, State};
use crate::table::{self, Saved, Table};
use crate::trace::{Step, Tracer, step};
use crate::ui::{self, Cache};
use crate::users::Account;
use crate::{
    archive, autostart, background, control, dump, files, format, mini, monitor, overlay, package,
    processes, services, shortcut, trash, tray, update, usage, users, warnings,
};

/// How long the last parts of an app may need to end before it is opened again.
const APP_ENDS: Duration = Duration::from_millis(if cfg!(test) { 4 } else { 2000 });
/// How often the numbers of a running scan change on the screen.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(50);
/// The pause before settings that could not be saved are tried again.
const SETTINGS_RETRY: Duration = Duration::from_secs(30);

pub(crate) struct App {
    pub(crate) state: State,
    cache: Cache,
    scan: Option<(Generation, ScanHandle)>,
    duplicates: Option<(Generation, DuplicateSearch)>,
    samples: Option<Samples>,
    drives: Option<Receiver<Vec<DriveInfo>>>,
    /// The open window for choosing a folder.
    picker: Option<Receiver<Option<PathBuf>>>,
    ctx: egui::Context,
    /// What short tasks in the background have found out.
    results: (Sender<Option<Action>>, Receiver<Option<Action>>),
    /// How many of them are running.
    jobs: usize,
    pub(crate) trash_command: Vec<OsString>,
    /// An update that is installed as soon as the program ends.
    waiting: Option<update::Waiting>,
    /// Whether the samples need the running processes.
    wishes: Arc<Wishes>,
    /// The size of the text that the window was told last.
    zoom: f32,
    tracer: Arc<Tracer>,
    /// Where the settings are kept. `None` in tests and pictures.
    store: Option<Arc<Store>>,
    /// Starts the program that warns.
    pub(crate) start_background: fn() -> io::Result<()>,
    /// Starts the small display over other windows.
    pub(crate) start_overlay: fn() -> io::Result<()>,
    /// Opens another window of SysMon, with these options.
    pub(crate) open_window: fn(&[&str]) -> io::Result<()>,
    /// Finds out whether the desktop has a place for icons.
    pub(crate) check_icon: fn() -> io::Result<()>,
    /// Reads and switches the keys that open SysMon.
    pub(crate) shortcut: Shortcut,
    /// Whether the size of the mini window was chosen already.
    sized: bool,
    /// Opens apps and the browser.
    pub(crate) launch: fn(&Launch) -> Result<(), String>,
    /// Whether an app runs right now.
    pub(crate) app_runs: fn(&Apps, &str) -> bool,
    /// Looks for the apps in the menu of the desktop.
    pub(crate) find_apps: fn() -> Apps,
    /// Asks for a place and saves a table there.
    pub(crate) save_table: fn(Table) -> Saved,
    /// Asks for a place and saves the memory of a process there.
    pub(crate) save_dump: SaveDump,
    /// Ends that early.
    pub(crate) stop_dump: Arc<dump::Stop>,
    /// Where the programs are that start after logging in.
    pub(crate) login: Option<autostart::Folders>,
    /// Reads the services of the system.
    pub(crate) find_services: fn() -> Result<Vec<Service>, String>,
    /// Asks who is logged in.
    pub(crate) find_users: fn() -> Vec<Account>,
    /// Where the background program keeps its values.
    pub(crate) archive: Option<PathBuf>,
}

type SaveDump = fn(ProcessId, &str, &dump::Stop) -> Result<Option<PathBuf>, String>;

/// Reads whether the keys open SysMon, and switches that.
type Shortcut = (
    fn() -> Result<bool, String>,
    fn(bool) -> Result<bool, String>,
);

/// Whether this stays true. Parts of an app may need a moment to end after the app itself.
fn stays(runs: impl Fn() -> bool) -> bool {
    for _ in 0..4 {
        if !runs() {
            return false;
        }
        thread::sleep(APP_ENDS / 4);
    }
    runs()
}

/// The smallest useful window.
pub(crate) const LEAST_SIZE: egui::Vec2 = egui::vec2(640.0, 400.0);

impl App {
    pub(crate) fn new(ctx: &egui::Context) -> Self {
        ui::apply(ctx);
        let home = std::env::var_os("HOME").map(PathBuf::from);
        Self {
            state: State::new(home.filter(|home| home.is_absolute())),
            cache: Cache::default(),
            scan: None,
            duplicates: None,
            samples: None,
            drives: None,
            picker: None,
            ctx: ctx.clone(),
            results: channel(),
            jobs: 0,
            trash_command: trash::command(),
            waiting: None,
            wishes: Arc::default(),
            zoom: 1.0,
            tracer: Arc::default(),
            store: None,
            start_background: background::start,
            start_overlay: overlay::start,
            open_window: if cfg!(test) {
                |_| Ok(())
            } else {
                background::spawn
            },
            check_icon: if cfg!(test) { || Ok(()) } else { tray::check },
            // Tests must never change the keys of the desktop.
            shortcut: if cfg!(test) {
                (|| Ok(false), Ok)
            } else {
                (shortcut::is_on, shortcut::switch)
            },
            sized: false,
            app_runs: if cfg!(test) {
                |_, _| false
            } else {
                monitor::runs
            },
            // Tests must never open anything.
            launch: if cfg!(test) {
                |_| Ok(())
            } else {
                launch::launch
            },
            // Tests must not depend on what is installed.
            find_apps: if cfg!(test) {
                Apps::default
            } else {
                apps::find
            },
            save_table: table::save,
            save_dump: dump::save,
            stop_dump: Arc::default(),
            // Tests must never touch the desktop or the services of the user.
            login: if cfg!(test) {
                None
            } else {
                autostart::Folders::find()
            },
            find_services: if cfg!(test) {
                || Ok(Vec::new())
            } else {
                services::list
            },
            find_users: if cfg!(test) { Vec::new } else { users::read },
            // Tests must never touch the values of the user.
            archive: if cfg!(test) { None } else { archive::folder() },
        }
    }

    /// Shows the samples that arrive here.
    pub(crate) fn watch(&mut self, samples: Samples) {
        self.samples = Some(samples);
    }

    /// Shows the drives that arrive here.
    pub(crate) fn watch_drives(&mut self, drives: Receiver<Vec<DriveInfo>>) {
        self.drives = Some(drives);
    }

    /// Loads and keeps the settings in this file, and starts the program that warns.
    pub(crate) fn use_settings(&mut self, file: Option<PathBuf>) {
        let Some(file) = file else {
            return;
        };
        if self.state.administrator {
            // Only looks at them. Files that an administrator writes would be closed to the user, and
            // the parts without a window would have all rights, too.
            let before = self.state.settings;
            self.state.use_settings(Settings::load(&file));
            return self.follow_settings(before);
        }
        if let Some(folder) = self.archive.clone() {
            self.start_job(step!("Delete old values"), move || {
                // Also when no new values are kept. What fails is tried again at the next start.
                let _ = archive::delete_old(&folder, table::now());
                let _ = usage::delete_old(&folder, usage::today());
                None
            });
        }
        let before = self.state.settings;
        self.state.use_settings(Settings::load(&file));
        self.follow_settings(before);
        self.store = Some(Arc::new(Store::new(file)));
        if self.state.settings.needs_background() {
            let start = self.start_background;
            self.start_job(step!("Start the part without a window"), move || {
                // Nobody has asked for it, so a problem is no news. The settings window
                // tells it when something is changed there.
                let _ = start();
                None
            });
        }
        if self.state.settings.overlay.is_some() {
            let start = self.start_overlay;
            self.start_job(step!("Start the small display"), move || {
                let _ = start();
                None
            });
        }
    }

    /// Lets Timesaver measure this window, as far as the settings allow it.
    pub(crate) fn start_tracer(&self) {
        if let Some(store) = &self.store {
            self.tracer.start(Arc::clone(store));
        }
    }

    /// Draws one frame and does what the user wants.
    pub(crate) fn ui(&mut self, ui: &mut egui::Ui) {
        self.news();
        // Bigger text needs a bigger window. Only now, because a new size of the text counts from the
        // next frame on.
        let zoom = self.ctx.zoom_factor();
        if self.zoom != zoom {
            self.zoom = zoom;
            let least = match self.state.mini {
                true => mini::LEAST_SIZE,
                false => LEAST_SIZE,
            };
            let command = egui::ViewportCommand::MinInnerSize(least);
            self.ctx.send_viewport_cmd(command);
        }
        if self.state.mini
            && !self.sized
            && let Some(size) = ui::wanted_size(&self.state)
        {
            self.sized = true;
            // Window managers forget the level of a window that was not on the screen yet.
            let level = mini::level(self.state.settings);
            for command in [
                egui::ViewportCommand::InnerSize(size),
                egui::ViewportCommand::WindowLevel(level),
            ] {
                self.ctx.send_viewport_cmd(command);
            }
        }
        for action in ui::show(&self.state, &mut self.cache, ui) {
            self.act(action);
            ui.ctx().request_repaint();
        }
        if self.scan.is_some() || self.duplicates.is_some() {
            ui.ctx().request_repaint_after(PROGRESS_INTERVAL);
        }
    }

    /// The window is about to be closed. That must not lose a recording.
    pub(crate) fn close_requested(&mut self) {
        if self.state.recording != Recording::Off {
            use egui::ViewportCommand::{CancelClose, Focus, Minimized};
            for command in [CancelClose, Minimized(false), Focus] {
                self.ctx.send_viewport_cmd(command);
            }
            self.act(Action::AskClose);
        }
    }

    /// Tells the monitor what to read and how often.
    pub(crate) fn wishes(&self) -> Arc<Wishes> {
        self.wishes.clone()
    }

    /// Measures the work for Timesaver.
    pub(crate) fn tracer(&self) -> Arc<Tracer> {
        Arc::clone(&self.tracer)
    }

    /// Does what has changed since these settings.
    fn follow_settings(&self, before: Settings) {
        let settings = self.state.settings;
        if settings.system_bar != before.system_bar {
            let command = egui::ViewportCommand::Decorations(settings.system_bar);
            self.ctx.send_viewport_cmd(command);
        }
        if settings.size != before.size {
            self.ctx.set_zoom_factor(f32::from(settings.size) / 100.0);
        }
        if self.state.mini && settings.mini_on_top != before.mini_on_top {
            let command = egui::ViewportCommand::WindowLevel(mini::level(settings));
            self.ctx.send_viewport_cmd(command);
        }
        format::use_fahrenheit(settings.fahrenheit);
        self.wishes.set(
            self.state.shows_processes(),
            !self.state.mini,
            settings.interval,
        );
    }

    pub(crate) fn act(&mut self, action: Action) {
        let before = self.state.settings;
        let effect = self.state.apply(action);
        self.follow_settings(before);
        if let Some(effect) = effect {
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
                self.scan = Some((
                    generation,
                    sysmon_scan::start_on(path, self.measured(step!("Scan"))),
                ));
            }
            Effect::CancelScan => self.scan = None,
            Effect::FindDuplicates(generation, files) => {
                self.duplicates = Some((
                    generation,
                    sysmon_scan::find_duplicates_on(
                        files,
                        self.measured(step!("Look for duplicates")),
                    ),
                ));
            }
            Effect::CancelDuplicates => self.duplicates = None,
            Effect::PickFolder => {
                // Only one window at a time.
                if self.picker.is_none() {
                    self.picker = Some(picker::open(self.ctx.clone()));
                }
            }
            Effect::FindApps => {
                let find = self.find_apps;
                self.start_job(step!("Look for apps"), move || {
                    Some(Action::AppsFound(find()))
                });
            }
            Effect::CopyText(text) => self.ctx.copy_text(text),
            Effect::Launch(what, name) => {
                let (launch, runs) = (self.launch, self.app_runs);
                let apps = self.state.processes.apps.clone();
                self.start_job(step!("Open an app"), move || {
                    // It may have been opened by hand, or open itself again. Twice would be wrong.
                    if let (Launch::App { id, .. }, Some(name)) = (&what, &name)
                        && stays(|| runs(&apps, id))
                    {
                        let text =
                            format!("“{name}” is still running, so it was not opened again.");
                        return Some(Action::Restarted(Ok(text)));
                    }
                    match (launch(&what), name) {
                        (result, None) => Some(Action::ProcessReport(Err(result.err()?))),
                        (Ok(()), Some(name)) => {
                            let text = format!("“{name}” was opened again.");
                            Some(Action::Restarted(Ok(text)))
                        }
                        (Err(problem), Some(_)) => Some(Action::Restarted(Err(problem))),
                    }
                });
            }
            Effect::ShowProgramFile(id, path) => {
                self.start_job(step!("Show in the file manager"), move || {
                    let shown = files::show_program(id, &path);
                    shown
                        .err()
                        .map(|problem| Action::ProcessReport(Err(problem)))
                });
            }
            Effect::ShowInFileManager(path) => {
                self.start_job(step!("Show in the file manager"), move || {
                    files::show(&path).err().map(Action::Problem)
                });
            }
            Effect::CheckTrash(target, path, folder, copies) => {
                let home = self.state.home().map(Path::to_path_buf);
                self.start_job(step!("Check before the trash"), move || {
                    let result = trash::check(&path, folder, home.as_deref());
                    let result = match copies {
                        Some(copies) => result.and_then(|checked| checked.only_with_copy(copies)),
                        None => result,
                    };
                    Some(Action::TrashChecked(target, result))
                });
            }
            Effect::MoveToTrash(target, checked) => {
                let command = self.trash_command.clone();
                self.start_job(step!("Move to the trash"), move || {
                    let outcome = trash::move_there(&checked, &command);
                    Some(Action::TrashDone(target, outcome))
                });
            }
            Effect::EndProcesses(ids, force) => {
                self.start_job(step!("End programs"), move || {
                    Some(Action::ProcessesEnded(processes::end(&ids, force)))
                });
            }
            Effect::ControlProcesses(ids, control) => {
                self.start_job(step!("Control programs"), move || {
                    Some(Action::Controlled(control::control(&ids, &control)))
                });
            }
            Effect::ReadDetails(choice, ids, expert, package) => {
                self.start_job(step!("Read the details of a program"), move || {
                    let details = Details::read(&ids);
                    let insight = expert.then(|| Insight::read(&ids));
                    let program = details.program.clone();
                    let source = program.zip(details.oldest).and_then(|(program, id)| {
                        match package {
                            FromPackage::Later => return None,
                            FromPackage::Known(source) if source.program == program => {
                                return Some(source);
                            }
                            FromPackage::Known(_) | FromPackage::Wanted => {}
                        }
                        Some(Source {
                            text: package::find(id, &program),
                            program,
                        })
                    });
                    let more = More {
                        details,
                        insight,
                        source,
                    };
                    Some(Action::DetailsRead(choice, Box::new(more)))
                })
            }
            Effect::CheckDump(id) => {
                self.start_job(step!("Measure the memory of a program"), move || {
                    Some(Action::DumpChecked(dump::size(id)))
                });
            }
            Effect::SaveDump(id, name) => {
                let (save, stop) = (self.save_dump, Arc::clone(&self.stop_dump));
                self.start_job(
                    step!("Choose a place and save the memory of a program"),
                    move || Some(Action::DumpDone(save(id, &name, &stop))),
                );
            }
            Effect::StopDump => self.stop_dump.stop(),
            Effect::ReadConnections(ids) => self.start_job(step!("Read connections"), move || {
                Some(Action::ConnectionsRead(Connections {
                    addresses: addresses(),
                    connections: connections(&ids),
                }))
            }),
            Effect::ReadLogin => {
                let folders = self.login.clone();
                self.start_job(step!("Read the programs at login"), move || {
                    let entries = folders.map(|folders| autostart::list(&folders));
                    Some(Action::LoginRead(entries.unwrap_or_default()))
                });
            }
            Effect::SwitchLogin(file, on) => {
                let folders = self.login.clone();
                self.start_job(step!("Switch a program at login"), move || {
                    let switch = |folders| autostart::switch(&folders, &file, on);
                    let result = folders.map_or(Ok(()), switch);
                    let result = result.map_err(|e| format!("This could not be changed ({e})."));
                    Some(Action::SystemChanged(result))
                });
            }
            Effect::ReadServices => {
                let find = self.find_services;
                self.start_job(step!("Read the services"), move || {
                    Some(Action::ServicesRead(find()))
                });
            }
            Effect::OrderService(id, order) => {
                self.start_job(step!("Change a service"), move || {
                    Some(Action::SystemChanged(services::order(&id, order)))
                });
            }
            Effect::ReadUsers => {
                let find = self.find_users;
                self.start_job(step!("Read the users"), move || {
                    Some(Action::UsersRead(find()))
                });
            }
            Effect::ReadUsage => {
                let folder = self.archive.clone();
                self.start_job(step!("Load the use per program"), move || {
                    let days = folder.map_or(Vec::new(), |folder| usage::load(&folder));
                    Some(Action::UsageRead(days))
                });
            }
            Effect::SaveSettings(before, after) => {
                let Some(store) = self.store.clone() else {
                    return;
                };
                store.change(before, after);
                self.save_settings(store, false);
            }
            Effect::OpenWindow => self.open(&[]),
            Effect::OpenMini => self.open(&[mini::OPTION]),
            Effect::ReadShortcut => {
                let is_on = self.shortcut.0;
                self.start_job(step!("Read the keys"), move || {
                    Some(Action::ShortcutRead(is_on()))
                });
            }
            Effect::SwitchShortcut(on) => {
                let switch = self.shortcut.1;
                self.start_job(step!("Switch the keys"), move || {
                    Some(Action::ShortcutRead(switch(on)))
                });
            }
            Effect::LoadSettings => {
                if let Some(store) = self.store.clone() {
                    self.start_job(step!("Load the settings"), move || {
                        Some(Action::SettingsLoaded(store.load(), None))
                    });
                }
            }
            Effect::SaveRecording(mut table) => {
                table.set_start(table::now() - monitor::now().as_secs() as i64);
                let save = self.save_table;
                self.start_job(step!("Choose a place and save a recording"), move || {
                    Some(Action::RecordingSaved(save(table)))
                });
            }
            Effect::ExportHistory => {
                let save = self.save_table;
                let folder = self.archive.clone();
                self.start_job(step!("Choose a place and save the last days"), move || {
                    let since = table::now() - archive::DAYS * 24 * 60 * 60;
                    let table = folder.map(|folder| archive::load(&folder, since));
                    let table = table.unwrap_or_default();
                    Some(Action::HistoryExported(if table.is_empty() {
                        Saved::Failed(table, "there are none yet.".into())
                    } else {
                        save(table)
                    }))
                });
            }
            Effect::CloseWindow => self.ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Effect::DeleteHistory => {
                let folder = self.archive.clone();
                self.start_job(step!("Delete the kept values"), move || {
                    let result = folder.map_or(Ok(()), |folder| {
                        archive::delete(&folder).and(usage::delete(&folder))
                    });
                    Some(Action::SettingsReport(match result {
                        Ok(()) => Ok("The kept values are deleted.".into()),
                        Err(error) => Err(format!("They could not be deleted ({error}).")),
                    }))
                });
            }
            Effect::TestWarning => self.start_job(step!("Send a test message"), || {
                Some(Action::SettingsReport(match warnings::test() {
                    true => Ok("Sent. You should see it at the edge of the screen.".into()),
                    false => Err("Your desktop did not accept the message.".into()),
                }))
            }),
            Effect::CheckUpdate(asked, build) => {
                self.start_job(step!("Look for an update"), move || {
                    Some(Action::UpdateChecked(asked, update::check(build)))
                });
            }
            Effect::DownloadUpdate(release) => {
                self.start_job(step!("Download an update"), move || {
                    Some(Action::UpdateDownloaded(update::download(&release)))
                });
            }
            Effect::InstallUpdate(package) => match update::install(package) {
                Ok(waiting) => {
                    self.waiting = Some(waiting);
                    self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Err(error) => {
                    let reason = format!("The update could not be started ({error}).");
                    self.act(Action::UpdateFailed(reason));
                }
            },
        }
    }

    /// Runs long work on a thread of its own, which Timesaver shows under the name of the step.
    fn measured(&self, step: Step) -> impl FnOnce(Work) + use<> {
        let tracer = self.tracer();
        move |work| {
            thread::spawn(move || tracer.measure(step, work));
        }
    }

    /// Opens another window of SysMon.
    fn open(&mut self, options: &'static [&'static str]) {
        let open = self.open_window;
        self.start_job(step!("Open a window"), move || {
            let error = open(options).err()?;
            Some(Action::NotOpened(error.to_string()))
        });
    }

    /// Runs something slow in the background. Timesaver shows it under the name of the step.
    fn start_job(&mut self, step: Step, job: impl FnOnce() -> Option<Action> + Send + 'static) {
        self.jobs += 1;
        let (sender, ctx) = (self.results.0.clone(), self.ctx.clone());
        let tracer = self.tracer();
        thread::spawn(move || {
            let news = tracer.measure(step, job);
            // Nobody listens any more if the program was closed.
            let _ = sender.send(news);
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
    pub(crate) fn finish_jobs(&mut self) {
        while self.jobs > 0 {
            let news = self.results.1.recv().ok().flatten();
            self.finish_job(news);
        }
    }

    /// Saves the settings once more if that failed at least this long ago.
    pub(crate) fn retry_settings(&mut self, pause: Duration) {
        let store = self.store.clone();
        if let Some(store) = store.filter(|store| store.should_retry(pause)) {
            self.save_settings(store, true);
        }
    }

    /// Saves what was changed, `again` if that failed before, and starts what is switched on.
    fn save_settings(&mut self, store: Arc<Store>, again: bool) {
        let (start, start_overlay) = (self.start_background, self.start_overlay);
        let check_icon = self.check_icon;
        self.start_job(step!("Save the settings"), move || {
            let saved = store.save();
            let saved_now = saved.is_ok();
            let settings = store.load();
            // What is switched off reads the settings and ends itself.
            let start_all = || {
                if settings.needs_background() {
                    start().map_err(|error| ("the part without a window", error))?;
                }
                if settings.overlay.is_some() {
                    start_overlay().map_err(|error| ("the small display", error))?;
                }
                // Last, because this only looks and starts nothing.
                if settings.icon {
                    check_icon().map_err(|error| ("the icon beside the clock", error))?;
                }
                Ok(())
            };
            let problem = match saved {
                Err(error) => Some(format!(
                    "This could not be saved ({error}). It counts for this window, and \
                     SysMon tries again."
                )),
                Ok(()) => start_all().err().map(|(part, error)| {
                    format!("Saved, but {part} could not be started ({error}).")
                }),
            };
            match (again, saved_now, problem) {
                // It was told already that this does not work.
                (true, false, _) => None,
                (true, true, None) => Some(Action::SettingsSaved(settings)),
                (.., problem) => Some(Action::SettingsLoaded(settings, problem)),
            }
        });
    }

    /// The program ends. Tries a last time to save what is not saved yet.
    pub(crate) fn save_at_end(&self) {
        if let Some(store) = &self.store {
            let _ = store.save();
        }
    }

    /// Takes over what the background threads have found out.
    pub(crate) fn news(&mut self) {
        zone!("Take over news");
        while let Some(sample) = self.samples.as_ref().and_then(Samples::next) {
            self.act(Action::Sample(Box::new(sample)));
            self.retry_settings(SETTINGS_RETRY);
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
        self.news_of_duplicates();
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

    fn news_of_duplicates(&mut self) {
        let Some((generation, search)) = &self.duplicates else {
            return;
        };
        let generation = *generation;
        let shown = self.state.view.as_ref().map(|view| view.generation);
        if shown != Some(generation) {
            // Another folder is shown now. Dropping the search cancels it.
            self.duplicates = None;
        } else if let Some(found) = search.try_result() {
            self.duplicates = None;
            self.act(Action::DuplicatesFound(generation, found));
        } else {
            let progress = search.progress();
            self.act(Action::DuplicatesProgress(generation, progress));
        }
    }

    /// Waits for the running search for duplicates.
    #[cfg(test)]
    pub(crate) fn finish_duplicates(&mut self) {
        if let Some((generation, search)) = self.duplicates.take() {
            self.act(Action::DuplicatesFound(generation, search.wait()));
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
