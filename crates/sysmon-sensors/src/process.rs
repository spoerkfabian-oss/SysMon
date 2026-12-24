//! The running programs, from the numbered folders in `/proc`.

use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::Duration;

use crate::parse;
use crate::reader::{entries, file_name};

/// One run of a program. Linux uses the numbers again, so the start time belongs to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProcessId {
    /// The number that Linux gave it.
    pub pid: u32,
    /// Start in clock ticks since the start of the computer.
    started: u64,
}

impl ProcessId {
    /// The process that has this number now.
    pub fn current(pid: u32) -> Option<Self> {
        Self::find(Path::new("/proc"), pid)
    }

    /// The same start, but another number.
    #[doc(hidden)]
    pub fn with_pid(self, pid: u32) -> Self {
        Self { pid, ..self }
    }

    fn find(proc: &Path, pid: u32) -> Option<Self> {
        let started = stat(&proc.join(pid.to_string()))?.started;
        Some(Self { pid, started })
    }
}

/// A running process.
#[derive(Debug, Clone, PartialEq)]
pub struct Process {
    /// Which one it is.
    pub id: ProcessId,
    /// Name of the program, for example `firefox` for all processes of Firefox.
    pub name: String,
    /// Share of the whole processor in percent since the last sample.
    pub load: Option<f32>,
    /// Main memory in bytes that it does not share with others.
    pub memory: Option<u64>,
    /// Whether it belongs to the user who runs SysMon.
    pub own: bool,
    /// Whether the name is only that of a runner like `python3` or `bash`. Then another process with
    /// the same name can be something completely different.
    pub runner: bool,
}

/// Reads processes and remembers how much processor time each one had used.
#[derive(Default)]
pub(crate) struct Processes {
    before: Option<(Duration, HashMap<ProcessId, u64>)>,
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
        for folder in entries(proc) {
            let Ok(pid) = file_name(&folder).parse() else {
                continue;
            };
            // It can end at any moment.
            let Some(stat) = stat(&folder) else {
                continue;
            };
            if stat.kernel || stat.ended {
                continue;
            }
            let started = stat.started;
            let id = ProcessId { pid, started };
            let load = || {
                let before = self.before.as_ref()?.1.get(&id)?;
                let used = stat.ticks.checked_sub(*before)? as f64;
                Some((used / possible? * 100.0).min(100.0) as f32)
            };
            let load = load();
            times.insert(id, stat.ticks);
            let pages = fs::read_to_string(folder.join("statm")).ok();
            let program = fs::read_link(folder.join("exe")).ok();
            let program = program.map(|path| file_name(&path));
            let script = || {
                let command = fs::read(folder.join("cmdline")).ok()?;
                parse::script(&String::from_utf8_lossy(&command))
            };
            let (name, runner) = name(&stat.name, program.as_deref(), script);
            processes.push(Process {
                id,
                name,
                runner,
                load,
                memory: pages.and_then(|text| Some(parse::statm(&text)? * page)),
                own: fs::metadata(&folder).is_ok_and(|folder| folder.uid() == user),
            });
        }
        self.before = Some((now, times));
        processes
    }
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
