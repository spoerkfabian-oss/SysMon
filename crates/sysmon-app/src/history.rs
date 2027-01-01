//! The values of the last minutes, for the graphs.

use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use sysmon_sensors::{Cpu, GpuId, Sensor, SensorId, SensorKind, Snapshot};

use crate::monitor::RARELY;
use crate::processes::Uses;

/// Between two points further apart, nothing was measured.
pub(crate) const GAP: Duration = Duration::from_secs(3);

/// One line in a graph. Disks, networks and batteries by their names.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Series {
    /// Percent.
    CpuLoad,
    /// Percent, only what the system itself does.
    CpuSystem,
    /// Average of all cores in MHz.
    CpuClock,
    /// Degrees Celsius.
    CpuTemperature,
    /// Percent.
    Core(u32),
    /// MHz.
    CoreClock(u32),
    /// Percent.
    Memory,
    /// Percent.
    Swap,
    /// Bytes, as the next five.
    Free,
    Cached,
    Reserved,
    Shared,
    System,
    Unwritten,
    /// Percent of the time.
    WaitingForMemory,
    /// Bytes per second.
    SwappedIn,
    SwappedOut,
    /// Per second.
    DiskAccesses(String),
    /// Milliseconds.
    DiskAnswer(String),
    /// Percent of the time.
    DiskBusy(String),
    /// Bytes per second, as the next three.
    DiskRead(String),
    DiskWrite(String),
    NetIn(String),
    NetOut(String),
    /// All disks together, bytes per second, as the next three.
    AllRead,
    AllWritten,
    AllReceived,
    AllSent,
    /// Percent.
    GpuLoad(GpuId),
    /// Percent, only the units for video.
    GpuVideo(GpuId),
    /// Bytes.
    GpuMemory(GpuId),
    /// MHz.
    GpuClock(GpuId),
    /// Degrees Celsius.
    GpuTemperature(GpuId),
    /// Watts.
    GpuPower(GpuId),
    /// Turns per minute, or else percent.
    GpuFan(GpuId),
    /// In the unit of its kind.
    Sensor(SensorId),
    /// Percent.
    Charge(String),
    /// Watts.
    BatteryPower(String),
    /// Of the chosen program. Percent.
    ProgramLoad,
    /// Bytes.
    ProgramMemory,
    /// Bytes per second.
    ProgramDisk,
    /// Percent.
    ProgramGpu,
}

/// All values of a snapshot that can be drawn.
fn values(snapshot: &Snapshot) -> Vec<(Series, Option<f64>)> {
    let cpu = &snapshot.cpu;
    let temperature = cpu_temperature(&snapshot.sensors).map(|sensor| sensor.value);
    let mut values = vec![
        (Series::CpuLoad, cpu.load.map(f64::from)),
        (Series::CpuSystem, cpu.system.map(f64::from)),
        (Series::CpuClock, cpu_clock(cpu)),
        (Series::CpuTemperature, temperature),
    ];
    for core in &cpu.cores {
        values.push((Series::Core(core.number), core.load.map(f64::from)));
        values.push((Series::CoreClock(core.number), core.mhz.map(f64::from)));
    }
    let part = |used: u64, total: u64| (total > 0).then(|| used as f64 / total as f64 * 100.0);
    let memory = snapshot.memory.unwrap_or_default();
    values.push((Series::Memory, part(memory.used(), memory.total)));
    values.push((Series::Swap, part(memory.swap_used(), memory.swap_total)));
    for (series, bytes) in [
        (Series::Free, memory.free),
        (Series::Cached, memory.cached),
        (Series::Reserved, memory.committed),
        (Series::Shared, memory.shared),
        (Series::System, memory.system),
        (Series::Unwritten, memory.unwritten),
    ] {
        values.push((series, bytes.map(|bytes| bytes as f64)));
    }
    values.push((Series::WaitingForMemory, memory.waiting.map(f64::from)));
    values.push((Series::SwappedIn, memory.swapped_in));
    values.push((Series::SwappedOut, memory.swapped_out));
    for sensor in &snapshot.sensors {
        values.push((Series::Sensor(sensor.id.clone()), Some(sensor.value)));
    }
    values.extend([
        (Series::AllRead, sum(snapshot.disks.iter().map(|d| d.read))),
        (
            Series::AllWritten,
            sum(snapshot.disks.iter().map(|d| d.written)),
        ),
        (
            Series::AllReceived,
            sum(snapshot.networks.iter().map(|n| n.received)),
        ),
        (
            Series::AllSent,
            sum(snapshot.networks.iter().map(|n| n.sent)),
        ),
    ]);
    for disk in &snapshot.disks {
        let name = || disk.name.clone();
        values.push((Series::DiskBusy(name()), disk.busy.map(f64::from)));
        values.push((Series::DiskAccesses(name()), disk.accesses));
        values.push((Series::DiskAnswer(name()), disk.answer));
        values.push((Series::DiskRead(name()), disk.read));
        values.push((Series::DiskWrite(name()), disk.written));
    }
    for network in &snapshot.networks {
        values.push((Series::NetIn(network.name.clone()), network.received));
        values.push((Series::NetOut(network.name.clone()), network.sent));
    }
    for gpu in &snapshot.gpus {
        values.push((Series::GpuLoad(gpu.id), gpu.load.map(f64::from)));
        values.push((Series::GpuVideo(gpu.id), gpu.video.map(f64::from)));
        let memory = gpu.memory_used.map(|bytes| bytes as f64);
        values.push((Series::GpuMemory(gpu.id), memory));
        values.push((Series::GpuClock(gpu.id), gpu.mhz.map(f64::from)));
        let temperature = gpu.temperature.map(f64::from);
        values.push((Series::GpuTemperature(gpu.id), temperature));
        values.push((Series::GpuPower(gpu.id), gpu.power.map(f64::from)));
        let fan = gpu.fan_rpm.or(gpu.fan);
        values.push((Series::GpuFan(gpu.id), fan.map(f64::from)));
    }
    for battery in &snapshot.batteries {
        let name = || battery.name.clone();
        values.push((Series::Charge(name()), battery.percent.map(f64::from)));
        values.push((Series::BatteryPower(name()), battery.power));
    }
    values
}

/// Adds up what is known. `None` if nothing is.
pub(crate) fn sum<T: std::ops::Add<Output = T>>(
    values: impl Iterator<Item = Option<T>>,
) -> Option<T> {
    values.flatten().reduce(|a, b| a + b)
}

/// The average of all cores in MHz.
pub(crate) fn cpu_clock(cpu: &Cpu) -> Option<f64> {
    let clocks = cpu.cores.iter().filter_map(|core| core.mhz);
    let (count, total) = clocks.fold((0u32, 0.0), |(count, total), mhz| {
        (count + 1, total + f64::from(mhz))
    });
    (count > 0).then(|| total / f64::from(count))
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
#[derive(Debug)]
pub(crate) struct History {
    lines: HashMap<Series, Points>,
    /// How far the graphs go back.
    length: Duration,
}

impl Default for History {
    fn default() -> Self {
        Self::new(Duration::from_secs(60))
    }
}

impl History {
    pub(crate) fn new(length: Duration) -> Self {
        Self {
            lines: HashMap::new(),
            length,
        }
    }

    pub(crate) fn length(&self) -> Duration {
        self.length
    }

    /// Values that are already forgotten do not come back.
    pub(crate) fn set_length(&mut self, length: Duration) {
        self.length = length;
    }

    /// Adds a snapshot and forgets what is too old.
    pub(crate) fn add(&mut self, snapshot: &Snapshot) {
        self.note(snapshot.time, values(snapshot));
    }

    /// Adds what some processes use together.
    pub(crate) fn add_program(&mut self, now: Duration, uses: &Uses) {
        let values = vec![
            (Series::ProgramLoad, uses.load.map(f64::from)),
            (Series::ProgramMemory, uses.memory.map(|bytes| bytes as f64)),
            (Series::ProgramDisk, uses.disk),
            (Series::ProgramGpu, uses.gpu.map(f64::from)),
        ];
        self.note(now, values);
    }

    fn note(&mut self, time: Duration, values: Vec<(Series, Option<f64>)>) {
        let mut now: HashMap<_, _> = values.into_iter().collect();
        for series in now.keys() {
            if !self.lines.contains_key(series) {
                self.lines.insert(series.clone(), Points::new());
            }
        }
        // Older values that stay, so that a line reaches the left edge.
        let spare = self.length / 10;
        // Also those of a part that is gone, so that its line ends.
        for (series, points) in &mut self.lines {
            // Time never runs backwards, so this is the same moment again.
            points.pop_back_if(|(last, _)| *last >= time);
            points.push_back((time, now.remove(series).flatten()));
            let start = time.saturating_sub(self.length + spare);
            while points.get(1).is_some_and(|(time, _)| *time <= start) {
                points.pop_front();
            }
        }
        self.lines
            .retain(|_, points| points.iter().any(|(_, value)| value.is_some()));
    }

    /// Whether there is any value to draw.
    pub(crate) fn knows(&self, series: &Series) -> bool {
        self.lines.contains_key(series)
    }

    /// The unbroken pieces of a line, each with at least one point.
    pub(crate) fn pieces(&self, series: &Series) -> Vec<Vec<(Duration, f64)>> {
        let mut pieces: Vec<Vec<(Duration, f64)>> = Vec::new();
        let mut last = None;
        let gap = match series {
            // While no programs are on the screen, they are read rarely.
            Series::ProgramLoad
            | Series::ProgramMemory
            | Series::ProgramDisk
            | Series::ProgramGpu => RARELY + GAP,
            _ => GAP,
        };
        for (time, value) in self.lines.get(series).into_iter().flatten() {
            if let Some(value) = value {
                let connected = last.is_some_and(|last| time.saturating_sub(last) <= gap);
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
    use sysmon_sensors::{Disk, Gpu};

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
        let pieces = history.pieces(&Series::CpuLoad).into_iter();
        pieces
            .map(|piece| piece.iter().map(|(time, _)| time.as_secs()).collect())
            .collect()
    }

    #[test]
    fn a_program_that_is_read_rarely_still_has_a_line() {
        let mut history = History::default();
        for seconds in [0, 11, 22, 40] {
            let uses = Uses {
                load: Some(1.0),
                ..Uses::default()
            };
            history.add_program(Duration::from_secs(seconds), &uses);
        }
        let pieces = history.pieces(&Series::ProgramLoad);
        let lengths: Vec<_> = pieces.iter().map(Vec::len).collect();
        assert_eq!(lengths, [3, 1]);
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
        assert!(history.pieces(&Series::Memory).is_empty());
    }

    #[test]
    fn only_the_last_minute_stays() {
        let mut history = History::default();
        for time in 0..200 {
            history.add(&load(time, Some(1.0)));
        }
        // Some more than a minute, so that lines reach the left edge.
        let expected: Vec<_> = (133..200).collect();
        assert_eq!(times(&history), [expected]);
        history.add(&load(199, Some(2.0)));
        let pieces = history.pieces(&Series::CpuLoad);
        assert_eq!(pieces[0].len(), 67, "the same moment counts once");
        assert_eq!(pieces[0][66].1, 2.0);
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
        assert_eq!(history.pieces(&Series::GpuLoad(id)).len(), 3);
        assert!(history.pieces(&Series::GpuTemperature(id)).is_empty());
    }

    #[test]
    fn every_disk_has_its_own_line_until_it_is_forgotten() {
        let disk = |name: &str, read| Disk {
            name: name.into(),
            read,
            ..Disk::default()
        };
        let sample = |time, disks| Snapshot {
            time: Duration::from_secs(time),
            disks,
            ..Snapshot::default()
        };
        let line = |history: &History, name: &str| history.pieces(&Series::DiskRead(name.into()));
        let mut history = History::default();
        history.add(&sample(
            0,
            vec![disk("sda", Some(5.0)), disk("sdb", Some(7.0))],
        ));
        history.add(&sample(1, vec![disk("sda", Some(6.0)), disk("sdc", None)]));
        assert_eq!(line(&history, "sda")[0].len(), 2);
        assert_eq!(line(&history, "sdb"), [[(Duration::ZERO, 7.0)]]);
        assert!(line(&history, "sdc").is_empty());
        for time in 2..70 {
            history.add(&sample(time, vec![disk("sda", Some(6.0))]));
        }
        assert_eq!(
            history.lines.len(),
            2,
            "no memory for disks that are long gone"
        );
    }
}
