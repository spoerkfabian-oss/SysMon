//! What the user has switched on and off, in a small file in the home folder.

use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde_json::{Value, json};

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

/// Everything except the small display and the system's title bar is on until it is switched off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Settings {
    /// All warnings together.
    pub(crate) warn: bool,
    pub(crate) heat: bool,
    pub(crate) drives: bool,
    pub(crate) memory: bool,
    /// Whether the values of the last days are kept.
    pub(crate) history: bool,
    /// Whether it is kept what each program has used in the last days.
    pub(crate) usage: bool,
    /// The small display over other windows, if it is on.
    pub(crate) overlay: Option<Corner>,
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
            history: true,
            usage: true,
            overlay: None,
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

    /// Whether there is anything to warn of.
    pub(crate) fn warns(self) -> bool {
        self.warn && (self.heat || self.drives || self.memory)
    }

    /// Whether the program in the background has something to do.
    pub(crate) fn needs_background(self) -> bool {
        self.warns() || self.history || self.usage
    }

    /// Reads the file. What is missing or broken in it counts as never changed.
    pub(crate) fn load(file: &Path) -> Self {
        let text = fs::read_to_string(file).unwrap_or_default();
        let json: Value = serde_json::from_str(&text).unwrap_or_default();
        let is_on = |value: &Value| value.as_bool().unwrap_or(true);
        let on = |name: &str| is_on(&json["warnings"][name]);
        Self {
            warn: on("on"),
            heat: on("heat"),
            drives: on("drives"),
            memory: on("memory"),
            history: is_on(&json["history"]),
            usage: is_on(&json["usage"]),
            overlay: Corner::ALL
                .into_iter()
                .find(|c| json["overlay"] == c.name()),
            timesaver: is_on(&json["timesaver"]),
            system_bar: json["system title bar"] == true,
        }
    }

    /// Replaces the file in one step, so that nobody ever reads half of it.
    fn save(self, file: &Path) -> io::Result<()> {
        let json = json!({ "history": self.history, "usage": self.usage, "overlay": self.overlay.map(Corner::name), "timesaver": self.timesaver, "system title bar": self.system_bar, "warnings": {
            "on": self.warn,
            "heat": self.heat,
            "drives": self.drives,
            "memory": self.memory,
        }});
        let folder = file.parent().unwrap_or(Path::new("/"));
        fs::create_dir_all(folder)?;
        let mut new = tempfile::NamedTempFile::new_in(folder)?;
        writeln!(new, "{json:#}")?;
        new.persist(file)?;
        Ok(())
    }
}

/// Saves settings from several threads, and always the newest ones last.
pub(crate) struct Store {
    file: PathBuf,
    /// What the user has changed and is not in the file yet.
    unsaved: Mutex<Option<Settings>>,
    writing: Mutex<()>,
}

impl Store {
    pub(crate) fn new(file: PathBuf) -> Self {
        Self {
            file,
            unsaved: Mutex::default(),
            writing: Mutex::default(),
        }
    }

    /// Never waits for the disk.
    pub(crate) fn set(&self, settings: Settings) {
        *self.unsaved() = Some(settings);
    }

    /// Writes what was set last. What cannot be written is given up.
    pub(crate) fn save(&self) -> io::Result<()> {
        let _alone = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let settings = self.unsaved().take();
        settings.map_or(Ok(()), |settings| settings.save(&self.file))
    }

    /// The settings that count now. Another window may have changed them.
    pub(crate) fn load(&self) -> Settings {
        let _alone = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let unsaved = *self.unsaved();
        unsaved.unwrap_or_else(|| Settings::load(&self.file))
    }

    fn unsaved(&self) -> MutexGuard<'_, Option<Settings>> {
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
                timesaver: false,
                ..Settings::default()
            },
        ] {
            let store = Store::new(file.clone());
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
}
