//! The icon beside the clock. It belongs to the process in the background, so it is also there while
//! no window is open.

use std::io;
use std::process::{Command, Stdio};

use egui::Color32;
use ksni::blocking::{Handle, TrayMethods as _};
use ksni::menu::{MenuItem, StandardItem};
use sysmon_sensors::Snapshot;

use crate::history::cpu_temperature;
use crate::settings::{Settings, Store};
use crate::{apps, background, format, mini};

/// The icon while it is there.
pub(crate) struct Tray(Handle<Icon>);

impl Tray {
    /// Also works before the desktop is ready after the login. Then the icon comes later.
    pub(crate) fn start() -> Option<Self> {
        let icon = Icon {
            values: Vec::new(),
            picture: picture(),
        };
        icon.assume_sni_available(true).spawn().ok().map(Self)
    }

    pub(crate) fn update(&self, snapshot: &Snapshot) {
        let values = values(snapshot);
        self.0.update(|icon| icon.values = values);
    }

    pub(crate) fn stop(self) {
        self.0.shutdown().wait();
    }
}

/// Whether the desktop has a place for icons.
pub(crate) fn check() -> io::Result<()> {
    let output = Command::new("gdbus")
        .args([
            "call",
            "--session",
            "--timeout=5",
            "--dest=org.freedesktop.DBus",
            "--object-path=/org/freedesktop/DBus",
            "--method=org.freedesktop.DBus.NameHasOwner",
            "org.kde.StatusNotifierWatcher",
        ])
        .stdin(Stdio::null())
        .output()?;
    match String::from_utf8_lossy(&output.stdout).contains("true") {
        true => Ok(()),
        false => Err(io::Error::other(
            "your desktop has no place for icons; on Debian the package \
             gnome-shell-extension-appindicator adds one",
        )),
    }
}

/// The most important values, one in each line.
fn values(snapshot: &Snapshot) -> Vec<String> {
    let line = |name: &str, load: Option<f32>, temperature: Option<f64>| {
        let load = load.map(|_| format::optional(load, 0, "%"));
        let temperature = temperature.map(|value| format::degrees(Some(value)));
        let parts: Vec<_> = load.into_iter().chain(temperature).collect();
        // What nobody can measure is left out.
        (!parts.is_empty()).then(|| format!("{name}  {}", parts.join("  ")))
    };
    let temperature = cpu_temperature(&snapshot.sensors).map(|sensor| sensor.value);
    let memory = snapshot.memory.filter(|memory| memory.total > 0);
    let used = memory.map(|memory| memory.used() as f32 / memory.total as f32 * 100.0);
    let mut lines = vec![
        line("CPU", snapshot.cpu.load, temperature),
        line("Memory", used, None),
    ];
    for gpu in &snapshot.gpus {
        lines.push(line("GPU", gpu.load, gpu.temperature.map(f64::from)));
    }
    lines.into_iter().flatten().collect()
}

/// For desktops where SysMon's icon is not installed.
fn picture() -> Vec<ksni::Icon> {
    let image = apps::draw(include_bytes!("../../../packaging/sysmon.svg"));
    let icon = image.map(|image| ksni::Icon {
        width: image.width() as i32,
        height: image.height() as i32,
        data: image.pixels().iter().copied().flat_map(argb).collect(),
    });
    icon.into_iter().collect()
}

/// In the order that the desktop wants.
fn argb(color: Color32) -> [u8; 4] {
    let [red, green, blue, opacity] = color.to_srgba_unmultiplied();
    [opacity, red, green, blue]
}

struct Icon {
    values: Vec<String>,
    picture: Vec<ksni::Icon>,
}

/// Opens a window of SysMon. Without a desktop nobody could read about a problem.
fn open(options: &[&str]) {
    let _ = background::spawn(options);
}

impl ksni::Tray for Icon {
    fn id(&self) -> String {
        "sysmon-desktop".into()
    }

    fn title(&self) -> String {
        "SysMon".into()
    }

    fn icon_name(&self) -> String {
        "sysmon-desktop".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        self.picture.clone()
    }

    fn category(&self) -> ksni::Category {
        ksni::Category::Hardware
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: "SysMon".into(),
            description: self.values.join("\n"),
            ..Default::default()
        }
    }

    fn activate(&mut self, _: i32, _: i32, _: Option<String>) {
        open(&[]);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let entry = |label: &str, run: fn()| {
            let item = StandardItem {
                label: label.into(),
                activate: Box::new(move |_: &mut Self, _| run()),
                ..Default::default()
            };
            MenuItem::from(item)
        };
        let value = |line: &String| {
            let item = StandardItem {
                label: line.clone(),
                enabled: false,
                ..Default::default()
            };
            MenuItem::from(item)
        };
        let mut menu: Vec<_> = self.values.iter().map(value).collect();
        if !menu.is_empty() {
            menu.push(MenuItem::Separator);
        }
        menu.push(entry("Open SysMon", || open(&[])));
        menu.push(entry("Mini window", || open(&[mini::OPTION])));
        menu.push(MenuItem::Separator);
        menu.push(entry("Take this icon away", take_away));
        menu
    }
}

/// The process in the background sees this and takes the icon away.
fn take_away() {
    if let Some(file) = Settings::file() {
        let store = Store::new(file);
        let before = store.load();
        let after = Settings {
            icon: false,
            ..before
        };
        store.change(before, after);
        // What cannot be written stays as it was, and so does the icon.
        let _ = store.save();
    }
}

#[cfg(test)]
mod tests {
    use sysmon_sensors::{Gpu, Memory};

    use super::*;

    #[test]
    fn only_values_that_exist_are_shown() {
        let mut snapshot = Snapshot::default();
        assert!(values(&snapshot).is_empty());
        snapshot.cpu.load = Some(12.4);
        snapshot.memory = Some(Memory {
            total: 200,
            available: 150,
            ..Memory::default()
        });
        snapshot.gpus.push(Gpu {
            temperature: Some(54.0),
            ..Gpu::default()
        });
        assert_eq!(values(&snapshot), ["CPU  12%", "Memory  25%", "GPU  54 °C"]);
    }

    #[test]
    fn the_picture_can_be_drawn() {
        let pictures = picture();
        let icon = &pictures[0];
        assert_eq!(icon.data.len() as i32, icon.width * icon.height * 4);
        assert!(icon.data.chunks(4).any(|pixel| pixel[0] == 255));
        assert_eq!(argb(Color32::from_rgb(1, 2, 3)), [255, 1, 2, 3]);
    }
}
