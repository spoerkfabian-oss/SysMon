//! Everything the window shows, and the only place that changes it.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use jiff::civil::Date;
use sysmon_scan::{
    Compared, DuplicateFile, Filter, Found, Kind, NodeId, Progress, ScanError, ScanResult,
    Selection, Shown, Tree, candidates,
};
use sysmon_sensors::{
    Connection, Details, Gpu, GpuId, Insight, Process, ProcessId, Sensor, SensorId, SensorKind,
    Snapshot,
};

use crate::apps::Apps;
use crate::autostart::Entry;
use crate::control::Control;
use crate::drives::DriveInfo;
use crate::handbook::Key;
use crate::heat::has_own_limit;
use crate::history::History;
use crate::launch::Launch;
use crate::package::Source;
use crate::peaks::{Peak, Peaks};
use crate::processes::{Choice, Ended, ProgramKey, Sorting, Uses, must_not_pause, protection};
use crate::services::{Order, Service, ServiceId};
use crate::settings::Settings;
use crate::system::{Period, Section, System};
use crate::table::{self, Saved, Table};
use crate::trash::{Checked, Outcome, Refusal};
use crate::update::{Origin, Package, Release, UpdateError, explain_result};
use crate::usage::Day;
use crate::users::Account;

/// The pages of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tab {
    Disk,
    Hardware,
    /// The running programs.
    Processes,
    Handbook,
}

/// What is open in the handbook.
#[derive(Debug)]
pub(crate) struct HandbookState {
    pub(crate) chapter: Key,
    pub(crate) search: String,
}

/// What the hardware tab shows.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Page {
    /// The most important values of all parts.
    Overview,
    Cpu,
    Memory,
    /// Disks, networks and batteries by their names.
    Disk(String),
    Network(String),
    Gpu(GpuId),
    Battery(String),
    /// All sensors in one list.
    Sensors,
}

/// Counts the scans, so that a late answer of an old one is recognised.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) struct Generation(u64);

/// Something that happened: a click or news from the background.
pub(crate) enum Action {
    SelectTab(Tab),
    /// Shows this part of the computer in the hardware tab.
    SelectPage(Page),
    /// Opens the handbook at this chapter.
    ReadChapter(Key),
    SearchHandbook(String),
    SetPath(String),
    /// Scans the folder in the path field.
    StartScan,
    /// Opens the system's window for choosing a folder.
    PickFolder,
    /// Scans this folder, chosen in that window or in the list of drives.
    ScanFolder(PathBuf),
    CancelScan,
    ScanProgress(Progress),
    ScanFinished(Generation, Result<ScanResult, ScanError>),
    /// Shows the content of this folder.
    ZoomTo(NodeId),
    ZoomUp,
    /// Marks a file in the list and in the treemap.
    Select(NodeId),
    /// Shows or hides the content of a folder in the list.
    ToggleFolder(NodeId),
    /// Shows only a part, or everything.
    SetFilter(Option<Filter>),
    CloseMessage,
    ShowInFileManager(NodeId),
    CopyPath(NodeId),
    /// Something in the background went wrong.
    Problem(String),
    /// Checks a file for the trash and then asks the user.
    AskTrash(NodeId),
    TrashChecked(Target, Result<Checked, Refusal>),
    /// The user said yes.
    ConfirmTrash,
    CancelTrash,
    TrashDone(Target, Outcome),
    /// Forgets the lowest and highest values so far.
    ResetRanges,
    Sample(Box<Snapshot>),
    Drives(Vec<DriveInfo>),
    SortProcesses(Sorting),
    SearchProcesses(String),
    /// Shows or hides the single processes of a program.
    ToggleProgram(ProgramKey),
    SelectProcess(Choice),
    DeselectProcess,
    /// Chooses a program without showing its details, because its menu is opened.
    OpenMenu(Choice),
    /// Shows the details of the chosen program.
    ShowDetails,
    ShowProgramFile,
    CopyOfProgram(Copied),
    /// Looks for the name of the chosen program on the internet.
    SearchProgram,
    CopyText(String),
    SearchWeb(String),
    /// Good news about a program, or else a problem.
    ProcessReport(Result<String, String>),
    /// How opening an app again went.
    Restarted(Result<String, String>),
    /// Which programs are in the list.
    ShowPrograms(Kinds),
    /// Shows who started whom, or the apps and programs.
    ShowTree(bool),
    /// Shows or hides what a process has started.
    ToggleBranch(ProcessId),
    /// Changes the chosen program.
    Control(Control),
    Controlled(Result<(), String>),
    DetailsRead(Choice, Box<More>),
    /// Looks whether the memory of the chosen process can be saved.
    AskDump,
    /// The size in bytes, if it is known without the password, or why it cannot be saved.
    DumpChecked(Result<Option<u64>, String>),
    /// The user said yes.
    ConfirmDump,
    /// Also ends one that is running.
    CancelDump,
    /// The file, or nothing if the user has changed their mind, or a problem.
    DumpDone(Result<Option<PathBuf>, String>),
    ConnectionsRead(Connections),
    /// Chooses what the tab with the processes shows.
    ShowSection(Section),
    LoginRead(Vec<Entry>),
    /// Lets the program of this file start after logging in, or not.
    SwitchLogin(String, bool),
    ServicesRead(Result<Vec<Service>, String>),
    SearchServices(String),
    AskOrder(ServiceId, Order),
    /// The user said yes.
    ConfirmOrder,
    CancelOrder,
    /// A program was switched, or a service was started or stopped.
    SystemChanged(Result<(), String>),
    UsersRead(Vec<Account>),
    UsageRead(Vec<(Date, Day)>),
    ShowPeriod(Period),
    CloseSystemMessage,
    /// Asks the user whether to end what is selected.
    AskEnd,
    /// Asks the user whether to end the chosen app and to open it again.
    AskRestart,
    /// The user said yes.
    ConfirmEnd,
    CancelEnd,
    ProcessesEnded(Ended),
    CloseProcessMessage,
    /// The apps in the menu of the desktop.
    AppsFound(Apps),
    ShowList(Listing),
    FindDuplicates,
    CancelDuplicates,
    DuplicatesProgress(Generation, Compared),
    DuplicatesFound(Generation, Found),
    /// Notes all values from now on.
    StartRecording,
    StopRecording,
    /// Asks again where to save what was recorded.
    SaveRecording,
    DiscardRecording,
    RecordingSaved(Saved),
    /// Saves the values that were kept in the background.
    ExportHistory,
    HistoryExported(Saved),
    /// Shows or hides the graph with this name on this page.
    ShowGraph(Page, &'static str, bool),
    ShowSettings(SettingsGroup),
    /// Asks whether all settings may become as usual, or no longer.
    AskUsual(bool),
    /// Holds the values on the screen, or lets them go on.
    Pause(bool),
    /// Asks the user whether to delete the kept values.
    AskDeleteHistory,
    KeepHistory,
    /// The user said yes.
    DeleteHistory,
    CloseTableMessage,
    /// The window is to be closed, but there is a recording.
    AskClose,
    KeepOpen,
    /// Closes the window without the recording.
    CloseAnyway,
    /// Opens the big window.
    OpenWindow,
    OpenMini,
    /// The window could not be opened, for this reason.
    NotOpened(String),
    /// Whether other windows cannot cover the mini window.
    StayOnTop(bool),
    /// Whether Ctrl+Shift+Esc opens SysMon, or why that cannot be.
    ShortcutRead(Result<bool, String>),
    SwitchShortcut(bool),
    OpenSettings,
    CloseSettings,
    /// The user has switched something on or off.
    ChangeSettings(Settings),
    TestWarning,
    /// What is really in the settings file, and what went wrong.
    SettingsLoaded(Settings, Option<String>),
    /// It failed before, but now it has worked.
    SettingsSaved(Settings),
    /// Good news, or else a problem, for the settings window.
    SettingsReport(Result<String, String>),
    CheckUpdate(Asked),
    UpdateChecked(Asked, Result<Option<Release>, UpdateError>),
    /// Asks the user whether to install the update.
    AskUpdate,
    /// The user said yes.
    ConfirmUpdate,
    CancelUpdate,
    UpdateDownloaded(Result<Package, UpdateError>),
    /// The installation could not be started.
    UpdateFailed(String),
    /// The program was started again after an attempt to install, which ended with this code.
    UpdateEnded(i32),
    CloseUpdateMessage,
}

const ADMINISTRATOR: &str = "SysMon was started as administrator, so it only shows and changes \
     nothing. Open it from the menu of the desktop to use everything.";

impl Action {
    /// Whether this begins to change files, programs or the system, or opens another program.
    fn changes_computer(&self) -> bool {
        matches!(
            self,
            Self::AskTrash(_)
                | Self::AskEnd
                | Self::AskRestart
                | Self::Control(_)
                | Self::AskDump
                | Self::AskOrder(..)
                | Self::SwitchLogin(..)
                | Self::SwitchShortcut(_)
                | Self::ShowInFileManager(_)
                | Self::ShowProgramFile
                | Self::SearchProgram
                | Self::SearchWeb(_)
                | Self::PickFolder
                | Self::StartRecording
                | Self::ExportHistory
                | Self::AskDeleteHistory
                | Self::DeleteHistory
                | Self::TestWarning
                | Self::CheckUpdate(_)
                | Self::AskUpdate
                | Self::ConfirmUpdate
        )
    }
}

/// Addresses and connections of this computer.
#[derive(Debug, PartialEq)]
pub(crate) struct Connections {
    /// By the names of the network devices.
    pub(crate) addresses: Vec<(String, IpAddr)>,
    pub(crate) connections: HashMap<ProcessId, BTreeSet<Connection>>,
}

/// The list of running programs.
#[derive(Default)]
pub(crate) struct ProcessList {
    /// Whether the details of the chosen program are on the screen.
    pub(crate) details_shown: bool,
    /// An app has ended and is being opened again.
    pub(crate) restarting: bool,
    pub(crate) shown: Kinds,
    pub(crate) apps: Arc<Apps>,
    pub(crate) sorting: Sorting,
    pub(crate) search: String,
    /// The programs whose single processes are shown.
    pub(crate) open: HashSet<ProgramKey>,
    pub(crate) selected: Option<Choice>,
    /// Whether it shows who started whom.
    pub(crate) tree: bool,
    /// The processes in the tree whose children are hidden.
    pub(crate) closed: HashSet<ProcessId>,
    /// More about the chosen program.
    pub(crate) details: Option<Details>,
    pub(crate) insight: Option<Insight>,
    /// Which package it comes from.
    pub(crate) source: Option<Source>,
    pub(crate) dump: Option<Dump>,
    /// Whether they are being read.
    reading: bool,
    /// What the chosen program has used since it was chosen.
    pub(crate) history: History,
    /// Whether a program is being changed.
    pub(crate) controlling: bool,
    pub(crate) ending: Option<Ending>,
    /// How the last attempt went: good news, or else a problem.
    pub(crate) message: Option<Result<String, String>>,
}

impl ProcessList {
    /// The name of what is chosen, if any of it still runs.
    pub(crate) fn name(&self, chosen: &[&Process]) -> Option<String> {
        self.name_of(self.selected.as_ref()?, chosen)
    }

    /// The name of the program alone, without numbers.
    fn short_name(&self, chosen: &[&Process]) -> Option<String> {
        match self.selected.as_ref()? {
            choice @ Choice::Program(_) => self.name_of(choice, chosen),
            Choice::One(_) | Choice::Branch(_) => Some(chosen.first()?.name.clone()),
        }
    }

    /// The name of this choice, whose processes are these.
    pub(crate) fn name_of(&self, choice: &Choice, chosen: &[&Process]) -> Option<String> {
        let first = chosen.first()?;
        Some(match choice {
            Choice::Program(ProgramKey::App(id)) => {
                let app = self.apps.get(id);
                app.map_or(&first.name, |app| &app.name).clone()
            }
            Choice::Program(_) => first.name.clone(),
            Choice::One(id) => format!("Process {} of {}", id.pid, first.name),
            Choice::Branch(_) if chosen.len() == 1 => first.name.clone(),
            Choice::Branch(_) => format!("{} and {} below it", first.name, chosen.len() - 1),
        })
    }

    fn select(&mut self, choice: Option<Choice>) {
        if self.selected != choice {
            self.selected = choice;
            self.details = None;
            self.insight = None;
            self.source = None;
            self.history = History::new(self.history.length());
        }
    }
}

/// What was read about the chosen program.
#[derive(Debug, Default)]
pub(crate) struct More {
    pub(crate) details: Details,
    pub(crate) insight: Option<Insight>,
    /// Which package it comes from.
    pub(crate) source: Option<Source>,
}

/// The memory of a process on its way into a file.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Dump {
    pub(crate) name: String,
    pub(crate) id: ProcessId,
    pub(crate) step: DumpStep,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DumpStep {
    Checking,
    /// Waits for the answer of the user. With the size in bytes, or nothing if Linux
    /// will ask for the password.
    Asking(Option<u64>),
    Saving,
}

/// A program that is to be ended.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Ending {
    pub(crate) name: String,
    pub(crate) ids: Vec<ProcessId>,
    /// Whether different programs belong to it.
    pub(crate) mixed: bool,
    /// It did not react, so now it gets no chance to save anything.
    pub(crate) force: bool,
    /// The user has agreed.
    pub(crate) running: bool,
    /// Opens it again afterwards.
    pub(crate) restart: Option<Launch>,
}

/// What is already known about the package of a program.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum FromPackage {
    Known(Source),
    /// It is to be looked for.
    Wanted,
    /// Not yet, because something else is needed sooner.
    Later,
}

/// What can be copied of a program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Copied {
    Name,
    Numbers,
    /// Where its file is.
    Path,
}

/// Which programs are in the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Kinds {
    #[default]
    All,
    Apps,
    /// Everything that is not in the menu of the desktop.
    Background,
}

/// A part of the settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) enum SettingsGroup {
    #[default]
    Look,
    Measuring,
    Warnings,
    Kept,
    Windows,
    Expert,
    Timesaver,
}

/// The settings window.
#[derive(Default)]
pub(crate) struct SettingsWindow {
    /// Good news, or else a problem.
    pub(crate) message: Option<Result<String, String>>,
    pub(crate) group: SettingsGroup,
    /// Whether the user was asked if everything may become as usual.
    pub(crate) asks_usual: bool,
    /// Whether the user was asked if the kept values may be deleted.
    pub(crate) asks_delete: bool,
    /// Whether Ctrl+Shift+Esc opens SysMon, or why that cannot be. `None` until it is known.
    pub(crate) shortcut: Option<Result<bool, String>>,
}

/// Who wants to know whether there is an update.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asked {
    ByUser,
    /// At the start. Says nothing without good news.
    Automatically,
}

/// How far an update is.
#[derive(Debug, PartialEq)]
pub(crate) enum Update {
    None,
    Checking,
    Available(Release),
    /// Waits for the answer of the user.
    Asking(Release),
    Downloading(Release),
    /// Waits until nothing is on its way to the trash.
    Ready(Package),
    /// SysMon closes.
    Installing,
}

/// What the program must do after an action.
#[derive(Debug, PartialEq)]
pub(crate) enum Effect {
    StartScan(Generation, PathBuf),
    CancelScan,
    PickFolder,
    FindApps,
    /// Compares these files of a scan.
    FindDuplicates(Generation, Vec<(NodeId, PathBuf)>),
    CancelDuplicates,
    /// Asks for a place and saves the table there.
    SaveRecording(Table),
    ExportHistory,
    DeleteHistory,
    CloseWindow,
    ShowInFileManager(PathBuf),
    /// Opens something. With the name of an app, the user is told how it went.
    Launch(Launch, Option<String>),
    /// Shows the file of this running program in the file manager.
    ShowProgramFile(ProcessId, PathBuf),
    CopyText(String),
    /// A path, and whether it is a folder.
    /// If it is to go as a duplicate, with all files of its group.
    CheckTrash(Target, PathBuf, bool, Option<Vec<(DuplicateFile, PathBuf)>>),
    MoveToTrash(Target, Checked),
    /// Ends processes, by force or not.
    EndProcesses(Vec<ProcessId>, bool),
    ControlProcesses(Vec<ProcessId>, Control),
    /// With the inside if an expert looks at it, and with what is known already.
    ReadDetails(Choice, Vec<ProcessId>, bool, FromPackage),
    CheckDump(ProcessId),
    /// Asks for a place and saves the memory of this process with this name.
    SaveDump(ProcessId, String),
    StopDump,
    /// The connections of these processes.
    ReadConnections(Vec<ProcessId>),
    ReadLogin,
    SwitchLogin(String, bool),
    ReadServices,
    OrderService(ServiceId, Order),
    ReadUsers,
    ReadUsage,
    /// Saves what is different in the second ones. Another window may have changed the rest.
    SaveSettings(Settings, Settings),
    /// Reads them again, because another window may have changed them.
    LoadSettings,
    OpenWindow,
    OpenMini,
    ReadShortcut,
    SwitchShortcut(bool),
    /// Shows a warning that means nothing.
    TestWarning,
    /// Looks for something newer than this build.
    CheckUpdate(Asked, u32),
    DownloadUpdate(Release),
    /// Installs the update after closing the program.
    InstallUpdate(Package),
}

/// A file or folder of a certain scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Target {
    generation: Generation,
    pub(crate) node: NodeId,
}

/// Something on its way to the trash.
#[derive(Debug)]
pub(crate) struct Trash {
    pub(crate) target: Target,
    pub(crate) step: TrashStep,
}

#[derive(Debug, PartialEq)]
pub(crate) enum TrashStep {
    /// Looks whether it may be moved.
    Checking,
    /// Waits for the answer of the user.
    Asking(Checked),
    Moving,
}

/// Values that are noted after a click.
#[derive(Debug, Default, PartialEq)]
pub(crate) enum Recording {
    #[default]
    Off,
    Running(Table),
    /// Finished, but not saved yet.
    Unsaved(Table),
    /// The window for saving is open.
    Saving,
}

/// A recording ends by itself after a day with one row for each second.
const LONGEST_RECORDING: usize = 24 * 60 * 60;

/// What the list beside the treemap shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Listing {
    /// The content of the folder.
    Folders,
    /// The biggest files anywhere in the folder.
    Largest,
    /// Files of the whole scan with the same content.
    Duplicates,
}

/// How far the search for duplicates is.
#[derive(Debug, PartialEq)]
pub(crate) enum Search {
    NotStarted,
    Running(Compared),
    Done(Found),
}

/// A finished scan and which part of it is shown.
pub(crate) struct View {
    pub(crate) generation: Generation,
    pub(crate) scan: ScanResult,
    pub(crate) folder: NodeId,
    pub(crate) selected: Option<NodeId>,
    pub(crate) listing: Listing,
    pub(crate) duplicates: Search,
    /// The folders whose content is shown in the list.
    pub(crate) open: HashSet<NodeId>,
    /// Grows with every change of `open`, so that finished rows are recognised as old.
    pub(crate) open_changes: u64,
    /// Grows with every change of the scan, so that finished pictures are recognised as old.
    pub(crate) changes: u64,
    pub(crate) filter: Option<Filter>,
    /// What matches the filter.
    selection: Option<Selection>,
}

impl View {
    /// The scan as the filter shows it.
    pub(crate) fn shown(&self) -> Shown<'_> {
        Shown::new(&self.scan.tree, self.selection.as_ref())
    }

    /// Shows this folder. What lies outside of it is not chosen any more.
    fn go_to(&mut self, folder: NodeId) {
        self.folder = folder;
        let tree = &self.scan.tree;
        let inside = |node: &NodeId| *node != folder && tree.contains(folder, *node);
        self.selected = self.selected.filter(inside);
    }

    fn set_filter(&mut self, filter: Option<Filter>) {
        self.filter = filter;
        self.selection = filter.map(|filter| Selection::new(&self.scan.tree, filter));
        self.changes += 1;
    }

    /// Takes out what is no longer there.
    fn remove(&mut self, node: NodeId) {
        let Some(parent) = self.scan.tree.parent(node) else {
            return;
        };
        if !self.scan.remove(node) {
            return;
        }
        let tree = &self.scan.tree;
        if tree.contains(node, self.folder) {
            self.folder = parent;
        }
        self.selected = self.selected.filter(|id| !tree.contains(node, *id));
        self.open.retain(|id| !tree.contains(node, *id));
        if let Search::Done(found) = &mut self.duplicates {
            clean(found, tree);
        }
        self.set_filter(self.filter);
    }
}

/// What is left to save, and what to tell the user.
fn table_news(saved: Saved) -> (Option<Table>, Option<Result<String, String>>) {
    match saved {
        Saved::Yes(path) => (None, Some(Ok(format!("Saved as {}", path.display())))),
        Saved::Cancelled(table) => (Some(table), None),
        Saved::Failed(table, reason) => {
            let problem = format!("The values could not be saved: {reason}");
            (Some(table), Some(Err(problem)))
        }
    }
}

/// Takes out files that are gone, and then files that are the only ones left.
fn clean(found: &mut Found, tree: &Tree) {
    for group in &mut found.groups {
        group.files.retain(|file| !tree.removed(file.node));
    }
    found.groups.retain(|group| group.files.len() > 1);
}

/// The lowest and the highest value since the start or the last reset.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Range {
    pub(crate) min: f64,
    pub(crate) max: f64,
}

pub(crate) struct State {
    /// Whether SysMon was started as administrator, for example with `sudo`. Then it changes nothing,
    /// because all programs and files of the system would count as those of the user.
    pub(crate) administrator: bool,
    /// Whether this is the mini window.
    pub(crate) mini: bool,
    /// Whether the desktop lets the mini window stay on top.
    pub(crate) can_stay_on_top: bool,
    pub(crate) tab: Tab,
    pub(crate) page: Page,
    /// The text in the path field.
    pub(crate) path: String,
    /// The folder behind `path`, whose name may not be valid text. `None` after typing.
    exact_path: Option<PathBuf>,
    /// The running scan.
    pub(crate) scanning: Option<Progress>,
    pub(crate) view: Option<View>,
    /// A problem.
    pub(crate) message: Option<String>,
    /// Good news.
    pub(crate) notice: Option<String>,
    pub(crate) trash: Option<Trash>,
    pub(crate) processes: ProcessList,
    pub(crate) system: System,
    peaks: Peaks,
    /// The programs that suddenly used more. Only found anew with new values, because it takes too
    /// long for every picture of the window.
    pub(crate) found_peaks: Vec<Peak>,
    /// Only read while a network page is open.
    pub(crate) connections: Option<Connections>,
    /// When the last reading of them was started, and whether it is still running.
    connections_asked: (Option<Duration>, bool),
    pub(crate) handbook: HandbookState,
    pub(crate) settings: Settings,
    /// Whether the values on the screen stand still.
    pub(crate) paused: bool,
    /// The settings window, if it is open.
    pub(crate) settings_window: Option<SettingsWindow>,
    pub(crate) update: Update,
    /// News about updates: good news, or else a problem.
    pub(crate) update_message: Option<Result<String, String>>,
    pub(crate) origin: Origin,
    pub(crate) snapshot: Option<Snapshot>,
    pub(crate) drives: Vec<DriveInfo>,
    ranges: HashMap<SensorId, Range>,
    pub(crate) history: History,
    pub(crate) recording: Recording,
    /// Whether the user is asked if the window may be closed without saving the recording.
    pub(crate) closing: bool,
    /// Whether the kept values are being saved.
    pub(crate) exporting: bool,
    /// News about saved values: good news, or else a problem.
    pub(crate) table_message: Option<Result<String, String>>,
    generation: Generation,
    home: Option<PathBuf>,
}

impl State {
    pub(crate) fn new(home: Option<PathBuf>) -> Self {
        let path = home.as_deref().unwrap_or(Path::new("/"));
        Self {
            administrator: false,
            mini: false,
            can_stay_on_top: true,
            tab: Tab::Disk,
            page: Page::Overview,
            path: path.to_string_lossy().into_owned(),
            exact_path: None,
            scanning: None,
            view: None,
            message: None,
            notice: None,
            trash: None,
            processes: ProcessList::default(),
            system: System::default(),
            peaks: Peaks::default(),
            found_peaks: Vec::new(),
            connections: None,
            connections_asked: (None, false),
            handbook: HandbookState {
                chapter: "start",
                search: String::new(),
            },
            settings: Settings::default(),
            paused: false,
            settings_window: None,
            update: Update::None,
            update_message: None,
            origin: Origin::Local,
            snapshot: None,
            drives: Vec::new(),
            ranges: HashMap::new(),
            history: History::default(),
            recording: Recording::Off,
            closing: false,
            exporting: false,
            table_message: None,
            generation: Generation::default(),
            home,
        }
    }

    /// From now on SysMon only shows, and says why.
    pub(crate) fn only_show(&mut self) {
        self.administrator = true;
        self.table_message = Some(Err(ADMINISTRATOR.into()));
    }

    /// Changes the state. Returns what must be done outside of it.
    pub(crate) fn apply(&mut self, action: Action) -> Option<Effect> {
        if self.administrator && action.changes_computer() {
            self.tell_of_settings(Err(ADMINISTRATOR.into()));
            return None;
        }
        let effect = self.change(action);
        effect.or_else(|| self.install_update())
    }

    /// Installs a finished download, but never while something is moved to the trash or a recording
    /// is not saved.
    fn install_update(&mut self) -> Option<Effect> {
        if self.trash.is_some() || self.recording != Recording::Off {
            return None;
        }
        match std::mem::replace(&mut self.update, Update::Installing) {
            Update::Ready(package) => Some(Effect::InstallUpdate(package)),
            other => {
                self.update = other;
                None
            }
        }
    }

    fn check_update(&mut self, asked: Asked) -> Option<Effect> {
        if self.update != Update::None {
            return None;
        }
        let hint = match self.origin {
            Origin::Package(build) => {
                self.update = Update::Checking;
                self.update_message = None;
                return Some(Effect::CheckUpdate(asked, build));
            }
            Origin::Folder => {
                "This copy does not update itself. Install the .deb package from SysMon's page on \
                 GitHub to get updates."
            }
            Origin::Local => "This copy was built by hand and does not update itself.",
        };
        if asked == Asked::ByUser {
            self.update_message = Some(Err(hint.into()));
        }
        None
    }

    fn change(&mut self, action: Action) -> Option<Effect> {
        match action {
            Action::SelectTab(tab) => {
                self.forget_marked();
                self.tab = tab;
                self.go_on();
                self.find_peaks();
                if tab == Tab::Processes && self.system.section != Section::Programs {
                    return self.system.read();
                }
                // Every time, because apps are installed and removed.
                return self.shows_processes().then_some(Effect::FindApps);
            }
            Action::AppsFound(apps) => {
                self.processes.apps = Arc::new(apps);
                self.find_peaks();
            }
            Action::ReadChapter(chapter) => {
                self.tab = Tab::Handbook;
                self.handbook.chapter = chapter;
            }
            Action::SearchHandbook(text) => self.handbook.search = text,
            Action::SelectPage(page) => {
                self.page = page;
                self.go_on();
                return self.shows_processes().then_some(Effect::FindApps);
            }
            Action::SetPath(path) => {
                self.path = path;
                self.exact_path = None;
            }
            Action::StartScan => {
                let path = self.typed_path();
                return self.start_scan(path);
            }
            Action::PickFolder => return Some(Effect::PickFolder),
            Action::ScanFolder(path) => return self.start_scan(path),
            Action::CancelScan => {
                self.scanning = None;
                // An answer that is already on its way is out of date now.
                self.generation.0 += 1;
                return Some(Effect::CancelScan);
            }
            Action::ScanProgress(progress) => {
                if let Some(scanning) = &mut self.scanning {
                    *scanning = progress;
                }
            }
            Action::ScanFinished(generation, result) if generation == self.generation => {
                self.scanning = None;
                match result {
                    Ok(scan) => {
                        self.view = Some(View {
                            generation,
                            scan,
                            folder: Tree::ROOT,
                            selected: None,
                            listing: Listing::Folders,
                            duplicates: Search::NotStarted,
                            open: HashSet::new(),
                            open_changes: 0,
                            changes: 0,
                            filter: None,
                            selection: None,
                        });
                    }
                    Err(ScanError::Cancelled) => {}
                    Err(error) => self.message = Some(explain(&error)),
                }
            }
            Action::ScanFinished(..) => {}
            Action::ZoomTo(folder) => {
                if let Some(view) = &mut self.view
                    && view.scan.tree.kind(folder) == Kind::Folder
                {
                    view.go_to(folder);
                }
            }
            Action::ZoomUp => {
                if let Some(view) = &mut self.view
                    && let Some(parent) = view.scan.tree.parent(view.folder)
                {
                    view.go_to(parent);
                }
            }
            Action::Select(node) => {
                if let Some(view) = &mut self.view {
                    view.selected = Some(node);
                }
            }
            Action::ToggleFolder(folder) => {
                if let Some(view) = &mut self.view {
                    if !view.open.remove(&folder) {
                        view.open.insert(folder);
                    }
                    view.open_changes += 1;
                }
            }
            Action::SetFilter(filter) => {
                if let Some(view) = &mut self.view {
                    view.set_filter(filter);
                    view.selected = None;
                }
            }
            Action::CloseMessage => {
                self.message = None;
                self.notice = None;
            }
            Action::ShowInFileManager(node) => {
                let tree = &self.view.as_ref()?.scan.tree;
                return Some(Effect::ShowInFileManager(tree.path(node)));
            }
            Action::CopyPath(node) => {
                let path = self.view.as_ref()?.scan.tree.path(node);
                return Some(Effect::CopyText(path.to_str()?.into()));
            }
            Action::Problem(message) => self.message = Some(message),
            Action::AskTrash(node) => return self.ask_trash(node),
            Action::TrashChecked(target, result) => {
                let step = self.trash.as_mut().filter(|trash| trash.target == target);
                let trash = step.filter(|trash| trash.step == TrashStep::Checking)?;
                match result {
                    Ok(checked) => trash.step = TrashStep::Asking(checked),
                    Err(refusal) => self.trash_refused(target, refusal),
                }
            }
            Action::ConfirmTrash => {
                let trash = self.trash.as_mut()?;
                match std::mem::replace(&mut trash.step, TrashStep::Moving) {
                    TrashStep::Asking(checked) => {
                        return Some(Effect::MoveToTrash(trash.target, checked));
                    }
                    other => trash.step = other,
                }
            }
            Action::CancelTrash => {
                self.trash.take_if(|trash| trash.step != TrashStep::Moving);
            }
            Action::TrashDone(target, outcome) => {
                let current = self.trash.as_ref()?;
                if current.target != target || current.step != TrashStep::Moving {
                    return None;
                }
                match outcome {
                    Outcome::Moved => {
                        let name = self.name(target.node);
                        self.notice = Some(format!(
                            "“{name}” is now in the trash. The space only becomes free when you \
                             empty the trash."
                        ));
                        self.remove(target);
                        self.trash = None;
                    }
                    Outcome::Gone => {
                        let name = self.name(target.node);
                        self.message = Some(format!(
                            "“{name}” is gone, but there was an error while moving it. Look in \
                             the trash."
                        ));
                        self.remove(target);
                        self.trash = None;
                    }
                    Outcome::Refused(refusal) => self.trash_refused(target, refusal),
                    Outcome::Failed(reason) => {
                        let name = self.name(target.node);
                        self.message = Some(format!(
                            "“{name}” could not be moved to the trash and was not deleted. \
                             {reason}"
                        ));
                        self.trash = None;
                    }
                }
            }
            Action::Drives(drives) => self.drives = drives,
            Action::SortProcesses(sorting) => self.processes.sorting = sorting,
            Action::SearchProcesses(text) => {
                self.processes.search = text;
                // It may be hidden now, and nobody should end what they do not see.
                self.processes.select(None);
            }
            Action::ToggleProgram(key) => {
                if !self.processes.open.remove(&key) {
                    self.processes.open.insert(key);
                } else if matches!(self.processes.selected, Some(Choice::One(_))) {
                    self.processes.select(None);
                }
            }
            Action::SelectProcess(choice) => {
                self.processes.select(Some(choice));
                self.processes.details_shown = true;
                self.note_program();
                return self.read_details();
            }
            Action::DeselectProcess => self.processes.select(None),
            Action::OpenMenu(choice) => {
                let list = &mut self.processes;
                // If the details are open, they follow.
                list.details_shown &= list.selected.is_some();
                list.select(Some(choice));
                self.note_program();
                // Also in the other tab, because the menu needs some of it.
                return self.read_chosen();
            }
            Action::ShowDetails => {
                let list = &mut self.processes;
                list.details_shown = true;
                if !self.shows_programs() {
                    // The line must be in the list.
                    let list = &mut self.processes;
                    list.search.clear();
                    list.shown = Kinds::All;
                    list.tree = false;
                    self.system.section = Section::Programs;
                    self.tab = Tab::Processes;
                }
                return self.read_details();
            }
            Action::ShowProgramFile => {
                let details = self.processes.details.as_ref()?;
                let (id, path) = (details.oldest?, details.program.clone()?);
                return Some(Effect::ShowProgramFile(id, path));
            }
            Action::CopyOfProgram(copied) => {
                let chosen = self.chosen();
                let text = match copied {
                    Copied::Name => self.processes.short_name(&chosen)?,
                    Copied::Numbers => {
                        let numbers = chosen.iter().map(|process| process.id.pid.to_string());
                        numbers.collect::<Vec<_>>().join(" ")
                    }
                    Copied::Path => {
                        let path = self.processes.details.as_ref()?.program.as_ref()?;
                        path.to_string_lossy().into_owned()
                    }
                };
                return Some(Effect::CopyText(text));
            }
            Action::SearchProgram => {
                let name = self.processes.short_name(&self.chosen())?;
                return Some(Effect::Launch(Launch::Search(name), None));
            }
            Action::CopyText(text) => return Some(Effect::CopyText(text)),
            Action::SearchWeb(text) => return Some(Effect::Launch(Launch::Search(text), None)),
            Action::ProcessReport(report) => self.processes.message = Some(report),
            Action::Restarted(report) => {
                self.processes.restarting = false;
                self.processes.message = Some(report);
            }
            Action::ShowPrograms(shown) => {
                self.processes.shown = shown;
                // It may be hidden now.
                self.processes.select(None);
            }
            Action::ShowTree(tree) => {
                self.processes.tree = tree;
                // A line of the other list.
                self.processes.select(None);
            }
            Action::ToggleBranch(id) => {
                let list = &mut self.processes;
                if !list.closed.remove(&id) {
                    list.closed.insert(id);
                }
                // It may be hidden now, and a closed line means more than an open one.
                list.select(None);
            }
            Action::Control(control) => {
                self.paused = false;
                let chosen = self.chosen();
                let forbidden = protection(&chosen).is_some()
                    || control == Control::Pause && must_not_pause(&chosen);
                if chosen.is_empty() || self.processes.controlling || forbidden {
                    return None;
                }
                let ids = chosen.iter().map(|process| process.id).collect();
                self.processes.controlling = true;
                self.processes.message = None;
                return Some(Effect::ControlProcesses(ids, control));
            }
            Action::Controlled(result) => {
                self.processes.controlling = false;
                self.processes.message = result.err().map(Err);
                return self.read_details();
            }
            Action::DetailsRead(choice, details) => {
                self.processes.reading = false;
                if self.processes.selected.as_ref() == Some(&choice) {
                    let list = &mut self.processes;
                    // Looking for the package takes longer, so it comes after the first answer.
                    let first = list.details.is_none() && details.details.program.is_some();
                    list.details = Some(details.details);
                    list.source = details.source;
                    let before = list.insight.take();
                    list.insight = details.insight;
                    if let (Some(insight), Some(before)) = (&mut list.insight, &before) {
                        insight.compare(before);
                    }
                    if first && list.source.is_none() {
                        return self.read_chosen();
                    }
                } else {
                    // Meanwhile something else was chosen.
                    return self.read_chosen();
                }
            }
            Action::AskDump => {
                let chosen = self.chosen();
                let &[process] = chosen.as_slice() else {
                    return None;
                };
                let (id, name) = (process.id, process.name.clone());
                if !self.settings.expert || self.processes.dump.is_some() {
                    return None;
                }
                self.processes.message = None;
                let step = DumpStep::Checking;
                self.processes.dump = Some(Dump { name, id, step });
                return Some(Effect::CheckDump(id));
            }
            Action::DumpChecked(size) => {
                let dump = self.processes.dump.as_mut()?;
                match size {
                    Ok(size) => dump.step = DumpStep::Asking(size),
                    Err(problem) => {
                        self.processes.dump = None;
                        self.processes.message = Some(Err(problem));
                    }
                }
            }
            Action::ConfirmDump => {
                let dump = self.processes.dump.as_mut()?;
                if !matches!(dump.step, DumpStep::Asking(_)) {
                    return None;
                }
                dump.step = DumpStep::Saving;
                return Some(Effect::SaveDump(dump.id, dump.name.clone()));
            }
            Action::CancelDump => match self.processes.dump.as_ref()?.step {
                DumpStep::Saving => return Some(Effect::StopDump),
                DumpStep::Asking(_) => self.processes.dump = None,
                DumpStep::Checking => {}
            },
            Action::DumpDone(result) => {
                self.processes.dump = None;
                self.processes.message = match result {
                    Ok(Some(path)) => Some(Ok(format!("Saved as {}", path.display()))),
                    Ok(None) => None,
                    Err(problem) => Some(Err(problem)),
                };
            }
            Action::AskEnd => self.ask_end(),
            Action::AskRestart => self.ask_restart(),
            Action::ConfirmEnd => {
                self.paused = false;
                let ending = self.processes.ending.as_mut().filter(|e| !e.running)?;
                ending.running = true;
                return Some(Effect::EndProcesses(ending.ids.clone(), ending.force));
            }
            Action::CancelEnd => {
                self.processes.ending.take_if(|ending| !ending.running);
            }
            Action::ProcessesEnded(ended) => return self.processes_ended(ended),
            Action::CloseProcessMessage => self.processes.message = None,
            Action::ConnectionsRead(connections) => {
                self.connections = Some(connections);
                self.connections_asked.1 = false;
            }
            Action::ShowSection(section) => {
                self.forget_marked();
                let effect = self.system.show(section);
                self.go_on();
                self.find_peaks();
                // The apps may never have been looked for.
                let apps = matches!(section, Section::Programs | Section::Peaks);
                return effect.or_else(|| apps.then_some(Effect::FindApps));
            }
            Action::LoginRead(entries) => {
                self.system.login = Some(entries);
                return self.system.arrived();
            }
            Action::SwitchLogin(file, on) => return self.system.switch(file, on),
            Action::ServicesRead(services) => {
                self.system.services = Some(services);
                return self.system.arrived();
            }
            Action::UsersRead(accounts) => {
                self.system.accounts = accounts;
                return self.system.arrived();
            }
            Action::UsageRead(days) => {
                self.system.usage = Some(days);
                return self.system.arrived();
            }
            Action::ShowPeriod(period) => self.system.period = period,
            Action::SearchServices(text) => self.system.search = text,
            Action::AskOrder(id, order) => self.system.ask(&id, order),
            Action::ConfirmOrder => return self.system.confirm(),
            Action::CancelOrder => self.system.asking = None,
            Action::SystemChanged(result) => return self.system.done(result),
            Action::CloseSystemMessage => self.system.message = None,
            Action::ShowList(listing) => {
                if let Some(view) = &mut self.view {
                    view.listing = listing;
                    view.selected = None;
                }
            }
            Action::FindDuplicates => {
                let view = self.view.as_mut()?;
                if matches!(view.duplicates, Search::Running(_)) {
                    return None;
                }
                view.duplicates = Search::Running(Compared::default());
                let files = candidates(&view.scan.tree);
                return Some(Effect::FindDuplicates(view.generation, files));
            }
            Action::CancelDuplicates => {
                if let Some(view) = &mut self.view {
                    view.duplicates = Search::NotStarted;
                }
                return Some(Effect::CancelDuplicates);
            }
            Action::DuplicatesProgress(generation, progress) => {
                if let Some(view) = self.view.as_mut().filter(|v| v.generation == generation)
                    && let Search::Running(old) = &mut view.duplicates
                {
                    *old = progress;
                }
            }
            Action::DuplicatesFound(generation, mut found) => {
                if let Some(view) = self.view.as_mut().filter(|v| v.generation == generation) {
                    // Something may have been moved to the trash in the meantime.
                    clean(&mut found, &view.scan.tree);
                    view.duplicates = Search::Done(found);
                    view.changes += 1;
                }
            }
            Action::StartRecording => {
                if self.recording == Recording::Off {
                    self.recording = Recording::Running(Table::default());
                    self.table_message = None;
                }
            }
            Action::StopRecording | Action::SaveRecording => {
                match std::mem::take(&mut self.recording) {
                    Recording::Running(table) if table.is_empty() => {}
                    Recording::Running(table) | Recording::Unsaved(table) => {
                        self.recording = Recording::Saving;
                        self.table_message = None;
                        return Some(Effect::SaveRecording(table));
                    }
                    other => self.recording = other,
                }
            }
            Action::DiscardRecording => {
                if matches!(self.recording, Recording::Unsaved(_)) {
                    self.recording = Recording::Off;
                    self.table_message = None;
                }
            }
            Action::RecordingSaved(saved) => {
                let (table, message) = table_news(saved);
                self.recording = table.map_or(Recording::Off, Recording::Unsaved);
                self.closing &= self.recording != Recording::Off;
                self.table_message = message;
            }
            Action::ExportHistory => {
                if !self.exporting {
                    self.exporting = true;
                    self.table_message = None;
                    return Some(Effect::ExportHistory);
                }
            }
            Action::HistoryExported(saved) => {
                self.exporting = false;
                self.table_message = table_news(saved).1;
            }
            Action::AskDeleteHistory | Action::KeepHistory => {
                if let Some(window) = &mut self.settings_window {
                    window.asks_delete = matches!(action, Action::AskDeleteHistory);
                    window.message = None;
                }
            }
            Action::DeleteHistory => {
                let window = self.settings_window.as_mut().filter(|w| w.asks_delete)?;
                window.asks_delete = false;
                return Some(Effect::DeleteHistory);
            }
            Action::AskClose => self.closing = self.recording != Recording::Off,
            Action::KeepOpen => self.closing = false,
            Action::CloseAnyway => {
                self.closing = false;
                self.recording = Recording::Off;
                return Some(Effect::CloseWindow);
            }
            Action::CloseTableMessage => self.table_message = None,
            Action::OpenSettings => {
                self.settings_window = Some(SettingsWindow::default());
                return Some(Effect::LoadSettings);
            }
            Action::SettingsLoaded(settings, problem) => {
                self.use_settings(settings);
                if let Some(problem) = problem {
                    self.tell_of_settings(Err(problem));
                }
            }
            Action::SettingsSaved(settings) => {
                self.use_settings(settings);
                self.tell_of_settings(Ok("The settings are saved now.".into()))
            }
            Action::CloseSettings => self.settings_window = None,
            Action::ShowGraph(page, name, shown) => {
                let mut settings = self.settings;
                settings.hidden = settings.hidden.with(&page, name, shown);
                return self.change(Action::ChangeSettings(settings));
            }
            Action::ShowSettings(group) => {
                if let Some(window) = &mut self.settings_window {
                    *window = SettingsWindow {
                        group,
                        ..SettingsWindow::default()
                    };
                }
                return (group == SettingsGroup::Windows).then_some(Effect::ReadShortcut);
            }
            Action::OpenWindow => return Some(Effect::OpenWindow),
            Action::OpenMini => return Some(Effect::OpenMini),
            Action::NotOpened(reason) => {
                let text = format!("The window could not be opened ({reason}).");
                self.tell_of_settings(Err(text));
            }
            Action::StayOnTop(on_top) => {
                let mut settings = self.settings;
                settings.mini_on_top = on_top;
                return self.change(Action::ChangeSettings(settings));
            }
            Action::ShortcutRead(shortcut) => {
                if let Some(window) = &mut self.settings_window {
                    window.shortcut = Some(shortcut);
                }
            }
            Action::SwitchShortcut(on) => {
                self.settings_window.as_mut()?.shortcut = None;
                return Some(Effect::SwitchShortcut(on));
            }
            Action::AskUsual(asks) => {
                if let Some(window) = &mut self.settings_window {
                    window.asks_usual = asks;
                    window.message = None;
                }
            }
            Action::ChangeSettings(settings) => {
                let before = self.settings;
                self.use_settings(settings);
                if let Some(window) = &mut self.settings_window {
                    window.asks_usual = false;
                }
                return Some(Effect::SaveSettings(before, settings));
            }
            Action::TestWarning => return Some(Effect::TestWarning),
            Action::SettingsReport(message) => {
                if let Some(window) = &mut self.settings_window {
                    window.message = Some(message);
                }
            }
            Action::CheckUpdate(asked) => return self.check_update(asked),
            Action::UpdateChecked(asked, result) => {
                let by_user = asked == Asked::ByUser;
                self.update = Update::None;
                match result {
                    Ok(Some(release)) if by_user => self.update = Update::Asking(release),
                    Ok(Some(release)) => self.update = Update::Available(release),
                    Ok(None) if by_user => {
                        self.update_message = Some(Ok("SysMon is up to date.".into()));
                    }
                    Err(error) if by_user => self.update_message = Some(Err(error.to_string())),
                    Ok(None) | Err(_) => {}
                }
            }
            Action::AskUpdate => {
                if let Update::Available(release) = &self.update {
                    self.update = Update::Asking(release.clone());
                }
            }
            Action::ConfirmUpdate => {
                if let Update::Asking(release) = &self.update {
                    let release = release.clone();
                    self.update_message = None;
                    self.update = Update::Downloading(release.clone());
                    return Some(Effect::DownloadUpdate(release));
                }
            }
            Action::CancelUpdate => {
                if let Update::Asking(release) = &self.update {
                    self.update = Update::Available(release.clone());
                }
            }
            Action::UpdateDownloaded(result) => {
                if let Update::Downloading(release) = &self.update {
                    self.update = match result {
                        Ok(package) => Update::Ready(package),
                        Err(error) => {
                            self.update_message = Some(Err(error.to_string()));
                            Update::Available(release.clone())
                        }
                    };
                }
            }
            Action::UpdateFailed(reason) => {
                self.update = Update::None;
                self.update_message = Some(Err(reason));
            }
            Action::UpdateEnded(code) => {
                self.update_message = Some(explain_result(code).map(Into::into));
            }
            Action::CloseUpdateMessage => self.update_message = None,
            // Until the next sample, `range` gives the current values.
            Action::ResetRanges => self.ranges.clear(),
            Action::Pause(paused) => self.paused = paused,
            Action::Sample(snapshot) => {
                for sensor in &snapshot.sensors {
                    let value = sensor.value;
                    let first = Range {
                        min: value,
                        max: value,
                    };
                    let range = self.ranges.entry(sensor.id.clone()).or_insert(first);
                    range.min = range.min.min(value);
                    range.max = range.max.max(value);
                }
                let full = self.record(&snapshot);
                if self.paused {
                    return full.then(|| self.apply(Action::StopRecording))?;
                }
                self.history.add(&snapshot);
                self.peaks.add(snapshot.time, &snapshot.processes);
                self.find_peaks();
                let time = snapshot.time;
                self.snapshot = Some(*snapshot);
                self.note_program();
                if self.mini {
                    // The big window may have changed them.
                    return Some(Effect::LoadSettings);
                }
                if full {
                    return self.apply(Action::StopRecording);
                }
                if self.tab == Tab::Processes && self.system.section != Section::Programs {
                    return self.system.tick(time);
                }
                if self.tab == Tab::Hardware && matches!(self.page, Page::Network(_)) {
                    return self.read_connections(time);
                }
                return self.read_details();
            }
        }
        None
    }

    /// Uses these settings from now on.
    pub(crate) fn use_settings(&mut self, settings: Settings) {
        self.settings = settings;
        let length = Duration::from_secs(60 * u64::from(settings.length));
        self.history.set_length(length);
        self.processes.history.set_length(length);
    }

    /// Notes the values if the user wants that. Returns whether there is no more room.
    fn record(&mut self, snapshot: &Snapshot) -> bool {
        let Recording::Running(table) = &mut self.recording else {
            return false;
        };
        let second = snapshot.time.as_secs() as i64;
        // One row for each second is enough.
        if table.last() != Some(second) {
            table.add(second, table::measure(snapshot));
        }
        table.len() >= LONGEST_RECORDING
    }

    /// Values that stand still would be of no use where there are none yet, or where something was
    /// changed just now.
    fn go_on(&mut self) {
        let snapshot = self.snapshot.as_ref();
        let empty = self.shows_processes() && snapshot.is_none_or(|s| s.processes.is_empty());
        // These lists are read again from time to time.
        let lists = matches!(
            self.system.section,
            Section::Login | Section::Services | Section::History
        );
        if empty || self.tab == Tab::Processes && lists {
            self.paused = false;
        }
    }

    /// Whether the running programs are on the screen. Some pages have those that use a part the most.
    pub(crate) fn shows_processes(&self) -> bool {
        let page = matches!(
            self.page,
            Page::Cpu | Page::Memory | Page::Disk(_) | Page::Network(_) | Page::Gpu(_)
        );
        !self.mini && (self.tab == Tab::Processes || self.tab == Tab::Hardware && page)
    }

    /// The processes that are chosen in the list and still run.
    pub(crate) fn chosen(&self) -> Vec<&Process> {
        let (Some(choice), Some(snapshot)) = (&self.processes.selected, &self.snapshot) else {
            return Vec::new();
        };
        choice.of(&snapshot.processes, &self.processes.apps)
    }

    /// Keeps what the chosen program uses now for its graphs.
    fn note_program(&mut self) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        // Without a list nothing is known. A program that is missing in one does not run, and then
        // its line has a gap.
        if self.processes.selected.is_none() || snapshot.processes.is_empty() {
            return;
        }
        let chosen = self.chosen();
        let uses = match chosen.is_empty() {
            true => Uses::default(),
            false => Uses::of(chosen),
        };
        self.processes.history.add_program(snapshot.time, &uses);
    }

    /// Reads the connections every few seconds.
    fn read_connections(&mut self, now: Duration) -> Option<Effect> {
        const REFRESH: Duration = Duration::from_secs(4);
        let (last, running) = self.connections_asked;
        let recent = last.is_some_and(|last| now.saturating_sub(last) < REFRESH);
        let processes = &self.snapshot.as_ref()?.processes;
        if running || recent || processes.is_empty() {
            return None;
        }
        self.connections_asked = (Some(now), true);
        // Linux tells it only about these.
        let own = processes.iter().filter(|process| process.own);
        Some(Effect::ReadConnections(
            own.map(|process| process.id).collect(),
        ))
    }

    fn shows_programs(&self) -> bool {
        self.tab == Tab::Processes && self.system.section == Section::Programs
    }

    /// Reads more about the chosen program, one at a time.
    fn read_details(&mut self) -> Option<Effect> {
        if !self.shows_programs() {
            return None;
        }
        self.read_chosen()
    }

    /// How far back the values go in which peaks are looked for.
    pub(crate) fn peaks_seen(&self) -> Duration {
        self.peaks.seen()
    }

    fn find_peaks(&mut self) {
        if self.tab == Tab::Processes && self.system.section == Section::Peaks {
            self.found_peaks = self.peaks.find(&self.processes.apps);
        }
    }

    /// A program that was only marked for its menu may be hidden in the next list. Nobody must end it
    /// there by accident.
    fn forget_marked(&mut self) {
        if !self.processes.details_shown {
            self.processes.select(None);
        }
    }

    fn read_chosen(&mut self) -> Option<Effect> {
        if self.processes.reading {
            return None;
        }
        let ids: Vec<_> = self.chosen().iter().map(|process| process.id).collect();
        let choice = self
            .processes
            .selected
            .clone()
            .filter(|_| !ids.is_empty())?;
        self.processes.reading = true;
        let source = self.processes.source.clone();
        let expert = self.settings.expert;
        let package = match (source, &self.processes.details) {
            (Some(source), _) => FromPackage::Known(source),
            (None, Some(_)) => FromPackage::Wanted,
            (None, None) => FromPackage::Later,
        };
        Some(Effect::ReadDetails(choice, ids, expert, package))
    }

    fn ask_end(&mut self) {
        let list = &mut self.processes;
        let (Some(choice), Some(snapshot), None) = (&list.selected, &self.snapshot, &list.ending)
        else {
            return;
        };
        let processes = choice.of(&snapshot.processes, &list.apps);
        let Some(first) = processes.first() else {
            return;
        };
        let Some(name) = list.name(&processes) else {
            return;
        };
        if protection(&processes).is_some() {
            return;
        }
        list.message = None;
        list.ending = Some(Ending {
            name,
            ids: processes.iter().map(|process| process.id).collect(),
            mixed: processes.iter().any(|process| process.name != first.name),
            force: false,
            running: false,
            restart: None,
        });
    }

    /// Always the whole app, also if only a part of it is chosen.
    fn ask_restart(&mut self) {
        let list = &mut self.processes;
        // Two at once could open the same app twice.
        if list.restarting {
            return;
        }
        let (Some(choice), Some(snapshot), None) = (&list.selected, &self.snapshot, &list.ending)
        else {
            return;
        };
        let chosen = choice.of(&snapshot.processes, &list.apps);
        let app = chosen.first().and_then(|process| list.apps.of(process));
        let Some((id, app)) = app.and_then(|id| Some((id, list.apps.get(id)?))) else {
            return;
        };
        let whole = Choice::Program(ProgramKey::App(id.to_owned()));
        let processes = whole.of(&snapshot.processes, &list.apps);
        let Some(first) = processes
            .first()
            .filter(|_| protection(&processes).is_none())
        else {
            return;
        };
        list.message = None;
        list.ending = Some(Ending {
            name: app.name.clone(),
            ids: processes.iter().map(|process| process.id).collect(),
            mixed: processes.iter().any(|process| process.name != first.name),
            force: false,
            running: false,
            restart: Some(Launch::App {
                id: id.to_owned(),
                file: app.file.clone(),
            }),
        });
    }

    fn processes_ended(&mut self, ended: Ended) -> Option<Effect> {
        let mut ending = self.processes.ending.take_if(|ending| ending.running)?;
        let name = &ending.name;
        let gone = ended.remaining.is_empty() && !ended.refused;
        if let Some(launch) = ending.restart.take_if(|_| gone) {
            self.processes.restarting = true;
            return Some(Effect::Launch(launch, Some(ending.name)));
        }
        self.processes.message = Some(if gone {
            Ok(format!("“{name}” was ended."))
        } else if ended.refused {
            Err(format!("Linux did not allow ending all of “{name}”."))
        } else if ending.force {
            Err(format!(
                "“{name}” is still there. It probably waits for a drive or another device. \
                 Restarting the computer helps."
            ))
        } else {
            self.processes.ending = Some(Ending {
                ids: ended.remaining,
                force: true,
                running: false,
                ..ending
            });
            return None;
        });
        None
    }

    fn ask_trash(&mut self, node: NodeId) -> Option<Effect> {
        let view = self.view.as_ref()?;
        let tree = &view.scan.tree;
        if !self.may_trash(node) || tree.removed(node) {
            return None;
        }
        let target = Target {
            generation: view.generation,
            node,
        };
        let copies = match &view.duplicates {
            Search::Done(found) if view.listing == Listing::Duplicates => {
                let mut groups = found.groups.iter();
                groups.find(|group| group.files.iter().any(|file| file.node == node))
            }
            _ => None,
        };
        let copies = copies.map(|group| {
            let file = |file: &DuplicateFile| (file.clone(), tree.path(file.node));
            group.files.iter().map(file).collect()
        });
        let folder = tree.kind(node) == Kind::Folder;
        let effect = Effect::CheckTrash(target, tree.path(node), folder, copies);
        self.message = None;
        self.notice = None;
        self.trash = Some(Trash {
            target,
            step: TrashStep::Checking,
        });
        Some(effect)
    }

    /// In the window for settings, or in the main one if that is closed.
    fn tell_of_settings(&mut self, message: Result<String, String>) {
        match &mut self.settings_window {
            Some(window) => window.message = Some(message),
            None => self.table_message = Some(message),
        }
    }

    /// Whether this can be moved to the trash now, as far as the state knows.
    pub(crate) fn may_trash(&self, node: NodeId) -> bool {
        let Some(view) = &self.view else {
            return false;
        };
        let idle =
            self.scanning.is_none() && self.trash.is_none() && self.update != Update::Installing;
        idle && node != Tree::ROOT && view.scan.tree.kind(node) != Kind::Foreign
    }

    fn trash_refused(&mut self, target: Target, refusal: Refusal) {
        let name = self.name(target.node);
        self.trash = None;
        let reason = match refusal {
            Refusal::Missing => {
                self.remove(target);
                self.notice = Some(format!("“{name}” no longer exists."));
                return;
            }
            Refusal::Changed => "It has changed since the scan. Scan the folder again.",
            Refusal::System => "This is the whole system.",
            Refusal::Home => "Your home folder is in it.",
            Refusal::Drive => "Another drive is mounted in it.",
            Refusal::Trash => "This belongs to the trash.",
            Refusal::Unknown => "Could not check whether this is safe.",
            Refusal::Unreadable => {
                "It or its copies could not be read, so it is not certain that one of them is the same."
            }
            Refusal::LastCopy => {
                "It or its other copies have changed since the search, so this may be the only one \
                 left. Look for duplicates again."
            }
        };
        self.message = Some(format!("“{name}” was not moved. {reason}"));
    }

    fn remove(&mut self, target: Target) {
        if let Some(view) = &mut self.view
            && view.generation == target.generation
        {
            view.remove(target.node);
        }
    }

    fn name(&self, node: NodeId) -> String {
        let view = self.view.as_ref();
        view.map_or_else(String::new, |view| {
            crate::format::name(view.scan.tree.name(node))
        })
    }

    /// Starts a scan of exactly this folder, unless a file is being moved right now.
    pub(crate) fn start_scan(&mut self, path: PathBuf) -> Option<Effect> {
        let trash = self.trash.as_ref();
        if trash.is_some_and(|trash| trash.step == TrashStep::Moving) {
            self.message = Some("Wait until everything is in the trash.".into());
            return None;
        }
        self.trash = None;
        self.path = path.to_string_lossy().into_owned();
        self.exact_path = Some(path.clone());
        self.generation.0 += 1;
        self.scanning = Some(Progress::default());
        self.message = None;
        self.notice = None;
        Some(Effect::StartScan(self.generation, path))
    }

    /// `~` means the home folder, as everywhere on Linux.
    fn typed_path(&self) -> PathBuf {
        if let Some(path) = &self.exact_path {
            return path.clone();
        }
        let path = Path::new(self.path.trim());
        match (path.strip_prefix("~"), &self.home) {
            (Ok(rest), Some(home)) => home.join(rest),
            _ => path.to_path_buf(),
        }
    }

    #[cfg(test)]
    pub(crate) fn set_home(&mut self, home: PathBuf) {
        self.home = Some(home);
    }

    pub(crate) fn home(&self) -> Option<&Path> {
        self.home.as_deref()
    }

    pub(crate) fn range(&self, sensor: &Sensor) -> Range {
        let now = Range {
            min: sensor.value,
            max: sensor.value,
        };
        self.ranges.get(&sensor.id).copied().unwrap_or(now)
    }
}

fn explain(error: &ScanError) -> String {
    match error {
        ScanError::Root { path, .. } => format!(
            "The folder “{}” cannot be opened. Check that it is spelled correctly and that you \
             are allowed to open it.",
            crate::format::name(path.as_os_str())
        ),
        ScanError::TooManyFiles => "These are too many files. Choose a smaller folder.".into(),
        ScanError::Cancelled => "The scan was cancelled.".into(),
        ScanError::Broken => "The scan failed. Please try again.".into(),
    }
}

/// How urgent a temperature is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Heat {
    Normal,
    Warm,
    Hot,
}

/// Hot for parts whose maker gives no limit, in degrees Celsius.
pub(crate) const HOT: f64 = 90.0;

/// Compares with the limits of the maker. Without them, usual values for computer parts apply.
pub(crate) fn heat(value: f64, high: Option<f64>, critical: Option<f64>) -> Heat {
    /// So many degrees before "hot" it is "warm".
    const MARGIN: f64 = 15.0;
    let hot = match (high, critical) {
        (Some(high), Some(critical)) => high.min(critical),
        (Some(limit), None) | (None, Some(limit)) => limit,
        (None, None) => HOT,
    };
    if value >= hot {
        Heat::Hot
    } else if value >= hot - MARGIN {
        Heat::Warm
    } else {
        Heat::Normal
    }
}

/// The urgency of a sensor. Only temperatures can be hot. The user's own `limit` in °C counts instead
/// of that of the maker where it applies.
pub(crate) fn sensor_heat(sensor: &Sensor, limit: Option<u8>) -> Heat {
    let own = limit.filter(|_| has_own_limit(sensor));
    match (sensor.kind, own) {
        (SensorKind::Temperature, Some(limit)) => heat(sensor.value, Some(limit.into()), None),
        (SensorKind::Temperature, None) => heat(sensor.value, sensor.high, sensor.critical),
        _ => Heat::Normal,
    }
}

/// The urgency of a graphics card, with the user's own `limit` in °C.
pub(crate) fn gpu_heat(gpu: &Gpu, own: Option<u8>) -> Heat {
    let limit = |limit: Option<f32>| limit.map(f64::from);
    gpu.temperature.map_or(Heat::Normal, |value| {
        if let Some(limit) = own {
            return heat(value.into(), Some(limit.into()), None);
        }
        heat(value.into(), limit(gpu.high), limit(gpu.critical))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(folder: &Path) -> Result<ScanResult, ScanError> {
        sysmon_scan::start(folder.into()).wait()
    }

    #[test]
    fn late_answers_of_old_scans_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = State::new(None);
        let Some(Effect::StartScan(old, _)) = state.apply(Action::StartScan) else {
            panic!("no scan");
        };
        assert_eq!(state.apply(Action::CancelScan), Some(Effect::CancelScan));
        assert!(state.scanning.is_none());
        state.apply(Action::ScanFinished(old, scan(dir.path())));
        assert!(state.view.is_none());

        let Some(Effect::StartScan(new, _)) = state.apply(Action::StartScan) else {
            panic!("no scan");
        };
        state.apply(Action::ScanFinished(old, scan(dir.path())));
        assert!(state.scanning.is_some());
        state.apply(Action::ScanFinished(new, scan(dir.path())));
        assert!(state.scanning.is_none() && state.view.is_some());
    }

    #[test]
    fn a_failed_scan_keeps_the_old_result() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = State::new(None);
        state.apply(Action::StartScan);
        state.apply(Action::ScanFinished(state.generation, scan(dir.path())));
        state.apply(Action::StartScan);
        let missing = scan(&dir.path().join("missing"));
        state.apply(Action::ScanFinished(state.generation, missing));
        assert!(state.message.as_ref().unwrap().contains("missing"));
        assert!(state.view.is_some());
    }

    #[test]
    fn a_tilde_is_the_home_folder() {
        let mut state = State::new(Some("/home/me".into()));
        for (typed, path) in [("~", "/home/me"), (" ~/a ", "/home/me/a"), ("/~", "/~")] {
            state.apply(Action::SetPath(typed.into()));
            let effect = state.apply(Action::StartScan);
            let Some(Effect::StartScan(_, started)) = effect else {
                panic!("no scan");
            };
            assert_eq!(started, Path::new(path));
        }
    }

    #[test]
    fn scanning_again_keeps_names_that_are_no_valid_text() {
        use std::os::unix::ffi::OsStringExt;
        let path = PathBuf::from(std::ffi::OsString::from_vec(b"/data/\xff ".to_vec()));
        let mut state = State::new(None);
        state.start_scan(path.clone());
        let again = state.apply(Action::StartScan);
        assert!(matches!(again, Some(Effect::StartScan(_, again)) if again == path));
    }

    #[test]
    fn a_card_uses_its_own_limit() {
        let gpu = |critical| Gpu {
            temperature: Some(92.0),
            critical,
            ..Gpu::default()
        };
        assert_eq!(gpu_heat(&gpu(None), None), Heat::Hot);
        assert_eq!(gpu_heat(&gpu(Some(110.0)), None), Heat::Normal);
        assert_eq!(gpu_heat(&Gpu::default(), None), Heat::Normal);
    }

    #[test]
    fn heat_uses_the_limits_of_the_sensor() {
        assert_eq!(heat(60.0, None, None), Heat::Normal);
        assert_eq!(heat(75.0, None, None), Heat::Warm);
        assert_eq!(heat(90.0, None, None), Heat::Hot);
        assert_eq!(heat(82.0, Some(82.0), Some(100.0)), Heat::Hot);
        assert_eq!(heat(70.0, None, Some(84.0)), Heat::Warm);
    }
}
