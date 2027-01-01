//! The values of one moment.

use std::sync::Arc;
use std::time::Duration;

use crate::process::Process;

/// Everything that was measured at one moment.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snapshot {
    /// When it was measured, since the same fixed moment for all snapshots.
    pub time: Duration,
    /// How long the computer has been running.
    pub running: Option<Duration>,
    /// The processor.
    pub cpu: Cpu,
    /// Main memory and swap.
    pub memory: Option<Memory>,
    /// The memory that is plugged in, if the system knows it.
    pub memory_modules: Option<Arc<MemoryModules>>,
    /// Whole disks, not their partitions.
    pub disks: Vec<Disk>,
    /// Network devices that are switched on. Without VPNs, bridges and so on, whose data also goes
    /// through a real device.
    pub networks: Vec<Network>,
    /// Temperatures, fans, voltages, currents and power.
    pub sensors: Vec<Sensor>,
    /// Graphics cards.
    pub gpus: Vec<Gpu>,
    /// Batteries of the computer itself, not of mice or headsets.
    pub batteries: Vec<Battery>,
    /// Running programs. Empty unless they are watched.
    pub processes: Vec<Process>,
}

/// The processor.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cpu {
    /// For example `AMD Ryzen 7 5800X`.
    pub name: Option<String>,
    /// Load of all cores together in percent.
    pub load: Option<f32>,
    /// The part of `load` that the system itself makes, in percent of the whole processor.
    pub system: Option<f32>,
    /// Threads of all programs and of the system.
    pub threads: Option<u32>,
    /// Every logical core that is switched on.
    pub cores: Vec<Core>,
    /// What never changes.
    pub facts: CpuFacts,
    /// How much of the last ten seconds some program had to wait for a free core, in percent.
    pub waiting: Option<f32>,
}

/// What a processor can do.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CpuFacts {
    /// Real cores. Each can work as several logical ones.
    pub cores: Option<u32>,
    /// The highest clock of the fastest core in MHz.
    pub most_mhz: Option<f32>,
    /// The caches of the levels 1 to 4 in bytes, all parts of a level together.
    pub caches: [Option<u64>; 4],
}

/// One logical processor core.
#[derive(Debug, Clone, PartialEq)]
pub struct Core {
    /// The number that the system gives it. There can be gaps.
    pub number: u32,
    /// Load in percent.
    pub load: Option<f32>,
    /// Clock in MHz.
    pub mhz: Option<f32>,
}

/// Main memory and swap, in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Memory {
    /// All memory.
    pub total: u64,
    /// What programs can still get.
    pub available: u64,
    /// Used for nothing at all.
    pub free: Option<u64>,
    /// Copies of files, which make reading faster. Most of it is also available.
    pub cached: Option<u64>,
    /// What programs have asked for. Can be more than there is, because they rarely use it all.
    pub committed: Option<u64>,
    /// Used by several programs together, also files that exist only in memory.
    pub shared: Option<u64>,
    /// What the system itself needs and cannot give back.
    pub system: Option<u64>,
    /// Changed files that still have to be written to a disk.
    pub unwritten: Option<u64>,
    /// How much of the last ten seconds some program had to wait for memory, in percent.
    pub waiting: Option<f32>,
    /// Size of the swap space, 0 if there is none.
    pub swap_total: u64,
    /// Unused swap space.
    pub swap_free: u64,
    /// Bytes per second that come back from the swap space.
    pub swapped_in: Option<f64>,
    /// Bytes per second that go to the swap space.
    pub swapped_out: Option<f64>,
}

impl Memory {
    /// Memory in use.
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.available)
    }

    /// Swap in use.
    pub fn swap_used(&self) -> u64 {
        self.swap_total.saturating_sub(self.swap_free)
    }
}

/// The memory that is plugged in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemoryModules {
    /// For example `DDR4`.
    pub kind: Option<String>,
    /// For example `SODIMM`.
    pub form: Option<String>,
    /// Million transfers per second.
    pub speed: Option<u32>,
    /// What is in the places that are not empty.
    pub modules: Vec<MemoryModule>,
    /// How many places there are.
    pub slots: Option<u32>,
    /// The most that fits, in bytes, as the maker of the computer says.
    pub most: Option<u64>,
}

/// One piece of memory.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemoryModule {
    /// The name of its place, for example `DIMM A`.
    pub place: Option<String>,
    /// In bytes.
    pub size: u64,
    /// Who made it.
    pub maker: Option<String>,
    /// The maker's name for it, to buy the same one again.
    pub part: Option<String>,
}

/// A disk.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Disk {
    /// The name in the system, for example `nvme0n1`.
    pub name: String,
    /// The name of the product.
    pub model: Option<String>,
    /// In bytes.
    pub size: Option<u64>,
    /// Whether it has turning platters. SSDs do not.
    pub turning: Option<bool>,
    /// Its partitions, and the encrypted or joined ones that are made of them, as they are called
    /// in `/dev`, for example `nvme0n1p2` or `mapper/vg-root`.
    pub parts: Vec<String>,
    /// Bytes read per second.
    pub read: Option<f64>,
    /// Bytes written per second.
    pub written: Option<f64>,
    /// How much of the time the disk was busy, in percent.
    pub busy: Option<f32>,
    /// How often it is read or written per second.
    pub accesses: Option<f64>,
    /// How many milliseconds one of these takes on average. `None` if there were none.
    pub answer: Option<f64>,
    /// Bytes read since the start of the computer.
    pub total_read: Option<u64>,
    /// Bytes written since the start of the computer.
    pub total_written: Option<u64>,
}

/// A network device.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Network {
    /// The name in the system, for example `enp5s0`.
    pub name: String,
    /// Whether it works without a cable.
    pub wireless: bool,
    /// The speed of the cable in million bits per second.
    pub link: Option<u32>,
    /// Strength of the radio signal in dBm, always below 0. Closer to 0 is better.
    pub signal: Option<f32>,
    /// Bytes received per second.
    pub received: Option<f64>,
    /// Bytes sent per second.
    pub sent: Option<f64>,
    /// Bytes received since the start of the computer.
    pub total_received: Option<u64>,
    /// Bytes sent since the start of the computer.
    pub total_sent: Option<u64>,
    /// Packets that were broken or thrown away since then, and all packets.
    pub lost: Option<(u64, u64)>,
}

/// Names a sensor. Stays the same when the system numbers its devices differently.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SensorId(pub(crate) String);

impl SensorId {
    /// The name as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The chip that the sensor belongs to. Different for two equal chips.
    pub fn chip(&self) -> &str {
        self.0.rsplit_once('/').map_or(&self.0, |(chip, _)| chip)
    }
}

/// What a sensor measures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SensorKind {
    /// Degrees Celsius.
    Temperature,
    /// Turns per minute.
    Fan,
    /// Watts.
    Power,
    /// Volts.
    Voltage,
    /// Amperes.
    Current,
}

/// One sensor with its value.
#[derive(Debug, Clone, PartialEq)]
pub struct Sensor {
    /// Which sensor it is.
    pub id: SensorId,
    /// The driver or chip, for example `coretemp`.
    pub chip: String,
    /// The product it belongs to, if known.
    pub model: Option<String>,
    /// The name of the sensor, for example `Core 0`.
    pub label: String,
    /// What it measures; also gives the unit.
    pub kind: SensorKind,
    /// The value.
    pub value: f64,
    /// From here on the maker calls it high.
    pub high: Option<f64>,
    /// From here on it is dangerous.
    pub critical: Option<f64>,
}

/// Where a graphics card is plugged in. Names it for as long as it stays there.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GpuId {
    domain: u32,
    bus: u8,
    device: u8,
    function: u8,
}

impl GpuId {
    /// Reads an address like `0000:01:00.0`. The first part may be longer.
    pub fn parse(address: &str) -> Option<Self> {
        let (rest, function) = address.trim().rsplit_once('.')?;
        let mut parts = rest.split(':');
        let (domain, bus, device) = (parts.next()?, parts.next()?, parts.next()?);
        let byte = |text| u8::from_str_radix(text, 16).ok();
        parts.next().is_none().then_some(Self {
            domain: u32::from_str_radix(domain, 16).ok()?,
            bus: byte(bus)?,
            device: byte(device)?,
            function: byte(function)?,
        })
    }
}

/// Like the system writes it, for example `0000:01:00.0`.
impl std::fmt::Display for GpuId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self {
            domain,
            bus,
            device,
            function,
        } = self;
        write!(f, "{domain:04x}:{bus:02x}:{device:02x}.{function:x}")
    }
}

/// Who made a graphics card.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GpuMaker {
    /// NVIDIA, read with its own tool.
    #[default]
    Nvidia,
    /// AMD.
    Amd,
    /// Intel. Its driver tells the load of the whole card only to administrators.
    Intel,
}

/// A graphics card.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Gpu {
    /// Which card it is.
    pub id: GpuId,
    /// Who made it.
    pub maker: GpuMaker,
    /// The product, if known.
    pub name: Option<String>,
    /// Switched off to save power. Then there are no values, because asking would wake it up.
    pub asleep: bool,
    /// The driver does not answer. Then there are no values either.
    pub silent: bool,
    /// Load in percent. For Intel only that of the user's own programs.
    pub load: Option<f32>,
    /// Load of the units for video in percent, only that of the user's own programs.
    pub video: Option<f32>,
    /// Graphics memory in use, in bytes. For Intel only that of the user's own programs.
    pub memory_used: Option<u64>,
    /// All graphics memory, in bytes.
    pub memory_total: Option<u64>,
    /// Degrees Celsius.
    pub temperature: Option<f32>,
    /// From here on the maker calls the temperature high.
    pub high: Option<f32>,
    /// From here on the temperature is dangerous.
    pub critical: Option<f32>,
    /// Fan speed in percent.
    pub fan: Option<f32>,
    /// Fan speed in turns per minute.
    pub fan_rpm: Option<f32>,
    /// Watts.
    pub power: Option<f32>,
    /// Clock in MHz.
    pub mhz: Option<f32>,
}

/// A battery.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Battery {
    /// The name in the system, for example `BAT0`.
    pub name: String,
    /// Charge in percent.
    pub percent: Option<f32>,
    /// What the system says, for example `Discharging`.
    pub status: Option<String>,
    /// Watts that flow in or out.
    pub power: Option<f64>,
    /// How much a full battery holds compared to a new one, in percent.
    pub health: Option<f32>,
    /// Until it is empty, or full if it is charging. Changes with the power.
    pub left: Option<Duration>,
    /// How often it was charged as a whole.
    pub cycles: Option<u32>,
    /// Watt-hours that it holds when it is full.
    pub full: Option<f64>,
    /// The same when it was new.
    pub new: Option<f64>,
}
