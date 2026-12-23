//! Finds out what fills up a disk: parallel scanner, file types and treemap layout.
//!
//! This crate only reads. It never changes or deletes files.

mod category;
mod drives;
mod mounts;
mod scan;
mod tree;
mod treemap;

pub use category::Category;
pub use drives::{Drive, Space, drives, space};
pub use mounts::mount_points;
pub use scan::{Progress, ScanError, ScanHandle, ScanResult, start};
pub use tree::{Kind, NodeId, Tree};
pub use treemap::{Area, Cell, cells, layout};
