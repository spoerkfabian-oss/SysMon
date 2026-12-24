//! Turns the text of system files into numbers. No function here reads a file.

use crate::snapshot::{Gpu, GpuId, GpuMaker, Memory};

/// The kernel counts disk sectors of this size, whatever the disk uses.
const SECTOR: u64 = 512;

/// How much time a processor has spent, in ticks since the start of the computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuTime {
    /// Working.
    pub busy: u64,
    /// Doing nothing or waiting for a disk.
    pub idle: u64,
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
        let time = CpuTime {
            busy: user + nice + system + others.iter().sum::<u64>(),
            idle: idle + waiting,
        };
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
        swap_total: bytes("SwapTotal").unwrap_or(0),
        swap_free: bytes("SwapFree").unwrap_or(0),
    })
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
        };
        Some(((*fields.get(2)?).to_owned(), counters))
    };
    text.lines().filter_map(line).collect()
}

/// What a network interface has moved since the start of the computer, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetCounters {
    /// Received.
    pub received: u64,
    /// Sent.
    pub sent: u64,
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
    Some(ProcessStat {
        name: name.to_owned(),
        kernel: number(9)? & KERNEL != 0,
        ended: matches!(*fields.first()?, "Z" | "X"),
        ticks: number(14)?.checked_add(number(15)?)?,
        started: number(22)?,
    })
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

#[cfg(test)]
mod tests {
    use super::*;

    const STAT: &str = "\
cpu  79242 1210 31820 5023470 6211 0 1502 0 400 0
cpu0 9921 150 4010 627800 790 0 900 0 0 0
cpu2 9850 140 3990 628100 770 0 120 0 0 0
intr 9211876 8 0 0
ctxt 18273645
btime 1766480000
";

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
        let time = |busy, idle| CpuTime { busy, idle };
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
}
