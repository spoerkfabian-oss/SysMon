//! Reads the hardware values of a Linux computer from `/proc` and `/sys`, without root.
//!
//! A value that the computer does not have, or that cannot be read, is `None` or left out.
//! It is never replaced by 0.

mod clients;
mod details;
mod gpu;
mod insight;
mod nvidia;
pub mod parse;
mod power;
mod process;
mod reader;
mod snapshot;

pub use details::{Connection, Details, addresses, connections, threads};
pub use insight::{Insight, Library, Thread};
pub use nvidia::NvidiaWatcher;
pub use process::{GpuShare, Process, ProcessId};
pub use reader::{Reader, Roots};
pub use snapshot::{
    Battery, Core, Cpu, CpuFacts, Disk, Gpu, GpuId, GpuMaker, Memory, MemoryModule, MemoryModules,
    Network, Sensor, SensorId, SensorKind, Snapshot,
};
