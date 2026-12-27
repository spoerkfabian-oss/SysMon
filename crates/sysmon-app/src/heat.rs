//! Which parts are too hot, with names that say something to people.

use sysmon_sensors::{GpuMaker, Sensor, SensorKind, Snapshot};

use crate::format;
use crate::state::{Heat, gpu_heat, sensor_heat};

/// A device that is too hot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HotPart {
    /// For example `CPU`.
    pub(crate) name: String,
    /// Its highest temperature with the unit.
    pub(crate) value: String,
}

/// Everything that is too hot, each device once with its hottest sensor. The user's own `limit` in °C
/// counts for processors and graphics cards instead of that of the maker.
pub(crate) fn hot_parts(snapshot: &Snapshot, limit: Option<u8>) -> Vec<HotPart> {
    let limit = limit.map(f64::from);
    let is_hot = |sensor: &Sensor| match limit.filter(|_| has_own_limit(sensor)) {
        Some(limit) => sensor.kind == SensorKind::Temperature && sensor.value >= limit,
        None => sensor_heat(sensor) == Heat::Hot,
    };
    let mut hottest: Vec<&Sensor> = Vec::new();
    for sensor in &snapshot.sensors {
        if !is_hot(sensor) {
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
    let part = |sensor: &Sensor| HotPart {
        name: device(sensor).to_owned(),
        value: format::sensor(sensor.kind, sensor.value),
    };
    let mut hot: Vec<_> = hottest.into_iter().map(part).collect();
    // Cards of AMD and Intel are already there as sensors.
    let gpus = snapshot.gpus.iter();
    let gpus = gpus.filter(|gpu| {
        let hot = match limit {
            Some(limit) => gpu
                .temperature
                .is_some_and(|value| f64::from(value) >= limit),
            None => gpu_heat(gpu) == Heat::Hot,
        };
        gpu.maker == GpuMaker::Nvidia && hot
    });
    hot.extend(gpus.map(|gpu| HotPart {
        name: "Graphics card".into(),
        value: format::degrees(gpu.temperature),
    }));
    hot
}

/// Whether this is a processor or a graphics card.
fn has_own_limit(sensor: &Sensor) -> bool {
    CPU_CHIPS.contains(&sensor.chip.as_str())
        || GPU_CHIPS.contains(&sensor.chip.as_str())
        || sensor.chip == "thermal" && sensor.label.starts_with("x86_pkg_temp")
}

const CPU_CHIPS: [&str; 3] = ["coretemp", "k10temp", "zenpower"];
const GPU_CHIPS: [&str; 5] = ["amdgpu", "radeon", "nouveau", "i915", "xe"];

/// A name for the chip that says something to people.
pub(crate) fn device(sensor: &Sensor) -> &str {
    match (sensor.chip.as_str(), &sensor.model) {
        (_, Some(model)) => model,
        (chip, _) if CPU_CHIPS.contains(&chip) => "CPU",
        (chip, _) if GPU_CHIPS.contains(&chip) => "Graphics card",
        ("nvme" | "drivetemp", _) => "Disk",
        ("acpitz" | "thermal", _) => "System",
        (chip, _) if chip.starts_with("iwlwifi") => "Wi-Fi",
        (chip, _) if chip.starts_with("BAT") => "Battery",
        (chip, _) => chip,
    }
}
