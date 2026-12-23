//! The tab for hardware values.

use std::time::Duration;

use egui::{
    CentralPanel, Color32, Frame, Grid, Panel, ProgressBar, RichText, ScrollArea, Ui, vec2,
};
use sysmon_sensors::{
    Battery, Cpu, Disk, Gpu, GpuMaker, Memory, Network, Sensor, SensorKind, Snapshot,
};

use super::graph::{self, Scale};
use super::{ACCENT, HOT, WARM, heat_color};
use crate::format;
use crate::history::{Series, cpu_temperature};
use crate::state::{Action, Heat, State, gpu_heat, sensor_heat};

/// The second line in a graph.
const SECOND: Color32 = Color32::from_rgb(190, 130, 240);

pub(super) fn show(state: &State, ui: &mut Ui, actions: &mut Vec<Action>) {
    Panel::top("hardware toolbar").show(ui, |ui| {
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button("Min/Max zurücksetzen").clicked() {
                actions.push(Action::ResetRanges);
            }
            let hot = state.snapshot.as_ref().map(hot_parts).unwrap_or_default();
            if !hot.is_empty() {
                let text = format!("Heiß: {}", hot.join(", "));
                ui.colored_label(HOT, RichText::new(text).strong())
                    .on_hover_text("Prüfe, ob die Lüfter laufen und frei von Staub sind.");
            }
        });
        ui.add_space(4.0);
    });
    CentralPanel::default().show(ui, |ui| {
        let Some(snapshot) = &state.snapshot else {
            ui.centered_and_justified(|ui| ui.label("Die Sensoren werden gelesen …"));
            return;
        };
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.columns(2, |columns| {
                let [left, right] = columns else {
                    return;
                };
                let graphs = Graphs {
                    state,
                    now: snapshot.time,
                };
                let temperature = cpu_temperature(&snapshot.sensors);
                cpu(&snapshot.cpu, temperature, &graphs, left);
                if let Some(value) = &snapshot.memory {
                    memory(value, &graphs, left);
                }
                for value in &snapshot.gpus {
                    gpu(value, &graphs, left);
                }
                let discharging = |battery: &&Battery| is_discharging(battery);
                let only = snapshot.batteries.iter().filter(discharging).count() == 1;
                for value in &snapshot.batteries {
                    battery(value, only, left);
                }
                sensors(state, &snapshot.sensors, right);
                disks(&snapshot.disks, &graphs, right);
                networks(&snapshot.networks, &graphs, right);
            });
        });
    });
}

/// Everything that is too hot, each device once with its hottest sensor.
pub(super) fn hot_parts(snapshot: &Snapshot) -> Vec<String> {
    let mut hottest: Vec<&Sensor> = Vec::new();
    for sensor in &snapshot.sensors {
        if sensor_heat(sensor) != Heat::Hot {
            continue;
        }
        let known = hottest
            .iter_mut()
            .find(|other| other.id.chip() == sensor.id.chip());
        match known {
            Some(other) if other.value < sensor.value => *other = sensor,
            Some(_) => {}
            None => hottest.push(sensor),
        }
    }
    let text = |sensor: &Sensor| {
        let value = format::sensor(sensor.kind, sensor.value);
        format!("{} ({value})", device(sensor))
    };
    let mut hot: Vec<_> = hottest.into_iter().map(text).collect();
    // Cards of AMD and Intel are already there as sensors.
    let gpus = snapshot.gpus.iter();
    let gpus = gpus.filter(|gpu| gpu.maker == GpuMaker::Nvidia && gpu_heat(gpu) == Heat::Hot);
    hot.extend(gpus.map(|gpu| {
        let value = format::optional(gpu.temperature, 0, "°C");
        format!("Grafikkarte ({value})")
    }));
    hot
}

fn line_color(heat: Heat) -> Color32 {
    match heat {
        Heat::Normal => ACCENT,
        Heat::Warm => WARM,
        Heat::Hot => HOT,
    }
}

/// Draws graphs of the last minute.
struct Graphs<'a> {
    state: &'a State,
    now: Duration,
}

impl Graphs<'_> {
    fn show(
        &self,
        ui: &mut Ui,
        lines: &[(Series, Color32)],
        scale: &Scale,
        label: impl Fn(f64) -> String,
    ) {
        graph::show(ui, &self.state.history, self.now, lines, scale, label);
    }

    fn percent(&self, ui: &mut Ui, series: Series) {
        self.show(ui, &[(series, ACCENT)], &Scale::Fixed(100.0), |top| {
            format::optional(Some(top), 0, "%")
        });
    }

    /// One line for reading or receiving, one for writing or sending.
    fn speeds(&self, ui: &mut Ui, into: Series, out: Series) {
        const LEAST: f64 = 100.0 * 1024.0;
        let lines = [(into, ACCENT), (out, SECOND)];
        self.show(ui, &lines, &Scale::Highest(LEAST), |top| speed(Some(top)));
    }
}

fn speed(value: Option<f64>) -> String {
    value.map_or(format::MISSING.into(), |value| {
        format!("{}/s", format::bytes(value as u64))
    })
}

fn card(ui: &mut Ui, title: &str, subtitle: Option<&str>, content: impl FnOnce(&mut Ui)) {
    Frame::group(ui.style())
        .fill(ui.visuals().faint_bg_color)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(title).size(15.0).strong());
                if let Some(subtitle) = subtitle {
                    ui.add(egui::Label::new(RichText::new(subtitle).weak()).truncate());
                }
            });
            content(ui);
        });
}

/// A bar with text in it. Without a value it is empty.
fn bar(ui: &mut Ui, percent: Option<f32>, text: String) {
    let color = match percent {
        Some(percent) if percent >= 95.0 => HOT,
        Some(percent) if percent >= 80.0 => WARM,
        _ => ACCENT,
    };
    let bar = ProgressBar::new(percent.unwrap_or(0.0) / 100.0);
    let text = RichText::new(text).color(Color32::WHITE);
    ui.add(bar.fill(color.gamma_multiply(0.6)).text(text));
}

fn cpu(cpu: &Cpu, temperature: Option<&Sensor>, graphs: &Graphs, ui: &mut Ui) {
    card(ui, "Prozessor", cpu.name.as_deref(), |ui| {
        bar(ui, cpu.load, format::optional(cpu.load, 0, "%"));
        graphs.percent(ui, Series::CpuLoad);
        ui.columns(2, |columns| {
            let [left, right] = columns else {
                return;
            };
            left.weak("Takt, Durchschnitt");
            let clock = [(Series::CpuClock, ACCENT)];
            graphs.show(left, &clock, &Scale::Highest(1000.0), |top| {
                format::optional(Some(top), 0, "MHz")
            });
            let text = temperature.map(|sensor| format::sensor(sensor.kind, sensor.value));
            let heat = temperature.map_or(Heat::Normal, sensor_heat);
            right.horizontal(|ui| {
                ui.weak("Temperatur");
                ui.colored_label(
                    heat_color(heat, ui),
                    text.as_deref().unwrap_or(format::MISSING),
                );
            });
            let line = [(Series::CpuTemperature, line_color(heat))];
            graphs.show(right, &line, &Scale::Fixed(100.0), |top| {
                format::optional(Some(top), 0, "°C")
            });
        });
        ui.columns(2, |columns| {
            let half = cpu.cores.len().div_ceil(2);
            for (ui, cores) in columns.iter_mut().zip(cpu.cores.chunks(half.max(1))) {
                for core in cores {
                    let load = format::optional(core.load, 0, "%");
                    let clock = format::optional(core.mhz, 0, "MHz");
                    bar(
                        ui,
                        core.load,
                        format!("Kern {}: {load}, {clock}", core.number),
                    );
                }
            }
        });
    });
}

fn part(used: u64, total: u64) -> Option<f32> {
    (total > 0).then(|| (used as f64 / total as f64 * 100.0) as f32)
}

fn used_of(used: u64, total: u64) -> String {
    format!("{} von {}", format::bytes(used), format::bytes(total))
}

fn memory(memory: &Memory, graphs: &Graphs, ui: &mut Ui) {
    card(ui, "Arbeitsspeicher", None, |ui| {
        let used = memory.used();
        bar(ui, part(used, memory.total), used_of(used, memory.total));
        graphs.percent(ui, Series::Memory);
        if memory.swap_total > 0 {
            let used = memory.swap_used();
            let text = format!("Swap: {}", used_of(used, memory.swap_total));
            bar(ui, part(used, memory.swap_total), text);
        } else {
            ui.weak("Kein Swap eingerichtet");
        }
    });
}

fn gpu(gpu: &Gpu, graphs: &Graphs, ui: &mut Ui) {
    let maker = match gpu.maker {
        GpuMaker::Nvidia => "NVIDIA",
        GpuMaker::Amd => "AMD",
        GpuMaker::Intel => "Intel",
    };
    let name = gpu.name.as_deref().unwrap_or(maker);
    card(ui, "Grafikkarte", Some(name), |ui| {
        if gpu.asleep {
            ui.weak("Schläft gerade, um Strom zu sparen.");
            return;
        }
        if gpu.load.is_none() && gpu.maker == GpuMaker::Intel {
            ui.weak("Die Auslastung zeigt Intels Treiber nur Administratoren.");
        } else {
            bar(ui, gpu.load, format::optional(gpu.load, 0, "%"));
            graphs.percent(ui, Series::GpuLoad(gpu.id));
        }
        if let (Some(used), Some(total)) = (gpu.memory_used, gpu.memory_total) {
            let text = format!("Speicher: {}", used_of(used, total));
            bar(ui, part(used, total), text);
        }
        let heat = gpu_heat(gpu);
        ui.horizontal_wrapped(|ui| {
            let text = format!("Temperatur {}", format::optional(gpu.temperature, 0, "°C"));
            ui.colored_label(heat_color(heat, ui), text);
            let fan = match gpu.fan_rpm {
                Some(rpm) => format::sensor(SensorKind::Fan, rpm.into()),
                None => format::optional(gpu.fan, 0, "%"),
            };
            ui.label(format!("Lüfter {fan}"));
            ui.label(format!("Leistung {}", format::optional(gpu.power, 1, "W")));
            ui.label(format!("Takt {}", format::optional(gpu.mhz, 0, "MHz")));
        });
        if gpu.temperature.is_some() {
            let line = [(Series::GpuTemperature(gpu.id), line_color(heat))];
            graphs.show(ui, &line, &Scale::Fixed(100.0), |top| {
                format::optional(Some(top), 0, "°C")
            });
        }
    });
}

fn is_discharging(battery: &Battery) -> bool {
    battery.status.as_deref() == Some("Discharging")
}

/// `only` means that a single battery feeds the computer.
fn battery(battery: &Battery, only: bool, ui: &mut Ui) {
    card(ui, "Akku", Some(&battery.name), |ui| {
        let status = match battery.status.as_deref() {
            Some("Charging") => "lädt",
            Some("Discharging") => "entlädt",
            Some("Full") => "voll",
            Some("Not charging") => "lädt nicht",
            _ => "Zustand unbekannt",
        };
        // Not `bar`: a full battery is no reason for a warning.
        let text = format!("{}, {status}", format::optional(battery.percent, 0, "%"));
        let bar = ProgressBar::new(battery.percent.unwrap_or(0.0) / 100.0);
        ui.add(bar.fill(ACCENT.gamma_multiply(0.6)).text(text));
        let power = match battery.status.as_deref() {
            // It feeds everything, so this is what the whole computer uses.
            Some("Discharging") if only => "Verbrauch des Computers",
            Some("Discharging") => "Liefert gerade",
            Some("Charging") => "Lädt mit",
            _ => "Leistung",
        };
        ui.label(format!(
            "{power} {}, Gesundheit {}",
            format::optional(battery.power, 1, "W"),
            format::optional(battery.health, 0, "%")
        ));
    });
}

fn disks(disks: &[Disk], graphs: &Graphs, ui: &mut Ui) {
    if disks.is_empty() {
        return;
    }
    card(ui, "Datenträger", None, |ui| {
        graphs.speeds(ui, Series::DiskRead, Series::DiskWrite);
        table(
            ui,
            "disks",
            ["Name", "Lesen", "Schreiben", "Ausgelastet"],
            |ui| {
                for disk in disks {
                    ui.label(&disk.name)
                        .on_hover_text(disk.model.as_deref().unwrap_or("Modell unbekannt"));
                    ui.colored_label(ACCENT, speed(disk.read));
                    ui.colored_label(SECOND, speed(disk.written));
                    ui.label(format::optional(disk.busy, 0, "%"));
                    ui.end_row();
                }
            },
        );
    });
}

fn networks(networks: &[Network], graphs: &Graphs, ui: &mut Ui) {
    if networks.is_empty() {
        return;
    }
    card(ui, "Netzwerk", None, |ui| {
        graphs.speeds(ui, Series::NetIn, Series::NetOut);
        table(
            ui,
            "networks",
            ["Name", "Empfangen", "Senden", "Art"],
            |ui| {
                for network in networks {
                    ui.label(&network.name);
                    ui.colored_label(ACCENT, speed(network.received));
                    ui.colored_label(SECOND, speed(network.sent));
                    ui.label(if network.wireless { "WLAN" } else { "Kabel" });
                    ui.end_row();
                }
            },
        );
    });
}

fn sensors(state: &State, sensors: &[Sensor], ui: &mut Ui) {
    let mut found = false;
    for (kind, title) in [
        (SensorKind::Temperature, "Temperaturen"),
        (SensorKind::Fan, "Lüfter"),
        (SensorKind::Power, "Leistung"),
        (SensorKind::Voltage, "Spannungen"),
        (SensorKind::Current, "Ströme"),
    ] {
        let sensors: Vec<_> = sensors
            .iter()
            .filter(|sensor| sensor.kind == kind)
            .collect();
        if sensors.is_empty() {
            continue;
        }
        found = true;
        card(ui, title, None, |ui| {
            table(ui, title, ["Sensor", "Min", "Aktuell", "Max"], |ui| {
                for sensor in sensors {
                    let range = state.range(sensor);
                    let device = device(sensor);
                    ui.label(format!("{device}: {}", sensor.label));
                    ui.weak(format::sensor(kind, range.min));
                    let color = heat_color(sensor_heat(sensor), ui);
                    let mut text = format::sensor(kind, sensor.value);
                    if sensor_heat(sensor) == Heat::Hot {
                        text.push_str(" heiß");
                    }
                    ui.label(RichText::new(text).color(color).strong())
                        .on_hover_text(limit_text(sensor));
                    ui.weak(format::sensor(kind, range.max));
                    ui.end_row();
                }
            });
        });
    }
    if !found {
        card(ui, "Sensoren", None, |ui| {
            ui.weak("Dieser Computer zeigt keine Temperaturen oder Lüfter an.");
        });
    } else if !sensors
        .iter()
        .any(|sensor| sensor.kind == SensorKind::Power && device(sensor) == "Prozessor")
    {
        ui.weak("Die Leistung des Prozessors zeigt Linux nur Administratoren.");
    }
}

/// From when on a value is shown as hot.
fn limit_text(sensor: &Sensor) -> String {
    match (
        sensor.kind,
        sensor
            .high
            .into_iter()
            .chain(sensor.critical)
            .reduce(f64::min),
    ) {
        (SensorKind::Temperature, Some(limit)) => {
            format!(
                "Heiß ab {} (vom Hersteller)",
                format::sensor(sensor.kind, limit)
            )
        }
        (SensorKind::Temperature, None) => {
            let limit = format::sensor(sensor.kind, crate::state::HOT);
            format!("Heiß ab {limit} (üblicher Wert, der Hersteller nennt keinen)")
        }
        _ => "Aktueller Wert".into(),
    }
}

/// A name for the chip that says something to people.
fn device(sensor: &Sensor) -> &str {
    match (sensor.chip.as_str(), &sensor.model) {
        (_, Some(model)) => model,
        ("coretemp" | "k10temp" | "zenpower", _) => "Prozessor",
        ("amdgpu" | "radeon" | "nouveau" | "i915" | "xe", _) => "Grafikkarte",
        ("nvme" | "drivetemp", _) => "Datenträger",
        ("acpitz" | "thermal", _) => "System",
        (chip, _) => chip,
    }
}

fn table(ui: &mut Ui, id: &str, titles: [&str; 4], rows: impl FnOnce(&mut Ui)) {
    Grid::new(id)
        .num_columns(titles.len())
        .striped(true)
        .spacing(vec2(20.0, 5.0))
        .show(ui, |ui| {
            for title in titles {
                ui.weak(title);
            }
            ui.end_row();
            rows(ui);
        });
}
