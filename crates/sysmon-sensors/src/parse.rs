//! Turns the text of system files into numbers. No function here reads a file.

use std::time::Duration;

use crate::details::{Connection, address};
use crate::snapshot::{Gpu, GpuId, GpuMaker, Memory, MemoryModule, MemoryModules};

/// The kernel counts disk sectors of this size, whatever the disk uses.
pub(crate) const SECTOR: u64 = 512;

/// How much time a processor has spent, in ticks since the start of the computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuTime {
    /// Working.
    pub busy: u64,
    /// Doing nothing or waiting for a disk.
    pub idle: u64,
    /// The part of `busy` that the system itself needed, also for its devices.
    pub system: u64,
}

impl CpuTime {
    /// Load in percent since an `earlier` moment, `None` if no time has passed.
    pub fn load_since(self, earlier: Self) -> Option<f32> {
        // The waiting time may go backwards a little.
        let idle = self.idle.saturating_sub(earlier.idle);
        let busy = self.busy.checked_sub(earlier.busy)?;
        let all = busy.checked_add(idle).filter(|all| *all > 0)?;
        Some((busy as f64 / all as f64 * 100.0) as f32)
    }

    /// The part of this load that the system itself made.
    pub fn system_since(self, earlier: Self) -> Option<f32> {
        let load = self.load_since(earlier)?;
        let busy = self.busy.checked_sub(earlier.busy)?;
        let system = self.system.checked_sub(earlier.system)?.min(busy);
        Some((f64::from(load) * system as f64 / busy.max(1) as f64) as f32)
    }
}

/// `/proc/stat`: the time of all cores together and of every core with its number.
pub fn stat(text: &str) -> (Option<CpuTime>, Vec<(u32, CpuTime)>) {
    let mut all = None;
    let mut cores = Vec::new();
    for line in text.lines() {
        let Some(line) = line.strip_prefix("cpu") else {
            continue;
        };
        let mut fields = line.split_ascii_whitespace();
        let number = if line.starts_with(' ') {
            None
        } else {
            match fields.next().and_then(|number| number.parse().ok()) {
                Some(number) => Some(number),
                None => continue,
            }
        };
        // user nice system idle iowait irq softirq steal. The two guest fields after these are
        // already part of user and nice.
        let times: Vec<u64> = fields
            .take(8)
            .map_while(|field| field.parse().ok())
            .collect();
        let [user, nice, system, idle, rest @ ..] = times.as_slice() else {
            continue;
        };
        let (waiting, others) = rest.split_first().unwrap_or((&0, &[]));
        let sum = |mut times: std::slice::Iter<'_, u64>, start: u64| {
            times.try_fold(start, |sum, time| sum.checked_add(*time))
        };
        // The last one is time that another computer on the same machine has taken.
        let (own, _) = others.split_at(others.len().min(2));
        let (Some(busy), Some(idle), Some(system)) = (
            sum([*nice, *system].iter(), *user).and_then(|busy| sum(others.iter(), busy)),
            idle.checked_add(*waiting),
            sum(own.iter(), *system),
        ) else {
            continue;
        };
        let time = CpuTime { busy, idle, system };
        match number {
            Some(number) => cores.push((number, time)),
            None => all = Some(time),
        }
    }
    (all, cores)
}

/// `/proc/meminfo`. `None` if the size of the memory is missing.
pub fn meminfo(text: &str) -> Option<Memory> {
    let bytes = |name: &str| {
        let mut lines = text.lines();
        let value = lines.find_map(|line| line.strip_prefix(name)?.strip_prefix(':'))?;
        // The file says "kB", but means 1024 bytes.
        let kib: u64 = value.trim().strip_suffix("kB")?.trim().parse().ok()?;
        kib.checked_mul(1024)
    };
    Some(Memory {
        total: bytes("MemTotal")?,
        // Systems before Linux 3.14 do not have MemAvailable.
        available: bytes("MemAvailable").or_else(|| bytes("MemFree"))?,
        free: bytes("MemFree"),
        cached: bytes("Cached").and_then(|files| {
            // The kernel's own copies count as well, shared memory of programs does not.
            let all = files.checked_add(bytes("SReclaimable").unwrap_or(0))?;
            Some(all.saturating_sub(bytes("Shmem").unwrap_or(0)))
        }),
        committed: bytes("Committed_AS"),
        shared: bytes("Shmem"),
        system: ["SUnreclaim", "KernelStack", "PageTables", "Percpu"]
            .into_iter()
            .filter_map(bytes)
            .reduce(u64::saturating_add),
        unwritten: bytes("Dirty"),
        waiting: None,
        swapped_in: None,
        swapped_out: None,
        swap_total: bytes("SwapTotal").unwrap_or(0),
        swap_free: bytes("SwapFree").unwrap_or(0),
    })
}

/// `/proc/pressure/memory`: how much of the last ten seconds some program had to wait, in percent.
pub fn pressure(text: &str) -> Option<f32> {
    let some = text.lines().find_map(|line| line.strip_prefix("some "))?;
    let mut fields = some.split_ascii_whitespace();
    let value = fields.find_map(|field| field.strip_prefix("avg10="))?;
    value.parse().ok().filter(|value: &f32| value.is_finite())
}

/// A line of `/proc/<number>/status`.
pub fn status<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let mut lines = text.lines();
    lines.find_map(|line| Some(line.strip_prefix(name)?.strip_prefix(':')?.trim()))
}

/// A list of cores such as `0-3,8`.
pub fn core_list(text: &str) -> Vec<u32> {
    // More than any computer has. Wrong input must not fill the memory.
    const MOST: u32 = 8192;
    let mut cores = Vec::new();
    for part in text.trim().split(',') {
        let (first, last) = part.split_once('-').unwrap_or((part, part));
        if let (Ok(first), Ok(last)) = (first.parse::<u32>(), last.parse::<u32>()) {
            cores.extend(first..=last.min(MOST));
        }
    }
    cores
}

/// `/proc/net/tcp` and its siblings: connections by the number of their socket.
pub fn sockets(text: &str, udp: bool) -> Vec<(u64, Connection)> {
    let line = |line: &str| {
        let fields: Vec<_> = line.split_ascii_whitespace().collect();
        let remote = address(fields.get(2)?)?;
        let connection = Connection {
            local: address(fields.get(1)?)?,
            // Without another side, its port is 0.
            remote: (remote.port() != 0).then_some(remote),
            udp,
        };
        Some((fields.get(9)?.parse().ok()?, connection))
    };
    text.lines().skip(1).filter_map(line).collect()
}

/// `/proc/loadavg`: the number of all threads.
pub fn threads(text: &str) -> Option<u32> {
    let (_, all) = text.split_ascii_whitespace().nth(3)?.split_once('/')?;
    all.parse().ok()
}

/// `/proc/uptime`: how long the computer has been running.
pub fn uptime(text: &str) -> Option<Duration> {
    let seconds = text.split_ascii_whitespace().next()?.parse().ok()?;
    Duration::try_from_secs_f64(seconds).ok()
}

/// `/proc/net/wireless`: the signal of each radio network device in dBm.
pub fn wireless(text: &str) -> Vec<(String, f32)> {
    let line = |line: &str| {
        let (name, values) = line.split_once(':')?;
        let level = values.split_ascii_whitespace().nth(2)?;
        // Some drivers give a number without a known unit instead. Then it is not below 0.
        let level: f32 = level.trim_end_matches('.').parse().ok()?;
        (-150.0..0.0)
            .contains(&level)
            .then(|| (name.trim().to_owned(), level))
    };
    text.lines().filter_map(line).collect()
}

/// A size as in the folders of the caches, for example `32768K`, in bytes.
pub fn cache_size(text: &str) -> Option<u64> {
    let text = text.trim();
    let (number, unit) = match text.strip_suffix('K') {
        Some(number) => (number, 1 << 10),
        None => match text.strip_suffix('M') {
            Some(number) => (number, 1 << 20),
            None => (text, 1),
        },
    };
    number.parse::<u64>().ok()?.checked_mul(unit)
}

/// `/proc/vmstat`: how many pages came back from the swap space and went there since the start.
pub fn swapped_pages(text: &str) -> Option<(u64, u64)> {
    let value = |name: &str| {
        let mut lines = text.lines();
        lines.find_map(|line| line.strip_prefix(name)?.strip_prefix(' ')?.parse().ok())
    };
    Some((value("pswpin")?, value("pswpout")?))
}

/// What a disk has done since the start of the computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskCounters {
    /// Bytes read.
    pub read: u64,
    /// Bytes written.
    pub written: u64,
    /// Milliseconds with work to do.
    pub busy_ms: u64,
    /// How often it was read or written.
    pub accesses: u64,
    /// Milliseconds that all of these took, added up.
    pub answer_ms: u64,
}

/// `/proc/diskstats`: disks and partitions with their names.
pub fn diskstats(text: &str) -> Vec<(String, DiskCounters)> {
    let line = |line: &str| {
        let fields: Vec<_> = line.split_ascii_whitespace().collect();
        let number = |i: usize| fields.get(i)?.parse::<u64>().ok();
        let counters = DiskCounters {
            read: number(5)?.checked_mul(SECTOR)?,
            written: number(9)?.checked_mul(SECTOR)?,
            busy_ms: number(12)?,
            accesses: number(3)?.checked_add(number(7)?)?,
            answer_ms: number(6)?.checked_add(number(10)?)?,
        };
        Some(((*fields.get(2)?).to_owned(), counters))
    };
    text.lines().filter_map(line).collect()
}

/// What a network interface has moved since the start of the computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetCounters {
    /// Bytes received.
    pub received: u64,
    /// Bytes sent.
    pub sent: u64,
    /// Packets that were received or sent.
    pub packets: u64,
    /// Those that were broken or thrown away.
    pub lost: u64,
}

/// `/proc/net/dev`: all interfaces with their names.
pub fn net_dev(text: &str) -> Vec<(String, NetCounters)> {
    let line = |line: &str| {
        // Old kernels write no space after the colon.
        let (name, values) = line.rsplit_once(':')?;
        let fields: Vec<_> = values.split_ascii_whitespace().collect();
        let number = |i: usize| fields.get(i)?.parse::<u64>().ok();
        let counters = NetCounters {
            received: number(0)?,
            sent: number(8)?,
            packets: number(1)?.checked_add(number(9)?)?,
            lost: [2, 3, 10, 11]
                .into_iter()
                .try_fold(0u64, |sum, place| sum.checked_add(number(place)?))?,
        };
        Some((name.trim().to_owned(), counters))
    };
    text.lines().filter_map(line).collect()
}

/// `/proc/cpuinfo`: the name of the processor and the clock of every core in MHz.
pub fn cpuinfo(text: &str) -> (Option<String>, Vec<(u32, f32)>) {
    let mut name = None;
    let mut clocks = Vec::new();
    let mut core = None;
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "processor" => core = value.parse().ok(),
            "model name" if name.is_none() && !value.is_empty() => name = Some(value.to_owned()),
            "cpu MHz" => clocks.extend(core.zip(value.parse().ok())),
            _ => {}
        }
    }
    (name, clocks)
}

/// A file in `/sys` with a single whole number.
pub fn number(text: &str) -> Option<i64> {
    text.trim().parse().ok()
}

/// The columns to ask `nvidia-smi` for. The name is last, because it may contain commas.
pub const NVIDIA_QUERY: &str = "--query-gpu=utilization.gpu,memory.used,memory.total,\
temperature.gpu,fan.speed,power.draw,clocks.gr,pci.bus_id,name";

/// The answer of `nvidia-smi` to [`NVIDIA_QUERY`] with `--format=csv,noheader,nounits`.
pub fn nvidia_smi(text: &str) -> Vec<Gpu> {
    let line = |line: &str| {
        let fields: Vec<_> = line.splitn(9, ',').map(str::trim).collect();
        let [
            load,
            used,
            total,
            temperature,
            fan,
            power,
            mhz,
            address,
            name,
        ] = fields[..]
        else {
            return None;
        };
        // Missing values look like "[N/A]" or "[Not Supported]".
        let number = |field: &str| field.parse::<f32>().ok().filter(|value| value.is_finite());
        let mib = |field: &str| field.parse::<u64>().ok()?.checked_mul(1 << 20);
        Some(Gpu {
            id: GpuId::parse(address)?,
            maker: GpuMaker::Nvidia,
            name: Some(name.to_owned()),
            load: number(load),
            memory_used: mib(used),
            memory_total: mib(total),
            temperature: number(temperature),
            fan: number(fan),
            power: number(power),
            mhz: number(mhz),
            ..Gpu::default()
        })
    };
    text.lines().filter_map(line).collect()
}

/// Looks up a product in the list `pci.ids`. The numbers are written like `0x1002`. If there is a
/// name for customers in brackets, only that is given.
pub fn pci_name(list: &str, vendor: &str, device: &str) -> Option<String> {
    let vendor = vendor.trim().strip_prefix("0x")?.to_ascii_lowercase();
    let device = device.trim().strip_prefix("0x")?.to_ascii_lowercase();
    let is_vendor = |line: &str| {
        line.strip_prefix(vendor.as_str())
            .is_some_and(|l| l.starts_with(' '))
    };
    let products = list.lines().skip_while(|line| !is_vendor(line)).skip(1);
    // The products of a vendor start with a tab, comments with "#".
    let mut products = products.take_while(|line| line.starts_with(['\t', '#']));
    let name = products.find_map(|line| {
        let line = line.strip_prefix('\t')?.strip_prefix(device.as_str())?;
        line.starts_with(' ').then(|| line.trim())
    })?;
    let inside = name
        .rsplit_once('[')
        .and_then(|(_, end)| end.strip_suffix(']'));
    Some(inside.unwrap_or(name).to_owned())
}

/// What `/proc/<number>/stat` says about a process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessStat {
    /// Name, cut after 15 bytes.
    pub name: String,
    /// Whether it is a part of the kernel and not a program.
    pub kernel: bool,
    /// Whether it has ended and only its number is left.
    pub ended: bool,
    /// Whether somebody has paused it.
    pub paused: bool,
    /// The letter for what it does, for example `R` for running.
    pub state: char,
    /// The process that started it.
    pub parent: u32,
    /// How much it lets others go first: from -20 (not at all) to 19.
    pub nice: i32,
    /// Processor time in clock ticks.
    pub ticks: u64,
    /// Start in clock ticks since the start of the computer.
    pub started: u64,
}

/// Reads `/proc/<number>/stat`.
pub fn process_stat(text: &str) -> Option<ProcessStat> {
    const KERNEL: u64 = 0x0020_0000;
    // The name can contain spaces and brackets itself.
    let (start, rest) = text.rsplit_once(')')?;
    let (_, name) = start.split_once('(')?;
    // The first one is number 3 in the documentation.
    let fields: Vec<_> = rest.split_ascii_whitespace().collect();
    let number = |place: usize| fields.get(place - 3)?.parse::<u64>().ok();
    let state = fields.first()?.chars().next()?;
    Some(ProcessStat {
        state,
        name: name.to_owned(),
        kernel: number(9)? & KERNEL != 0,
        ended: matches!(state, 'Z' | 'X'),
        paused: state == 'T',
        nice: fields.get(19 - 3)?.parse().ok()?,
        parent: number(4)?.try_into().ok()?,
        ticks: number(14)?.checked_add(number(15)?)?,
        started: number(22)?,
    })
}

/// A part of the memory of a process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mapping {
    /// The first address.
    pub start: u64,
    /// The address after the last one.
    pub end: u64,
    /// Whether the process may read it.
    pub read: bool,
    /// Whether the process may write to it.
    pub write: bool,
    /// Whether it is program code.
    pub execute: bool,
    /// Whether other processes see what is written there.
    pub shared: bool,
    /// The file, or a name in brackets, or nothing.
    pub path: String,
}

/// Reads `/proc/<number>/maps`.
pub fn maps(text: &str) -> Vec<Mapping> {
    let mapping = |line: &str| {
        let mut rest = line;
        let mut word = || {
            let (word, after) = rest.split_once(' ')?;
            rest = after;
            Some(word)
        };
        let (start, end) = word()?.split_once('-')?;
        let rights = word()?.as_bytes();
        // Place in the file, device and number of the file.
        for _ in 0..3 {
            word()?;
        }
        let has = |place: usize, letter| rights.get(place) == Some(&letter);
        Some(Mapping {
            start: u64::from_str_radix(start, 16).ok()?,
            end: u64::from_str_radix(end, 16).ok()?,
            read: has(0, b'r'),
            write: has(1, b'w'),
            execute: has(2, b'x'),
            shared: has(3, b's'),
            path: rest.trim_start().replace("\\012", "\n"),
        })
    };
    text.lines().filter_map(mapping).collect()
}

/// Reads `/proc/<number>/statm`: pages in main memory that are not shared.
pub fn statm(text: &str) -> Option<u64> {
    let mut fields = text.split_ascii_whitespace().skip(1).map(str::parse::<u64>);
    let (resident, shared) = (fields.next()?.ok()?, fields.next()?.ok()?);
    Some(resident.saturating_sub(shared))
}

/// The file name of the script that a runner like Python runs, from `/proc/<number>/cmdline`. Only
/// if it is clear which word that is: the first one, or the one after `-jar`.
pub fn script(command: &str) -> Option<String> {
    let mut words = command.split('\0').skip(1);
    let first = words.next()?;
    let path = if first.starts_with('-') {
        std::iter::once(first)
            .chain(words.by_ref())
            .find(|word| *word == "-jar")?;
        words.next()?
    } else {
        first
    };
    let name = path.rsplit('/').next()?;
    (!name.is_empty()).then(|| name.to_owned())
}

/// Reads `/proc/<number>/io`: bytes read from and written to disks.
pub fn process_io(text: &str) -> Option<u64> {
    let value = |name: &str| {
        let line = text.lines().find_map(|line| line.strip_prefix(name))?;
        line.trim().parse::<u64>().ok()
    };
    value("read_bytes:")?.checked_add(value("write_bytes:")?)
}

/// Reads `/proc/<number>/status`: bytes in the swap space.
pub fn process_swap(text: &str) -> Option<u64> {
    let line = text.lines().find_map(|line| line.strip_prefix("VmSwap:"))?;
    let kib: u64 = line.trim().strip_suffix("kB")?.trim().parse().ok()?;
    kib.checked_mul(1024)
}

/// The app that a process was started for, from `/proc/<number>/cgroup`. Desktops give every app
/// its own group, whose name contains the name of its `.desktop` file.
pub fn cgroup_app(text: &str) -> Option<String> {
    let path = text.lines().find_map(|line| line.strip_prefix("0::"))?;
    let units = path.rsplit('/').filter_map(|unit| {
        let scope = unit.strip_suffix(".scope").map(|name| (name, true));
        scope.or_else(|| Some((unit.strip_suffix(".service")?, false)))
    });
    // The innermost one. Tabs of a terminal have their own inside that of the terminal.
    let (name, scope) = units.into_iter().next()?;
    if let Some(snap) = name.strip_prefix("snap.").filter(|_| scope) {
        // `snap.firefox.firefox-` and an UUID.
        let end = snap.len().checked_sub(37)?;
        let (snap, app) = snap.get(..end)?.split_once('.')?;
        return Some(format!("{snap}_{app}"));
    }
    let name = match scope {
        true => name,
        false => name.split_once('@').map_or(name, |(name, _)| name),
    };
    // Dashes inside the parts are written as `\x2d`.
    let mut parts: Vec<_> = name.split('-').collect();
    match (parts.first(), scope) {
        (Some(&"app"), true) => {
            // A number at the end.
            parts.pop();
        }
        (Some(&"app"), false) => {}
        // `dbus-:1.2-org.gnome.Nautilus`
        (Some(&"dbus"), false) if parts.len() == 3 => {}
        _ => return None,
    }
    let app = parts.get(1..)?.last()?;
    unescape(app).filter(|app| !app.is_empty())
}

/// Undoes the way in which systemd writes unusual letters: `\x2d` is a dash.
fn unescape(text: &str) -> Option<String> {
    let mut parts = text.split("\\x");
    let mut bytes = parts.next()?.as_bytes().to_vec();
    for part in parts {
        bytes.push(u8::from_str_radix(part.get(..2)?, 16).ok()?);
        bytes.extend_from_slice(part.get(2..)?.as_bytes());
    }
    String::from_utf8(bytes).ok()
}

/// One unit of a graphics card, for example for 3D or for video, and how a program used it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuEngine {
    /// The driver's name for it.
    pub name: String,
    /// Nanoseconds of work, or clock ticks if `total` is known.
    pub busy: u64,
    /// All clock ticks so far.
    pub total: Option<u64>,
    /// How many units of this kind there are.
    pub count: u32,
}

/// A program's connection to a graphics card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuClient {
    /// Which card.
    pub card: GpuId,
    /// Names the connection.
    pub number: u64,
    /// What it used so far.
    pub engines: Vec<GpuEngine>,
    /// Graphics memory in bytes.
    pub memory: Option<u64>,
}

/// Reads `/proc/<number>/fdinfo/<file>` of a graphics device.
pub fn gpu_client(text: &str) -> Option<GpuClient> {
    let mut fields = Vec::new();
    for line in text.lines() {
        if let Some((name, value)) = line.split_once(':')
            && let Some(name) = name.strip_prefix("drm-")
        {
            fields.push((name, value.trim()));
        }
    }
    let field = |wanted: &str| {
        let mut fields = fields.iter();
        fields.find_map(|(name, value)| (*name == wanted).then_some(*value))
    };
    let number = |value: &str| value.split(' ').next()?.parse::<u64>().ok();
    let mut engines = Vec::new();
    for (name, value) in &fields {
        let nanoseconds = name.strip_prefix("engine-");
        let nanoseconds = nanoseconds.filter(|name| !name.starts_with("capacity-"));
        let (name, total) = match (nanoseconds, name.strip_prefix("cycles-")) {
            (Some(name), _) => (name, None),
            // Without all ticks, they say nothing.
            (_, Some(name)) => match field(&format!("total-cycles-{name}")).and_then(number) {
                Some(total) => (name, Some(total)),
                None => continue,
            },
            _ => continue,
        };
        let Some(busy) = number(value) else {
            continue;
        };
        let count = field(&format!("engine-capacity-{name}")).and_then(number);
        let count = count
            .and_then(|count| u32::try_from(count).ok())
            .unwrap_or(1);
        engines.push(GpuEngine {
            name: name.to_owned(),
            busy,
            total,
            count: count.max(1),
        });
    }
    let sum = |start: &str| {
        let sizes = fields.iter().filter(|(name, _)| name.starts_with(start));
        let sizes = sizes.filter_map(|(_, value)| size(value));
        sizes.reduce(u64::saturating_add)
    };
    Some(GpuClient {
        card: GpuId::parse(field("pdev")?)?,
        number: field("client-id").and_then(number)?,
        engines,
        // Older drivers know only the second one.
        memory: sum("resident-").or_else(|| sum("memory-")),
    })
}

/// A number of bytes like `12 KiB`.
fn size(text: &str) -> Option<u64> {
    let (number, unit) = text.split_once(' ').unwrap_or((text, ""));
    let factor = match unit.trim() {
        "" => 1,
        "KiB" => 1 << 10,
        "MiB" => 1 << 20,
        "GiB" => 1 << 30,
        _ => return None,
    };
    number.parse::<u64>().ok()?.checked_mul(factor)
}

/// The memory that is plugged in, from what the system's device manager has noted about the
/// computer. The firmware's own table is only for administrators.
pub fn memory_modules(text: &str) -> Option<MemoryModules> {
    let field = |name: &str| {
        let mut lines = text.lines();
        lines.find_map(|line| {
            line.strip_prefix("E:")?
                .strip_prefix(name)?
                .strip_prefix('=')
        })
    };
    let slots = field("MEMORY_ARRAY_NUM_DEVICES").and_then(|n| n.parse::<u32>().ok());
    let of = |place: u32, what: &str| field(&format!("MEMORY_DEVICE_{place}_{what}"));
    const MOST: u32 = 64;
    let filled = |place: &u32| {
        let size = of(*place, "SIZE").and_then(|size| size.parse::<u64>().ok());
        size.is_some_and(|size| size > 0)
    };
    let filled: Vec<_> = (0..slots.unwrap_or(MOST).min(MOST))
        .filter(filled)
        .collect();
    let first = *filled.first()?;
    let text = |place, what| {
        let value = of(place, what)?.trim();
        let known = !["", "Unknown", "Not Specified", "None"].contains(&value);
        known.then(|| value.to_owned())
    };
    let module = |place: &u32| MemoryModule {
        place: text(*place, "LOCATOR"),
        size: of(*place, "SIZE")
            .and_then(|size| size.parse().ok())
            .unwrap_or(0),
        maker: text(*place, "MANUFACTURER"),
        part: text(*place, "PART_NUMBER"),
    };
    let speed = of(first, "CONFIGURED_SPEED_MTS").or_else(|| of(first, "SPEED_MTS"));
    Some(MemoryModules {
        kind: text(first, "TYPE"),
        form: text(first, "FORM_FACTOR"),
        speed: speed.and_then(|speed| speed.parse().ok()),
        modules: filled.iter().map(module).collect(),
        slots,
        most: field("MEMORY_ARRAY_MAX_CAPACITY")
            .and_then(|size| size.parse().ok())
            .filter(|size| *size > 0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many damaged texts are tried.
    const ROUNDS: usize = 3_000;

    const STAT: &str = "\
cpu  79242 1210 31820 5023470 6211 0 1502 0 400 0
cpu0 9921 150 4010 627800 790 0 900 0 0 0
cpu2 9850 140 3990 628100 770 0 120 0 0 0
intr 9211876 8 0 0
ctxt 18273645
btime 1766480000
";

    /// Every parser gets damaged text: with parts cut out, doubled, or replaced by odd ones.
    #[test]
    fn damaged_text_never_crashes() {
        let parsers: [fn(&str); 24] = [
            |t| _ = stat(t),
            |t| _ = meminfo(t).map(|memory| (memory.used(), memory.swap_used())),
            |t| _ = pressure(t),
            |t| _ = core_list(t),
            |t| _ = (sockets(t, false), sockets(t, true)),
            |t| _ = threads(t),
            |t| _ = uptime(t),
            |t| _ = wireless(t),
            |t| _ = cache_size(t),
            |t| _ = swapped_pages(t),
            |t| _ = diskstats(t),
            |t| _ = net_dev(t),
            |t| _ = cpuinfo(t),
            |t| _ = number(t),
            |t| _ = nvidia_smi(t),
            |t| _ = pci_name(t, "0x10de", "0x2684"),
            |t| _ = process_stat(t),
            |t| _ = maps(t),
            |t| _ = (statm(t), script(t)),
            |t| _ = process_io(t),
            |t| _ = process_swap(t),
            |t| _ = cgroup_app(t),
            |t| _ = gpu_client(t),
            |t| _ = memory_modules(t),
        ];
        let samples = [
            STAT,
            "MemTotal: 100 kB\nMemFree: 10 kB\nMemAvailable: 40 kB\nSwapTotal: 9 kB\nSwapFree: 2 kB\n",
            "some avg10=1.50 avg60=0.10 avg300=0.00 total=12\n",
            "0-3,8,10-11",
            "  sl local\n 0: 0100007F:1F90 00000000:0000 0A 0:0 0:0 0 1000 0 4242 1\n \
             1: 00000000000000000000000001000000:0050 00000000000000000000000001000000:0051 \
             01 0:0 0:0 0 0 0 77 1\n",
            "0.10 0.20 0.30 2/1234 99\n",
            "a\nb\nwlan0: 0000 50. -60. -256 0 0\n",
            "32768K",
            "pswpin 5\npswpout 6\n",
            "8 0 sda 1 2 3 4 5 6 7 8 9 10 11\n",
            "h\nh\neth0: 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16\n",
            "processor : 0\nmodel name : X\ncpu MHz : 800.1\n",
            "5, 10, 20, 40, 30, 50.5, 1000, 00000000:01:00.0, Name\n",
            "10de  NVIDIA\n\t2684  AD102 [GeForce RTX 4090]\n",
            "42 (a b) c) S 1 1 1 0 -1 4194304 1 0 0 0 7 8 0 0 20 5 1 0 999 1 1\n",
            "55d0-55e0 r-xp 00000000 08:01 12 /usr/bin/a\\012b\n",
            "1 2 3\0-jar\0/a/b.jar",
            "read_bytes: 5\nwrite_bytes: 6\nVmSwap: 7 kB\n",
            "0::/user.slice/app-gnome-org.gnome.Foo\\x2dBar-123.scope\n",
            "0::/snap.firefox.firefox-01234567-89ab-cdef-0123-456789abcdef.scope\n",
            "drm-pdev: 0000:03:00.0\ndrm-client-id: 4\ndrm-engine-gfx: 5 ns\ndrm-cycles-x: 1\n\
             drm-total-cycles-x: 2\ndrm-engine-capacity-gfx: 2\ndrm-memory-vram: 5 KiB\n",
            "E:MEMORY_ARRAY_NUM_DEVICES=2\nE:MEMORY_DEVICE_0_SIZE=8\nE:MEMORY_DEVICE_0_TYPE=DDR5\n",
        ];
        let odd = [
            "",
            " ",
            "\n",
            "\0",
            ":",
            "-",
            ",",
            "(",
            ")",
            "[",
            "]",
            "/",
            "\\x",
            "\\xä",
            "ä",
            "\u{fffd}",
            "-1",
            "0",
            "18446744073709551615",
            "18446744073709551616",
            "4294967295",
            "nan",
            "inf",
            "-inf",
            "1e999",
            "=",
            ".scope",
            "::",
            "kB",
            "K",
        ];
        // Always the same numbers, so that a failure can be repeated.
        let mut state = 0x9E37_79B9_7F4A_7C15_u64;
        let mut random = |below: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % below.max(1) as u64) as usize
        };
        for round in 0..ROUNDS {
            let mut text: Vec<char> = samples[round % samples.len()].chars().collect();
            for _ in 0..=random(4) {
                let start = random(text.len() + 1);
                let end = (start + random(12)).min(text.len());
                let new: Vec<char> = match random(3) {
                    0 => text[start..end].repeat(2),
                    _ => odd[random(odd.len())].chars().collect(),
                };
                text.splice(start..end, new);
            }
            let text: String = text.into_iter().collect();
            for parser in parsers {
                parser(&text);
            }
        }
    }

    #[test]
    fn cpu_time_without_counting_guests_twice() {
        let (all, cores) = stat(STAT);
        let all = all.unwrap();
        assert_eq!(all.busy, 79242 + 1210 + 31820 + 1502);
        assert_eq!(all.idle, 5023470 + 6211);
        let numbers: Vec<_> = cores.iter().map(|(number, _)| *number).collect();
        assert_eq!(numbers, [0, 2], "core 1 is switched off");
    }

    #[test]
    fn load_is_the_busy_part_of_the_time() {
        let time = |busy, idle| CpuTime {
            busy,
            idle,
            system: busy / 4,
        };
        assert_eq!(time(130, 270).load_since(time(100, 200)), Some(30.0));
        assert_eq!(time(130, 190).load_since(time(100, 200)), Some(100.0));
        assert_eq!(time(100, 200).load_since(time(100, 200)), None);
        assert_eq!(time(5, 9).load_since(time(100, 200)), None);
    }

    #[test]
    fn memory_in_bytes() {
        let text = "\
MemTotal:       24539516 kB
MemFree:         1203844 kB
MemAvailable:   15320180 kB
SwapCached:            0 kB
SwapTotal:       2097148 kB
SwapFree:        2097000 kB
HugePages_Total:       0
Hugepagesize:       2048 kB
";
        let memory = meminfo(text).unwrap();
        assert_eq!(memory.total, 24_539_516 * 1024);
        assert_eq!(memory.used(), (24_539_516 - 15_320_180) * 1024);
        assert_eq!(memory.swap_used(), 148 * 1024);
        assert_eq!(meminfo("MemFree: 1 kB"), None);
        let old = meminfo("MemTotal: 10 kB\nMemFree: 4 kB").unwrap();
        assert_eq!((old.used(), old.swap_total), (6 * 1024, 0));
    }

    #[test]
    fn the_parts_of_the_memory() {
        let text = "MemTotal: 100 kB\nMemFree: 10 kB\nMemAvailable: 40 kB\nCached: 30 kB\n\
                    SwapCached: 9 kB\nShmem: 5 kB\nSReclaimable: 7 kB\nCommitted_AS: 250 kB\n\
                    SUnreclaim: 3 kB\nPageTables: 2 kB\nDirty: 6 kB\n";
        let memory = meminfo(text).unwrap();
        assert_eq!(memory.free, Some(10 << 10));
        assert_eq!(memory.cached, Some(32 << 10));
        assert_eq!(memory.committed, Some(250 << 10));
        assert_eq!(memory.shared, Some(5 << 10));
        assert_eq!(memory.system, Some(5 << 10));
        assert_eq!(memory.unwritten, Some(6 << 10));
        assert_eq!(
            meminfo("MemTotal: 1 kB\nMemFree: 1 kB").unwrap().cached,
            None
        );
    }

    #[test]
    fn lists_of_cores_and_sockets() {
        assert_eq!(core_list("0-3,8\n"), [0, 1, 2, 3, 8]);
        assert_eq!(core_list("5"), [5]);
        assert!(core_list("").is_empty() && core_list("3-1").is_empty());
        assert_eq!(status("Name:\tx\nThreads:\t12\n", "Threads"), Some("12"));
        let text = "\
  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 00000000:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 4242 1
   1: 00000000:A000 08080808:01BB 01 00000000:00000000 00:00000000 00000000  1000        0 4243 1
broken
";
        let sockets = sockets(text, false);
        assert_eq!(sockets.len(), 2);
        assert_eq!((sockets[0].0, sockets[0].1.remote), (4242, None));
        assert_eq!(sockets[0].1.local.port(), 8080);
        let remote = sockets[1].1.remote.unwrap();
        assert_eq!(remote.to_string(), "8.8.8.8:443");
    }

    #[test]
    fn running_time_signal_and_cache() {
        assert_eq!(
            uptime("703.50 2407.45\n"),
            Some(Duration::from_millis(703_500))
        );
        assert_eq!(uptime("-1 2"), None);
        let text = "\
Inter-| sta-|   Quality        |   Discarded packets               | Missed | WE
 face | tus | link level noise |  nwid  crypt   frag  retry   misc | beacon | 22
wlp3s0: 0000   58.  -52.  -256        0      0      0      0      9        0
wlp4s0: 0000   58.   40.  0        0      0      0      0      9        0
";
        assert_eq!(wireless(text), [("wlp3s0".to_owned(), -52.0)]);
        assert_eq!(cache_size("32768K\n"), Some(32 << 20));
        assert_eq!(cache_size("8M"), Some(8 << 20));
        assert_eq!(cache_size("much"), None);
        assert_eq!(threads("0.20 0.18 0.12 1/1480 11206\n"), Some(1480));
        assert_eq!(threads("0.20"), None);
    }

    #[test]
    fn waiting_for_memory_and_swapping() {
        let text = "some avg10=2.35 avg60=1.10 avg300=0.40 total=123\n\
                    full avg10=0.90 avg60=0.00 avg300=0.00 total=99\n";
        assert_eq!(pressure(text), Some(2.35));
        assert_eq!(pressure("full avg10=0.90"), None);
        let text = "pgpgin 9\npswpin 12\npswpout 40\npswpout_zero 7\n";
        assert_eq!(swapped_pages(text), Some((12, 40)));
        assert_eq!(swapped_pages("pswpin 12\n"), None);
    }

    #[test]
    fn the_app_of_a_process() {
        let user = "0::/user.slice/user-1000.slice/user@1000.service";
        let app = |unit: &str| cgroup_app(&format!("1:x:/\n{user}/app.slice/{unit}\n"));
        for (unit, expected) in [
            ("app-gnome-google\\x2dchrome-4242.scope", "google-chrome"),
            (
                "app-flatpak-com.rtosta.zapzap-99.scope",
                "com.rtosta.zapzap",
            ),
            ("app-org.kde.kate-1f2e.scope", "org.kde.kate"),
            ("app-firefox@4f1c2d.service", "firefox"),
            (
                "dbus-:1.2-org.gnome.Nautilus@0.service",
                "org.gnome.Nautilus",
            ),
            (
                "snap.firefox.firefox-0a1b2c3d-1111-2222-3333-444455556666.scope",
                "firefox_firefox",
            ),
        ] {
            assert_eq!(app(unit).as_deref(), Some(expected), "{unit}");
        }
        for unit in [
            // A tab of the terminal.
            "app-org.gnome.Terminal.slice/vte-spawn-0a1b.scope",
            "gvfs-daemon.service",
            "app-gnome-bad\\x2-1.scope",
            "snap.x.scope",
            "",
        ] {
            assert_eq!(app(unit), None, "{unit}");
        }
        assert_eq!(cgroup_app("0::/system.slice/cups.service"), None);
    }

    #[test]
    fn graphics_use_of_different_drivers() {
        // Written after the documentation of the kernel.
        let i915 = "pos:\t0\nflags:\t02100002\ndrm-driver:\ti915\ndrm-client-id:\t7\n\
                    drm-pdev:\t0000:00:02.0\ndrm-total-system0:\t9000 KiB\n\
                    drm-resident-system0:\t2 MiB\ndrm-resident-stolen-system0:\t0\n\
                    drm-engine-render:\t25662044495 ns\ndrm-engine-video:\t5 ns\n\
                    drm-engine-capacity-video:\t2\n";
        let client = gpu_client(i915).unwrap();
        assert_eq!(client.card, GpuId::parse("0000:00:02.0").unwrap());
        assert_eq!((client.number, client.memory), (7, Some(2 << 20)));
        let engine = |name: &str, busy, total, count| GpuEngine {
            name: name.into(),
            busy,
            total,
            count,
        };
        let expected = [
            engine("render", 25_662_044_495, None, 1),
            engine("video", 5, None, 2),
        ];
        assert_eq!(client.engines, expected);
        let xe = "drm-driver:\txe\ndrm-client-id:\t3\ndrm-pdev:\t0000:03:00.0\n\
                  drm-cycles-rcs:\t28257900\ndrm-total-cycles-rcs:\t7655183225\n\
                  drm-cycles-ccs:\t1\n";
        let client = gpu_client(xe).unwrap();
        assert_eq!(client.memory, None);
        let expected = [engine("rcs", 28_257_900, Some(7_655_183_225), 1)];
        assert_eq!(client.engines, expected);
        let amd = "drm-client-id:\t3\ndrm-pdev:\t0000:03:00.0\ndrm-memory-vram:\t5 KiB\n\
                   drm-memory-gtt:\t1 KiB\n";
        assert_eq!(gpu_client(amd).unwrap().memory, Some(6 << 10));
        assert_eq!(gpu_client("pos:\t0\nflags:\t02\n"), None);
    }

    #[test]
    fn plugged_in_memory() {
        let text = "I:1\nE:ID_VENDOR=LENOVO\nE:MEMORY_ARRAY_NUM_DEVICES=2\n\
                    E:MEMORY_DEVICE_0_SIZE=8589934592\nE:MEMORY_DEVICE_0_FORM_FACTOR=SODIMM\n\
                    E:MEMORY_DEVICE_0_TYPE=DDR4\nE:MEMORY_DEVICE_0_SPEED_MTS=3200\n\
                    E:MEMORY_DEVICE_0_CONFIGURED_SPEED_MTS=2667\n\
                    E:MEMORY_DEVICE_0_LOCATOR=DIMM A\nE:MEMORY_DEVICE_0_MANUFACTURER=Samsung \n\
                    E:MEMORY_DEVICE_0_PART_NUMBER=Not Specified\n\
                    E:MEMORY_ARRAY_MAX_CAPACITY=68719476736\n\
                    E:MEMORY_DEVICE_1_PRESENT=0\n";
        let expected = MemoryModules {
            kind: Some("DDR4".into()),
            form: Some("SODIMM".into()),
            speed: Some(2667),
            modules: vec![MemoryModule {
                place: Some("DIMM A".into()),
                size: 8 << 30,
                maker: Some("Samsung".into()),
                part: None,
            }],
            slots: Some(2),
            most: Some(64 << 30),
        };
        assert_eq!(memory_modules(text), Some(expected));
        assert_eq!(memory_modules("E:ID_VENDOR=LENOVO\n"), None);
    }

    #[test]
    fn disk_counters_of_old_and_new_kernels() {
        let text = "\
   7       0 loop0 53 0 2156 21 0 0 0 0 0 48 21 0 0 0 0 0 0
 259       0 nvme0n1 184302 51233 12890342 30211 95012 88123 9823144 120331 0 98120 160212 0 0 0 0 9120 9669
   8       0 sda 100 0 2000 50 10 0 400 7 0 60 57
broken
";
        let disks = diskstats(text);
        assert_eq!(disks.len(), 3);
        assert_eq!(disks[1].0, "nvme0n1");
        assert_eq!(disks[1].1.read, 12_890_342 * 512);
        assert_eq!(disks[1].1.written, 9_823_144 * 512);
        assert_eq!(disks[1].1.busy_ms, 98_120);
        assert_eq!(disks[2].1.busy_ms, 60);
        assert!(disks[1].1.accesses > 0 && disks[1].1.answer_ms > 0);
    }

    #[test]
    fn network_counters() {
        let text = "\
Inter-|   Receive                                                |  Transmit
 face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed
    lo:  912345    1200    0    0    0     0          0         0   912345    1200    0    0    0     0       0          0
enp5s0: 7812345678 6123456    0   12    0     0          0     45123 412345678 2123456    0    0    0     0       0          0
wlp3s0:100 1 0 0 0 0 0 0 200 2 0 0 0 0 0 0
";
        let names = net_dev(text);
        assert_eq!(names.len(), 3);
        assert_eq!(names[1].0, "enp5s0");
        assert_eq!(names[1].1.received, 7_812_345_678);
        assert_eq!(names[1].1.sent, 412_345_678);
        assert_eq!((names[2].1.received, names[2].1.sent), (100, 200));
    }

    #[test]
    fn processor_name_and_clocks() {
        let text = "\
processor\t: 0
model name\t: Intel(R) Core(TM) i7-8700K CPU @ 3.70GHz
cpu MHz\t\t: 4300.012
flags\t\t: fpu vme

processor\t: 1
model name\t: Intel(R) Core(TM) i7-8700K CPU @ 3.70GHz
cpu MHz\t\t: 800.000
";
        let (name, clocks) = cpuinfo(text);
        assert_eq!(name.unwrap(), "Intel(R) Core(TM) i7-8700K CPU @ 3.70GHz");
        assert_eq!(clocks, [(0, 4300.012), (1, 800.0)]);
    }

    #[test]
    fn graphics_cards_with_missing_values() {
        let text = "\
7, 1021, 8192, 46, 23, 38.52, 1506, 00000000:01:00.0, NVIDIA GeForce GTX 1070 Ti
0, 12, 6144, 40, [N/A], [Not Supported], 210, 00000000:02:00.0, Laptop GPU, special
NVIDIA-SMI has failed because it couldn't communicate with the NVIDIA driver.
";
        let gpus = nvidia_smi(text);
        assert_eq!(gpus.len(), 2);
        assert_eq!(gpus[0].name.as_deref(), Some("NVIDIA GeForce GTX 1070 Ti"));
        assert_eq!(Some(gpus[0].id), GpuId::parse("0000:01:00.0"));
        assert_eq!(gpus[0].memory_total, Some(8 << 30));
        assert_eq!(gpus[0].power, Some(38.52));
        assert_eq!((gpus[1].fan, gpus[1].power), (None, None));
        assert_eq!(gpus[1].name.as_deref(), Some("Laptop GPU, special"));
    }

    #[test]
    fn product_names() {
        let list = "\
# comment
1002  Advanced Micro Devices, Inc. [AMD/ATI]
\t1638  Cezanne [Radeon Vega Series / Radeon Vega Mobile Series]
\t73bf  Navi 21 [Radeon RX 6800/6800 XT / 6900 XT]
\t\t1002 0e3a  Radeon RX 6900 XT
8086  Intel Corporation
\t3e92  CoffeeLake-S GT2 [UHD Graphics 630]
\t46a6  Alder Lake-P GT2
";
        let name = |vendor, device| pci_name(list, vendor, device);
        assert_eq!(
            name("0x1002\n", "0x73BF\n").as_deref(),
            Some("Radeon RX 6800/6800 XT / 6900 XT")
        );
        assert_eq!(
            name("0x8086", "0x46a6").as_deref(),
            Some("Alder Lake-P GT2")
        );
        assert_eq!(name("0x1002", "0x3e92"), None, "a product of someone else");
        assert_eq!(name("0x1234", "0x73bf"), None);
    }

    #[test]
    fn addresses_of_cards() {
        let short = GpuId::parse("0000:0a:00.1");
        assert_eq!(short.unwrap().to_string(), "0000:0a:00.1");
        assert_eq!(short, GpuId::parse("00000000:0A:00.1\n"));
        assert_ne!(short, GpuId::parse("0000:0b:00.1"));
        for wrong in ["", "0000:0a:00", "0a:00.1", "[N/A]", "0:0:0:0.1"] {
            assert_eq!(GpuId::parse(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn numbers_can_be_negative() {
        assert_eq!(number("-5000\n"), Some(-5000));
        assert_eq!(number("N/A\n"), None);
    }

    #[test]
    fn a_process_with_a_difficult_name() {
        let text = "26707 (a (b) c) R 26693 26707 26693 0 -1 4194304 83 0 0 0 12 30 0 0 20 0 1 0 \
                    13278 2793472 398 18446744073709551615 0 0 0\n";
        let stat = process_stat(text).unwrap();
        assert_eq!(stat.name, "a (b) c");
        assert_eq!((stat.ticks, stat.started), (42, 13278));
        assert!(!stat.kernel && !stat.ended);
        let ended = process_stat(&text.replace(") R", ") Z")).unwrap();
        assert!(ended.ended);
    }

    #[test]
    fn a_broken_process_is_nothing() {
        for text in ["", "1 (a", "1 (a)", "1 (a) R 1 2 3", ") ("] {
            assert_eq!(process_stat(text), None, "{text}");
        }
        assert_eq!(statm("715 411 381 5 0 126 0\n"), Some(30));
        assert_eq!(statm("715"), None);
    }

    #[test]
    fn parts_of_the_memory() {
        let text = "\
7f10-7f20 r-xp 00001000 08:01 1234                       /usr/lib/my lib.so (deleted)
7f20-7f30 rw-s 00000000 00:00 0 
nonsense
";
        let all = maps(text);
        assert_eq!(all.len(), 2);
        assert_eq!((all[0].start, all[0].end), (0x7f10, 0x7f20));
        assert_eq!(all[0].path, "/usr/lib/my lib.so (deleted)");
        assert!(all[0].read && all[0].execute && !all[0].write && !all[0].shared);
        assert!(all[1].write && all[1].shared && all[1].path.is_empty());
    }

    #[test]
    fn the_script_of_a_runner() {
        let name = |text: &str| script(&text.replace(' ', "\0"));
        assert_eq!(name("python3 /opt/a.py --x "), Some("a.py".into()));
        assert_eq!(
            name("java -Xmx1g -jar /opt/game.jar "),
            Some("game.jar".into())
        );
        for unclear in [
            "",
            "bash",
            "bash ",
            "python3 -c x ",
            "java -cp a.jar Main ",
            "java -jar",
        ] {
            assert_eq!(name(unclear), None, "{unclear}");
        }
    }

    /// Gives all functions of this module a text. What they make of it does not matter.
    fn read_as_everything(text: &str) {
        let (all, cores) = stat(text);
        for time in cores.iter().map(|(_, time)| *time).chain(all) {
            let zero = CpuTime {
                busy: 0,
                idle: 0,
                system: 0,
            };
            time.load_since(zero);
            time.system_since(zero);
        }
        if let Some(memory) = meminfo(text) {
            memory.used();
            memory.swap_used();
        }
        pressure(text);
        status(text, "VmSwap");
        core_list(text);
        sockets(text, true);
        threads(text);
        uptime(text);
        wireless(text);
        cache_size(text);
        swapped_pages(text);
        diskstats(text);
        net_dev(text);
        cpuinfo(text);
        number(text);
        nvidia_smi(text);
        pci_name(text, "0x1002", "0x73bf");
        process_stat(text);
        maps(text);
        statm(text);
        script(text);
        process_io(text);
        process_swap(text);
        cgroup_app(text);
        gpu_client(text);
        memory_modules(text);
    }

    #[test]
    fn broken_text_never_ends_the_program() {
        const SAMPLES: [&str; 12] = [
            STAT,
            "MemTotal: 24539516 kB\nMemFree: 1203844 kB\nSwapTotal: 20 kB\nSwapFree: 7 kB\n\
             Cached: 30 kB\nVmSwap: 12 kB\n",
            "some avg10=2.35 avg60=1.10 total=123\npswpin 12\npswpout 40\n",
            "0-3,8",
            " 0: 00000000:1F90 08080808:01BB 0A 0:0 00:0 0 1000 0 4242 1\n\
             1: 0000000000000000FFFF00000100007F:1F90 00000000000000000000000000000000:0000 0A \
             0:0 00:0 0 1000 0 4242 1\n",
            "0.52 0.58 0.59 2/1480 9999\n703.50 2407.45\n32768K\n",
            " 259 0 nvme0n1 184302 51233 12890342 30211 95012 88123 9823144 120331 0 98120 160212\n\
             wlp3s0: 100 1 0 0 0 0 0 0 200 2 0 0 0 0 0 0\nwlp3s0: 0000 58. -52. -256 0\n",
            "processor\t: 0\nmodel name\t: Intel(R) é\ncpu MHz\t\t: 4300.012\n\
             7, 1021, 8192, 46, 23, 38.52, 1506, 00000000:01:00.0, NVIDIA GeForce\n",
            "1002  Advanced Micro Devices, Inc.\n\t73bf  Navi 21 [Radeon RX 6800]\n",
            "26707 (a (b) c) R 26693 26707 26693 0 -1 4194304 83 0 0 0 12 30 0 0 20 0 1 0 13278 2\n\
             7f00-7f10 rw-p 00000000 00:00 0  /usr/lib/a b\nread_bytes: 5\nwrite_bytes: 6\n",
            "0::/user.slice/app-gnome-google\\x2dchrome-4242.scope\n\
             0::/app.slice/snap.firefox.firefox-01234567-89ab-cdef-0123-456789abcdef.scope\n",
            "drm-client-id:\t7\ndrm-pdev:\t0000:00:02.0\ndrm-resident-system0:\t2 MiB\n\
             drm-engine-render:\t25662 ns\ndrm-engine-capacity-video:\t2\n\
             E:MEMORY_ARRAY_NUM_DEVICES=2\nE:MEMORY_DEVICE_0_SIZE=8589934592\n",
        ];
        const PIECES: [&str; 14] = [
            "",
            " ",
            "\n",
            "-",
            ":",
            "0",
            "-1",
            "18446744073709551615",
            "4294967295",
            "NaN",
            "inf",
            "é",
            "\\x",
            ")",
        ];
        // Always the same numbers, so that the test always does the same.
        let mut seed = 1u64;
        let mut random = |below: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % below as u64) as usize
        };
        for _ in 0..1500 {
            for sample in SAMPLES {
                let mut letters: Vec<char> = sample.chars().collect();
                for _ in 0..=random(4) {
                    let start = random(letters.len() + 1);
                    let end = (start + random(12)).min(letters.len());
                    letters.splice(start..end, PIECES[random(PIECES.len())].chars());
                }
                read_as_everything(&letters.into_iter().collect::<String>());
            }
        }
    }
}
