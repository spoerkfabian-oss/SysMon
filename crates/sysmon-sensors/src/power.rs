//! Decides which devices may be asked for their values, so that graphics cards of laptops can sleep.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::reader::read_text;

/// The second graphics card of a laptop is asked at most this often. Every question keeps it awake,
/// and it only falls asleep after 5 seconds without one.
pub(crate) const SPARING_INTERVAL: Duration = Duration::from_secs(10);

/// Whether a device may be asked for its values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Power {
    /// Always.
    Normal,
    /// Rarely, because every question keeps it awake.
    Sparing,
    /// Not at all, because a question would wake it up and empty the battery.
    Asleep,
}

/// Reading these files does not wake the device.
pub(crate) fn power(device: &Path) -> Power {
    let is =
        |file: &str, value: &str| read_text(&device.join(file)).is_some_and(|text| text == value);
    if is("power/runtime_status", "suspended") {
        Power::Asleep
    } else if read_text(&device.join("class")).is_some_and(|class| class.starts_with("0x03"))
        && !is("boot_vga", "1")
        && is("power/control", "auto")
    {
        // A graphics card that is not the main one and may fall asleep. Cards without a
        // connector for a screen have no file `boot_vga` at all.
        Power::Sparing
    } else {
        Power::Normal
    }
}

/// What to do with a device in the current sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Access {
    /// Read it.
    Read,
    /// Show the last values again.
    Hold,
    /// Leave it alone.
    Asleep,
}

/// Decides once per sample and device. So everything of a device is read at the same time, and its
/// pause is not interrupted.
#[derive(Default)]
pub(crate) struct Sparing {
    now: Duration,
    decided: HashMap<PathBuf, Access>,
    last_read: HashMap<PathBuf, Duration>,
}

impl Sparing {
    /// Starts a new sample.
    pub(crate) fn start(&mut self, now: Duration) {
        self.now = now;
        self.decided.clear();
    }

    pub(crate) fn access(&mut self, device: &Path) -> Access {
        // The same device can be reached through different links.
        let Ok(device) = device.canonicalize() else {
            return Access::Read;
        };
        if let Some(access) = self.decided.get(&device) {
            return *access;
        }
        let access = match power(&device) {
            Power::Normal => Access::Read,
            Power::Asleep => {
                self.last_read.remove(&device);
                Access::Asleep
            }
            Power::Sparing => {
                let age = self.last_read.get(&device);
                let age = age.and_then(|time| self.now.checked_sub(*time));
                if age.is_some_and(|age| age < SPARING_INTERVAL) {
                    Access::Hold
                } else {
                    self.last_read.insert(device.clone(), self.now);
                    Access::Read
                }
            }
        };
        self.decided.insert(device, access);
        access
    }
}
