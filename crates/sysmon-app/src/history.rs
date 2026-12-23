//! The values of the last minute, for the graphs.

use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use sysmon_sensors::{Gpu, GpuId, Sensor, SensorKind, Snapshot};

/// How far the graphs go back.
pub(crate) const LENGTH: Duration = Duration::from_secs(60);
/// Between two points further apart, nothing was measured.
const GAP: Duration = Duration::from_secs(3);

/// One line in a graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Series {
    /// Percent.
    CpuLoad,
    /// Average of all cores in MHz.
    CpuClock,
    /// Degrees Celsius.
    CpuTemperature,
    /// Percent.
    Memory,
    /// Bytes per second of all disks together, as the next three.
    DiskRead,
    DiskWrite,
    NetIn,
    NetOut,
    /// Percent.
    GpuLoad(GpuId),
    /// Degrees Celsius.
    GpuTemperature(GpuId),
}

impl Series {
    /// Those that every computer has.
    const ALWAYS: [Self; 8] = [
        Self::CpuLoad,
        Self::CpuClock,
        Self::CpuTemperature,
        Self::Memory,
        Self::DiskRead,
        Self::DiskWrite,
        Self::NetIn,
        Self::NetOut,
    ];

    fn value(self, snapshot: &Snapshot) -> Option<f64> {
        let disks = &snapshot.disks;
        let networks = &snapshot.networks;
        let gpu = |id: GpuId| -> Option<&Gpu> { snapshot.gpus.iter().find(|gpu| gpu.id == id) };
        match self {
            Self::CpuLoad => snapshot.cpu.load.map(f64::from),
            Self::CpuClock => {
                let clocks = snapshot.cpu.cores.iter().filter_map(|core| core.mhz);
                let (count, total) = clocks.fold((0u32, 0.0), |(count, total), mhz| {
                    (count + 1, total + f64::from(mhz))
                });
                (count > 0).then(|| total / f64::from(count))
            }
            Self::CpuTemperature => cpu_temperature(&snapshot.sensors).map(|sensor| sensor.value),
            Self::Memory => {
                let memory = snapshot.memory.filter(|memory| memory.total > 0)?;
                Some(memory.used() as f64 / memory.total as f64 * 100.0)
            }
            Self::DiskRead => sum(disks.iter().map(|disk| disk.read)),
            Self::DiskWrite => sum(disks.iter().map(|disk| disk.written)),
            Self::NetIn => sum(networks.iter().map(|network| network.received)),
            Self::NetOut => sum(networks.iter().map(|network| network.sent)),
            Self::GpuLoad(id) => gpu(id)?.load.map(f64::from),
            Self::GpuTemperature(id) => gpu(id)?.temperature.map(f64::from),
        }
    }
}

/// `None` if nothing was measured at all.
fn sum(values: impl Iterator<Item = Option<f64>>) -> Option<f64> {
    values.flatten().reduce(|a, b| a + b)
}

/// The sensor that stands for the whole processor.
pub(crate) fn cpu_temperature(sensors: &[Sensor]) -> Option<&Sensor> {
    let find = |chips: &[&str], label: &str| {
        let matching = sensors.iter().filter(|sensor| {
            sensor.kind == SensorKind::Temperature
                && chips.contains(&sensor.chip.as_str())
                && sensor.label.starts_with(label)
        });
        // Computers with several processors: the hottest one.
        matching.max_by(|a, b| a.value.total_cmp(&b.value))
    };
    const AMD: &[&str] = &["k10temp", "zenpower"];
    // Tctl can be higher than the real temperature, Tdie is the real one.
    find(&["coretemp"], "Package id")
        .or_else(|| find(AMD, "Tdie"))
        .or_else(|| find(AMD, "Tctl"))
        .or_else(|| find(&["thermal"], "x86_pkg_temp"))
}

/// Points of time with a value, or `None` where it was missing.
type Points = VecDeque<(Duration, Option<f64>)>;

/// The values of all lines.
#[derive(Debug, Default)]
pub(crate) struct History(HashMap<Series, Points>);

impl History {
    /// Adds a snapshot and forgets what is too old.
    pub(crate) fn add(&mut self, snapshot: &Snapshot) {
        let gpus = snapshot.gpus.iter();
        let gpus = gpus.flat_map(|gpu| [Series::GpuLoad(gpu.id), Series::GpuTemperature(gpu.id)]);
        for series in Series::ALWAYS.into_iter().chain(gpus) {
            self.0.entry(series).or_default();
        }
        // Also those of a card that is gone, so that its line ends.
        for (series, points) in &mut self.0 {
            // Time never runs backwards, so this is the same moment again.
            points.pop_back_if(|(time, _)| *time >= snapshot.time);
            points.push_back((snapshot.time, series.value(snapshot)));
            let start = snapshot.time.saturating_sub(LENGTH);
            // One older point stays, so that the line reaches the left edge.
            while points.get(1).is_some_and(|(time, _)| *time <= start) {
                points.pop_front();
            }
        }
    }

    /// The unbroken pieces of a line, each with at least one point.
    pub(crate) fn pieces(&self, series: Series) -> Vec<Vec<(Duration, f64)>> {
        let mut pieces: Vec<Vec<(Duration, f64)>> = Vec::new();
        let mut last = None;
        for (time, value) in self.0.get(&series).into_iter().flatten() {
            if let Some(value) = value {
                let connected = last.is_some_and(|last| time.saturating_sub(last) <= GAP);
                match pieces.last_mut().filter(|_| connected) {
                    Some(piece) => piece.push((*time, *value)),
                    None => pieces.push(vec![(*time, *value)]),
                }
            }
            last = value.map(|_| *time);
        }
        pieces
    }
}

#[cfg(test)]
mod tests {
    use sysmon_sensors::{Cpu, Disk};

    use super::*;

    fn load(seconds: u64, load: Option<f32>) -> Snapshot {
        Snapshot {
            time: Duration::from_secs(seconds),
            cpu: Cpu {
                load,
                ..Cpu::default()
            },
            ..Snapshot::default()
        }
    }

    fn times(history: &History) -> Vec<Vec<u64>> {
        let pieces = history.pieces(Series::CpuLoad).into_iter();
        pieces
            .map(|piece| piece.iter().map(|(time, _)| time.as_secs()).collect())
            .collect()
    }

    #[test]
    fn missing_values_and_pauses_break_the_line() {
        let mut history = History::default();
        for (time, value) in [
            (1, None),
            (2, Some(5.0)),
            (3, Some(6.0)),
            (4, None),
            (5, Some(7.0)),
            (20, Some(8.0)),
        ] {
            history.add(&load(time, value));
        }
        assert_eq!(times(&history), [vec![2, 3], vec![5], vec![20]]);
        assert!(history.pieces(Series::DiskRead).is_empty());
    }

    #[test]
    fn only_the_last_minute_stays() {
        let mut history = History::default();
        for time in 0..200 {
            history.add(&load(time, Some(1.0)));
        }
        let expected: Vec<_> = (139..200).collect();
        assert_eq!(times(&history), [expected]);
        history.add(&load(199, Some(2.0)));
        let pieces = history.pieces(Series::CpuLoad);
        assert_eq!(pieces[0].len(), 61, "the same moment counts once");
        assert_eq!(pieces[0][60].1, 2.0);
    }

    #[test]
    fn the_line_of_a_sleeping_or_missing_card_ends() {
        let id = GpuId::parse("0000:01:00.0").unwrap();
        let gpu = |load| Gpu {
            id,
            load,
            ..Gpu::default()
        };
        let mut history = History::default();
        let steps = [
            vec![gpu(Some(5.0))],
            vec![gpu(None)],
            vec![gpu(Some(6.0))],
            vec![],
            vec![gpu(Some(7.0))],
        ];
        for (time, gpus) in steps.into_iter().enumerate() {
            history.add(&Snapshot {
                time: Duration::from_secs(time as u64),
                gpus,
                ..Snapshot::default()
            });
        }
        assert_eq!(history.pieces(Series::GpuLoad(id)).len(), 3);
        assert!(history.pieces(Series::GpuTemperature(id)).is_empty());
    }

    #[test]
    fn disks_are_added_up_without_inventing_values() {
        let disk = |read| Disk {
            name: "sda".into(),
            model: None,
            read,
            written: None,
            busy: None,
        };
        let snapshot = Snapshot {
            disks: vec![disk(Some(5.0)), disk(None), disk(Some(2.0))],
            ..Snapshot::default()
        };
        assert_eq!(Series::DiskRead.value(&snapshot), Some(7.0));
        assert_eq!(Series::DiskWrite.value(&snapshot), None);
    }
}
