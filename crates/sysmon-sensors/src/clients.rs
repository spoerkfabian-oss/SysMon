//! What each program uses of the graphics cards.
//!
//! Linux tells this for every open graphics device in `/proc/<pid>/fdinfo`, but only for the
//! programs of the same user. It is the only way to learn the load of Intel graphics without root.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::time::Duration;

use crate::parse::{self, GpuClient, GpuEngine};
use crate::process::GpuShare;
use crate::reader::{entries, file_name};
use crate::snapshot::GpuId;

/// Looking through all open files of a program takes long, so each one has its turn after so many
/// seconds. New programs are looked at immediately.
const TURN: u64 = 5;

/// What uses a card.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Use {
    /// The busiest unit of the card, in percent.
    pub(crate) load: Option<f32>,
    /// The busiest unit for video, in percent.
    pub(crate) video: Option<f32>,
    /// Graphics memory in bytes.
    pub(crate) memory: Option<u64>,
}

/// All uses at one moment.
#[derive(Debug, Default)]
pub(crate) struct Uses {
    pub(crate) cards: HashMap<GpuId, Use>,
    /// By process number.
    pub(crate) processes: HashMap<u32, Shares>,
}

/// What one process uses.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Shares {
    pub(crate) units: Vec<GpuShare>,
    /// Graphics memory in bytes.
    pub(crate) memory: Option<u64>,
}

/// What every connection had used of the units of a card.
type Before = HashMap<(GpuId, u64), Vec<GpuEngine>>;

/// Finds the programs that use graphics cards and remembers how much they had used.
#[derive(Default)]
pub(crate) struct Clients {
    /// The open graphics devices of each process, by number.
    open: HashMap<u32, Vec<String>>,
    before: Option<(Duration, Before)>,
}

/// Percent by card and unit.
type Loads = HashMap<(GpuId, String), f64>;

impl Clients {
    /// Forgets the last sample, so that the next one has no loads.
    pub(crate) fn forget(&mut self) {
        self.before = None;
    }

    pub(crate) fn read(&mut self, proc: &Path, now: Duration) -> Uses {
        self.look_for_devices(proc, now.as_secs());
        let last = self.before.take();
        let seconds = last.as_ref().and_then(|(time, _)| now.checked_sub(*time));
        let seconds = seconds.map(|time| time.as_secs_f64()).unwrap_or_default();
        let mut uses = Uses::default();
        let mut all = Loads::new();
        let mut seen = Before::new();
        // Always in the same order, so that a client of two processes stays with one of them.
        let mut pids: Vec<_> = self.open.keys().copied().collect();
        pids.sort_unstable();
        for pid in pids {
            let mut own = Loads::new();
            let folder = proc.join(pid.to_string()).join("fdinfo");
            for number in &self.open[&pid] {
                let text = fs::read_to_string(folder.join(number)).unwrap_or_default();
                let Some(client) = parse::gpu_client(&text) else {
                    continue;
                };
                let key = (client.card, client.number);
                // The same client can be open several times.
                if seen.contains_key(&key) {
                    continue;
                }
                let before = last.as_ref().and_then(|(_, before)| before.get(&key));
                for (name, load) in loads(&client, before, seconds) {
                    for loads in [&mut own, &mut all] {
                        *loads.entry((client.card, name.clone())).or_default() += load;
                    }
                }
                let card = uses.cards.entry(client.card).or_default();
                add(&mut card.memory, client.memory);
                add(
                    &mut uses.processes.entry(pid).or_default().memory,
                    client.memory,
                );
                seen.insert(key, client.engines);
            }
            if let Some(process) = uses.processes.get_mut(&pid) {
                let units = own.into_iter().map(|((card, unit), load)| GpuShare {
                    card,
                    unit,
                    load: load.min(100.0) as f32,
                });
                process.units = units.collect();
            }
        }
        for ((id, name), load) in &all {
            uses.cards.entry(*id).or_default().raise(name, *load);
        }
        self.before = Some((now, seen));
        uses
    }

    fn look_for_devices(&mut self, proc: &Path, second: u64) {
        let mut running = HashSet::new();
        for folder in entries(proc) {
            let Ok(pid) = file_name(&folder).parse::<u32>() else {
                continue;
            };
            running.insert(pid);
            if self.open.contains_key(&pid) && !(u64::from(pid) + second).is_multiple_of(TURN) {
                continue;
            }
            let files = entries(&folder.join("fd")).into_iter();
            let devices = files.filter(|file| {
                fs::read_link(file).is_ok_and(|target| target.starts_with("/dev/dri"))
            });
            let mut devices: Vec<_> = devices.map(|file| file_name(&file)).collect();
            devices.sort_unstable();
            self.open.insert(pid, devices);
        }
        self.open.retain(|pid, _| running.contains(pid));
    }
}

fn add(sum: &mut Option<u64>, value: Option<u64>) {
    if let Some(value) = value {
        *sum = Some(sum.unwrap_or(0).saturating_add(value));
    }
}

impl Use {
    fn raise(&mut self, engine: &str, load: f64) {
        let load = load.min(100.0) as f32;
        let highest = |old: Option<f32>| Some(old.map_or(load, |old| old.max(load)));
        self.load = highest(self.load);
        // The names of the drivers i915, xe and amdgpu.
        const VIDEO: [&str; 8] = [
            "video",
            "video-enhance",
            "vcs",
            "vecs",
            "dec",
            "enc",
            "enc_1",
            "jpeg",
        ];
        if VIDEO.contains(&engine) {
            self.video = highest(self.video);
        }
    }
}

/// The load of each unit since the last sample. Empty for a new client.
fn loads(client: &GpuClient, before: Option<&Vec<GpuEngine>>, seconds: f64) -> Vec<(String, f64)> {
    let load = |engine: &GpuEngine| {
        let old = before?.iter().find(|old| old.name == engine.name)?;
        let busy = engine.busy.checked_sub(old.busy)? as f64;
        let possible = match (engine.total, old.total) {
            (Some(total), Some(old)) => total.checked_sub(old)? as f64,
            _ => seconds * 1e9,
        };
        let possible = possible * f64::from(engine.count);
        (possible > 0.0).then(|| (engine.name.clone(), busy / possible * 100.0))
    };
    client.engines.iter().filter_map(load).collect()
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    struct Fake(tempfile::TempDir);

    impl Fake {
        fn new() -> Self {
            Self(tempfile::tempdir().unwrap())
        }

        fn write(&self, pid: u32, fd: u32, client: u32, render: u64, video: u64) {
            let folder = self.0.path().join(pid.to_string());
            fs::create_dir_all(folder.join("fd")).unwrap();
            fs::create_dir_all(folder.join("fdinfo")).unwrap();
            let link = folder.join(format!("fd/{fd}"));
            if link.symlink_metadata().is_err() {
                symlink("/dev/dri/renderD128", link).unwrap();
            }
            let text = format!(
                "pos:\t0\ndrm-driver:\ti915\ndrm-client-id:\t{client}\n\
                 drm-pdev:\t0000:00:02.0\ndrm-resident-system0:\t1024 KiB\n\
                 drm-engine-render:\t{render} ns\ndrm-engine-video:\t{video} ns\n\
                 drm-engine-capacity-video:\t2\n"
            );
            fs::write(folder.join(format!("fdinfo/{fd}")), text).unwrap();
        }
    }

    #[test]
    fn programs_are_added_up_and_shared_clients_count_once() {
        let fake = Fake::new();
        let card = GpuId::parse("0000:00:02.0").unwrap();
        let mut clients = Clients::default();
        fake.write(7, 3, 1, 1000, 0);
        // The same client under a second number and in a second process.
        fake.write(7, 4, 1, 1000, 0);
        fake.write(8, 3, 1, 1000, 0);
        fake.write(8, 5, 2, 0, 0);
        let first = clients.read(fake.0.path(), Duration::from_secs(10));
        let memory = Some(1 << 20);
        assert_eq!(first.cards[&card].load, None, "nothing to compare with");
        assert_eq!(first.cards[&card].memory, Some(2 << 20));
        for (pid, fd) in [(7, 3), (7, 4), (8, 3)] {
            fake.write(pid, fd, 1, 1000 + 300_000_000, 0);
        }
        fake.write(8, 5, 2, 200_000_000, 800_000_000);
        let second = clients.read(fake.0.path(), Duration::from_secs(11));
        let units = |pid| {
            let units = second.processes[&pid].units.iter();
            let mut units: Vec<_> = units.map(|unit| (unit.unit.as_str(), unit.load)).collect();
            units.sort_by_key(|unit| unit.0);
            units
        };
        assert_eq!(units(7), [("render", 30.0), ("video", 0.0)]);
        // There are two units for video.
        assert_eq!(units(8), [("render", 20.0), ("video", 40.0)]);
        assert_eq!(second.processes[&7].memory, memory);
        assert_eq!(second.processes[&8].memory, memory);
        assert_eq!(second.cards[&card].load, Some(50.0));
        assert_eq!(second.cards[&card].video, Some(40.0));
    }

    #[test]
    fn a_new_device_of_a_known_program_is_found_after_some_seconds() {
        let fake = Fake::new();
        fs::create_dir_all(fake.0.path().join("7/fd")).unwrap();
        let mut clients = Clients::default();
        let mut found = |second| {
            let uses = clients.read(fake.0.path(), Duration::from_secs(second));
            uses.processes.contains_key(&7)
        };
        assert!(!found(0));
        fake.write(7, 3, 1, 0, 0);
        assert!((1..=TURN).any(&mut found));
        fs::remove_dir_all(fake.0.path().join("7")).unwrap();
        assert!(!found(TURN + 1));
    }

    #[test]
    #[ignore = "only measures"]
    fn speed_on_this_computer() {
        let mut clients = Clients::default();
        let start = std::time::Instant::now();
        for second in 0..20 {
            clients.read(Path::new("/proc"), Duration::from_secs(second));
        }
        println!("{:?} per sample", start.elapsed() / 20);
    }
}
