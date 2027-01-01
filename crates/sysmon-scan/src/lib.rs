//! Finds out what fills up a disk: parallel scanner, file types and treemap layout.
//!
//! This crate only reads. It never changes or deletes files.

mod category;
mod drives;
mod duplicates;
mod filter;
mod hints;
mod mounts;
mod scan;
mod tree;
mod treemap;

pub use category::{Category, Special};
pub use drives::{Drive, Space, drives, space};
pub use duplicates::{
    Compared, DuplicateFile, DuplicateSearch, Duplicates, Found, SMALLEST_DUPLICATE, candidates,
    find_duplicates, find_duplicates_on, same_content,
};
pub use filter::{Filter, Selection, Shown};
pub use hints::{Hint, Reason};
pub use mounts::mount_points;
pub use scan::{Progress, ScanError, ScanHandle, ScanResult, start, start_on};
pub use tree::{Kind, NodeId, Tree};
pub use treemap::{Area, Cell, cells, layout};

/// Long work for a thread of its own.
pub type Work = Box<dyn FnOnce() + Send>;

fn spawn(work: Work) {
    std::thread::spawn(work);
}
