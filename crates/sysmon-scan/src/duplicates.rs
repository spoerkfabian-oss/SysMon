//! Finds files with the same content.
//!
//! Only files that can really be the same are read: first by their length, then by their
//! beginning, and at last completely.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::hash::Hash;
use std::io::{self, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::SystemTime;

use rustix::fs::OFlags;
use sha2::{Digest, Sha256};

use crate::Work;
use crate::category::Special;
use crate::tree::{Kind, NodeId, Tree};

/// Smaller files are not compared. There are many of them, and they take up little.
pub const SMALLEST_DUPLICATE: u64 = 1024 * 1024;
/// This much of the beginning is compared first.
const BEGINNING: u64 = 64 * 1024;
const BUFFER: usize = 256 * 1024;

/// Files with the same content, at least two.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Duplicates {
    /// In the order of their paths.
    pub files: Vec<DuplicateFile>,
}

/// One of several files with the same content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicateFile {
    /// The file in the scan.
    pub node: NodeId,
    state: FileState,
}

impl DuplicateFile {
    /// Whether the file at this path is still the one that was compared, without any change.
    pub fn is_unchanged(&self, path: &Path) -> bool {
        let data = path.symlink_metadata();
        data.is_ok_and(|data| data.is_file() && FileState::of(&data) == self.state)
    }
}

impl Duplicates {
    /// How much space would become free if only the biggest file stayed.
    pub fn wasted(&self, tree: &Tree) -> u64 {
        let sizes = self.files.iter().map(|file| tree.size(file.node));
        let biggest = sizes.clone().max().unwrap_or(0);
        sizes.sum::<u64>() - biggest
    }
}

/// The result of a search.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    /// The one that wastes the most space first.
    pub groups: Vec<Duplicates>,
    /// Files that could not be read or changed in the meantime.
    pub skipped: u64,
}

/// How far a search is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Compared {
    /// Bytes read so far.
    pub read: u64,
    /// Bytes to read, 0 as long as it is not known.
    pub total: u64,
}

/// The files of a scan that are worth comparing. What is already in the trash is left out.
pub fn candidates(tree: &Tree) -> Vec<(NodeId, PathBuf)> {
    // Parents come before their content.
    let mut hidden = vec![false; tree.len()];
    let mut files = Vec::new();
    for id in tree.ids() {
        let around = tree.parent(id).is_some_and(|parent| hidden[parent.index()]);
        let trash = tree.special(id) == Some(Special::Trash);
        hidden[id.index()] = around || trash || tree.taken_out(id);
        let big = tree.kind(id) == Kind::File && tree.size(id) >= SMALLEST_DUPLICATE;
        if big && !hidden[id.index()] {
            files.push((id, tree.path(id)));
        }
    }
    files
}

#[derive(Default)]
struct Shared {
    read: AtomicU64,
    total: AtomicU64,
    cancelled: AtomicBool,
}

/// A running search. Dropping it cancels the search.
pub struct DuplicateSearch {
    shared: Arc<Shared>,
    result: Receiver<Found>,
}

impl DuplicateSearch {
    /// How far the search is.
    pub fn progress(&self) -> Compared {
        Compared {
            read: self.shared.read.load(Relaxed),
            total: self.shared.total.load(Relaxed),
        }
    }

    /// The result, once it is there. Gives it only once.
    pub fn try_result(&self) -> Option<Found> {
        match self.result.try_recv() {
            Ok(found) => Some(found),
            Err(TryRecvError::Empty) => None,
            // It only ends early if it crashes.
            Err(TryRecvError::Disconnected) => Some(Found::default()),
        }
    }

    /// Waits for the result.
    pub fn wait(&self) -> Found {
        self.result.recv().unwrap_or_default()
    }
}

impl Drop for DuplicateSearch {
    fn drop(&mut self) {
        self.shared.cancelled.store(true, Relaxed);
    }
}

/// Starts to compare files in the background. Only reads them.
pub fn find_duplicates(files: Vec<(NodeId, PathBuf)>) -> DuplicateSearch {
    find_duplicates_on(files, crate::spawn)
}

/// Like [`find_duplicates`], but `spawn` has to run the work on a thread of its choice.
pub fn find_duplicates_on(
    files: Vec<(NodeId, PathBuf)>,
    spawn: impl FnOnce(Work),
) -> DuplicateSearch {
    let shared = Arc::new(Shared::default());
    let (sender, result) = channel();
    let search = Arc::clone(&shared);
    spawn(Box::new(move || {
        if let Some(found) = run(files, &search) {
            // Nobody listens any more after a cancel.
            let _ = sender.send(found);
        }
    }));
    DuplicateSearch { shared, result }
}

/// A file and how it was when the search started.
struct Candidate {
    node: NodeId,
    path: PathBuf,
    state: FileState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileState {
    device: u64,
    inode: u64,
    length: u64,
    changed: Option<SystemTime>,
}

impl FileState {
    fn of(data: &std::fs::Metadata) -> Self {
        Self {
            device: data.dev(),
            inode: data.ino(),
            length: data.len(),
            changed: data.modified().ok(),
        }
    }
}

/// `None` after a cancel.
fn run(files: Vec<(NodeId, PathBuf)>, shared: &Shared) -> Option<Found> {
    let mut skipped = 0;
    let mut same_length: HashMap<u64, Vec<Candidate>> = HashMap::new();
    for (node, path) in files {
        if shared.cancelled.load(Relaxed) {
            return None;
        }
        match path.symlink_metadata() {
            // A file with several names stays on the disk until the last name is gone, so moving
            // one of them away would free nothing.
            Ok(data) if data.is_file() && data.nlink() == 1 => {
                let state = FileState::of(&data);
                let same = same_length.entry(state.length).or_default();
                same.push(Candidate { node, path, state });
            }
            Ok(_) => {}
            Err(_) => skipped += 1,
        }
    }
    let mut groups: Vec<_> = same_length.into_values().collect();
    groups.retain(|group| group.len() > 1);
    let mut alike = Vec::new();
    for group in groups {
        alike.extend(split(group, BEGINNING, shared, &mut skipped)?);
    }
    let length = |group: &Vec<Candidate>| -> u64 { group.iter().map(|c| c.state.length).sum() };
    shared.read.store(0, Relaxed);
    shared.total.store(alike.iter().map(length).sum(), Relaxed);
    let mut found = Vec::new();
    for group in alike {
        found.extend(split(group, u64::MAX, shared, &mut skipped)?);
    }
    let group = |mut group: Vec<Candidate>| {
        group.sort_by(|a, b| a.path.cmp(&b.path));
        let wasted = group[0].state.length * (group.len() as u64 - 1);
        let first = group[0].path.clone();
        let file = |Candidate { node, state, .. }| DuplicateFile { node, state };
        let files = group.into_iter().map(file).collect();
        (wasted, first, Duplicates { files })
    };
    let mut found: Vec<_> = found.into_iter().map(group).collect();
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    Some(Found {
        groups: found.into_iter().map(|(.., group)| group).collect(),
        skipped,
    })
}

/// Splits files by their first `limit` bytes. Files that are alone then are left out.
fn split(
    files: Vec<Candidate>,
    limit: u64,
    shared: &Shared,
    skipped: &mut u64,
) -> Option<Vec<Vec<Candidate>>> {
    let mut sums = Vec::new();
    for file in files {
        match checksum(&file, limit, shared) {
            Ok(Some(sum)) => sums.push((sum, file)),
            Ok(None) => return None,
            Err(_) => *skipped += 1,
        }
    }
    Some(together(sums))
}

fn together<K: Eq + Hash, T>(items: Vec<(K, T)>) -> Vec<Vec<T>> {
    let mut groups: HashMap<K, Vec<T>> = HashMap::new();
    for (key, item) in items {
        groups.entry(key).or_default().push(item);
    }
    groups.into_values().filter(|g| g.len() > 1).collect()
}

/// `None` after a cancel. An error if the file is no longer what it was.
fn checksum(file: &Candidate, limit: u64, shared: &Shared) -> io::Result<Option<[u8; 32]>> {
    let changed = || io::Error::other("the file has changed");
    let open = open(&file.path)?;
    if FileState::of(&open.metadata()?) != file.state {
        return Err(changed());
    }
    let mut sum = Sha256::new();
    let mut buffer = vec![0; BUFFER];
    let mut part = (&open).take(limit);
    loop {
        if shared.cancelled.load(Relaxed) {
            return Ok(None);
        }
        let count = match part.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        sum.update(&buffer[..count]);
        shared.read.fetch_add(count as u64, Relaxed);
    }
    if FileState::of(&open.metadata()?) != file.state {
        return Err(changed());
    }
    Ok(Some(sum.finalize().into()))
}

/// Compares two files completely, byte by byte. May take a while.
pub fn same_content(a: &Path, b: &Path) -> io::Result<bool> {
    let (mut a, mut b) = (open(a)?, open(b)?);
    let mut buffers = [vec![0; BUFFER], vec![0; BUFFER]];
    loop {
        let [of_a, of_b] = &mut buffers;
        let (count, other) = (fill(&mut a, of_a)?, fill(&mut b, of_b)?);
        if of_a[..count] != of_b[..other] {
            return Ok(false);
        }
        if count == 0 {
            return Ok(true);
        }
    }
}

/// Reads until the buffer is full or the file ends.
fn fill(file: &mut File, buffer: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match file.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(count) => filled += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(filled)
}

/// Never follows a link and never waits for another program, whatever is there by now.
fn open(path: &Path) -> io::Result<File> {
    let flags = OFlags::NOFOLLOW | OFlags::NONBLOCK;
    OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits() as i32)
        .open(path)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    const BIG: usize = SMALLEST_DUPLICATE as usize;

    fn search(folder: &Path) -> (Tree, Found) {
        let tree = crate::start(folder.into()).wait().unwrap().tree;
        let found = find_duplicates(candidates(&tree)).wait();
        (tree, found)
    }

    fn names(tree: &Tree, found: &Found) -> Vec<Vec<String>> {
        let name = |file: &DuplicateFile| tree.name(file.node).to_string_lossy().into_owned();
        let groups = found.groups.iter();
        groups.map(|g| g.files.iter().map(name).collect()).collect()
    }

    /// A big file that differs from others with another `last` only in the last byte.
    fn content(length: usize, last: u8) -> Vec<u8> {
        let mut content = vec![7; length];
        content[length - 1] = last;
        content
    }

    #[test]
    fn finds_only_files_with_the_same_content() {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, content: Vec<u8>| {
            let path = dir.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        };
        write("a", content(BIG, 1));
        write("deep/in/b", content(BIG, 1));
        write("other end", content(BIG, 2));
        write("longer", content(BIG + 1, 1));
        write("c", content(3 * BIG, 1));
        write("d", content(3 * BIG, 1));
        write("small 1", vec![1; 1000]);
        write("small 2", vec![1; 1000]);
        let (tree, found) = search(dir.path());
        assert_eq!(names(&tree, &found), [["c", "d"], ["a", "b"]]);
        assert_eq!(found.skipped, 0);
        assert_eq!(found.groups[0].wasted(&tree), 3 * SMALLEST_DUPLICATE);

        let file = &found.groups[0].files[0];
        let path = tree.path(file.node);
        assert!(file.is_unchanged(&path));
        fs::write(&path, "something else").unwrap();
        assert!(!file.is_unchanged(&path));
        fs::remove_file(&path).unwrap();
        assert!(!file.is_unchanged(&path));
    }

    #[test]
    fn files_are_compared_to_the_last_byte() {
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name);
        for (name, content) in [
            ("a", content(BIG + 5, 1)),
            ("b", content(BIG + 5, 1)),
            ("end", content(BIG + 5, 2)),
            ("longer", [content(BIG + 5, 1), vec![0]].concat()),
            ("empty", Vec::new()),
        ] {
            fs::write(path(name), content).unwrap();
        }
        std::os::unix::fs::symlink(path("b"), path("link")).unwrap();
        let same = |a, b| same_content(&path(a), &path(b));
        assert!(same("a", "b").unwrap());
        for other in ["end", "longer", "empty"] {
            assert!(!same("a", other).unwrap() && !same(other, "a").unwrap());
        }
        assert!(same("a", "link").is_err() && same("gone", "a").is_err());
    }

    #[test]
    fn links_and_the_trash_are_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name);
        fs::write(path("a"), content(BIG, 1)).unwrap();
        fs::hard_link(path("a"), path("same file")).unwrap();
        std::os::unix::fs::symlink(path("a"), path("link")).unwrap();
        fs::write(path("alone"), content(BIG, 1)).unwrap();
        fs::create_dir_all(path(".Trash-1000/files")).unwrap();
        fs::write(path(".Trash-1000/files/b"), content(BIG, 1)).unwrap();
        assert_eq!(search(dir.path()).1, Found::default());
    }

    #[test]
    fn a_file_that_has_changed_is_skipped() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["a", "b"] {
            fs::write(dir.path().join(name), content(BIG, 1)).unwrap();
        }
        let path = dir.path().join("a");
        let state = FileState::of(&path.metadata().unwrap());
        let file = Candidate {
            node: Tree::ROOT,
            path: path.clone(),
            state,
        };
        let shared = Shared::default();
        assert!(checksum(&file, u64::MAX, &shared).unwrap().is_some());
        fs::rename(dir.path().join("b"), &path).unwrap();
        assert!(checksum(&file, u64::MAX, &shared).is_err());
        shared.cancelled.store(true, Relaxed);
        assert!(run(vec![(Tree::ROOT, path)], &shared).is_none());
    }

    #[test]
    #[ignore = "measures the speed"]
    fn speed() {
        let folder = std::env::var_os("SYSMON_BENCH").unwrap_or("/usr".into());
        let tree = crate::start(folder.into()).wait().unwrap().tree;
        let start = std::time::Instant::now();
        let files = candidates(&tree);
        let count = files.len();
        let listed = start.elapsed();
        let search = find_duplicates(files);
        let found = search.wait();
        let total = search.progress().total;
        println!(
            "{count} files listed in {listed:?}, {total} bytes compared, {} groups, {:?}",
            found.groups.len(),
            start.elapsed()
        );
    }
}
