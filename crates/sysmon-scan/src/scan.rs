//! Reads folders on all processor cores at the same time.

use std::collections::HashSet;
use std::fs::{DirEntry, Metadata};
use std::io::{self, ErrorKind};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Mutex, PoisonError};

use rayon::Scope;

use crate::Work;
use crate::hints::{self, Hint};
use crate::mounts::Mounts;
use crate::tree::{Entry, Kind, NodeId, Tree, id};

/// `st_blocks` always counts blocks of this size, whatever the file system uses.
const BLOCK: u64 = 512;
/// Folder scans mostly wait for the disk, so a few more threads than cores help on small machines.
const MIN_THREADS: usize = 4;

/// Why a scan gave no result.
#[derive(Debug, thiserror::Error)]
pub enum ScanError {
    /// The folder to scan cannot be opened.
    #[error("cannot open {path}: {source}")]
    Root {
        /// The folder.
        path: PathBuf,
        /// What the system says.
        source: io::Error,
    },
    /// [`ScanHandle::cancel`] was called.
    #[error("the scan was cancelled")]
    Cancelled,
    /// More than four billion files.
    #[error("too many files; choose a smaller folder")]
    TooManyFiles,
    /// The scanner itself failed.
    #[error("the scanner stopped unexpectedly; please try again")]
    Broken,
}

/// How far a scan is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Progress {
    /// Files found so far.
    pub files: u64,
    /// Folders found so far.
    pub folders: u64,
    /// Bytes on the disk so far. Files with several names may still count more than once.
    pub bytes: u64,
    /// Folders and files that could not be read.
    pub unreadable: u64,
}

/// A finished scan.
pub struct ScanResult {
    /// Everything that was found.
    pub tree: Tree,
    /// The final numbers.
    pub progress: Progress,
    /// Folders that take up unusually much space, the biggest first.
    pub hints: Vec<Hint>,
}

impl ScanResult {
    /// Takes out a file or folder that was moved away, so that no new scan is needed. All other
    /// ids stay valid. Returns whether it was there.
    pub fn remove(&mut self, id: NodeId) -> bool {
        let Some(gone) = self.tree.remove(id) else {
            return false;
        };
        let progress = &mut self.progress;
        progress.files = progress.files.saturating_sub(gone.files);
        progress.folders = progress.folders.saturating_sub(gone.folders);
        progress.unreadable = progress.unreadable.saturating_sub(gone.unreadable);
        self.hints = hints::find(&self.tree);
        true
    }
}

#[derive(Default)]
struct Counters {
    files: AtomicU64,
    folders: AtomicU64,
    bytes: AtomicU64,
    unreadable: AtomicU64,
    cancelled: AtomicBool,
}

impl Counters {
    fn progress(&self) -> Progress {
        Progress {
            files: self.files.load(Relaxed),
            folders: self.folders.load(Relaxed),
            bytes: self.bytes.load(Relaxed),
            unreadable: self.unreadable.load(Relaxed),
        }
    }

    /// Counts a problem. Returns whether it is one.
    fn failed(&self, error: &io::Error) -> bool {
        // Files may disappear during the scan; that is no problem.
        let real = error.kind() != ErrorKind::NotFound;
        if real {
            self.unreadable.fetch_add(1, Relaxed);
        }
        real
    }
}

/// A running scan. Dropping it cancels the scan.
pub struct ScanHandle {
    counters: Arc<Counters>,
    result: Receiver<Result<ScanResult, ScanError>>,
}

impl ScanHandle {
    /// How far the scan is.
    pub fn progress(&self) -> Progress {
        self.counters.progress()
    }

    /// Asks the scan to stop. Returns at once.
    pub fn cancel(&self) {
        self.counters.cancelled.store(true, Relaxed);
    }

    /// The result, once it is there. Gives it only once.
    pub fn try_result(&self) -> Option<Result<ScanResult, ScanError>> {
        match self.result.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(ScanError::Broken)),
        }
    }

    /// Waits for the result.
    pub fn wait(&self) -> Result<ScanResult, ScanError> {
        self.result.recv().unwrap_or(Err(ScanError::Broken))
    }
}

impl Drop for ScanHandle {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Starts to scan a folder in the background.
///
/// Symbolic links and other mounted file systems are listed, but not entered.
pub fn start(root: PathBuf) -> ScanHandle {
    start_on(root, crate::spawn)
}

/// Like [`start`], but `spawn` has to run the work on a thread of its choice.
pub fn start_on(root: PathBuf, spawn: impl FnOnce(Work)) -> ScanHandle {
    let counters = Arc::new(Counters::default());
    let (sender, result) = channel();
    let shared = Arc::clone(&counters);
    spawn(Box::new(move || {
        let mounts = std::fs::read("/proc/self/mountinfo").unwrap_or_default();
        // Nobody listens any more after a cancel.
        let _ = sender.send(run(&root, &Mounts::parse(&mounts), &shared));
    }));
    ScanHandle { counters, result }
}

struct Scan<'a> {
    counters: &'a Counters,
    tree: Mutex<Tree>,
    /// Files with several names: device, number and node.
    links: Mutex<Vec<(u64, u64, NodeId)>>,
    /// Folders that belong to another file system.
    foreign: HashSet<PathBuf>,
    /// On btrfs, parts of the same file system have different device numbers.
    any_device: bool,
    full: AtomicBool,
}

fn run(root: &Path, mounts: &Mounts, counters: &Counters) -> Result<ScanResult, ScanError> {
    let root_error = |source| ScanError::Root {
        path: root.to_path_buf(),
        source,
    };
    let path = root.canonicalize().map_err(root_error)?;
    let metadata = path.metadata().map_err(root_error)?;
    // Gives a clear error for files and for folders without permission.
    std::fs::read_dir(&path).map_err(root_error)?;

    let scan = Scan {
        counters,
        tree: Mutex::new(Tree::new(path.clone(), metadata.blocks() * BLOCK)),
        links: Mutex::default(),
        foreign: mounts.below(&path),
        any_device: mounts.file_system(&path) == Some("btrfs"),
        full: AtomicBool::new(false),
    };
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(cores.max(MIN_THREADS))
        .build()
        .map_err(|_| ScanError::Broken)?;
    pool.scope(|scope| scan.folder(scope, path, Tree::ROOT, metadata.dev()));

    if counters.cancelled.load(Relaxed) {
        return Err(ScanError::Cancelled);
    }
    if scan.full.load(Relaxed) {
        return Err(ScanError::TooManyFiles);
    }
    let mut tree = scan
        .tree
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner);
    let links = scan
        .links
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner);
    count_links_once(&mut tree, links);
    tree.finish();
    Ok(ScanResult {
        hints: hints::find(&tree),
        tree,
        progress: counters.progress(),
    })
}

/// A file with several names takes up its space only once. The first path in the alphabet gets
/// the size, so that every scan gives the same result.
fn count_links_once(tree: &mut Tree, mut links: Vec<(u64, u64, NodeId)>) {
    links.sort_unstable();
    for names in links.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)) {
        let mut nodes: Vec<_> = names.iter().map(|(_, _, node)| *node).collect();
        if nodes.len() > 1 {
            nodes.sort_by_cached_key(|node| tree.path(*node));
            tree.set_links(nodes);
        }
    }
}

impl Scan<'_> {
    fn stopped(&self) -> bool {
        self.counters.cancelled.load(Relaxed) || self.full.load(Relaxed)
    }

    /// Reads one folder and queues the folders in it.
    fn folder<'s>(&'s self, scope: &Scope<'s>, path: PathBuf, node: NodeId, device: u64) {
        if self.stopped() {
            return;
        }
        let content = match std::fs::read_dir(&path) {
            Ok(content) => content,
            Err(error) => {
                if self.counters.failed(&error) {
                    lock(&self.tree).set_unreadable(node, 1);
                }
                return;
            }
        };
        let mut unreadable = 0;
        let mut entries = Vec::new();
        // Positions in `entries` with what must happen next.
        let mut folders = Vec::new();
        let mut links = Vec::new();
        for entry in content {
            if self.stopped() {
                return;
            }
            let read = entry.and_then(|entry| self.entry(&path, &entry, device));
            let (entry, next) = match read {
                Ok(read) => read,
                Err(error) => {
                    unreadable += u32::from(self.counters.failed(&error));
                    continue;
                }
            };
            let counter = match entry.kind {
                Kind::Folder | Kind::Foreign => &self.counters.folders,
                Kind::File | Kind::Other => &self.counters.files,
            };
            counter.fetch_add(1, Relaxed);
            self.counters.bytes.fetch_add(entry.size, Relaxed);
            match next {
                Next::Enter { device } => folders.push((entries.len(), device)),
                Next::Link { device, inode } => links.push((entries.len(), device, inode)),
                Next::Nothing => {}
            }
            entries.push(entry);
        }
        let names: Vec<_> = folders
            .iter()
            .map(|(position, _)| path.join(&entries[*position].name))
            .collect();
        let added = {
            let mut tree = lock(&self.tree);
            tree.set_unreadable(node, unreadable);
            tree.add_children(node, entries)
        };
        let Some(added) = added else {
            self.full.store(true, Relaxed);
            return;
        };
        // Fits: all positions are inside `added`.
        let node_at = |position: usize| id(added.start + position as u32);
        if !links.is_empty() {
            let links = links.into_iter();
            lock(&self.links).extend(links.map(|(at, device, inode)| (device, inode, node_at(at))));
        }
        for (path, (position, device)) in names.into_iter().zip(folders) {
            let node = node_at(position);
            scope.spawn(move |scope| self.folder(scope, path, node, device));
        }
    }

    fn entry(&self, folder: &Path, entry: &DirEntry, device: u64) -> io::Result<(Entry, Next)> {
        let name = entry.file_name();
        if entry.file_type()?.is_dir() {
            // Even asking a dead network drive for its size could hang, so check this first.
            if !self.foreign.is_empty() && self.foreign.contains(&folder.join(&name)) {
                return Ok((Entry::new(name, Kind::Foreign, 0), Next::Nothing));
            }
        }
        // Does not follow symbolic links.
        Ok(self.classify(name, &entry.metadata()?, device))
    }

    fn classify(&self, name: std::ffi::OsString, data: &Metadata, device: u64) -> (Entry, Next) {
        let mut size = data.blocks().saturating_mul(BLOCK);
        let (kind, next) = if data.is_dir() {
            if same_file_system(data.dev(), device, self.any_device) {
                (Kind::Folder, Next::Enter { device: data.dev() })
            } else {
                size = 0;
                (Kind::Foreign, Next::Nothing)
            }
        } else {
            let next = if data.nlink() > 1 {
                Next::Link {
                    device: data.dev(),
                    inode: data.ino(),
                }
            } else {
                Next::Nothing
            };
            let kind = if data.is_file() {
                Kind::File
            } else {
                Kind::Other
            };
            (kind, next)
        };
        (Entry::new(name, kind, size), next)
    }
}

/// Whether a folder that is no mount point belongs to the file system of the folder around it.
/// On btrfs (`any_device`) that is always so, because subvolumes have their own device number.
fn same_file_system(device: u64, around: u64, any_device: bool) -> bool {
    device == around || any_device
}

/// What to do with an entry after its folder is stored.
enum Next {
    Enter { device: u64 },
    Link { device: u64, inode: u64 },
    Nothing,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;

    use super::*;
    use crate::{Category, Filter, Selection, Shown, Special, cells};

    fn scan(root: &Path, mounts: &Mounts) -> ScanResult {
        run(root, mounts, &Counters::default()).unwrap()
    }

    fn find(tree: &Tree, path: &Path) -> NodeId {
        let mut node = Tree::ROOT;
        for part in path {
            let children = tree.children(node);
            node = *children
                .iter()
                .find(|child| tree.name(**child) == part)
                .unwrap();
        }
        node
    }

    fn blocks(path: &Path) -> u64 {
        fs::symlink_metadata(path).unwrap().blocks() * 512
    }

    #[test]
    fn finds_everything_and_sums_the_sizes() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("a/b")).unwrap();
        fs::write(dir.path().join("a/b/big"), vec![1; 300_000]).unwrap();
        fs::write(dir.path().join("small"), "x").unwrap();
        let result = scan(dir.path(), &Mounts::default());
        let progress = result.progress;
        assert_eq!((progress.files, progress.folders), (2, 2));
        assert_eq!(result.tree.len(), 5);
        let paths = ["", "a", "a/b", "a/b/big", "small"];
        let sum: u64 = paths
            .iter()
            .map(|path| blocks(&dir.path().join(path)))
            .sum();
        assert_eq!(result.tree.size(Tree::ROOT), sum);
        assert!(result.tree.size(find(&result.tree, Path::new("a/b/big"))) >= 300_000);
    }

    #[test]
    fn a_file_with_holes_counts_only_what_is_on_the_disk() {
        let dir = tempfile::tempdir().unwrap();
        let file = fs::File::create(dir.path().join("holes")).unwrap();
        file.set_len(1 << 30).unwrap();
        let result = scan(dir.path(), &Mounts::default());
        assert!(result.tree.size(Tree::ROOT) < 1 << 20);
    }

    #[test]
    fn a_file_with_two_names_counts_once_at_the_first_path() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("z")).unwrap();
        fs::write(dir.path().join("z/one"), vec![1; 100_000]).unwrap();
        fs::hard_link(dir.path().join("z/one"), dir.path().join("a")).unwrap();
        let tree = scan(dir.path(), &Mounts::default()).tree;
        assert_eq!(tree.size(find(&tree, Path::new("z/one"))), 0);
        assert!(tree.size(find(&tree, Path::new("a"))) >= 100_000);
    }

    /// Everything that is visible of a scan, in the order of the list.
    fn picture(result: &ScanResult) -> Vec<(PathBuf, u64, u32)> {
        let tree = &result.tree;
        let mut lines = Vec::new();
        let mut open = vec![Tree::ROOT];
        while let Some(node) = open.pop() {
            lines.push((tree.path(node), tree.size(node), tree.files(node)));
            open.extend(tree.children(node));
        }
        lines
    }

    #[test]
    fn removing_gives_the_same_as_a_new_scan() {
        let build = || {
            let dir = tempfile::tempdir().unwrap();
            let path = |name: &str| dir.path().join(name);
            fs::create_dir_all(path("a/inner")).unwrap();
            fs::create_dir_all(path("b/deep/deeper")).unwrap();
            for (name, size) in [
                ("a/linked", 300_000),
                ("a/inner/x", 50_000),
                ("b/deep/y", 90_000),
                ("b/twice", 20_000),
                ("z", 100_000),
            ] {
                fs::write(path(name), vec![1; size]).unwrap();
            }
            fs::hard_link(path("a/linked"), path("a/inner/again")).unwrap();
            fs::hard_link(path("a/linked"), path("b/deep/deeper/again")).unwrap();
            fs::hard_link(path("b/twice"), path("b/deep/twice")).unwrap();
            dir
        };
        let names = [
            "a",
            "a/inner",
            "a/inner/again",
            "a/inner/x",
            "a/linked",
            "b",
            "b/deep",
            "b/deep/deeper",
            "b/deep/twice",
            "b/twice",
            "z",
        ];
        for first in names {
            for second in names {
                let dir = build();
                let mut result = scan(dir.path(), &Mounts::default());
                for name in [first, second] {
                    let path = dir.path().join(name);
                    if !path.exists() {
                        continue;
                    }
                    let node = find(&result.tree, Path::new(name));
                    if path.is_dir() {
                        fs::remove_dir_all(path).unwrap();
                    } else {
                        fs::remove_file(path).unwrap();
                    }
                    assert!(result.remove(node));
                    assert!(!result.remove(node), "only once");
                }
                let fresh = scan(dir.path(), &Mounts::default());
                assert_eq!(picture(&result), picture(&fresh), "{first}, {second}");
                let counts = |p: Progress| (p.files, p.folders);
                assert_eq!(counts(result.progress), counts(fresh.progress));
            }
        }
    }

    #[test]
    fn the_root_cannot_be_removed() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!scan(dir.path(), &Mounts::default()).remove(Tree::ROOT));
    }

    #[test]
    fn links_are_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        symlink(dir.path(), dir.path().join("loop")).unwrap();
        let tree = scan(dir.path(), &Mounts::default()).tree;
        assert_eq!(tree.len(), 2);
        assert_eq!(tree.kind(find(&tree, Path::new("loop"))), Kind::Other);
    }

    #[test]
    fn other_file_systems_are_listed_but_not_entered() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::create_dir(root.join("usb")).unwrap();
        fs::write(root.join("usb/file"), "x").unwrap();
        let line = format!(
            "1 2 8:1 / {} rw - vfat /dev/sdb1 rw",
            root.join("usb").display()
        );
        let result = scan(&root, &Mounts::parse(line.as_bytes()));
        assert_eq!(result.tree.len(), 2);
        let usb = find(&result.tree, Path::new("usb"));
        assert_eq!(result.tree.kind(usb), Kind::Foreign);
        assert_eq!(result.tree.files(Tree::ROOT), 0);
    }

    #[test]
    fn problems_are_counted_but_vanished_files_are_not() {
        let counters = Counters::default();
        assert!(!counters.failed(&ErrorKind::NotFound.into()));
        assert!(counters.failed(&ErrorKind::PermissionDenied.into()));
        assert_eq!(counters.progress().unreadable, 1);
    }

    /// Tests may run as root, who can read everything. But nobody can open a path that is longer
    /// than the system allows.
    #[test]
    fn a_folder_that_cannot_be_read_is_marked() {
        use rustix::fs::{CWD, Mode, OFlags, mkdirat, openat};
        let dir = tempfile::tempdir().unwrap();
        let mut folder = openat(CWD, dir.path(), OFlags::DIRECTORY, Mode::empty()).unwrap();
        let name = "x".repeat(200);
        for _ in 0..30 {
            mkdirat(&folder, &name, Mode::RWXU).unwrap();
            folder = openat(&folder, &name, OFlags::DIRECTORY, Mode::empty()).unwrap();
        }
        let mut result = scan(dir.path(), &Mounts::default());
        assert_eq!(result.progress.unreadable, 1);
        let tree = &result.tree;
        assert_eq!(tree.unreadable_inside(Tree::ROOT), 1);
        let mut node = Tree::ROOT;
        while let Some(child) = tree.children(node).first() {
            assert!(!tree.unreadable(node));
            node = *child;
        }
        assert!(tree.unreadable(node));
        let top = tree.children(Tree::ROOT)[0];
        assert!(result.remove(top));
        assert_eq!(result.progress.unreadable, 0);
        assert_eq!(result.tree.unreadable_inside(Tree::ROOT), 0);
    }

    #[test]
    fn folders_on_another_device_are_entered_only_on_btrfs() {
        assert!(same_file_system(1, 1, false));
        assert!(!same_file_system(2, 1, false));
        assert!(same_file_system(2, 1, true));
    }

    #[test]
    fn dropping_the_handle_cancels_the_scan() {
        let dir = tempfile::tempdir().unwrap();
        let handle = start(dir.path().into());
        let counters = Arc::clone(&handle.counters);
        drop(handle);
        assert!(counters.cancelled.load(Relaxed));
    }

    #[test]
    fn a_cancelled_scan_gives_no_result() {
        let dir = tempfile::tempdir().unwrap();
        let counters = Counters::default();
        counters.cancelled.store(true, Relaxed);
        let result = run(dir.path(), &Mounts::default(), &counters);
        assert!(matches!(result, Err(ScanError::Cancelled)));
    }

    #[test]
    fn a_missing_folder_or_a_file_gives_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        fs::write(&file, "x").unwrap();
        for path in [dir.path().join("missing"), file] {
            assert!(matches!(start(path).wait(), Err(ScanError::Root { .. })));
        }
    }

    /// Two backups that share all files. `cargo test --release -p sysmon-scan links_speed --
    /// --ignored --nocapture`
    #[test]
    #[ignore = "measurement"]
    fn links_speed() {
        const FILES: u32 = 100_000;
        let mut tree = Tree::new("/".into(), 0);
        let folder = |name: &str| Entry::new(name.into(), Kind::Folder, 0);
        let top = tree.add_children(Tree::ROOT, vec![folder("a"), folder("b")]);
        let top = top.unwrap().start;
        let [a, b] = [top, top + 1].map(|folder| {
            let file = |i| Entry::new(format!("{i}").into(), Kind::File, 4096);
            let files = (0..FILES).map(file).collect();
            tree.add_children(id(folder), files).unwrap().start
        });
        for i in 0..FILES {
            tree.set_links(vec![id(a + i), id(b + i)]);
        }
        tree.finish();
        let before = std::time::Instant::now();
        tree.remove(id(top)).unwrap();
        println!("{:?}", before.elapsed());
        assert_eq!(tree.size(Tree::ROOT), u64::from(FILES) * 4096);
    }

    /// `SCAN=/usr cargo test --release -p sysmon-scan -- --ignored --nocapture`
    #[test]
    #[ignore = "measurement"]
    fn speed() {
        let root = std::env::var("SCAN").unwrap_or_else(|_| "/usr".into());
        let before = std::time::Instant::now();
        let result = start(root.into()).wait().unwrap();
        let bytes = result.tree.size(Tree::ROOT);
        println!(
            "{:?}, {bytes} bytes, {:?}",
            before.elapsed(),
            result.progress
        );
        let mut result = result;
        let tree = &result.tree;
        let time = |name: &str, work: &mut dyn FnMut()| {
            let before = std::time::Instant::now();
            work();
            println!("{name}: {:?}", before.elapsed());
        };
        let area = crate::Area {
            x: 0.0,
            y: 0.0,
            width: 1500.0,
            height: 900.0,
        };
        let all = Shown::new(tree, None);
        time("treemap", &mut || {
            println!("{}", cells(all, Tree::ROOT, area, 16.0, 2.0).len())
        });
        for filter in [
            Filter::Category(Category::Document),
            Filter::Special(Special::Cache),
        ] {
            let mut selection = None;
            time("filter", &mut || {
                selection = Some(Selection::new(tree, filter))
            });
            let some = Shown::new(tree, selection.as_ref());
            time("treemap with filter", &mut || {
                cells(some, Tree::ROOT, area, 16.0, 2.0);
            });
        }
        let first = tree.children(Tree::ROOT)[0];
        time("remove", &mut || assert!(result.remove(first)));
        let status = fs::read_to_string("/proc/self/status").unwrap();
        println!(
            "{:?}",
            status.lines().find(|line| line.starts_with("VmHWM"))
        );
    }
}
