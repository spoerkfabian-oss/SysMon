//! Finds the sensors of this computer and reads them.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use trace_client::zone;

use crate::clients::Clients;
use crate::gpu::Gpus;
use crate::parse::{self, CpuTime, DiskCounters, NetCounters};
use crate::power::{Access, Sparing};
use crate::process::Processes;
use crate::snapshot::{
    Battery, Core, Cpu, CpuFacts, Disk, GpuMaker, Memory, MemoryModules, Network, Sensor, SensorId,
    SensorKind, Snapshot,
};

/// Where the system files are. Tests use their own folders.
#[derive(Debug, Clone)]
pub struct Roots {
    /// Normally `/proc`.
    pub proc: PathBuf,
    /// Normally `/sys`.
    pub sys: PathBuf,
    /// Normally `/run`.
    pub run: PathBuf,
    /// The list with the names of all products, normally `/usr/share/misc/pci.ids`.
    pub pci_ids: PathBuf,
}

impl Default for Roots {
    fn default() -> Self {
        Self {
            proc: "/proc".into(),
            sys: "/sys".into(),
            run: "/run".into(),
            pci_ids: "/usr/share/misc/pci.ids".into(),
        }
    }
}

/// Counters that only make sense compared to an earlier moment.
struct Counters {
    time: Duration,
    all: Option<CpuTime>,
    cores: HashMap<u32, CpuTime>,
    disks: HashMap<String, DiskCounters>,
    networks: HashMap<String, NetCounters>,
    /// Pages from the swap space and to it.
    swapped: Option<(u64, u64)>,
}

/// After a longer pause the computer was in standby. An average over that time says nothing. Who asks
/// less often than this needs `Reader::set_pause`.
const PAUSE: Duration = Duration::from_secs(5);

/// Intel's driver always reports 20 degrees for this zone; nothing is measured.
const PLACEHOLDER_ZONE: &str = "INT3400 Thermal";

/// Reads all values except those of NVIDIA cards, see [`crate::NvidiaWatcher`].
///
/// Some sensors answer slowly, so do not use it on the thread that draws the window.
pub struct Reader {
    roots: Roots,
    before: Option<Counters>,
    sparing: Sparing,
    /// Last values of chips that must not be asked all the time, by device and chip.
    held: HashMap<(String, String), Vec<Sensor>>,
    gpus: Gpus,
    /// Only while somebody looks at them, because it takes the longest.
    processes: Option<Processes>,
    /// Whether the next samples leave them out.
    skip_processes: bool,
    /// The longest time between two samples that belong together.
    pause: Duration,
    /// Only for a window, for the same reason.
    clients: Option<Clients>,
    /// Nobody changes it while the computer runs.
    memory_modules: Option<Arc<MemoryModules>>,
    /// With the number of cores then, because cores can be switched off and on.
    cpu_facts: Option<(usize, CpuFacts)>,
}

impl Reader {
    /// Prepares to read from these folders.
    pub fn new(roots: Roots) -> Self {
        let notes = fs::read_to_string(roots.run.join("udev/data/+dmi:id"));
        Self {
            memory_modules: notes
                .ok()
                .and_then(|text| Some(Arc::new(parse::memory_modules(&text)?))),
            cpu_facts: None,
            clients: None,
            roots,
            before: None,
            sparing: Sparing::default(),
            held: HashMap::new(),
            gpus: Gpus::default(),
            processes: None,
            skip_processes: false,
            pause: PAUSE,
        }
    }

    /// Sets the longest time between two samples that is not taken for standby. It must be longer than
    /// the usual time between them, else there are never any loads or speeds.
    pub fn set_pause(&mut self, pause: Duration) {
        self.pause = pause;
    }

    /// From now on, the samples have the running processes, or no longer.
    pub fn watch_processes(&mut self, watch: bool) {
        if !watch {
            self.processes = None;
        } else if self.processes.is_none() {
            self.processes = Some(Processes::default());
        }
    }

    /// Whether the next samples leave the processes out. The first one that has them again knows what
    /// they have used since the last one that had them.
    pub fn skip_processes(&mut self, skip: bool) {
        self.skip_processes = skip;
    }

    /// From now on, the samples say what the user's programs use of the graphics cards.
    pub fn watch_graphics(&mut self) {
        self.clients.get_or_insert_default();
    }

    /// Reads everything. `now` is the time since any fixed moment. Loads and speeds are the
    /// average since the last call, so the first call and the first one after standby have none.
    pub fn sample(&mut self, now: Duration) -> Snapshot {
        let (all, cores) = parse::stat(&self.proc("stat"));
        let disks = parse::diskstats(&self.proc("diskstats"));
        let networks = parse::net_dev(&self.proc("net/dev"));
        let after = Counters {
            time: now,
            all,
            cores: cores.into_iter().collect(),
            disks: disks.into_iter().collect(),
            networks: networks.into_iter().collect(),
            swapped: parse::swapped_pages(&self.proc("vmstat")),
        };
        let last = self.before.as_ref().map(|before| before.time);
        if last.is_some_and(|last| now.saturating_sub(last) > self.pause) {
            self.before = None;
            self.gpus.forget_energy();
            if let Some(processes) = &mut self.processes {
                processes.forget();
            }
            if let Some(clients) = &mut self.clients {
                clients.forget();
            }
        }
        self.sparing.start(now);
        let sensors = self.sensors();
        let mut snapshot = Snapshot {
            time: now,
            running: parse::uptime(&self.proc("uptime")),
            cpu: self.cpu(&after),
            memory: self.memory(&after),
            memory_modules: self.memory_modules.clone(),
            disks: self.disks(&after),
            networks: self.networks(&after),
            gpus: self
                .gpus
                .read(&self.roots, &mut self.sparing, &sensors, now),
            sensors,
            batteries: self.batteries(),
            processes: self
                .processes
                .as_mut()
                .filter(|_| !self.skip_processes)
                .map_or_else(Vec::new, |processes| {
                    zone!("Read the processes");
                    processes.read(&self.roots.proc, now, after.cores.len())
                }),
        };
        self.before = Some(after);
        if let Some(clients) = &mut self.clients {
            let uses = clients.read(&self.roots.proc, now);
            for gpu in snapshot.gpus.iter_mut().filter(|gpu| !gpu.asleep) {
                let used = uses.cards.get(&gpu.id).copied().unwrap_or_default();
                gpu.video = used.video;
                if gpu.maker == GpuMaker::Intel {
                    gpu.load = used.load;
                    gpu.memory_used = used.memory;
                }
            }
            for process in &mut snapshot.processes {
                if let Some(used) = uses.processes.get(&process.id.pid) {
                    process.gpu = used.units.clone();
                    process.gpu_memory = used.memory;
                }
            }
        }
        snapshot
    }

    fn proc(&self, name: &str) -> String {
        fs::read_to_string(self.roots.proc.join(name)).unwrap_or_default()
    }

    fn cpu_facts(&mut self, cores: &[Core]) -> CpuFacts {
        if let Some((count, facts)) = self.cpu_facts
            && count == cores.len()
        {
            return facts;
        }
        let mut real = HashSet::new();
        let mut caches = HashMap::new();
        let mut most_khz = None;
        for core in cores {
            let folder = format!("devices/system/cpu/cpu{}", core.number);
            let folder = self.roots.sys.join(folder);
            let id = |name: &str| read_number(&folder.join("topology").join(name));
            real.extend(id("physical_package_id").zip(id("core_id")));
            let khz = read_number(&folder.join("cpufreq/cpuinfo_max_freq"));
            most_khz = most_khz.max(khz);
            for cache in folders(&folder.join("cache")) {
                let level = read_number(&cache.join("level"));
                let size = read_text(&cache.join("size")).and_then(|s| parse::cache_size(&s));
                // Several cores share one.
                let shared = read_text(&cache.join("shared_cpu_list"));
                // The first level has separate ones for programs and data.
                let kind = read_text(&cache.join("type"));
                if let (Some(level), Some(size), Some(shared)) = (level, size, shared) {
                    caches.insert((level, kind, shared), size);
                }
            }
        }
        let cache = |wanted: i64| {
            let sizes = caches.iter().filter(|((level, ..), _)| *level == wanted);
            sizes.map(|(_, size)| *size).reduce(|a, b| a + b)
        };
        let facts = CpuFacts {
            cores: (!real.is_empty()).then_some(real.len() as u32),
            most_mhz: most_khz.map(|khz| khz as f32 / 1000.0),
            caches: [1, 2, 3, 4].map(cache),
        };
        self.cpu_facts = Some((cores.len(), facts));
        facts
    }

    fn cpu(&mut self, after: &Counters) -> Cpu {
        let (name, clocks) = parse::cpuinfo(&self.proc("cpuinfo"));
        let clocks: HashMap<_, _> = clocks.into_iter().collect();
        let before = self.before.as_ref();
        let load = |after: CpuTime, before: Option<CpuTime>| after.load_since(before?);
        let mut cores: Vec<_> = after
            .cores
            .iter()
            .map(|(number, time)| {
                let clock = format!("devices/system/cpu/cpu{number}/cpufreq/scaling_cur_freq");
                let khz = read_number(&self.roots.sys.join(clock));
                Core {
                    number: *number,
                    load: load(*time, before.and_then(|c| c.cores.get(number).copied())),
                    mhz: khz
                        .map(|khz| khz as f32 / 1000.0)
                        .or_else(|| clocks.get(number).copied()),
                }
            })
            .collect();
        cores.sort_by_key(|core| core.number);
        let earlier = before.and_then(|c| c.all);
        let load = after.all.and_then(|time| load(time, earlier));
        let system = after.all.and_then(|time| time.system_since(earlier?));
        Cpu {
            name,
            load,
            system,
            threads: parse::threads(&self.proc("loadavg")),
            facts: self.cpu_facts(&cores),
            waiting: parse::pressure(&self.proc("pressure/cpu")),
            cores,
        }
    }

    /// Seconds since the last sample, `None` if there is none or no time has passed.
    fn seconds_until(&self, after: &Counters) -> Option<f64> {
        let time = after.time.checked_sub(self.before.as_ref()?.time)?;
        Some(time.as_secs_f64()).filter(|seconds| *seconds > 0.0)
    }

    fn networks(&self, after: &Counters) -> Vec<Network> {
        let seconds = self.seconds_until(after);
        let signals = parse::wireless(&self.proc("net/wireless"));
        let mut networks = Vec::new();
        for folder in folders(&self.roots.sys.join("class/net")) {
            // Only real devices have one; VPNs, bridges and containers do not.
            if !folder.join("device").exists()
                || read_text(&folder.join("operstate")).as_deref() == Some("down")
            {
                continue;
            }
            let name = file_name(&folder);
            let now = after.networks.get(&name);
            let before = self.before.as_ref().and_then(|c| c.networks.get(&name));
            let rate = |value: fn(&NetCounters) -> u64| {
                let difference = value(now?).checked_sub(value(before?))?;
                Some(difference as f64 / seconds?)
            };
            let link = read_number(&folder.join("speed")).filter(|speed| *speed > 0);
            let signal = signals.iter().find(|(device, _)| *device == name);
            networks.push(Network {
                link: link.and_then(|speed| speed.try_into().ok()),
                signal: signal.map(|(_, signal)| *signal),
                wireless: folder.join("wireless").exists() || folder.join("phy80211").exists(),
                received: rate(|network| network.received),
                sent: rate(|network| network.sent),
                total_received: now.map(|network| network.received),
                total_sent: now.map(|network| network.sent),
                lost: now.map(|network| (network.lost, network.packets)),
                name,
            });
        }
        networks
    }

    fn memory(&self, after: &Counters) -> Option<Memory> {
        let mut memory = parse::meminfo(&self.proc("meminfo"))?;
        memory.waiting = parse::pressure(&self.proc("pressure/memory"));
        let seconds = self.seconds_until(after);
        let before = self.before.as_ref().and_then(|before| before.swapped);
        let rate = |value: fn((u64, u64)) -> u64| {
            let pages = value(after.swapped?).checked_sub(value(before?))?;
            Some(pages as f64 * rustix::param::page_size() as f64 / seconds?)
        };
        memory.swapped_in = rate(|(from, _)| from);
        memory.swapped_out = rate(|(_, to)| to);
        Some(memory)
    }

    fn disks(&self, after: &Counters) -> Vec<Disk> {
        let seconds = self.seconds_until(after);
        let mut disks = Vec::new();
        for folder in folders(&self.roots.sys.join("block")) {
            // Only real disks have a device; loop devices, zram, RAID and so on do not.
            if !folder.join("device").exists() || read_number(&folder.join("hidden")) == Some(1) {
                continue;
            }
            let name = file_name(&folder);
            let now = after.disks.get(&name);
            let before = self.before.as_ref().and_then(|c| c.disks.get(&name));
            let rate = |value: fn(&DiskCounters) -> u64| {
                let difference = value(now?).checked_sub(value(before?))?;
                Some(difference as f64 / seconds?)
            };
            // An empty drive for discs still tells a size.
            let sectors = read_number(&folder.join("size"))
                .filter(|size| *size > 0 && !name.starts_with("sr"));
            disks.push(Disk {
                size: sectors.and_then(|size| u64::try_from(size).ok()?.checked_mul(parse::SECTOR)),
                turning: turning(&folder, &name),
                parts: self.parts(&folder, &name),
                model: read_text(&folder.join("device/model")),
                read: rate(|disk| disk.read),
                written: rate(|disk| disk.written),
                // Milliseconds per second are a tenth of a percent.
                total_read: now.map(|disk| disk.read),
                total_written: now.map(|disk| disk.written),
                accesses: rate(|disk| disk.accesses),
                answer: rate(|disk| disk.answer_ms)
                    .zip(rate(|disk| disk.accesses).filter(|accesses| *accesses > 0.0))
                    .map(|(ms, accesses)| ms / accesses),
                busy: rate(|disk| disk.busy_ms).map(|ms| (ms / 10.0).min(100.0) as f32),
                name,
            });
        }
        disks
    }

    /// Everything that a disk contains, by its name in `/dev`.
    fn parts(&self, disk: &Path, name: &str) -> Vec<String> {
        let blocks = self.roots.sys.join("block");
        let mut parts = vec![name.to_owned()];
        let mut open = vec![disk.to_path_buf()];
        for folder in folders(disk) {
            if folder.join("partition").exists() {
                parts.push(file_name(&folder));
                open.push(folder);
            }
        }
        // Encrypted partitions and groups of partitions are devices of their own.
        while let Some(folder) = open.pop() {
            for holder in entries(&folder.join("holders")) {
                let holder = file_name(&holder);
                let folder = blocks.join(&holder);
                let name = read_text(&folder.join("dm/name"));
                let name = name.map_or(holder, |name| format!("mapper/{name}"));
                if !parts.contains(&name) {
                    parts.push(name);
                    open.push(folder);
                }
            }
        }
        parts
    }

    fn sensors(&mut self) -> Vec<Sensor> {
        let mut sensors = Vec::new();
        let mut nameless = HashMap::new();
        let mut chips = HashSet::new();
        for folder in folders(&self.roots.sys.join("class/hwmon")) {
            let chip = read_text(&folder.join("name")).unwrap_or_else(|| "hwmon".into());
            // "hwmon3" may be another chip after the next start, but the device stays.
            let device = fs::canonicalize(folder.join("device")).ok();
            let place = device.map_or_else(
                || {
                    let count: &mut u32 = nameless.entry(chip.clone()).or_default();
                    *count += 1;
                    count.to_string()
                },
                |path| path.to_string_lossy().into_owned(),
            );
            let model = read_text(&folder.join("device/model"));
            let read = || {
                let mut sensors = Vec::new();
                chip_sensors(&folder, &chip, &place, model.as_deref(), &mut sensors);
                sensors
            };
            let key = (place.clone(), chip.clone());
            match self.sparing.access(&folder.join("device")) {
                Access::Read => {
                    let values = read();
                    sensors.extend(values.iter().cloned());
                    self.held.insert(key, values);
                }
                Access::Hold => sensors.extend(self.held.get(&key).into_iter().flatten().cloned()),
                Access::Asleep => {
                    self.held.remove(&key);
                }
            }
            chips.insert(chip);
        }
        self.thermal_zones(chips.contains("coretemp"), &mut sensors);
        sensors.sort_by(|a, b| a.id.cmp(&b.id));
        // Two sensors can have the same path, for example two chips on one device.
        sensors.dedup_by(|a, b| a.id == b.id);
        sensors.sort_by_cached_key(|sensor| {
            (
                sensor.chip.clone(),
                sensor.model.clone(),
                natural(&sensor.id.0),
            )
        });
        sensors
    }

    /// Thermal zones, unless the same value is already there from a chip.
    fn thermal_zones(&self, coretemp: bool, sensors: &mut Vec<Sensor>) {
        let mut zones = folders(&self.roots.sys.join("class/thermal"));
        zones.retain(|folder| file_name(folder).starts_with("thermal_zone"));
        let kind = |zone: &Path| read_text(&zone.join("type")).unwrap_or_else(|| file_name(zone));
        // The kernel makes one chip for all zones of a type and puts it into the first of them.
        let has_chip = |zone: &&PathBuf| {
            let mut inside = folders(zone).into_iter();
            inside.any(|folder| file_name(&folder).starts_with("hwmon"))
        };
        let shown: HashSet<_> = zones.iter().filter(has_chip).map(|z| kind(z)).collect();
        for folder in &zones {
            let (name, kind) = (file_name(folder), kind(folder));
            if kind == PLACEHOLDER_ZONE
                || shown.contains(&kind)
                || (coretemp && kind == "x86_pkg_temp")
            {
                continue;
            }
            let value = read_number(&folder.join("temp")).map(|value| value as f64 / 1000.0);
            if let Some(value) = value.filter(|value| plausible(SensorKind::Temperature, *value)) {
                sensors.push(Sensor {
                    id: SensorId(format!("thermal/{kind}/{name}")),
                    chip: "thermal".into(),
                    model: None,
                    label: kind,
                    kind: SensorKind::Temperature,
                    value,
                    high: None,
                    critical: None,
                });
            }
        }
    }

    fn batteries(&self) -> Vec<Battery> {
        let supplies = folders(&self.roots.sys.join("class/power_supply"));
        supplies
            .iter()
            .filter_map(|folder| battery(folder))
            .collect()
    }
}

fn battery(folder: &Path) -> Option<Battery> {
    let text = |name: &str| read_text(&folder.join(name));
    let number = |name: &str| read_number(&folder.join(name)).map(|value| value as f64);
    // "Device" means a mouse, a headset and so on.
    if text("type")? != "Battery" || text("scope").as_deref() == Some("Device") {
        return None;
    }
    let micro = 1e-6;
    let from_current = || Some(number("current_now")? * micro * number("voltage_now")? * micro);
    let power = number("power_now").map(|power| power * micro);
    let full = |kind: &str| {
        let new = number(&format!("{kind}_full_design")).filter(|new| *new > 0.0)?;
        Some((number(&format!("{kind}_full"))? / new * 100.0) as f32)
    };
    let status = text("status");
    let end = number("charge_control_end_threshold");
    let end = end
        .filter(|end| (1.0..=100.0).contains(end))
        .unwrap_or(100.0);
    // In watt-hours and watts, or else in ampere-hours and amperes.
    let left = |kind: &str, flow: &str| {
        let now = number(&format!("{kind}_now"))?;
        let flow = number(&format!("{flow}_now")).map(f64::abs)?;
        let rest = match status.as_deref()? {
            "Discharging" => now,
            // Some laptops stop earlier, to save the battery.
            "Charging" => number(&format!("{kind}_full"))? * end / 100.0 - now,
            _ => return None,
        };
        // Almost no power would give years.
        const MOST: f64 = 100.0;
        let hours = Some(rest / flow).filter(|hours| (0.0..=MOST).contains(hours))?;
        Some(Duration::from_secs_f64(hours * 3600.0))
    };
    let energy = |name: &str| number(name).map(|energy| energy * micro);
    Some(Battery {
        name: file_name(folder),
        percent: number("capacity").map(|percent| percent as f32),
        left: left("energy", "power").or_else(|| left("charge", "current")),
        // Many batteries say 0 if they do not count.
        cycles: read_number(&folder.join("cycle_count"))
            .filter(|cycles| *cycles > 0)
            .and_then(|cycles| cycles.try_into().ok()),
        full: energy("energy_full"),
        new: energy("energy_full_design"),
        status,
        // The sign of the current differs between drivers.
        power: power.or_else(from_current).map(f64::abs),
        health: full("energy").or_else(|| full("charge")),
    })
}

/// How the files of a chip are named: beginning, ending, kind and how many units make one.
const INPUTS: [(&str, &str, SensorKind, f64); 6] = [
    ("temp", "input", SensorKind::Temperature, 1e3),
    ("fan", "input", SensorKind::Fan, 1.0),
    ("power", "input", SensorKind::Power, 1e6),
    ("power", "average", SensorKind::Power, 1e6),
    ("in", "input", SensorKind::Voltage, 1e3),
    ("curr", "input", SensorKind::Current, 1e3),
];

fn chip_sensors(
    folder: &Path,
    chip: &str,
    place: &str,
    model: Option<&str>,
    sensors: &mut Vec<Sensor>,
) {
    for file in entries(folder) {
        let file = file_name(&file);
        let Some((channel, ending)) = file.split_once('_') else {
            continue;
        };
        let input = INPUTS.iter().find(|(start, end, ..)| {
            let number = channel.strip_prefix(start);
            ending == *end && number.is_some_and(|number| number.parse::<u32>().is_ok())
        });
        let Some((_, _, kind, unit)) = input else {
            continue;
        };
        let read = |ending: &str| {
            let value = read_number(&folder.join(format!("{channel}_{ending}")))?;
            Some(value as f64 / unit)
        };
        if ending == "average" && read("input").is_some() {
            continue;
        }
        let broken = read("fault").is_some_and(|fault| fault != 0.0);
        let Some(value) = read(ending).filter(|value| !broken && plausible(*kind, *value)) else {
            continue;
        };
        // Chips without a limit often say 0 or something absurd.
        let limit = |ending| {
            let limit = read(ending)?;
            (limit > 0.0 && plausible(*kind, limit)).then_some(limit)
        };
        let label = read_text(&folder.join(format!("{channel}_label")));
        sensors.push(Sensor {
            id: SensorId(format!("{place}/{chip}/{channel}")),
            chip: chip.to_owned(),
            model: model.map(str::to_owned),
            label: label.unwrap_or_else(|| channel.to_owned()),
            kind: *kind,
            value,
            high: limit("max"),
            critical: limit("crit"),
        });
    }
}

/// Unconnected temperature inputs give values like -128, 127 or 255 °C.
fn plausible(kind: SensorKind, value: f64) -> bool {
    kind != SensorKind::Temperature || (value > -100.0 && value < 200.0 && value != 127.0)
}

/// A key that sorts `temp2` before `temp10`.
fn natural(text: &str) -> Vec<(String, u64)> {
    let mut parts = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let digits = rest
            .find(|c: char| c.is_ascii_digit())
            .unwrap_or(rest.len());
        let (word, tail) = rest.split_at(digits);
        let end = tail
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(tail.len());
        let (number, tail) = tail.split_at(end);
        parts.push((word.to_owned(), number.parse().unwrap_or(0)));
        rest = tail;
    }
    parts
}

pub(crate) fn entries(folder: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut paths: Vec<_> = entries.map(|entry| entry.path()).collect();
    paths.sort();
    paths
}

/// Whether a disk has turning platters. `None` where the kernel only guesses: it calls most USB sticks
/// turning, and memory cards are neither.
fn turning(disk: &Path, name: &str) -> Option<bool> {
    if name.starts_with("nvme") {
        return Some(false);
    }
    let device = fs::canonicalize(disk.join("device")).ok()?;
    let usb = device.components().any(|part| {
        let part = part.as_os_str().to_string_lossy();
        part.starts_with("usb")
    });
    if usb || !name.starts_with("sd") {
        return None;
    }
    read_number(&disk.join("queue/rotational")).map(|turning| turning == 1)
}

/// The folders in a folder, also through links, sorted by name.
pub(crate) fn folders(folder: &Path) -> Vec<PathBuf> {
    let mut paths = entries(folder);
    paths.retain(|path| path.is_dir());
    paths
}

pub(crate) fn file_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

pub(crate) fn read_text(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

pub(crate) fn read_number(path: &Path) -> Option<i64> {
    parse::number(&fs::read_to_string(path).ok()?)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use tempfile::TempDir;

    use super::*;

    /// A computer made of files.
    struct Fake(TempDir);

    impl Fake {
        fn new() -> Self {
            Self(tempfile::tempdir().unwrap())
        }

        fn write(&self, path: &str, text: &str) {
            let path = self.0.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        fn link(&self, path: &str, target: &str) {
            let path = self.0.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            symlink(self.0.path().join(target), path).unwrap();
        }

        fn reader(&self) -> Reader {
            Reader::new(Roots {
                proc: self.0.path().join("proc"),
                sys: self.0.path().join("sys"),
                run: self.0.path().join("run"),
                pci_ids: self.0.path().join("pci.ids"),
            })
        }

        fn sample(&self) -> Snapshot {
            self.reader().sample(Duration::ZERO)
        }
    }

    #[test]
    fn an_empty_computer_gives_no_values() {
        assert_eq!(Fake::new().sample(), Snapshot::default());
    }

    #[test]
    fn loads_and_speeds_need_two_samples() {
        let fake = Fake::new();
        fake.write(
            "proc/stat",
            "cpu  100 0 0 100 0 0 0 0 0 0\ncpu0 100 0 0 100 0 0 0 0 0 0\n",
        );
        fake.write(
            "proc/cpuinfo",
            "processor : 0\nmodel name : Test\ncpu MHz : 1000.5\n",
        );
        fake.write("proc/diskstats", "8 0 sda 1 0 100 1 1 0 200 1 0 1000 1\n");
        fake.write("sys/block/sda/device/model", "Disk 1  \n");
        fake.write("sys/block/loop0/size", "1");
        let mut reader = fake.reader();
        let first = reader.sample(Duration::from_secs(10));
        assert_eq!((first.cpu.load, first.cpu.cores[0].load), (None, None));
        assert_eq!(first.cpu.cores[0].mhz, Some(1000.5));
        assert_eq!(first.disks.len(), 1);
        assert_eq!(first.disks[0].read, None);

        fake.write(
            "proc/stat",
            "cpu  115 0 10 175 0 0 0 0 0 0\ncpu0 200 0 0 100 0 0 0 0 0 0\n",
        );
        fake.write("proc/diskstats", "8 0 sda 4 0 300 7 2 0 200 3 0 2000 1\n");
        fake.write(
            "sys/devices/system/cpu/cpu0/cpufreq/scaling_cur_freq",
            "3700000\n",
        );
        let second = reader.sample(Duration::from_secs(12));
        assert_eq!(
            (second.cpu.load, second.cpu.system),
            (Some(25.0), Some(10.0))
        );
        assert_eq!(second.cpu.cores[0].load, Some(100.0));
        assert_eq!(second.cpu.cores[0].mhz, Some(3700.0));
        let disk = &second.disks[0];
        assert_eq!(disk.model.as_deref(), Some("Disk 1"));
        assert_eq!((disk.read, disk.written), (Some(51_200.0), Some(0.0)));
        assert_eq!(disk.busy, Some(50.0));
        // Four in two seconds, which took eight milliseconds together.
        assert_eq!((disk.accesses, disk.answer), (Some(2.0), Some(2.0)));
        let idle = reader.sample(Duration::from_secs(12) + Duration::from_millis(500));
        assert_eq!(
            (idle.disks[0].accesses, idle.disks[0].answer),
            (Some(0.0), None)
        );
        // No time has passed.
        let again = reader.sample(Duration::from_secs(12) + Duration::from_millis(500));
        assert_eq!(again.disks[0].read, None);
    }

    #[test]
    fn who_asks_rarely_gets_loads_too() {
        let fake = Fake::new();
        let load = |reader: &mut Reader, second, busy| {
            fake.write("proc/stat", &format!("cpu {busy} 0 0 100 0 0 0 0 0 0\n"));
            reader.sample(Duration::from_secs(second)).cpu.load
        };
        let mut reader = fake.reader();
        assert_eq!(load(&mut reader, 10, 100), None);
        assert_eq!(load(&mut reader, 20, 200), None, "taken for standby");
        reader.set_pause(Duration::from_secs(30));
        assert_eq!(load(&mut reader, 30, 300), Some(100.0));
        assert_eq!(load(&mut reader, 61, 400), None);
    }

    #[test]
    fn swapping_is_a_speed_and_waiting_comes_from_the_kernel() {
        let fake = Fake::new();
        fake.write("proc/meminfo", "MemTotal: 100 kB\nMemAvailable: 40 kB\n");
        fake.write("proc/vmstat", "pswpin 10\npswpout 100\n");
        let mut reader = fake.reader();
        let first = reader.sample(Duration::from_secs(1)).memory.unwrap();
        assert_eq!((first.swapped_in, first.waiting), (None, None));

        fake.write("proc/vmstat", "pswpin 14\npswpout 100\n");
        let pressure = "some avg10=1.50 avg60=0.00 avg300=0.00 total=1\n";
        fake.write("proc/pressure/memory", pressure);
        let second = reader.sample(Duration::from_secs(3)).memory.unwrap();
        let page = rustix::param::page_size() as f64;
        assert_eq!(second.swapped_in, Some(2.0 * page));
        assert_eq!(second.swapped_out, Some(0.0));
        assert_eq!(second.waiting, Some(1.5));
    }

    #[test]
    fn facts_about_the_processor() {
        let fake = Fake::new();
        fake.write(
            "proc/stat",
            "cpu 9 0 0 9\ncpu0 3 0 0 3 0 0 0 0\ncpu1 3 0 0 3 0 0 0 0\ncpu2 3 0 0 3 0 0 0 0\n",
        );
        // Two logical ones on the first core.
        for (cpu, core, shared, khz) in [
            (0, 0, "0-1", 4_000_000),
            (1, 0, "0-1", 4_000_000),
            (2, 1, "2", 5_000_000),
        ] {
            let cpu = format!("sys/devices/system/cpu/cpu{cpu}");
            fake.write(&format!("{cpu}/topology/physical_package_id"), "0\n");
            fake.write(&format!("{cpu}/topology/core_id"), &format!("{core}\n"));
            fake.write(
                &format!("{cpu}/cpufreq/cpuinfo_max_freq"),
                &format!("{khz}\n"),
            );
            for (index, level, size) in [(0, 1, "32K"), (3, 3, "16384K")] {
                let cache = format!("{cpu}/cache/index{index}");
                fake.write(&format!("{cache}/level"), &format!("{level}\n"));
                fake.write(&format!("{cache}/size"), size);
                fake.write(&format!("{cache}/shared_cpu_list"), shared);
            }
        }
        fake.write("proc/pressure/cpu", "some avg10=3.00 avg60=0 total=1\n");
        fake.write("proc/uptime", "90.00 100.00\n");
        let snapshot = fake.sample();
        let expected = CpuFacts {
            cores: Some(2),
            most_mhz: Some(5000.0),
            caches: [Some(64 << 10), None, Some(32 << 20), None],
        };
        assert_eq!(snapshot.cpu.facts, expected);
        assert_eq!(snapshot.cpu.waiting, Some(3.0));
        assert_eq!(snapshot.running, Some(Duration::from_secs(90)));
    }

    #[test]
    fn the_kind_and_size_of_a_disk_only_if_they_are_known() {
        let fake = Fake::new();
        for name in ["mmcblk0", "nvme0n1", "sda", "sr0"] {
            fake.write(&format!("sys/block/{name}/device/model"), "Disk\n");
        }
        fake.write("sys/devices/usb1/1-1/model", "Stick\n");
        fake.link("sys/block/sdb/device", "sys/devices/usb1/1-1");
        for name in ["mmcblk0", "nvme0n1", "sda", "sdb", "sr0"] {
            fake.write(&format!("sys/block/{name}/size"), "2097151\n");
            fake.write(&format!("sys/block/{name}/queue/rotational"), "1\n");
        }
        let disks = fake.sample().disks;
        let kinds: Vec<_> = disks
            .iter()
            .map(|disk| (disk.name.as_str(), disk.turning, disk.size.is_some()))
            .collect();
        let expected = [
            ("mmcblk0", None, true),
            ("nvme0n1", Some(false), true),
            ("sda", Some(true), true),
            ("sdb", None, true),
            ("sr0", None, false),
        ];
        assert_eq!(kinds, expected);
    }

    #[test]
    fn what_a_disk_contains() {
        let fake = Fake::new();
        fake.write("sys/block/sda/device/model", "Disk\n");
        fake.write("sys/block/sda/size", "1000\n");
        fake.write("sys/block/sda/queue/rotational", "1\n");
        fake.write("sys/block/sda/sda1/partition", "1\n");
        fake.write("sys/block/sda/sda2/partition", "2\n");
        fake.write("sys/block/sda/sda2/holders/dm-0/x", "");
        fake.write("sys/block/dm-0/dm/name", "secret\n");
        fake.write("sys/block/dm-0/holders/dm-1/x", "");
        fake.write("sys/block/dm-1/dm/name", "vg-root\n");
        let disks = fake.sample().disks;
        assert_eq!(disks.len(), 1);
        assert_eq!(
            (disks[0].size, disks[0].turning),
            (Some(512_000), Some(true))
        );
        let mut parts = disks[0].parts.clone();
        parts.sort();
        assert_eq!(
            parts,
            ["mapper/secret", "mapper/vg-root", "sda", "sda1", "sda2"]
        );
    }

    fn cpu_chip(fake: &Fake, number: u32) {
        let chip = format!("sys/class/hwmon/hwmon{number}");
        fake.write(&format!("{chip}/name"), "coretemp\n");
        fake.write(&format!("{chip}/temp1_input"), "46000\n");
        fake.write(&format!("{chip}/temp1_label"), "Package id 0\n");
        fake.write(&format!("{chip}/temp1_max"), "82000\n");
        fake.write(&format!("{chip}/temp1_crit"), "100000\n");
        fake.link(&format!("{chip}/device"), "sys/devices/platform/coretemp.0");
    }

    #[test]
    fn chips_keep_their_identity_when_numbers_change() {
        let fake = Fake::new();
        fs::create_dir_all(fake.0.path().join("sys/devices/platform/coretemp.0")).unwrap();
        cpu_chip(&fake, 3);
        let before = fake.sample().sensors;
        assert_eq!(before.len(), 1);
        assert_eq!(before[0].label, "Package id 0");
        assert_eq!(before[0].value, 46.0);
        assert_eq!(
            (before[0].high, before[0].critical),
            (Some(82.0), Some(100.0))
        );
        fs::remove_dir_all(fake.0.path().join("sys/class/hwmon/hwmon3")).unwrap();
        cpu_chip(&fake, 0);
        assert_eq!(fake.sample().sensors, before);
    }

    #[test]
    fn units_and_broken_inputs() {
        let fake = Fake::new();
        for (file, text) in [
            ("name", "nct6798"),
            ("temp1_input", "-5500"),
            ("temp2_input", "127000"),
            ("temp2_fault", "1"),
            ("temp3_input", "-128000"),
            ("temp5_input", "127000"),
            ("temp10_input", "30000"),
            ("temp10_max", "0"),
            ("fan1_input", "0"),
            ("fan2_input", "1210"),
            ("in0_input", "1184"),
            ("power1_average", "38520000"),
            ("curr1_input", "1500"),
            ("fan1_pulses", "2"),
            ("temp4_input", ""),
        ] {
            fake.write(&format!("sys/class/hwmon/hwmon0/{file}"), text);
        }
        let sensors = fake.sample().sensors;
        let values: Vec<_> = sensors
            .iter()
            .map(|sensor| (sensor.label.as_str(), sensor.value))
            .collect();
        assert_eq!(
            values,
            [
                ("curr1", 1.5),
                ("fan1", 0.0),
                ("fan2", 1210.0),
                ("in0", 1.184),
                ("power1", 38.52),
                ("temp1", -5.5),
                ("temp10", 30.0),
            ]
        );
        assert_eq!(sensors[6].high, None);
    }

    #[test]
    fn the_second_graphics_card_can_sleep() {
        let fake = Fake::new();
        let card = "sys/devices/pci/card";
        fake.write(&format!("{card}/class"), "0x038000\n");
        fake.write(&format!("{card}/power/control"), "auto\n");
        fake.write(&format!("{card}/power/runtime_status"), "active\n");
        fake.write("sys/class/hwmon/hwmon0/name", "amdgpu");
        fake.write("sys/class/hwmon/hwmon0/temp1_input", "50000");
        fake.link("sys/class/hwmon/hwmon0/device", card);
        let mut reader = fake.reader();
        let mut values = |seconds| -> Vec<f64> {
            let sensors = reader.sample(Duration::from_secs(seconds)).sensors;
            sensors.iter().map(|sensor| sensor.value).collect()
        };
        assert_eq!(values(0), [50.0]);
        fake.write("sys/class/hwmon/hwmon0/temp1_input", "60000");
        assert_eq!(values(9), [50.0], "not asked again yet");
        assert_eq!(values(10), [60.0]);
        fake.write(&format!("{card}/power/runtime_status"), "suspended\n");
        assert_eq!(values(11), [0.0; 0], "asleep, so not asked");
        fake.write(&format!("{card}/power/runtime_status"), "active\n");
        fake.write("sys/class/hwmon/hwmon0/temp1_input", "40000");
        assert_eq!(values(12), [40.0], "no old value after waking up");
    }

    #[test]
    fn the_main_graphics_card_is_always_read() {
        let fake = Fake::new();
        fake.write("sys/devices/pci/card/class", "0x030000\n");
        fake.write("sys/devices/pci/card/boot_vga", "1\n");
        fake.write("sys/devices/pci/card/power/control", "auto\n");
        fake.write("sys/class/hwmon/hwmon0/name", "amdgpu");
        fake.write("sys/class/hwmon/hwmon0/temp1_input", "50000");
        fake.link("sys/class/hwmon/hwmon0/device", "sys/devices/pci/card");
        let mut reader = fake.reader();
        reader.sample(Duration::ZERO);
        fake.write("sys/class/hwmon/hwmon0/temp1_input", "60000");
        let sensors = reader.sample(Duration::from_secs(1)).sensors;
        assert_eq!(sensors[0].value, 60.0);
    }

    #[test]
    fn only_real_networks_count() {
        let fake = Fake::new();
        for name in ["enp5s0", "tun0", "wlp3s0"] {
            fake.write(&format!("sys/class/net/{name}/operstate"), "up\n");
        }
        fake.write("sys/class/net/enp5s0/device/vendor", "0x8086");
        fake.write("sys/class/net/wlp3s0/device/vendor", "0x8086");
        fake.write("sys/class/net/wlp3s0/operstate", "down\n");
        let counters = |bytes: u64| {
            let zeros = "0 0 0 0 0 0 0";
            let line = |name| format!("{name}: {bytes} {zeros} 5 {zeros}\n");
            fake.write("proc/net/dev", &(line("enp5s0") + &line("tun0")));
        };
        let mut reader = fake.reader();
        counters(1000);
        let first = reader.sample(Duration::from_secs(1)).networks;
        assert_eq!(first.len(), 1);
        assert_eq!(
            (first[0].name.as_str(), first[0].received),
            ("enp5s0", None)
        );
        counters(5000);
        let second = &reader.sample(Duration::from_secs(3)).networks[0];
        assert_eq!((second.received, second.sent), (Some(2000.0), Some(0.0)));
        // The driver was loaded anew.
        counters(10);
        let third = &reader.sample(Duration::from_secs(4)).networks[0];
        assert_eq!(third.received, None);
        // An hour of standby.
        counters(5010);
        let fourth = &reader.sample(Duration::from_secs(3604)).networks[0];
        assert_eq!(fourth.received, None);
        counters(6010);
        let fifth = &reader.sample(Duration::from_secs(3605)).networks[0];
        assert_eq!(fifth.received, Some(1000.0));
    }

    #[test]
    fn equal_chips_stay_apart() {
        let fake = Fake::new();
        for number in 0..2 {
            let chip = format!("sys/class/hwmon/hwmon{number}");
            fake.write(&format!("{chip}/name"), "nvme");
            fake.write(&format!("{chip}/temp1_label"), "Composite");
            fake.write(&format!("{chip}/temp1_input"), "40850");
        }
        let sensors = fake.sample().sensors;
        assert_eq!(sensors.len(), 2);
        assert_ne!(sensors[0].id, sensors[1].id);
    }

    #[test]
    fn thermal_zones_only_if_no_chip_shows_them() {
        let fake = Fake::new();
        let zone = |number: u32, kind: &str| {
            fake.write(
                &format!("sys/class/thermal/thermal_zone{number}/type"),
                kind,
            );
            fake.write(
                &format!("sys/class/thermal/thermal_zone{number}/temp"),
                "27800",
            );
        };
        zone(0, "acpitz");
        zone(1, "x86_pkg_temp");
        zone(2, "iwlwifi_1");
        zone(3, "acpitz");
        zone(4, "INT3400 Thermal");
        fake.write("sys/class/thermal/thermal_zone0/hwmon1/name", "acpitz");
        fake.write("sys/class/thermal/cooling_device0/type", "Processor");
        let labels = |fake: &Fake| -> Vec<String> {
            let sensors = fake.sample().sensors.into_iter();
            let zones = sensors.filter(|sensor| sensor.chip == "thermal");
            zones.map(|sensor| sensor.label).collect()
        };
        assert_eq!(labels(&fake), ["iwlwifi_1", "x86_pkg_temp"]);
        cpu_chip(&fake, 0);
        assert_eq!(labels(&fake), ["iwlwifi_1"]);
    }

    #[test]
    fn batteries_of_the_computer_only() {
        let fake = Fake::new();
        let write = |supply: &str, files: &[(&str, &str)]| {
            for (file, text) in files {
                fake.write(&format!("sys/class/power_supply/{supply}/{file}"), text);
            }
        };
        write("AC", &[("type", "Mains"), ("online", "1")]);
        write(
            "mouse",
            &[("type", "Battery"), ("scope", "Device"), ("capacity", "50")],
        );
        write(
            "BAT0",
            &[
                ("type", "Battery"),
                ("capacity", "83"),
                ("status", "Discharging\n"),
                ("current_now", "-1500000"),
                ("voltage_now", "12000000"),
                ("charge_now", "3000000"),
                ("cycle_count", "213"),
                ("charge_full", "4000000"),
                ("charge_full_design", "5000000"),
            ],
        );
        let batteries = fake.sample().batteries;
        assert_eq!(batteries.len(), 1);
        let battery = &batteries[0];
        assert_eq!(battery.percent, Some(83.0));
        assert_eq!(battery.status.as_deref(), Some("Discharging"));
        assert!((battery.power.unwrap() - 18.0).abs() < 1e-9);
        assert_eq!(battery.health, Some(80.0));
        assert_eq!(battery.cycles, Some(213));
        assert_eq!(battery.left, Some(Duration::from_secs(2 * 3600)));
        let charging = [
            ("status", "Charging"),
            ("energy_now", "30000000"),
            ("energy_full", "40000000"),
            ("energy_full_design", "50000000"),
            ("power_now", "20000000"),
            ("cycle_count", "0"),
        ];
        write("BAT0", &charging);
        let battery = &fake.sample().batteries[0];
        assert_eq!(battery.left, Some(Duration::from_secs(1800)));
        assert_eq!((battery.full, battery.new), (Some(40.0), Some(50.0)));
        assert_eq!(battery.cycles, None);
        write("BAT0", &[("charge_control_end_threshold", "80")]);
        let left = fake.sample().batteries[0].left;
        assert_eq!(left, Some(Duration::from_secs(360)));
        write("BAT0", &[("status", "Full"), ("power_now", "0")]);
        assert_eq!(fake.sample().batteries[0].left, None);
    }
}
