//! Sorts processes by programs, and ends them. The only place that ends programs.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::ops::Add;
use std::os::fd::OwnedFd;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, poll};
use rustix::io::Errno;
use rustix::process::{Pid, PidfdFlags, Signal, pidfd_open, pidfd_send_signal};
use sysmon_sensors::{GpuShare, Process, ProcessId};

use crate::apps::Apps;

/// How long programs may take to tidy up.
const PATIENCE: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Sorting {
    Name,
    #[default]
    Load,
    Memory,
    Swap,
    Disk,
    Gpu,
    GpuMemory,
}

/// What some processes use together. Missing values stay missing.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Uses {
    pub(crate) load: Option<f32>,
    pub(crate) memory: Option<u64>,
    pub(crate) swap: Option<u64>,
    /// Bytes per second.
    pub(crate) disk: Option<f64>,
    pub(crate) gpu: Option<f32>,
    pub(crate) gpu_memory: Option<u64>,
}

impl Uses {
    pub(crate) fn of<'a>(processes: impl IntoIterator<Item = &'a Process>) -> Self {
        let mut all = Self::default();
        // The units of a card work side by side, so the busiest one counts, not all together.
        let mut units: Vec<GpuShare> = Vec::new();
        for process in processes {
            add(&mut all.load, process.load);
            add(&mut all.memory, process.memory);
            add(&mut all.swap, process.swap);
            add(&mut all.disk, process.disk);
            for share in &process.gpu {
                let same =
                    |unit: &&mut GpuShare| unit.card == share.card && unit.unit == share.unit;
                match units.iter_mut().find(same) {
                    Some(unit) => unit.load += share.load,
                    None => units.push(share.clone()),
                }
            }
            add(&mut all.gpu_memory, process.gpu_memory);
        }
        let loads = units.iter().map(|unit| unit.load.min(100.0));
        all.gpu = loads.reduce(f32::max);
        all
    }

    /// The value that this sorting looks at.
    pub(crate) fn amount(&self, sorting: Sorting) -> Option<f64> {
        let bytes = |value: Option<u64>| value.map(|bytes| bytes as f64);
        match sorting {
            Sorting::Name => None,
            Sorting::Load => self.load.map(f64::from),
            Sorting::Memory => bytes(self.memory),
            Sorting::Swap => bytes(self.swap),
            Sorting::Disk => self.disk,
            Sorting::Gpu => self.gpu.map(f64::from),
            Sorting::GpuMemory => bytes(self.gpu_memory),
        }
    }
}

fn add<T: Copy + Add<Output = T>>(sum: &mut Option<T>, value: Option<T>) {
    *sum = match (*sum, value) {
        (Some(sum), Some(value)) => Some(sum + value),
        (sum, value) => sum.or(value),
    };
}

/// All processes that are one line in the list.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum ProgramKey {
    /// An app in the menu of the desktop, with everything that was started from it.
    App(String),
    /// All with this name that belong to the same kind of user.
    Program { name: String, own: bool },
    /// The name does not tell which program it is, so every process is its own line.
    Single(ProcessId),
}

impl ProgramKey {
    fn of(process: &Process, apps: &Apps) -> Self {
        if let Some(app) = apps.of(process) {
            Self::App(app.to_owned())
        } else if process.runner {
            Self::Single(process.id)
        } else {
            Self::Program {
                name: process.name.clone(),
                own: process.own,
            }
        }
    }
}

/// A line in the list.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Choice {
    Program(ProgramKey),
    One(ProcessId),
}

impl Choice {
    /// The processes that are meant.
    pub(crate) fn of<'a>(&self, processes: &'a [Process], apps: &Apps) -> Vec<&'a Process> {
        let meant = |process: &&Process| match self {
            Self::Program(key) => ProgramKey::of(process, apps) == *key,
            Self::One(id) => process.id == *id,
        };
        processes.iter().filter(meant).collect()
    }
}

#[derive(Debug)]
pub(crate) struct Program<'a> {
    pub(crate) key: ProgramKey,
    /// The name of the app, or else of the program.
    pub(crate) name: &'a str,
    pub(crate) uses: Uses,
    pub(crate) processes: Vec<&'a Process>,
}

impl Program<'_> {
    pub(crate) fn own(&self) -> bool {
        self.processes.iter().any(|process| process.own)
    }

    pub(crate) fn is_app(&self) -> bool {
        matches!(self.key, ProgramKey::App(_))
    }
}

/// The programs whose names contain `search`, or that have a process with such a name. The apps
/// come first, and in both parts the first in this sorting.
pub(crate) fn programs<'a>(
    processes: &'a [Process],
    apps: &'a Apps,
    search: &str,
    sorting: Sorting,
) -> Vec<Program<'a>> {
    let mut groups: HashMap<ProgramKey, Vec<&Process>> = HashMap::new();
    for process in processes {
        let key = ProgramKey::of(process, apps);
        groups.entry(key).or_default().push(process);
    }
    let search = search.trim().to_lowercase();
    let fits = |name: &str| name.to_lowercase().contains(&search);
    let mut programs = Vec::new();
    for (key, mut processes) in groups {
        let app = match &key {
            ProgramKey::App(id) => apps.get(id),
            _ => None,
        };
        let Some(first) = processes.first() else {
            continue;
        };
        let name = app.map_or(first.name.as_str(), |app| app.name.as_str());
        // A line always shows everything that ending it would end.
        if !fits(name) && !processes.iter().any(|process| fits(&process.name)) {
            continue;
        }
        processes.sort_by_cached_key(|process| (process.name.to_lowercase(), process.id));
        processes.sort_by(|a, b| order(sorting, &Uses::of([*a]), &Uses::of([*b])));
        programs.push(Program {
            uses: Uses::of(processes.iter().copied()),
            key,
            name,
            processes,
        });
    }
    // Equal ones stay sorted by name, and never change places without a reason.
    programs.sort_by_cached_key(|program| {
        let first = program.processes.iter().map(|process| process.id).min();
        (!program.is_app(), program.name.to_lowercase(), first)
    });
    programs.sort_by(|a, b| {
        let app = b.is_app().cmp(&a.is_app());
        app.then_with(|| order(sorting, &a.uses, &b.uses))
    });
    programs
}

/// A process in the tree of who started whom.
#[derive(Debug)]
pub(crate) struct Branch<'a> {
    pub(crate) process: &'a Process,
    pub(crate) depth: u16,
    /// How many were started from it, also by those in between.
    pub(crate) below: usize,
    /// Whether those are left out.
    pub(crate) closed: bool,
    /// Of the process, or if it is closed, together with all below it.
    pub(crate) uses: Uses,
}

/// All processes, each followed by those that it started. A search keeps those with such a name and
/// everything above them.
pub(crate) fn tree<'a>(
    processes: &'a [Process],
    closed: &HashSet<ProcessId>,
    search: &str,
    sorting: Sorting,
) -> Vec<Branch<'a>> {
    let search = search.trim().to_lowercase();
    let known: HashMap<u32, &Process> = processes.iter().map(|p| (p.id.pid, p)).collect();
    let parent = |process: &Process| {
        let parent = known.get(&process.parent)?;
        // The number may have been used again by something younger.
        (parent.id != process.id).then_some(parent.id.pid)
    };
    let mut shown = HashSet::new();
    for process in processes {
        if process.name.to_lowercase().contains(&search) {
            let mut next = Some(process.id.pid);
            while let Some(pid) = next.filter(|pid| shown.insert(*pid)) {
                next = known.get(&pid).and_then(|process| parent(process));
            }
        }
    }
    let mut children: HashMap<Option<u32>, Vec<&Process>> = HashMap::new();
    for process in processes.iter().filter(|p| shown.contains(&p.id.pid)) {
        children.entry(parent(process)).or_default().push(process);
    }
    for processes in children.values_mut() {
        processes.sort_by_cached_key(|process| (process.name.to_lowercase(), process.id));
        processes.sort_by(|a, b| order(sorting, &Uses::of([*a]), &Uses::of([*b])));
        processes.reverse();
    }
    let below = |process: &Process| {
        let mut found: Vec<&Process> = Vec::new();
        let mut next = vec![process.id.pid];
        while let Some(pid) = next.pop() {
            let children = children.get(&Some(pid)).into_iter().flatten();
            for child in children {
                found.push(child);
                next.push(child.id.pid);
            }
        }
        found
    };
    let mut branches = Vec::new();
    // Not by functions that call themselves, because a tree can be very deep.
    let mut next: Vec<(&Process, u16)> = Vec::new();
    next.extend(children.get(&None).into_iter().flatten().map(|p| (*p, 0)));
    while let Some((process, depth)) = next.pop() {
        let closed = closed.contains(&process.id);
        let below = below(process);
        branches.push(Branch {
            process,
            depth,
            below: below.len(),
            closed,
            uses: match closed {
                true => Uses::of(below.iter().copied().chain([process])),
                false => Uses::of([process]),
            },
        });
        if !closed {
            let children = children.get(&Some(process.id.pid)).into_iter().flatten();
            next.extend(children.map(|child| (*child, depth.saturating_add(1))));
        }
    }
    branches
}

/// The programs that use the most of something, the biggest first. Without those that use nothing.
pub(crate) fn biggest<'a>(
    processes: &'a [Process],
    apps: &'a Apps,
    sorting: Sorting,
    count: usize,
) -> Vec<Program<'a>> {
    let mut programs = programs(processes, apps, "", sorting);
    programs.retain(|program| {
        program
            .uses
            .amount(sorting)
            .is_some_and(|amount| amount > 0.0)
    });
    programs.sort_by(|a, b| order(sorting, &a.uses, &b.uses));
    programs.truncate(count);
    programs
}

/// The biggest first. Missing values come last.
fn order(sorting: Sorting, a: &Uses, b: &Uses) -> Ordering {
    // Steps as fine as on the screen, so that lines with the same number do not jump around.
    let percent = |value: Option<f32>| value.map(|value| (value * 10.0).round() as u64);
    let key = |uses: &Uses| match sorting {
        Sorting::Name => (None, None),
        Sorting::Load => (percent(uses.load), uses.memory),
        Sorting::Memory => (uses.memory, None),
        Sorting::Swap => (uses.swap, uses.memory),
        Sorting::Disk => (uses.disk.map(|speed| speed as u64 / 1024), uses.memory),
        Sorting::Gpu => (percent(uses.gpu), uses.memory),
        Sorting::GpuMemory => (uses.gpu_memory, uses.memory),
    };
    key(b).cmp(&key(a))
}

/// Why these processes cannot be ended here, if so.
pub(crate) fn protection(processes: &[&Process]) -> Option<&'static str> {
    if processes.iter().any(|process| !process.own) {
        Some("It belongs to the system or to another user.")
    } else if processes.iter().any(|p| carries_session(&p.name)) {
        Some("Your desktop needs it. Ending it would close all your programs.")
    } else if processes.iter().any(|p| p.id.pid == std::process::id()) {
        Some("This is SysMon itself. Just close the window.")
    } else {
        None
    }
}

/// Whether the whole session ends without this program, and with it unsaved work everywhere.
fn carries_session(name: &str) -> bool {
    const NAMES: [&str; 23] = [
        "systemd",
        "(sd-pam)",
        "Xorg",
        "Xwayland",
        "dbus-daemon",
        "dbus-broker",
        "dbus-broker-launch",
        "gnome-shell",
        "kwin_wayland",
        "kwin_wayland_wrapper",
        "kwin_x11",
        "ksmserver",
        "plasma_session",
        "startplasma-x11",
        "startplasma-wayland",
        "xfce4-session",
        "xfwm4",
        "cinnamon",
        "mate-session",
        "lxqt-session",
        "lxsession",
        "sway",
        "Hyprland",
    ];
    const STARTS: [&str; 3] = ["gnome-session", "gdm-", "cinnamon-sessio"];
    // Linux cuts names after 15 letters if the program file cannot be read.
    let same = |known: &&str| *known == name || (name.len() == 15 && known.starts_with(name));
    NAMES.iter().any(same) || STARTS.iter().any(|start| name.starts_with(start))
}

/// How an attempt to end programs went.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Ended {
    /// Still there after some time.
    pub(crate) remaining: Vec<ProcessId>,
    /// Whether Linux did not allow it for some.
    pub(crate) refused: bool,
}

/// Asks the processes to end, or ends them without asking (`force`). Takes some seconds if they
/// do not react.
pub(crate) fn end(processes: &[ProcessId], force: bool) -> Ended {
    end_within(processes, force, PATIENCE)
}

fn end_within(processes: &[ProcessId], force: bool, patience: Duration) -> Ended {
    let signal = if force { Signal::KILL } else { Signal::TERM };
    let mut ended = Ended::default();
    let mut waiting = Vec::new();
    for &id in processes {
        match send(id, signal) {
            Ok(Some(process)) => {
                // A paused one hears nothing before it goes on. It may be gone already.
                let _ = pidfd_send_signal(&process, Signal::CONT);
                waiting.push((id, process));
            }
            // Already gone.
            Ok(None) | Err(Errno::SRCH) => {}
            Err(_) => ended.refused = true,
        }
    }
    let end = Instant::now() + patience;
    for (id, process) in waiting {
        if !gone(&process, end) {
            ended.remaining.push(id);
        }
    }
    ended
}

/// Sends the signal to exactly this process, even if its number is used again meanwhile.
pub(crate) fn send(id: ProcessId, signal: Signal) -> Result<Option<OwnedFd>, Errno> {
    let Some(pid) = i32::try_from(id.pid).ok().and_then(Pid::from_raw) else {
        return Ok(None);
    };
    let process = pidfd_open(pid, PidfdFlags::empty())?;
    // From here on `process` always means the same one, so this check stays true.
    if ProcessId::current(id.pid) != Some(id) {
        return Ok(None);
    }
    pidfd_send_signal(&process, signal)?;
    Ok(Some(process))
}

/// Waits for the end of the process, but not longer than until `end`.
fn gone(process: &OwnedFd, end: Instant) -> bool {
    loop {
        let left = end.saturating_duration_since(Instant::now());
        let mut events = [PollFd::new(process, PollFlags::IN)];
        match poll(&mut events, left.try_into().ok().as_ref()) {
            Err(Errno::INTR) => {}
            result => return result.is_ok_and(|count| count > 0),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};

    use super::*;

    /// Runs a script that says when it is ready.
    fn run(script: &str) -> (Child, ProcessId) {
        let mut shell = Command::new("sh");
        shell.args(["-c", script]).stdin(Stdio::piped());
        let mut child = shell.stdout(Stdio::piped()).spawn().unwrap();
        let mut line = String::new();
        let output = child.stdout.take().unwrap();
        BufReader::new(output).read_line(&mut line).unwrap();
        let id = ProcessId::current(child.id()).unwrap();
        (child, id)
    }

    #[test]
    fn a_program_ends_when_asked() {
        let (mut child, id) = run("echo ready; read x");
        assert_eq!(end(&[id], false), Ended::default());
        assert!(!child.wait().unwrap().success());
        assert_eq!(end(&[id], false), Ended::default(), "already gone");
    }

    #[test]
    fn a_program_that_does_not_react_ends_only_with_force() {
        let (mut child, id) = run("trap '' TERM; echo ready; read x");
        let ended = end_within(&[id], false, Duration::from_millis(50));
        assert_eq!(ended.remaining, [id]);
        assert!(child.try_wait().unwrap().is_none());
        assert_eq!(end(&[id], true), Ended::default());
        child.wait().unwrap();
    }

    #[test]
    fn another_process_with_the_same_number_is_left_alone() {
        let (mut child, id) = run("echo ready; read x");
        // The first process of the system started long before.
        let earlier = ProcessId::current(1).unwrap();
        let other = earlier.with_pid(id.pid);
        assert_ne!(other, id);
        assert_eq!(end(&[other], true), Ended::default());
        assert!(child.try_wait().unwrap().is_none());
        child.kill().unwrap();
        child.wait().unwrap();
    }

    fn process(name: &str, pid: u32, load: Option<f32>, memory: u64, own: bool) -> Process {
        let id = ProcessId::current(std::process::id()).unwrap();
        Process {
            id: id.with_pid(pid),
            parent: 1,
            paused: false,
            nice: 0,
            name: name.into(),
            load,
            memory: Some(memory),
            own,
            runner: false,
            swap: None,
            disk: None,
            gpu: Vec::new(),
            gpu_memory: None,
            app: None,
        }
    }

    #[test]
    fn the_tree_shows_who_started_whom() {
        let child = |name: &str, pid, parent, load| Process {
            parent,
            ..process(name, pid, Some(load), 1, true)
        };
        let all = [
            child("tab", 12, 11, 3.0),
            child("desktop", 10, 1, 1.0),
            child("web", 11, 10, 2.0),
            child("game", 13, 10, 9.0),
            child("alone", 14, 77, 0.0),
        ];
        let show = |closed: &[u32], search: &str| -> Vec<_> {
            let closed = all.iter().filter(|p| closed.contains(&p.id.pid));
            let closed = closed.map(|p| p.id).collect();
            let tree = tree(&all, &closed, search, Sorting::Load);
            let line = |b: &Branch| (b.process.name.clone(), b.depth, b.below, b.uses.load);
            tree.iter().map(line).collect()
        };
        let line = |name: &str, depth, below, load| (name.to_owned(), depth, below, Some(load));
        let whole = [
            line("desktop", 0, 3, 1.0),
            line("game", 1, 0, 9.0),
            line("web", 1, 1, 2.0),
            line("tab", 2, 0, 3.0),
            line("alone", 0, 0, 0.0),
        ];
        assert_eq!(show(&[], ""), whole);
        let closed = [
            line("desktop", 0, 3, 1.0),
            line("game", 1, 0, 9.0),
            line("web", 1, 1, 5.0),
            line("alone", 0, 0, 0.0),
        ];
        assert_eq!(show(&[11], ""), closed);
        let found = [line("desktop", 0, 1, 1.0), line("game", 1, 0, 9.0)];
        assert_eq!(show(&[], "GAM"), found);
    }

    #[test]
    fn processes_of_a_program_are_added_up() {
        let all = [
            process("web", 1, Some(5.0), 100, true),
            process("Editor", 2, Some(9.0), 50, true),
            process("web", 3, Some(6.0), 200, true),
            process("web", 4, None, 1, false),
        ];
        let lines = |search, sorting| {
            let apps = Apps::default();
            let programs = programs(&all, &apps, search, sorting);
            let line = |p: &Program| {
                let name = p.name.to_owned();
                (name, p.processes.len(), p.uses.load, p.uses.memory)
            };
            programs.iter().map(line).collect::<Vec<_>>()
        };
        let web = ("web".to_owned(), 2, Some(11.0), Some(300));
        let editor = ("Editor".to_owned(), 1, Some(9.0), Some(50));
        let system = ("web".to_owned(), 1, None, Some(1));
        let by_load = [web.clone(), editor.clone(), system.clone()];
        assert_eq!(lines("", Sorting::Load), by_load);
        assert_eq!(lines("", Sorting::Memory), by_load);
        assert_eq!(lines("", Sorting::Name), [editor.clone(), web, system]);
        assert_eq!(lines(" EDIT", Sorting::Load), [editor]);
    }

    #[test]
    fn units_of_a_graphics_card_are_not_added_up() {
        let share = |unit: &str, load| GpuShare {
            card: Default::default(),
            unit: unit.into(),
            load,
        };
        let mut all = [1, 2].map(|pid| process("web", pid, None, 0, true));
        assert_eq!(Uses::of(&all).gpu, None);
        all[0].gpu = vec![share("render", 60.0)];
        all[1].gpu = vec![share("video", 70.0), share("render", 20.0)];
        assert_eq!(Uses::of(&all).gpu, Some(80.0));
    }

    #[test]
    fn an_app_contains_everything_that_was_started_from_it() {
        let apps = Apps::with("org.Web", "web", "Web Browser");
        let mut all = [
            process("helper", 1, Some(1.0), 10, true),
            process("web", 2, None, 20, true),
            process("web", 3, None, 40, false),
            process("busy", 4, Some(90.0), 80, true),
        ];
        // Told by the desktop. The other one is known by its name.
        all[0].app = Some("org.Web".into());
        all[0].disk = Some(5.0);
        all[3].app = Some("not.in.the.menu".into());
        let list = programs(&all, &apps, "", Sorting::Load);
        let names: Vec<_> = list.iter().map(|program| program.name).collect();
        assert_eq!(names, ["Web Browser", "busy", "web"]);
        let uses = Uses {
            load: Some(1.0),
            memory: Some(30),
            disk: Some(5.0),
            ..Uses::default()
        };
        assert_eq!(list[0].uses, uses);
        assert_eq!(
            Choice::Program(list[0].key.clone()).of(&all, &apps).len(),
            2
        );
        // Also found by a part of it, but then with everything.
        let found = programs(&all, &apps, "HELP", Sorting::Load);
        assert_eq!((found.len(), found[0].processes.len()), (1, 2));
    }

    #[test]
    fn unknown_scripts_are_not_put_together() {
        let mut all = [1, 2].map(|pid| process("python3", pid, None, 1, true));
        all.iter_mut().for_each(|process| process.runner = true);
        let apps = Apps::default();
        let programs = programs(&all, &apps, "", Sorting::Load);
        assert_eq!(programs.len(), 2);
        let choice = Choice::Program(programs[1].key.clone());
        assert_eq!(choice.of(&all, &apps), [programs[1].processes[0]]);
    }

    #[test]
    fn the_desktop_the_system_and_sysmon_are_protected() {
        let reason = |process: &Process| protection(&[process]);
        assert!(reason(&process("web", 1, None, 0, true)).is_none());
        assert!(reason(&process("web", 1, None, 0, false)).is_some());
        assert!(reason(&process("gnome-shell", 1, None, 0, true)).is_some());
        for name in ["xfce4-session", "kwin_wayland_wr", "gnome-session-b"] {
            assert!(reason(&process(name, 1, None, 0, true)).is_some(), "{name}");
        }
        let own = std::process::id();
        assert!(reason(&process("sysmon", own, None, 0, true)).is_some());
    }
}
