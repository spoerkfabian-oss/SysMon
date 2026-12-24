//! What the user has switched on and off, in a small file in the home folder.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde_json::{Value, json};

/// Which warnings the user wants. Everything is on until it is switched off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Settings {
    /// All warnings together.
    pub(crate) warn: bool,
    pub(crate) heat: bool,
    pub(crate) drives: bool,
    pub(crate) memory: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            warn: true,
            heat: true,
            drives: true,
            memory: true,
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

    /// Whether there is anything to warn of.
    pub(crate) fn any(self) -> bool {
        self.warn && (self.heat || self.drives || self.memory)
    }

    /// Reads the file. What is missing or broken in it counts as never changed.
    pub(crate) fn load(file: &Path) -> Self {
        let text = fs::read_to_string(file).unwrap_or_default();
        let json: Value = serde_json::from_str(&text).unwrap_or_default();
        let on = |name: &str| json["warnings"][name].as_bool().unwrap_or(true);
        Self {
            warn: on("on"),
            heat: on("heat"),
            drives: on("drives"),
            memory: on("memory"),
        }
    }

    /// Replaces the file in one step, so that nobody ever reads half of it.
    fn save(self, file: &Path) -> io::Result<()> {
        let json = json!({ "warnings": {
            "on": self.warn,
            "heat": self.heat,
            "drives": self.drives,
            "memory": self.memory,
        }});
        fs::create_dir_all(file.parent().unwrap_or(Path::new("/")))?;
        let new = file.with_extension("new");
        fs::write(&new, format!("{json:#}\n"))?;
        fs::rename(new, file)
    }
}

/// Saves settings from several threads, and always the newest ones last.
pub(crate) struct Store {
    file: PathBuf,
    newest: Mutex<Settings>,
    writing: Mutex<()>,
}

impl Store {
    pub(crate) fn new(file: PathBuf, settings: Settings) -> Self {
        Self {
            file,
            newest: Mutex::new(settings),
            writing: Mutex::default(),
        }
    }

    /// Never waits for the disk.
    pub(crate) fn set(&self, settings: Settings) {
        *self.newest.lock().unwrap_or_else(PoisonError::into_inner) = settings;
    }

    /// Writes what was set last.
    pub(crate) fn save(&self) -> io::Result<()> {
        let _alone = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let settings = *self.newest.lock().unwrap_or_else(PoisonError::into_inner);
        settings.save(&self.file)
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
        ] {
            let store = Store::new(file.clone(), Settings::default());
            store.set(settings);
            store.save().unwrap();
            assert_eq!(Settings::load(&file), settings);
        }
        fs::write(&file, "{ broken").unwrap();
        assert_eq!(Settings::load(&file), Settings::default());
    }

    #[test]
    fn without_any_kind_there_is_nothing_to_warn_of() {
        let all = Settings::default();
        assert!(all.any());
        assert!(!Settings { warn: false, ..all }.any());
        let none = Settings {
            heat: false,
            drives: false,
            memory: false,
            ..all
        };
        assert!(!none.any());
    }
}
