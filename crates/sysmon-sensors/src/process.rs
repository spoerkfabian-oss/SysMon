//! The running programs, from the numbered folders in `/proc`.

use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::Duration;

use crate::parse;
use crate::reader::{entries, file_name};
use crate::snapshot::GpuId;

/// One run of a program. Linux uses the numbers again, so the start time belongs to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProcessId {
    /// The number that Linux gave it.
    pub pid: u32,
    /// Start in clock ticks since the start of the computer.
    pub(crate) started: u64,
}

impl ProcessId {
    /// The process that has this number now.
    pub fn current(pid: u32) -> Option<Self> {
        Self::find(Path::new("/proc"), pid)
    }

    /// Whether this one was started before the other one, or at the same moment.
    pub fn is_older(self, other: Self) -> bool {
        self.started <= other.started
    }

    /// The same start, but another number.
    #[doc(hidden)]
    pub fn with_pid(self, pid: u32) -> Self {
        Self { pid, ..self }
    }

    /// As text, for another process of this program.
    pub fn to_text(self) -> String {
        format!("{}:{}", self.pid, self.started)
    }

    /// Reads that text.
    pub fn from_text(text: &str) -> Option<Self> {
        let (pid, started) = text.split_once(':')?;
        Some(Self {
            pid: pid.parse().ok()?,
            started: started.parse().ok()?,
        })
    }

    pub(crate) fn find(proc: &Path, pid: u32) -> Option<Self> {
        let started = stat(&proc.join(pid.to_string()))?.started;
        Some(Self { pid, started })
    }
}

/// How much of one unit of a graphics card a process uses. Units work side by side, so only shares of
/// the same one can be added up.
#[derive(Debug, Clone, PartialEq)]
pub struct GpuShare {
    /// The card.
    pub card: GpuId,
    /// The driver's name for the unit, for example for 3D or for video.
    pub unit: String,
    /// Percent of what the unit can do.
    pub load: f32,
}

/// A running process.
#[derive(Debug, Clone, PartialEq)]
pub struct Process {
    /// Which one it is.
    pub id: ProcessId,
    /// The number of the process that started it, or that has taken it over.
    pub parent: u32,
    /// Whether somebody has paused it.
    pub paused: bool,
    /// How much it lets others go first: 0 is usual, 19 the most.
    pub nice: i32,
    /// Name of the program, for example `firefox` for all processes of Firefox.
    pub name: String,
    /// Share of the whole processor in percent since the last sample.
    pub load: Option<f32>,
    /// Main memory in bytes that it does not share with others.
    pub memory: Option<u64>,
    /// Bytes that were moved to the swap space.
    pub swap: Option<u64>,
    /// Bytes per second read from and written to disks. Only known for the user's own.
    pub disk: Option<f64>,
    /// What it uses of the graphics cards. Only known for the user's own, and not for NVIDIA.
    pub gpu: Vec<GpuShare>,
    /// Graphics memory in bytes, known like `gpu`.
    pub gpu_memory: Option<u64>,
    /// The desktop's name for the app that it was started for, for example `org.gnome.Nautilus`.
    pub app: Option<String>,
    /// The number of the user that it belongs to.
    pub user: Option<u32>,
    /// Whether it belongs to the user who runs SysMon.
    pub own: bool,
    /// Whether the name is only that of a runner like `python3` or `bash`. Then another process with
    /// the same name can be something completely different.
    pub runner: bool,
}

/// What a process has used since its start.
#[derive(Clone, Copy)]
struct Counters {
    /// Processor time in clock ticks.
    ticks: u64,
    /// Bytes read from and written to disks, and when that was read. Linux does not always tell it.
    disk: Option<(u64, Duration)>,
    parent: u32,
}

/// Desktops move a new process into the group of its app only a moment after its start.
const LOOKS: u8 = 5;

/// Reads processes and remembers how much processor time each one had used.
#[derive(Default)]
pub(crate) struct Processes {
    before: Option<(Duration, HashMap<ProcessId, Counters>)>,
    /// The app, or else how often it was looked for.
    apps: HashMap<ProcessId, Result<String, u8>>,
}

impl Processes {
    /// Forgets the last sample, so that the next one has no loads.
    pub(crate) fn forget(&mut self) {
        self.before = None;
    }

    /// Reads all processes except those of the kernel itself. `cores` are the logical ones.
    pub(crate) fn read(&mut self, proc: &Path, now: Duration, cores: usize) -> Vec<Process> {
        let user = rustix::process::geteuid().as_raw();
        let page = rustix::param::page_size() as u64;
        // What the whole processor could have done since the last sample.
        let possible = self.before.as_ref().and_then(|(time, _)| {
            let seconds = now.checked_sub(*time)?.as_secs_f64();
            let ticks = rustix::param::clock_ticks_per_second() as f64;
            Some(seconds * ticks * cores as f64).filter(|possible| *possible > 0.0)
        });
        let mut times = HashMap::new();
        let mut processes = Vec::new();
        // Bytes and seconds of each process in the list.
        let mut moved_by = Vec::new();
        for folder in entries(proc) {
            let Ok(pid) = file_name(&folder).parse() else {
                continue;
            };
            // It can end at any moment.
            let Some(stat) = stat(&folder) else {
                continue;
            };
            if stat.kernel {
                continue;
            }
            let started = stat.started;
            let id = ProcessId { pid, started };
            let before = self.before.as_ref().and_then(|(_, all)| all.get(&id));
            if stat.ended {
                // Its parent gets its numbers only when it asks for them.
                times.extend(before.map(|before| (id, *before)));
                continue;
            }
            let read = |file: &str| fs::read(folder.join(file)).ok();
            let text = |file: &str| Some(String::from_utf8_lossy(&read(file)?).into_owned());
            // All that a new one has used was used since the last sample.
            let last = self.before.as_ref().map(|(time, _)| *time);
            let start = started as f64 / rustix::param::clock_ticks_per_second() as f64;
            let nothing = Counters {
                ticks: 0,
                disk: last.map(|last| (0, last)),
                parent: stat.parent,
            };
            let is_new = last.is_some_and(|last| start >= last.as_secs_f64());
            let earlier = before.copied().or(is_new.then_some(nothing));
            let ticks = stat.ticks;
            let disk = text("io").and_then(|text| parse::process_io(&text));
            let load = || {
                let used = stat.ticks.checked_sub(earlier?.ticks)? as f64;
                Some((used / possible? * 100.0).min(100.0) as f32)
            };
            let load = load();
            let moved = || {
                let (before, time) = earlier?.disk?;
                let seconds = now.checked_sub(time)?.as_secs_f64();
                let bytes = disk?.checked_sub(before)? as f64;
                (seconds > 0.0).then_some((bytes, seconds))
            };
            moved_by.push(moved());
            let counters = Counters {
                ticks,
                disk: disk
                    .map(|bytes| (bytes, now))
                    .or(before.and_then(|before| before.disk)),
                parent: stat.parent,
            };
            times.insert(id, counters);
            let app = self.apps.entry(id).or_insert(Err(0));
            if let Err(looks) = *app
                && looks < LOOKS
            {
                let found = text("cgroup").and_then(|group| parse::cgroup_app(&group));
                *app = found.ok_or(looks + 1);
            }
            let pages = text("statm");
            let program = fs::read_link(folder.join("exe")).ok();
            let program = program.map(|path| file_name(&path));
            let script = || parse::script(&text("cmdline")?);
            let (name, runner) = name(&stat.name, program.as_deref(), script);
            let owner = fs::metadata(&folder).ok().map(|folder| folder.uid());
            processes.push(Process {
                id,
                parent: stat.parent,
                paused: stat.paused,
                nice: stat.nice,
                name,
                runner,
                load,
                memory: pages.and_then(|text| Some(parse::statm(&text)? * page)),
                swap: text("status").and_then(|text| parse::process_swap(&text)),
                disk: None,
                gpu: Vec::new(),
                gpu_memory: None,
                app: app.clone().ok(),
                user: owner,
                own: owner == Some(user),
            });
        }
        let ended = self
            .before
            .as_ref()
            .map(|(_, before)| inherited(before, &times));
        for (process, moved) in processes.iter_mut().zip(moved_by) {
            let of_others = ended.as_ref().and_then(|ended| ended.get(&process.id.pid));
            let of_others = of_others.map_or(0.0, |bytes| *bytes as f64);
            // A program that does not wait for its children does not get their numbers.
            let own = |bytes: f64| {
                if bytes < of_others {
                    bytes
                } else {
                    bytes - of_others
                }
            };
            process.disk = moved.map(|(bytes, seconds)| own(bytes) / seconds);
        }
        self.apps.retain(|id, _| times.contains_key(id));
        self.before = Some((now, times));
        processes
    }
}

/// Linux adds what an ended process has moved to and from disks to the one that started it. These are
/// the bytes that were already told for the ended ones, by the number of the process that got them.
fn inherited(
    before: &HashMap<ProcessId, Counters>,
    now: &HashMap<ProcessId, Counters>,
) -> HashMap<u32, u64> {
    let ended = before.iter().filter(|(id, _)| !now.contains_key(id));
    let ended: HashMap<u32, &Counters> = ended.map(|(id, last)| (id.pid, last)).collect();
    let mut bytes = HashMap::new();
    for last in ended.values() {
        let mut parent = last.parent;
        // The parent may have ended as well. Not endless, because numbers are used again.
        for _ in 0..ended.len() {
            match ended.get(&parent) {
                Some(next) => parent = next.parent,
                None => break,
            }
        }
        *bytes.entry(parent).or_default() += last.disk.map_or(0, |(bytes, _)| bytes);
    }
    bytes
}

fn stat(folder: &Path) -> Option<parse::ProcessStat> {
    // The name in it need not be valid text.
    let text = fs::read(folder.join("stat")).ok()?;
    parse::process_stat(&String::from_utf8_lossy(&text))
}

/// The name for people, and whether it is only that of a runner. Linux cuts `short` after 15
/// letters, and programs can change it: browsers call their parts "Web Content" and so on. The file
/// name of the program is better, unless it is a runner. Then its script says more, which is only
/// asked for if needed.
fn name(
    short: &str,
    program: Option<&str>,
    script: impl FnOnce() -> Option<String>,
) -> (String, bool) {
    // After an update, the file of a running program is gone.
    let program = program.map(|program| program.strip_suffix(" (deleted)").unwrap_or(program));
    match program.filter(|program| !program.is_empty()) {
        Some(program) if !is_runner(program) => (program.to_owned(), false),
        _ if !is_runner(short) => (short.to_owned(), false),
        _ => script().map_or_else(|| (short.to_owned(), true), |script| (script, false)),
    }
}

/// Whether this program runs many different ones.
fn is_runner(program: &str) -> bool {
    const NAMES: [&str; 15] = [
        "sh",
        "bash",
        "dash",
        "zsh",
        "node",
        "nodejs",
        "java",
        "mono",
        "gjs",
        "gjs-console",
        "electron",
        "busybox",
        "coreutils",
        "flatpak",
        "bwrap",
    ];
    const STARTS: [&str; 5] = ["python", "perl", "ruby", "wine", "ld-linux"];
    NAMES.contains(&program) || STARTS.iter().any(|start| program.starts_with(start))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    /// Taken from a real computer, with other names and times.
    fn write(proc: &Path, pid: u32, name: &str, flags: u32, ticks: u64, started: u64) {
        let folder = proc.join(pid.to_string());
        fs::create_dir_all(&folder).unwrap();
        let stat = format!(
            "{pid} ({name}) S 1 {pid} {pid} 0 -1 {flags} 83 0 0 0 {ticks} 5 0 0 20 0 1 0 \
             {started} 2793472 398 18446744073709551615 0 0 0 0 0 0 0 0 0 0 0 0 17 1 0 0 0 0 0\n"
        );
        fs::write(folder.join("stat"), stat).unwrap();
        fs::write(folder.join("statm"), "715 411 381 5 0 126 0\n").unwrap();
    }

    #[test]
    fn the_load_is_the_share_of_the_whole_processor() {
        let dir = tempfile::tempdir().unwrap();
        let mut processes = Processes::default();
        write(dir.path(), 7, "a) b", 4194304, 100, 50);
        let first = processes.read(dir.path(), Duration::from_secs(1), 4);
        assert_eq!((first.len(), first[0].load), (1, None));
        assert_eq!(first[0].name, "a) b");
        assert!(first[0].own);
        let page = rustix::param::page_size() as u64;
        assert_eq!(first[0].memory, Some(30 * page));

        // One of four cores was busy for a whole second.
        let second = rustix::param::clock_ticks_per_second();
        write(dir.path(), 7, "a) b", 4194304, 100 + second, 50);
        let next = processes.read(dir.path(), Duration::from_secs(2), 4);
        assert_eq!(next[0].load, Some(25.0));

        // One that has started since then, and one that was only not seen.
        write(dir.path(), 8, "new", 4194304, second, 2 * second);
        write(dir.path(), 9, "old", 4194304, second, second);
        let mut next = processes.read(dir.path(), Duration::from_secs(3), 4);
        next.sort_by_key(|process| process.id.pid);
        assert!(next[1].load.unwrap() >= 25.0);
        assert_eq!(next[2].load, None);
    }

    #[test]
    fn swap_disk_and_app_of_a_process() {
        let dir = tempfile::tempdir().unwrap();
        let mut processes = Processes::default();
        write(dir.path(), 7, "a", 0, 0, 1);
        write(dir.path(), 8, "b", 0, 0, 1);
        let file = |name: &str, text: &str| fs::write(dir.path().join("7").join(name), text);
        file("status", "Name:\ta\nVmSwap:\t     12 kB\n").unwrap();
        file("cgroup", "0::/app.slice/app-gnome-org.a-7.scope\n").unwrap();
        let io = "rchar: 9\nread_bytes: 4096\nwrite_bytes: 0\ncancelled_write_bytes: 0\n";
        file("io", io).unwrap();
        let first = processes.read(dir.path(), Duration::from_secs(1), 1);
        assert_eq!((first[0].swap, first[0].disk), (Some(12 << 10), None));
        assert_eq!(first[0].app.as_deref(), Some("org.a"));
        file("io", &io.replace("write_bytes: 0", "write_bytes: 8192")).unwrap();
        let second = processes.read(dir.path(), Duration::from_secs(3), 1);
        assert_eq!(second[0].disk, Some(4096.0));
        let other = (second[1].swap, second[1].disk, &second[1].app);
        assert_eq!(other, (None, None, &None), "not told, so not 0");
    }

    #[test]
    fn after_a_gap_the_speed_is_that_of_the_whole_time() {
        let dir = tempfile::tempdir().unwrap();
        let mut processes = Processes::default();
        write(dir.path(), 7, "a", 0, 0, 1);
        let io = dir.path().join("7/io");
        let mut read = |second, bytes: Option<u32>| {
            let _ = fs::remove_file(&io);
            if let Some(bytes) = bytes {
                let text = format!("read_bytes: {bytes}\nwrite_bytes: 0\n");
                fs::write(&io, text).unwrap();
            }
            processes.read(dir.path(), Duration::from_secs(second), 1)[0].disk
        };
        assert_eq!(read(1, Some(1000)), None);
        assert_eq!(read(2, None), None);
        assert_eq!(read(3, Some(3000)), Some(1000.0));
    }

    #[test]
    fn what_an_ended_child_has_written_is_not_told_again() {
        let dir = tempfile::tempdir().unwrap();
        let mut processes = Processes::default();
        let io = |pid: u32, bytes: u32| {
            let text = format!("read_bytes: 0\nwrite_bytes: {bytes}\n");
            fs::write(dir.path().join(format!("{pid}/io")), text).unwrap();
        };
        let start = |pid: u32, parent: u32, state: &str| {
            write(dir.path(), pid, "a", 0, 0, 1);
            let file = dir.path().join(format!("{pid}/stat"));
            let text = fs::read_to_string(&file).unwrap();
            let text = text.replace(") S 1 ", &format!(") {state} {parent} "));
            fs::write(file, text).unwrap();
        };
        for (pid, parent) in [(7, 1), (8, 7), (9, 8), (20, 1), (21, 20)] {
            start(pid, parent, "S");
            io(pid, 1000);
        }
        let mut read = |second| processes.read(dir.path(), Duration::from_secs(second), 1);
        read(1);
        // It has ended, but its parent does not know yet.
        start(9, 8, "Z");
        assert_eq!(read(2).len(), 4);
        fs::remove_dir_all(dir.path().join("21")).unwrap();
        // Does not get the numbers of its child.
        io(20, 1300);
        fs::remove_dir_all(dir.path().join("8")).unwrap();
        fs::remove_dir_all(dir.path().join("9")).unwrap();
        // 1000 of each child, and 50 of its own.
        io(7, 3050);
        let disks: Vec<_> = read(3)
            .iter()
            .map(|process| (process.id.pid, process.disk))
            .collect();
        assert!(disks.contains(&(7, Some(50.0))) && disks.contains(&(20, Some(300.0))));
    }

    #[test]
    fn the_app_is_also_found_a_moment_after_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let mut processes = Processes::default();
        write(dir.path(), 7, "a", 0, 0, 1);
        let mut app = |second| {
            let mut all = processes.read(dir.path(), Duration::from_secs(second), 1);
            all.remove(0).app
        };
        assert_eq!(app(1), None);
        let group = "0::/app.slice/app-gnome-org.a-7.scope\n";
        fs::write(dir.path().join("7/cgroup"), group).unwrap();
        assert_eq!(app(2).as_deref(), Some("org.a"));
    }

    #[test]
    fn a_number_that_is_used_again_is_another_process() {
        let dir = tempfile::tempdir().unwrap();
        let mut processes = Processes::default();
        write(dir.path(), 7, "old", 0, 100, 50);
        let old = processes.read(dir.path(), Duration::from_secs(1), 1);
        write(dir.path(), 7, "new", 0, 900, 60);
        let new = processes.read(dir.path(), Duration::from_secs(2), 1);
        assert_eq!(new[0].load, None);
        assert_ne!(old[0].id, new[0].id);
        assert_eq!(ProcessId::find(dir.path(), 7), Some(new[0].id));
        assert_eq!(ProcessId::find(dir.path(), 8), None);
    }

    #[test]
    fn an_id_survives_as_text() {
        let id = ProcessId {
            pid: 7,
            started: 99,
        };
        assert_eq!(ProcessId::from_text(&id.to_text()), Some(id));
        for wrong in ["", "7", "7:", "../7:1", "-7:1"] {
            assert_eq!(ProcessId::from_text(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn the_kernel_and_broken_folders_are_left_out() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), 2, "kthreadd", 0x0020_8040, 0, 1);
        fs::create_dir(dir.path().join("9")).unwrap();
        fs::create_dir(dir.path().join("sys")).unwrap();
        let processes = Processes::default().read(dir.path(), Duration::ZERO, 1);
        assert_eq!(processes, []);
    }

    #[test]
    fn all_parts_of_a_browser_have_its_name() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), 7, "Isolated Web Co", 0, 0, 1);
        symlink("/usr/lib/firefox/firefox", dir.path().join("7/exe")).unwrap();
        let processes = Processes::default().read(dir.path(), Duration::ZERO, 1);
        assert_eq!(processes[0].name, "firefox");
    }

    #[test]
    #[ignore = "only measures"]
    fn speed_on_this_computer() {
        let mut processes = Processes::default();
        let start = std::time::Instant::now();
        let mut count = 0;
        for second in 0..20 {
            count = processes
                .read(Path::new("/proc"), Duration::from_secs(second), 4)
                .len();
        }
        println!("{count} processes, {:?} per sample", start.elapsed() / 20);
    }

    #[test]
    fn a_runner_goes_by_its_script() {
        let name = |short, program, script: Option<&str>| {
            name(short, program, || script.map(str::to_owned))
        };
        let clear = |name: &str| (name.to_owned(), false);
        let python = Some("python3.12");
        assert_eq!(
            name("update-manager", python, None),
            clear("update-manager")
        );
        assert_eq!(name("python3", python, Some("a.py")), clear("a.py"));
        assert_eq!(name("python3", python, None), ("python3".into(), true));
        assert_eq!(name("bash", None, None), ("bash".into(), true));
        let firefox = Some("firefox (deleted)");
        assert_eq!(name("Web Content", firefox, Some("x")), clear("firefox"));
        assert_eq!(name("systemd", None, None), clear("systemd"));
    }

    #[test]
    fn the_script_is_read_from_the_command() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), 7, "python3", 0, 0, 1);
        fs::write(dir.path().join("7/cmdline"), "python3\0/opt/a.py\0secret\0").unwrap();
        let processes = Processes::default().read(dir.path(), Duration::ZERO, 1);
        assert_eq!(
            (processes[0].name.as_str(), processes[0].runner),
            ("a.py", false)
        );
    }
}
