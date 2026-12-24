//! Tables of sensors with value, minimum and maximum, sorted by device.

use egui::{Align, CollapsingHeader, Label, Layout, RichText, Ui, vec2};
use sysmon_sensors::{Disk, Sensor, SensorKind, Snapshot};

use super::{heat_color, look};
use crate::format;
use crate::state::{Action, HOT, Heat, State, sensor_heat};

const ROW: f32 = 21.0;
/// Width of the columns with numbers, if there is room.
const NUMBER: f32 = 92.0;
const KINDS: [(SensorKind, &str); 5] = [
    (SensorKind::Temperature, "Temperatures"),
    (SensorKind::Fan, "Fans"),
    (SensorKind::Voltage, "Voltages"),
    (SensorKind::Power, "Powers"),
    (SensorKind::Current, "Currents"),
];

/// All sensors, every device with its own part that can be closed.
pub(super) fn all(state: &State, sensors: &[Sensor], ui: &mut Ui, actions: &mut Vec<Action>) {
    if sensors.is_empty() {
        ui.weak("This computer shows no temperatures or fans.");
        return;
    }
    head(ui, actions);
    ui.spacing_mut().item_spacing.y = 2.0;
    let mut devices: Vec<(&str, Vec<&Sensor>)> = Vec::new();
    for sensor in sensors {
        // The kernel's own zones are one device each, with one sensor.
        let device = match sensor.chip.as_str() {
            "thermal" => "thermal",
            _ => sensor.id.chip(),
        };
        match devices.iter_mut().find(|(other, _)| *other == device) {
            Some((_, sensors)) => sensors.push(sensor),
            None => devices.push((device, vec![sensor])),
        }
    }
    // The most interesting first; the order inside stays.
    devices.sort_by_key(|(_, sensors)| sensors.first().map(|sensor| rank(sensor)));
    for (id, sensors) in devices {
        let name = sensors.first().map_or("", |sensor| device(sensor));
        CollapsingHeader::new(
            RichText::new(name)
                .font(look::title_font(look::TITLE))
                .strong(),
        )
        .id_salt(id)
        .default_open(true)
        .show_unindented(ui, |ui| kinds(state, &sensors, ui));
    }
}

/// The sensors of one device.
pub(super) fn table(state: &State, sensors: &[&Sensor], ui: &mut Ui, actions: &mut Vec<Action>) {
    head(ui, actions);
    kinds(state, sensors, ui);
}

fn rank(sensor: &Sensor) -> u8 {
    match device(sensor) {
        "CPU" => 0,
        "Graphics card" => 1,
        "System" => 3,
        _ => 2,
    }
}

fn head(ui: &mut Ui, actions: &mut Vec<Action>) {
    let name = |ui: &mut Ui| {
        if ui.small_button("Reset min/max").clicked() {
            actions.push(Action::ResetRanges);
        }
    };
    let titles = ["Value", "Min", "Max"].map(|title| RichText::new(title).weak());
    row(ui, true, name, titles);
}

fn kinds(state: &State, sensors: &[&Sensor], ui: &mut Ui) {
    ui.spacing_mut().item_spacing.y = 0.0;
    for (kind, title) in KINDS {
        let sensors = sensors.iter().filter(|sensor| sensor.kind == kind);
        for (number, sensor) in sensors.enumerate() {
            if number == 0 {
                ui.add_space(4.0);
                ui.weak(RichText::new(title).size(look::SMALL));
            }
            let range = state.range(sensor);
            let heat = sensor_heat(sensor);
            let mut value = format::sensor(kind, sensor.value);
            if heat == Heat::Hot {
                value.push_str(" hot");
            }
            let name = |ui: &mut Ui| {
                ui.add_space(12.0);
                ui.add(Label::new(label(sensor)).truncate())
                    .on_hover_text(limit_text(sensor));
            };
            let numbers = [
                RichText::new(value).color(heat_color(heat, ui)).strong(),
                RichText::new(format::sensor(kind, range.min)).weak(),
                RichText::new(format::sensor(kind, range.max)).weak(),
            ];
            row(ui, number % 2 == 0, name, numbers);
        }
    }
    ui.add_space(3.0);
}

/// One line: a name and three numbers that stand below each other in all lines.
fn row(ui: &mut Ui, striped: bool, name: impl FnOnce(&mut Ui), numbers: [RichText; 3]) {
    // Very wide lines are hard to follow.
    let width = ui.available_width().min(720.0);
    let number_width = NUMBER.min(width / 4.5);
    let (rect, _) = ui.allocate_exact_size(vec2(width, ROW), egui::Sense::hover());
    if striped {
        ui.painter().rect_filled(rect, 0.0, look::STRIPE);
    }
    let mut place = rect;
    place.max.x = (rect.right() - 3.0 * number_width).max(rect.left());
    let left = egui::UiBuilder::new()
        .max_rect(place)
        .layout(Layout::left_to_right(Align::Center));
    ui.scope_builder(left, name);
    for number in numbers {
        place.min.x = place.max.x;
        place.max.x += number_width;
        let right = egui::UiBuilder::new()
            .max_rect(place.shrink2(vec2(6.0, 0.0)))
            .layout(Layout::right_to_left(Align::Center));
        ui.scope_builder(right, |ui| ui.add(Label::new(number).extend()));
    }
}

/// The sensors that belong to a disk. None if two disks are the same product, because nobody
/// knows which is which.
pub(super) fn of_disk<'a>(disk: &Disk, snapshot: &'a Snapshot) -> Vec<&'a Sensor> {
    let same = snapshot.disks.iter().filter(|d| d.model == disk.model);
    if disk.model.is_none() || same.count() > 1 {
        return Vec::new();
    }
    let sensors = snapshot.sensors.iter();
    sensors
        .filter(|sensor| matches!(sensor.chip.as_str(), "nvme" | "drivetemp"))
        .filter(|sensor| sensor.model == disk.model)
        .collect()
}

pub(super) fn shows_cpu_power(sensors: &[Sensor]) -> bool {
    let mut sensors = sensors.iter();
    sensors.any(|sensor| sensor.kind == SensorKind::Power && device(sensor) == "CPU")
}

/// From when on a value is shown as hot.
fn limit_text(sensor: &Sensor) -> String {
    if sensor.kind != SensorKind::Temperature {
        return sensor.chip.clone();
    }
    let limits = sensor.high.into_iter().chain(sensor.critical);
    match limits.reduce(f64::min) {
        Some(limit) => {
            let limit = format::sensor(sensor.kind, limit);
            format!("Hot from {limit} (says the maker)")
        }
        None => {
            let limit = format::sensor(sensor.kind, HOT);
            format!("Hot from {limit} (a usual value, the maker gives none)")
        }
    }
}

/// The name of a sensor. Chips without names only number them, like `temp1`.
fn label(sensor: &Sensor) -> String {
    let names = [
        ("temp", "Temperature"),
        ("fan", "Fan"),
        ("in", "Voltage"),
        ("power", "Power"),
        ("curr", "Current"),
    ];
    let numbered = names.iter().find_map(|(start, name)| {
        let number = sensor.label.strip_prefix(start)?;
        number.parse::<u32>().ok()?;
        Some(format!("{name} {number}"))
    });
    numbered.unwrap_or_else(|| sensor.label.clone())
}

/// A name for the chip that says something to people.
pub(super) fn device(sensor: &Sensor) -> &str {
    match (sensor.chip.as_str(), &sensor.model) {
        (_, Some(model)) => model,
        ("coretemp" | "k10temp" | "zenpower", _) => "CPU",
        ("amdgpu" | "radeon" | "nouveau" | "i915" | "xe", _) => "Graphics card",
        ("nvme" | "drivetemp", _) => "Disk",
        ("acpitz" | "thermal", _) => "System",
        (chip, _) if chip.starts_with("iwlwifi") => "Wi-Fi",
        (chip, _) if chip.starts_with("BAT") => "Battery",
        (chip, _) => chip,
    }
}
