//! What the user has switched on and off, in a small file in the home folder.

use std::fs;
use std::io::{self, ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::apps::read_small;
use crate::graphs::HiddenGraphs;
use crate::state::Tab;

/// Where the small display is on the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Corner {
    pub(crate) const ALL: [Self; 4] = [
        Self::TopLeft,
        Self::TopRight,
        Self::BottomLeft,
        Self::BottomRight,
    ];

    /// For the user and for the file.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::TopLeft => "Top left",
            Self::TopRight => "Top right",
            Self::BottomLeft => "Bottom left",
            Self::BottomRight => "Bottom right",
        }
    }
}

/// Limits for warnings that can be chosen: temperature in °C, free space and memory in percent.
pub(crate) const HEAT_LIMITS: [u8; 7] = [60, 70, 80, 85, 90, 95, 100];
pub(crate) const FREE_LIMITS: [u8; 5] = [5, 10, 15, 20, 30];
pub(crate) const MEMORY_LIMITS: [u8; 4] = [70, 80, 90, 95];
/// Milliseconds between two measurements.
pub(crate) const INTERVALS: [(u16, &str); 3] = [
    (500, "Twice per second"),
    (1000, "Every second"),
    (2000, "Every 2 seconds"),
];
/// Minutes that the graphs go back.
pub(crate) const LENGTHS: [u8; 4] = [1, 2, 5, 10];
/// Size of everything in the window, in percent.
pub(crate) const SIZES: [u8; 6] = [80, 90, 100, 110, 125, 150];
/// What the window can show first, with the names in the file.
pub(crate) const FIRST: [(Tab, &str); 3] = [
    (Tab::Disk, "Disk space"),
    (Tab::Hardware, "Hardware"),
    (Tab::Processes, "Processes"),
];

/// Everything except the small display, the icon, the expert functions and the system's title bar is on until it is switched off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Settings {
    /// All warnings together.
    pub(crate) warn: bool,
    pub(crate) heat: bool,
    pub(crate) drives: bool,
    pub(crate) memory: bool,
    /// Processors and graphics cards are too hot from here on, in °C. `None` for what the makers say.
    pub(crate) heat_limit: Option<u8>,
    /// Less free space on a drive is too little, in percent.
    pub(crate) free_limit: u8,
    /// This much used memory is too much, in percent.
    pub(crate) memory_limit: u8,
    /// Milliseconds between two measurements.
    pub(crate) interval: u16,
    /// Minutes that the graphs go back.
    pub(crate) length: u8,
    /// Size of everything in the window, in percent.
    pub(crate) size: u8,
    pub(crate) fahrenheit: bool,
    pub(crate) hidden: HiddenGraphs,
    /// What the window shows first.
    pub(crate) first: Tab,
    /// Whether the values of the last days are kept.
    pub(crate) history: bool,
    /// Whether it is kept what each program has used in the last days.
    pub(crate) usage: bool,
    /// The small display over other windows, if it is on.
    pub(crate) overlay: Option<Corner>,
    /// Whether other windows cannot cover the mini window.
    pub(crate) mini_on_top: bool,
    /// Whether functions for experts are shown.
    pub(crate) expert: bool,
    /// Whether there is an icon beside the clock.
    pub(crate) icon: bool,
    /// Whether Timesaver may measure SysMon.
    pub(crate) timesaver: bool,
    /// Whether the system draws the frame of the window.
    pub(crate) system_bar: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            warn: true,
            heat: true,
            drives: true,
            memory: true,
            heat_limit: None,
            free_limit: 10,
            memory_limit: 90,
            interval: 1000,
            length: 1,
            size: 100,
            fahrenheit: false,
            hidden: HiddenGraphs::default(),
            first: Tab::Disk,
            history: true,
            usage: true,
            overlay: None,
            mini_on_top: true,
            expert: false,
            icon: false,
            timesaver: true,
            system_bar: false,
        }
    }
}

impl Settings {
    /// Where the settings are, or nothing if there is no home folder.
    pub(crate) fn file() -> Option<PathBuf> {
        let folder = |name| std::env::var_os(name).map(PathBuf::from);
        let folder = |name| folder(name).filter(|folder| folder.is_absolute());
        let config = folder("XDG_CONFIG_HOME").or_else(|| Some(folder("HOME")?.join(".config")))?;
        Some(config.join("sysmon-desktop/settings.json"))
    }

    /// The usual ones. What is kept or told about the user stays as it was chosen.
    pub(crate) fn usual(self) -> Self {
        Self {
            history: self.history,
            usage: self.usage,
            timesaver: self.timesaver,
            ..Self::default()
        }
    }

    /// Whether there is anything to warn of.
    pub(crate) fn warns(self) -> bool {
        self.warn && (self.heat || self.drives || self.memory)
    }

    /// Whether the program in the background has something to do.
    pub(crate) fn needs_background(self) -> bool {
        self.warns() || self.history || self.usage || self.icon
    }

    /// Reads the file. What is missing or broken in it counts as never changed.
    pub(crate) fn load(file: &Path) -> Self {
        read_file(file).unwrap_or_default()
    }

    fn read(json: &Value) -> Self {
        let is_on = |value: &Value| value.as_bool().unwrap_or(true);
        let on = |name: &str| is_on(&json["warnings"][name]);
        let usual = Self::default();
        let limit = |name: &str| &json["warnings"][name];
        let first = |(_, name): &&(Tab, &str)| json["first page"] == *name;
        let intervals = INTERVALS.map(|(interval, _)| interval);
        Self {
            warn: on("on"),
            heat: on("heat"),
            drives: on("drives"),
            memory: on("memory"),
            heat_limit: one_of(&HEAT_LIMITS, limit("hot from")),
            free_limit: one_of(&FREE_LIMITS, limit("free below")).unwrap_or(usual.free_limit),
            memory_limit: one_of(&MEMORY_LIMITS, limit("memory from"))
                .unwrap_or(usual.memory_limit),
            interval: one_of(&intervals, &json["interval"]).unwrap_or(usual.interval),
            length: one_of(&LENGTHS, &json["graph minutes"]).unwrap_or(usual.length),
            size: one_of(&SIZES, &json["size"]).unwrap_or(usual.size),
            fahrenheit: json["fahrenheit"] == true,
            hidden: HiddenGraphs::read(&json["hidden graphs"]),
            first: FIRST
                .iter()
                .find(first)
                .map_or(usual.first, |(tab, _)| *tab),
            history: is_on(&json["history"]),
            usage: is_on(&json["usage"]),
            overlay: Corner::ALL
                .into_iter()
                .find(|c| json["overlay"] == c.name()),
            mini_on_top: is_on(&json["mini window on top"]),
            expert: json["expert"] == true,
            icon: json["icon"] == true,
            timesaver: is_on(&json["timesaver"]),
            system_bar: json["system title bar"] == true,
        }
    }

    fn json(self) -> Value {
        let first = FIRST.iter().find(|(tab, _)| *tab == self.first);
        json!({
            "history": self.history,
            "usage": self.usage,
            "overlay": self.overlay.map(Corner::name),
            "mini window on top": self.mini_on_top,
            "expert": self.expert,
            "icon": self.icon,
            "timesaver": self.timesaver,
            "system title bar": self.system_bar,
            "interval": self.interval,
            "graph minutes": self.length,
            "size": self.size,
            "fahrenheit": self.fahrenheit,
            "hidden graphs": self.hidden.texts(),
            "first page": first.map(|(_, name)| name),
            "warnings": {
                "on": self.warn,
                "heat": self.heat,
                "drives": self.drives,
                "memory": self.memory,
                "hot from": self.heat_limit,
                "free below": self.free_limit,
                "memory from": self.memory_limit,
            },
        })
    }

    /// Replaces the file in one step, so that nobody ever reads half of it.
    fn save(self, file: &Path) -> io::Result<()> {
        let json = self.json();
        let folder = file.parent().unwrap_or(Path::new("/"));
        fs::create_dir_all(folder)?;
        let mut new = tempfile::NamedTempFile::new_in(folder)?;
        writeln!(new, "{json:#}")?;
        new.persist(file)?;
        Ok(())
    }
}

/// Takes over from `after` what is different from `before`. If it is `old`, only where nobody has
/// changed it meanwhile.
fn merge(into: &mut Value, before: &Value, after: &Value, old: bool) {
    match (into, after) {
        (Value::Object(into), Value::Object(after)) => {
            for (name, value) in after {
                merge(&mut into[name], &before[name], value, old);
            }
        }
        (into, after) if before != after && (!old || into == before) => *into = after.clone(),
        _ => {}
    }
}

/// The number in the file if it is one of these.
fn one_of<T: Copy + Into<u64>>(choices: &[T], value: &Value) -> Option<T> {
    let value = value.as_u64()?;
    choices
        .iter()
        .copied()
        .find(|choice| (*choice).into() == value)
}

/// What the user has changed.
#[derive(Clone, Copy)]
struct Change {
    before: Settings,
    after: Settings,
    /// It could not be saved before. Changes of other windows may be newer.
    old: bool,
}

/// What the file holds, or an error if that is not known right now.
fn read_file(file: &Path) -> io::Result<Settings> {
    match read_small(file) {
        Ok(text) => Ok(Settings::read(
            &serde_json::from_slice(&text).unwrap_or_default(),
        )),
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            Ok(Settings::default())
        }
        Err(error) => Err(error),
    }
}

/// The settings with these changes.
fn with(settings: Settings, changes: &[Change]) -> Settings {
    let mut json = settings.json();
    for change in changes {
        let (before, after) = (change.before.json(), change.after.json());
        merge(&mut json, &before, &after, change.old);
    }
    Settings::read(&json)
}

/// Saves settings from several threads, and always the newest ones last.
pub(crate) struct Store {
    file: PathBuf,
    /// What is not in the file yet.
    unsaved: Mutex<Vec<Change>>,
    /// When saving failed last, if it has not worked since.
    failed: Mutex<Option<Instant>>,
    writing: Mutex<()>,
}

impl Store {
    pub(crate) fn new(file: PathBuf) -> Self {
        Self {
            file,
            unsaved: Mutex::default(),
            failed: Mutex::default(),
            writing: Mutex::default(),
        }
    }

    /// Never waits for the disk. Only what is different counts, so that everything else stays as
    /// another window left it.
    pub(crate) fn change(&self, before: Settings, after: Settings) {
        self.unsaved().push(Change {
            before,
            after,
            old: false,
        });
    }

    /// Writes what was changed. What cannot be written stays for the next time.
    pub(crate) fn save(&self) -> io::Result<()> {
        let _alone = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let changes = std::mem::take(&mut *self.unsaved());
        if changes.is_empty() {
            return Ok(());
        }
        // What cannot be read now must not be replaced: the other settings would be lost.
        let result = match read_file(&self.file) {
            Ok(held) => {
                let wanted = with(held, &changes);
                wanted.save(&self.file).map_err(|error| {
                    // This window may have shown something older than the file. So only what others
                    // change from now on is newer.
                    let change = Change {
                        before: held,
                        after: wanted,
                        old: true,
                    };
                    (error, vec![change])
                })
            }
            Err(error) => Err((error, changes)),
        };
        let result = result.map_err(|(error, kept)| {
            // Newer changes may have come meanwhile. They count more, so they stay behind these.
            self.unsaved().splice(0..0, kept);
            error
        });
        *self.failed() = result.is_err().then(Instant::now);
        result
    }

    /// Whether saving failed this long ago, so that it is time to try again. Says so only once for
    /// each failure, so that attempts do not pile up if the drive does not answer.
    pub(crate) fn should_retry(&self, pause: Duration) -> bool {
        let over = |failed: &mut Instant| failed.elapsed() >= pause;
        self.failed().take_if(over).is_some()
    }

    /// The settings that count now. Another window may have changed them.
    pub(crate) fn load(&self) -> Settings {
        let _alone = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let changes = self.unsaved().clone();
        self.with(&changes)
    }

    /// The file with these changes.
    fn with(&self, changes: &[Change]) -> Settings {
        with(Settings::load(&self.file), changes)
    }

    fn failed(&self) -> MutexGuard<'_, Option<Instant>> {
        self.failed.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn unsaved(&self) -> MutexGuard<'_, Vec<Change>> {
        self.unsaved.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("new folder/settings.json");
        assert_eq!(Settings::load(&file), Settings::default());
        for settings in [
            Settings {
                warn: false,
                ..Settings::default()
            },
            Settings {
                heat: false,
                ..Settings::default()
            },
            Settings {
                drives: false,
                ..Settings::default()
            },
            Settings {
                memory: false,
                ..Settings::default()
            },
            Settings {
                system_bar: true,
                ..Settings::default()
            },
            Settings {
                heat_limit: Some(85),
                free_limit: 20,
                memory_limit: 70,
                interval: 500,
                length: 10,
                size: 125,
                fahrenheit: true,
                expert: true,
                hidden: HiddenGraphs::default().with(&crate::state::Page::Cpu, "Fans", false),
                first: Tab::Processes,
                ..Settings::default()
            },
            Settings {
                timesaver: false,
                ..Settings::default()
            },
        ] {
            let store = Store::new(file.clone());
            store.change(Settings::load(&file), settings);
            store.save().unwrap();
            assert_eq!(Settings::load(&file), settings);
        }
        fs::write(&file, r#"{"size": 4000, "interval": 0, "length": "x"}"#).unwrap();
        assert_eq!(Settings::load(&file), Settings::default());
        fs::write(&file, "{ broken").unwrap();
        assert_eq!(Settings::load(&file), Settings::default());
    }

    #[test]
    fn what_cannot_be_saved_is_kept_and_saved_later() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("config");
        // No folder can be made where a file is.
        fs::write(&folder, "").unwrap();
        let store = Store::new(folder.join("settings.json"));
        let usual = Settings::default();
        let first = Settings {
            warn: false,
            heat: false,
            ..usual
        };
        store.change(usual, first);
        assert!(!store.should_retry(Duration::ZERO));
        assert!(store.save().is_err());
        assert!(!store.should_retry(Duration::from_secs(3600)));
        assert!(store.should_retry(Duration::ZERO));
        assert!(!store.should_retry(Duration::ZERO), "only one attempt");
        assert_eq!(store.load(), first);
        let second = Settings {
            heat: true,
            ..first
        };
        store.change(first, second);
        fs::remove_file(&folder).unwrap();
        store.save().unwrap();
        assert!(!store.should_retry(Duration::ZERO));
        assert_eq!(Settings::load(&folder.join("settings.json")), second);
    }

    #[test]
    fn what_is_saved_late_does_not_replace_a_newer_choice() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("config");
        fs::write(&folder, "").unwrap();
        let file = folder.join("settings.json");
        let (late, other) = (Store::new(file.clone()), Store::new(file.clone()));
        let limit = |free_limit| Settings {
            free_limit,
            ..Settings::default()
        };
        let usual = Settings::default();
        let first = Settings {
            heat: false,
            ..limit(20)
        };
        late.change(usual, first);
        assert!(late.save().is_err());
        fs::remove_file(&folder).unwrap();
        other.change(usual, limit(5));
        other.save().unwrap();
        late.save().unwrap();
        let both = Settings {
            heat: false,
            ..limit(5)
        };
        assert_eq!(Settings::load(&file), both);
    }

    #[test]
    fn a_failed_choice_loses_only_against_later_ones() {
        let dir = tempfile::tempdir().unwrap();
        let (folder, aside) = (dir.path().join("config"), dir.path().join("aside"));
        let file = folder.join("settings.json");
        let store = || Store::new(file.clone());
        let limit = |free_limit| Settings {
            free_limit,
            ..Settings::default()
        };
        let choose = |store: &Store, before, after| {
            store.change(limit(before), limit(after));
            store.save()
        };
        // No folder can be made where a file is. Without one, the usual 10 counts.
        let block = || fs::write(&folder, "").unwrap();
        let free = || fs::remove_file(&folder).unwrap();

        // The window still shows 30, so its choice counts from the 10.
        let late = store();
        block();
        assert!(choose(&late, 30, 5).is_err());
        assert_eq!(late.load(), limit(5));
        // A step in between does not count any more.
        assert!(choose(&late, 5, 20).is_err() && choose(&late, 20, 15).is_err());
        free();
        choose(&store(), 10, 20).unwrap();
        late.save().unwrap();
        assert_eq!(Settings::load(&file), limit(20));

        // A file that cannot be read stays, and the choice waits for it.
        fs::rename(&file, &aside).unwrap();
        fs::create_dir(&file).unwrap();
        assert!(choose(&late, 20, 10).is_err());
        fs::remove_dir(&file).unwrap();
        fs::rename(&aside, &file).unwrap();
        late.save().unwrap();
        assert_eq!(Settings::load(&file), limit(10));
    }

    #[test]
    fn a_change_leaves_everything_else_as_another_window_left_it() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        let this_window = Store::new(file.clone());
        let other = Settings {
            usage: false,
            heat_limit: Some(80),
            memory: false,
            ..Settings::default()
        };
        other.save(&file).unwrap();
        let hidden = HiddenGraphs::default().with(&crate::state::Page::Cpu, "Fans", false);
        let before = Settings::default();
        this_window.change(before, Settings { hidden, ..before });
        let expected = Settings { hidden, ..other };
        assert_eq!(this_window.load(), expected);
        this_window.save().unwrap();
        assert_eq!(Settings::load(&file), expected);
    }

    #[test]
    fn without_any_kind_there_is_nothing_to_warn_of() {
        let all = Settings::default();
        assert!(all.warns());
        assert!(!Settings { warn: false, ..all }.warns());
        let none = Settings {
            heat: false,
            drives: false,
            memory: false,
            ..all
        };
        assert!(!none.warns());
    }

    #[test]
    fn a_pipe_in_place_of_the_file_does_not_block() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        crate::fake::pipe(&file);
        assert_eq!(Settings::load(&file), Settings::default());
        let store = Store::new(file);
        let changed = Settings {
            heat: false,
            ..Settings::default()
        };
        store.change(Settings::default(), changed);
        assert!(store.save().is_err());
    }
}
