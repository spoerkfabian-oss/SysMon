//! Finds the programs that suddenly used much more in the last minutes.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Duration;

use sysmon_sensors::{Process, ProcessId};

use crate::apps::Apps;
use crate::processes::ProgramKey;

/// How far it looks back.
pub(crate) const LENGTH: Duration = Duration::from_secs(300);
/// Values this close together count as one, so that a single moment does not look like a peak.
const STEP: Duration = Duration::from_secs(5);
/// How many programs are named for each part of the computer.
const MOST: usize = 6;

/// What a program can use more of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    Cpu,
    Memory,
    Disk,
}

impl Part {
    pub(crate) const ALL: [Self; 3] = [Self::Cpu, Self::Memory, Self::Disk];

    fn value(self, process: &Process) -> Option<f64> {
        match self {
            Self::Cpu => process.load.map(f64::from),
            Self::Memory => process.memory.map(|bytes| bytes as f64),
            Self::Disk => process.disk,
        }
    }

    /// Less than this is no news.
    fn least(self) -> f64 {
        match self {
            Self::Cpu => 2.0,
            Self::Memory => 30e6,
            Self::Disk => 1e6,
        }
    }
}

/// The biggest rise of one program.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Peak {
    pub(crate) part: Part,
    pub(crate) key: ProgramKey,
    pub(crate) name: String,
    pub(crate) from: f64,
    pub(crate) to: f64,
    /// How long ago it was at the top.
    pub(crate) age: Duration,
    /// Whether it still runs.
    pub(crate) running: bool,
}

/// The sum of some values and how many they are, for each part.
type Sums = [(f64, u32); 3];

struct Slot {
    start: Duration,
    /// How many samples had any value of each part. A process that lived only in one of five counts a
    /// fifth, because others may have followed it.
    samples: [u32; 3],
    sums: HashMap<ProcessId, Sums>,
}

/// What every process has used in the last minutes.
#[derive(Default)]
pub(crate) struct Peaks {
    slots: VecDeque<Slot>,
    /// All processes in the slots, as they were seen last.
    known: HashMap<ProcessId, Process>,
    running: HashSet<ProcessId>,
    now: Duration,
}

impl std::fmt::Debug for Peaks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Peaks of {} processes", self.known.len())
    }
}

impl Peaks {
    /// Notes what the processes use at this time.
    pub(crate) fn add(&mut self, now: Duration, processes: &[Process]) {
        if processes.is_empty() {
            return;
        }
        self.now = now;
        let recent = |slot: &Slot| now.saturating_sub(slot.start) < STEP;
        if !self.slots.back().is_some_and(recent) {
            self.slots.push_back(Slot {
                start: now,
                samples: [0; 3],
                sums: HashMap::new(),
            });
        }
        while self
            .slots
            .front()
            .is_some_and(|slot| now.saturating_sub(slot.start) > LENGTH)
        {
            self.slots.pop_front();
        }
        self.running = processes.iter().map(|process| process.id).collect();
        if let Some(slot) = self.slots.back_mut() {
            for (samples, part) in slot.samples.iter_mut().zip(Part::ALL) {
                let known = processes.iter().any(|p| part.value(p).is_some());
                *samples += u32::from(known);
            }
        }
        for process in processes {
            if let Some(slot) = self.slots.back_mut() {
                let sums = slot.sums.entry(process.id).or_default();
                for (sum, part) in sums.iter_mut().zip(Part::ALL) {
                    if let Some(value) = part.value(process) {
                        *sum = (sum.0 + value, sum.1 + 1);
                    }
                }
            }
            self.known.insert(process.id, process.clone());
        }
        let slots = &self.slots;
        self.known
            .retain(|id, _| slots.iter().any(|slot| slot.sums.contains_key(id)));
    }

    /// How far back the values go.
    pub(crate) fn seen(&self) -> Duration {
        let first = self.slots.front().map_or(self.now, |slot| slot.start);
        self.now.saturating_sub(first)
    }

    /// The programs with the biggest rises, for each part the biggest first.
    pub(crate) fn find(&self, apps: &Apps) -> Vec<Peak> {
        let keys: HashMap<ProcessId, ProgramKey> = self
            .known
            .iter()
            .map(|(id, process)| (*id, ProgramKey::of(process, apps)))
            .collect();
        // For every slot, what each program used.
        let slots: Vec<HashMap<&ProgramKey, [Option<f64>; 3]>> = self
            .slots
            .iter()
            .map(|slot| {
                let mut programs: HashMap<_, [Option<f64>; 3]> = HashMap::new();
                for (id, sums) in &slot.sums {
                    let Some(key) = keys.get(id) else {
                        continue;
                    };
                    let values = programs.entry(key).or_default();
                    let parts = values.iter_mut().zip(sums).zip(slot.samples);
                    for ((value, (sum, count)), samples) in parts {
                        if *count > 0 {
                            *value.get_or_insert(0.0) += sum / f64::from(samples);
                        }
                    }
                }
                programs
            })
            .collect();
        let programs: HashSet<&ProgramKey> = keys.values().collect();
        let running: HashSet<&ProgramKey> =
            self.running.iter().filter_map(|id| keys.get(id)).collect();
        let mut all = Vec::new();
        for (place, part) in Part::ALL.into_iter().enumerate() {
            let mut peaks: Vec<_> = programs
                .iter()
                .filter_map(|key| {
                    let (from, to, at) = rise(&slots, key, place)?;
                    let start = self.slots.get(at)?.start;
                    (to - from >= part.least()).then(|| Peak {
                        part,
                        key: (*key).clone(),
                        name: self.name(key, &keys, apps),
                        from,
                        to,
                        age: self.now.saturating_sub(start),
                        running: running.contains(key),
                    })
                })
                .collect();
            peaks.sort_by(|a, b| {
                let rises = (b.to - b.from).total_cmp(&(a.to - a.from));
                rises.then_with(|| a.name.cmp(&b.name))
            });
            peaks.truncate(MOST);
            all.extend(peaks);
        }
        all
    }

    fn name(&self, key: &ProgramKey, keys: &HashMap<ProcessId, ProgramKey>, apps: &Apps) -> String {
        if let ProgramKey::App(id) = key
            && let Some(app) = apps.get(id)
        {
            return app.name.clone();
        }
        let same = keys.iter().filter(|(_, other)| *other == key);
        let oldest = same.map(|(id, _)| id).min();
        let process = oldest.and_then(|id| self.known.get(id));
        process.map_or_else(String::new, |process| process.name.clone())
    }
}

/// The biggest rise of a program from any earlier value: from, to, and the place of the top.
fn rise(
    slots: &[HashMap<&ProgramKey, [Option<f64>; 3]>],
    key: &ProgramKey,
    part: usize,
) -> Option<(f64, f64, usize)> {
    let first = slots.iter().position(|slot| slot.contains_key(key))?;
    // What was started meanwhile used nothing before.
    let mut lowest = (first > 0).then_some(0.0);
    let mut best: Option<(f64, f64, usize)> = None;
    for (at, slot) in slots.iter().enumerate().skip(first) {
        let Some(value) = slot.get(key).and_then(|values| values.get(part).copied()?) else {
            continue;
        };
        let low = lowest.map_or(value, |low: f64| low.min(value));
        if best.is_none_or(|(from, to, _)| value - low > to - from) {
            best = Some((low, value, at));
        }
        lowest = Some(low);
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(pid: u32, name: &str, load: Option<f32>, memory: u64) -> Process {
        Process {
            id: ProcessId::current(std::process::id())
                .unwrap()
                .with_pid(pid),
            parent: 1,
            paused: false,
            nice: 0,
            name: name.into(),
            load,
            memory: Some(memory),
            swap: None,
            disk: None,
            gpu: Vec::new(),
            gpu_memory: None,
            app: None,
            user: Some(1000),
            own: true,
            runner: false,
        }
    }

    fn at(seconds: u64) -> Duration {
        Duration::from_secs(1000 + seconds)
    }

    #[test]
    fn the_biggest_rise_comes_first_and_falling_is_none() {
        let mut peaks = Peaks::default();
        for (seconds, calm, wild, falling) in [
            (0, 5.0, 2.0, 90.0),
            (10, 9.0, 60.0, 50.0),
            (20, 9.0, 4.0, 10.0),
        ] {
            let processes = [
                process(1, "calm", Some(calm), 1 << 30),
                process(2, "wild", Some(wild), 1 << 30),
                process(3, "falling", Some(falling), 1 << 30),
            ];
            peaks.add(at(seconds), &processes);
        }
        let found = peaks.find(&Apps::default());
        let names: Vec<_> = found.iter().map(|peak| peak.name.as_str()).collect();
        assert_eq!(names, ["wild", "calm"]);
        let wild = &found[0];
        assert_eq!((wild.part, wild.from, wild.to), (Part::Cpu, 2.0, 60.0));
        assert_eq!(wild.age, Duration::from_secs(10));
        assert_eq!(peaks.seen(), Duration::from_secs(20));
    }

    #[test]
    fn a_new_program_starts_at_nothing_and_an_old_one_does_not() {
        let mut peaks = Peaks::default();
        let old = process(1, "old", None, 4 << 30);
        peaks.add(at(0), std::slice::from_ref(&old));
        peaks.add(at(10), &[old.clone(), process(2, "new", None, 1 << 30)]);
        peaks.add(at(20), &[old]);
        let found = peaks.find(&Apps::default());
        let [new] = found.as_slice() else {
            panic!("{found:?}");
        };
        assert_eq!((new.name.as_str(), new.part), ("new", Part::Memory));
        assert_eq!((new.from, new.to), (0.0, f64::from(1 << 30)));
        assert!(!new.running);
    }

    #[test]
    fn many_short_processes_are_not_added_up() {
        let mut peaks = Peaks::default();
        peaks.add(at(0), &[process(1, "other", Some(1.0), 0)]);
        for second in 0..5 {
            // One after the other, each only for a moment.
            let short = process(100 + second, "compiler", Some(20.0), 500_000_000);
            let processes = [process(1, "other", Some(1.0), 0), short];
            peaks.add(at(10 + u64::from(second)), &processes);
        }
        let found = peaks.find(&Apps::default());
        let values: Vec<_> = found.iter().map(|peak| peak.to).collect();
        assert_eq!(values, [20.0, 500e6]);
    }

    #[test]
    fn a_first_sample_without_loads_is_no_rise() {
        let mut peaks = Peaks::default();
        for (second, load) in [
            (0, None),
            (1, Some(50.0)),
            (2, Some(50.0)),
            (10, Some(50.0)),
        ] {
            peaks.add(at(second), &[process(1, "busy", load, 0)]);
        }
        assert_eq!(peaks.find(&Apps::default()), []);
    }

    #[test]
    fn values_close_together_are_averaged_and_old_ones_forgotten() {
        let mut peaks = Peaks::default();
        peaks.add(at(0), &[process(1, "a", Some(0.0), 0)]);
        for (second, load) in [(10, 100.0), (11, 0.0), (12, 0.0), (13, 0.0)] {
            peaks.add(at(second), &[process(1, "a", Some(load), 0)]);
        }
        assert_eq!(peaks.find(&Apps::default())[0].to, 25.0);
        peaks.add(at(400), &[process(1, "a", Some(0.0), 0)]);
        assert_eq!(peaks.find(&Apps::default()), []);
        // Without a list of processes nothing is known, which is not the same as nothing.
        peaks.add(at(410), &[]);
        assert_eq!(peaks.seen(), Duration::ZERO);
    }

    #[test]
    #[ignore = "only measures"]
    fn speed() {
        let mut peaks = Peaks::default();
        let processes: Vec<_> = (0..500)
            .map(|n| {
                process(
                    n + 1,
                    &format!("program {}", n / 2),
                    Some(n as f32 / 100.0),
                    1 << 20,
                )
            })
            .collect();
        let start = std::time::Instant::now();
        for second in 0..300 {
            peaks.add(Duration::from_secs(second), &processes);
        }
        println!("add: {:?}", start.elapsed() / 300);
        let start = std::time::Instant::now();
        for _ in 0..50 {
            std::hint::black_box(peaks.find(&Apps::default()));
        }
        println!("find: {:?}", start.elapsed() / 50);
    }
}
