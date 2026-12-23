//! The tab for hardware values.

use egui::{
    CentralPanel, Color32, Frame, Grid, Panel, ProgressBar, RichText, ScrollArea, Ui, vec2,
};
use sysmon_sensors::{Battery, Cpu, Disk, Gpu, Memory, Sensor, SensorKind};

use super::{ACCENT, HOT, WARM, heat_color};
use crate::format;
use crate::state::{Action, State, heat, sensor_heat};

pub(super) fn show(state: &State, ui: &mut Ui, actions: &mut Vec<Action>) {
    Panel::top("hardware toolbar").show(ui, |ui| {
        ui.add_space(4.0);
        if ui.button("Min/Max zurücksetzen").clicked() {
            actions.push(Action::ResetRanges);
        }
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
                cpu(&snapshot.cpu, left);
                if let Some(value) = &snapshot.memory {
                    memory(value, left);
                }
                for value in &snapshot.gpus {
                    gpu(value, left);
                }
                for value in &snapshot.batteries {
                    battery(value, left);
                }
                sensors(state, &snapshot.sensors, right);
                disks(&snapshot.disks, right);
            });
        });
    });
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

fn cpu(cpu: &Cpu, ui: &mut Ui) {
    card(ui, "Prozessor", cpu.name.as_deref(), |ui| {
        bar(ui, cpu.load, format::optional(cpu.load, 0, "%"));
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

fn memory(memory: &Memory, ui: &mut Ui) {
    card(ui, "Arbeitsspeicher", None, |ui| {
        let used = memory.used();
        bar(ui, part(used, memory.total), used_of(used, memory.total));
        if memory.swap_total > 0 {
            let used = memory.swap_used();
            let text = format!("Swap: {}", used_of(used, memory.swap_total));
            bar(ui, part(used, memory.swap_total), text);
        } else {
            ui.weak("Kein Swap eingerichtet");
        }
    });
}

fn gpu(gpu: &Gpu, ui: &mut Ui) {
    card(ui, "Grafikkarte", Some(&gpu.name), |ui| {
        bar(ui, gpu.load, format::optional(gpu.load, 0, "%"));
        if let (Some(used), Some(total)) = (gpu.memory_used, gpu.memory_total) {
            let text = format!("Speicher: {}", used_of(used, total));
            bar(ui, part(used, total), text);
        }
        ui.horizontal_wrapped(|ui| {
            let text = format!("Temperatur {}", format::optional(gpu.temperature, 0, "°C"));
            let color = gpu.temperature.map(|value| heat(value.into(), None, None));
            let color = color.map_or(ui.visuals().text_color(), |heat| heat_color(heat, ui));
            ui.colored_label(color, text);
            ui.label(format!("Lüfter {}", format::optional(gpu.fan, 0, "%")));
            ui.label(format!("Leistung {}", format::optional(gpu.power, 1, "W")));
            ui.label(format!("Takt {}", format::optional(gpu.mhz, 0, "MHz")));
        });
    });
}

fn battery(battery: &Battery, ui: &mut Ui) {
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
        ui.label(format!(
            "Leistung {}, Gesundheit {}",
            format::optional(battery.power, 1, "W"),
            format::optional(battery.health, 0, "%")
        ));
    });
}

fn disks(disks: &[Disk], ui: &mut Ui) {
    if disks.is_empty() {
        return;
    }
    card(ui, "Datenträger", None, |ui| {
        let speed = |value: Option<f64>| {
            value.map_or(format::MISSING.into(), |value| {
                format!("{}/s", format::bytes(value as u64))
            })
        };
        table(
            ui,
            "disks",
            ["Name", "Lesen", "Schreiben", "Ausgelastet"],
            |ui| {
                for disk in disks {
                    ui.label(&disk.name)
                        .on_hover_text(disk.model.as_deref().unwrap_or("Modell unbekannt"));
                    ui.label(speed(disk.read));
                    ui.label(speed(disk.written));
                    ui.label(format::optional(disk.busy, 0, "%"));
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
                    ui.label(
                        RichText::new(format::sensor(kind, sensor.value))
                            .color(color)
                            .strong(),
                    );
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
