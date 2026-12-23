//! Reads the hardware values of a Linux computer from `/proc` and `/sys`, without root.
//!
//! A value that the computer does not have, or that cannot be read, is `None` or left out.
//! It is never replaced by 0.

mod nvidia;
pub mod parse;
mod reader;
mod snapshot;

pub use nvidia::NvidiaWatcher;
pub use reader::{Reader, Roots};
pub use snapshot::{
    Battery, Core, Cpu, Disk, Gpu, Memory, Network, Sensor, SensorId, SensorKind, Snapshot,
};
