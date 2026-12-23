//! Everything the window shows, and the only place that changes it.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use sysmon_scan::{Kind, NodeId, Progress, ScanError, ScanResult, Tree};
use sysmon_sensors::{Sensor, SensorId, SensorKind, Snapshot};

use crate::drives::DriveInfo;

/// The two pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tab {
    Disk,
    Hardware,
}

/// Counts the scans, so that a late answer of an old one is recognised.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) struct Generation(u64);

/// Something that happened: a click or news from the background.
pub(crate) enum Action {
    SelectTab(Tab),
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
    CloseMessage,
    /// Forgets the lowest and highest values so far.
    ResetRanges,
    Sample(Snapshot),
    Drives(Vec<DriveInfo>),
}

/// What the program must do after an action.
#[derive(Debug, PartialEq)]
pub(crate) enum Effect {
    StartScan(Generation, PathBuf),
    CancelScan,
    PickFolder,
}

/// A finished scan and which part of it is shown.
pub(crate) struct View {
    pub(crate) generation: Generation,
    pub(crate) scan: ScanResult,
    pub(crate) folder: NodeId,
    pub(crate) selected: Option<NodeId>,
    /// The folders whose content is shown in the list.
    pub(crate) open: HashSet<NodeId>,
    /// Grows with every change of `open`, so that finished rows are recognised as old.
    pub(crate) open_changes: u64,
}

/// The lowest and the highest value since the start or the last reset.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Range {
    pub(crate) min: f64,
    pub(crate) max: f64,
}

pub(crate) struct State {
    pub(crate) tab: Tab,
    /// The text in the path field.
    pub(crate) path: String,
    /// The folder behind `path`, whose name may not be valid text. `None` after typing.
    exact_path: Option<PathBuf>,
    /// The running scan.
    pub(crate) scanning: Option<Progress>,
    pub(crate) view: Option<View>,
    pub(crate) message: Option<String>,
    pub(crate) snapshot: Option<Snapshot>,
    pub(crate) drives: Vec<DriveInfo>,
    ranges: HashMap<SensorId, Range>,
    generation: Generation,
    home: Option<PathBuf>,
}

impl State {
    pub(crate) fn new(home: Option<PathBuf>) -> Self {
        let path = home.as_deref().unwrap_or(Path::new("/"));
        Self {
            tab: Tab::Disk,
            path: path.to_string_lossy().into_owned(),
            exact_path: None,
            scanning: None,
            view: None,
            message: None,
            snapshot: None,
            drives: Vec::new(),
            ranges: HashMap::new(),
            generation: Generation::default(),
            home,
        }
    }

    /// Changes the state. Returns what must be done outside of it.
    pub(crate) fn apply(&mut self, action: Action) -> Option<Effect> {
        match action {
            Action::SelectTab(tab) => self.tab = tab,
            Action::SetPath(path) => {
                self.path = path;
                self.exact_path = None;
            }
            Action::StartScan => {
                let path = self.typed_path();
                return Some(self.start_scan(path));
            }
            Action::PickFolder => return Some(Effect::PickFolder),
            Action::ScanFolder(path) => return Some(self.start_scan(path)),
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
                            open: HashSet::new(),
                            open_changes: 0,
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
                    view.folder = folder;
                }
            }
            Action::ZoomUp => {
                if let Some(view) = &mut self.view
                    && let Some(parent) = view.scan.tree.parent(view.folder)
                {
                    view.folder = parent;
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
            Action::CloseMessage => self.message = None,
            Action::Drives(drives) => self.drives = drives,
            // Until the next sample, `range` gives the current values.
            Action::ResetRanges => self.ranges.clear(),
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
                self.snapshot = Some(snapshot);
            }
        }
        None
    }

    /// Starts a scan of exactly this folder.
    pub(crate) fn start_scan(&mut self, path: PathBuf) -> Effect {
        self.path = path.to_string_lossy().into_owned();
        self.exact_path = Some(path.clone());
        self.generation.0 += 1;
        self.scanning = Some(Progress::default());
        self.message = None;
        Effect::StartScan(self.generation, path)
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
            "Der Ordner „{}“ lässt sich nicht öffnen. Prüfe, ob er richtig geschrieben ist \
             und ob du ihn öffnen darfst.",
            crate::format::name(path.as_os_str())
        ),
        ScanError::TooManyFiles => {
            "Das sind zu viele Dateien. Wähle einen kleineren Ordner.".into()
        }
        ScanError::Cancelled => "Der Scan wurde abgebrochen.".into(),
        ScanError::Broken => "Der Scan ist fehlgeschlagen. Bitte versuche es noch einmal.".into(),
    }
}

/// How urgent a temperature is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Heat {
    Normal,
    Warm,
    Hot,
}

/// Compares with the limits of the maker. Without them, usual values for computer parts apply.
pub(crate) fn heat(value: f64, high: Option<f64>, critical: Option<f64>) -> Heat {
    const HOT: f64 = 90.0;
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

/// The urgency of a sensor. Only temperatures can be hot.
pub(crate) fn sensor_heat(sensor: &Sensor) -> Heat {
    match sensor.kind {
        SensorKind::Temperature => heat(sensor.value, sensor.high, sensor.critical),
        _ => Heat::Normal,
    }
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
    fn heat_uses_the_limits_of_the_sensor() {
        assert_eq!(heat(60.0, None, None), Heat::Normal);
        assert_eq!(heat(75.0, None, None), Heat::Warm);
        assert_eq!(heat(90.0, None, None), Heat::Hot);
        assert_eq!(heat(82.0, Some(82.0), Some(100.0)), Heat::Hot);
        assert_eq!(heat(70.0, None, Some(84.0)), Heat::Warm);
    }
}
