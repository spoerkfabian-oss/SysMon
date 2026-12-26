//! Which parts are too hot, with names that say something to people.

use sysmon_sensors::{GpuMaker, Sensor, Snapshot};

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

/// Everything that is too hot, each device once with its hottest sensor.
pub(crate) fn hot_parts(snapshot: &Snapshot) -> Vec<HotPart> {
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
    let part = |sensor: &Sensor| HotPart {
        name: device(sensor).to_owned(),
        value: format::sensor(sensor.kind, sensor.value),
    };
    let mut hot: Vec<_> = hottest.into_iter().map(part).collect();
    // Cards of AMD and Intel are already there as sensors.
    let gpus = snapshot.gpus.iter();
    let gpus = gpus.filter(|gpu| gpu.maker == GpuMaker::Nvidia && gpu_heat(gpu) == Heat::Hot);
    hot.extend(gpus.map(|gpu| HotPart {
        name: "Graphics card".into(),
        value: format::optional(gpu.temperature, 0, "°C"),
    }));
    hot
}

/// A name for the chip that says something to people.
pub(crate) fn device(sensor: &Sensor) -> &str {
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
