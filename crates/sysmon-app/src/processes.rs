//! Sorts processes by programs, and ends them. The only place that ends programs.

use std::os::fd::OwnedFd;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, poll};
use rustix::io::Errno;
use rustix::process::{Pid, PidfdFlags, Signal, pidfd_open, pidfd_send_signal};
use sysmon_sensors::{Process, ProcessId};

/// How long programs may take to tidy up.
const PATIENCE: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Sorting {
    Name,
    #[default]
    Load,
    Memory,
}

/// All processes of a program that belong to the same kind of user.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct ProgramKey {
    pub(crate) name: String,
    pub(crate) own: bool,
    /// Set if the name does not tell which program it is. Then every process is its own line.
    pub(crate) only: Option<ProcessId>,
}

impl ProgramKey {
    fn of(process: &Process) -> Self {
        Self {
            name: process.name.clone(),
            own: process.own,
            only: process.runner.then_some(process.id),
        }
    }
}

/// A line in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Choice {
    Program(ProgramKey),
    One(ProcessId),
}

impl Choice {
    /// The processes that are meant.
    pub(crate) fn of<'a>(&self, processes: &'a [Process]) -> Vec<&'a Process> {
        let meant = |process: &&Process| match self {
            Self::Program(key) => ProgramKey::of(process) == *key,
            Self::One(id) => process.id == *id,
        };
        processes.iter().filter(meant).collect()
    }
}

#[derive(Debug)]
pub(crate) struct Program<'a> {
    pub(crate) key: ProgramKey,
    pub(crate) load: Option<f32>,
    pub(crate) memory: Option<u64>,
    pub(crate) processes: Vec<&'a Process>,
}

/// The programs whose names contain `search`, the first in this sorting first.
pub(crate) fn programs<'a>(
    processes: &'a [Process],
    search: &str,
    sorting: Sorting,
) -> Vec<Program<'a>> {
    let search = search.trim().to_lowercase();
    let mut sorted: Vec<_> = processes
        .iter()
        .filter(|process| process.name.to_lowercase().contains(&search))
        .collect();
    sorted.sort_by(|a, b| (&a.name, a.own, a.id).cmp(&(&b.name, b.own, b.id)));
    let same =
        |a: &&Process, b: &&Process| a.name == b.name && a.own == b.own && !a.runner && !b.runner;
    let mut programs: Vec<_> = sorted
        .chunk_by(same)
        .map(|group| {
            let mut processes = group.to_vec();
            processes.sort_by(|a, b| order(sorting, (a.load, a.memory), (b.load, b.memory)));
            Program {
                key: ProgramKey::of(group[0]),
                load: group.iter().filter_map(|p| p.load).reduce(|a, b| a + b),
                memory: group.iter().filter_map(|p| p.memory).reduce(|a, b| a + b),
                processes,
            }
        })
        .collect();
    // Equal ones stay sorted by name.
    match sorting {
        Sorting::Name => programs.sort_by_cached_key(|program| program.key.name.to_lowercase()),
        _ => programs.sort_by(|a, b| order(sorting, (a.load, a.memory), (b.load, b.memory))),
    }
    programs
}

type Use = (Option<f32>, Option<u64>);

fn order(sorting: Sorting, a: Use, b: Use) -> std::cmp::Ordering {
    // Steps as fine as on the screen, so that lines with the same number do not jump around.
    let load = |value: Use| value.0.map(|load| (load * 10.0).round() as u32);
    match sorting {
        Sorting::Name => std::cmp::Ordering::Equal,
        Sorting::Load => (load(b), b.1).cmp(&(load(a), a.1)),
        Sorting::Memory => b.1.cmp(&a.1),
    }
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
            Ok(Some(process)) => waiting.push((id, process)),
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
fn send(id: ProcessId, signal: Signal) -> Result<Option<OwnedFd>, Errno> {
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
            name: name.into(),
            load,
            memory: Some(memory),
            own,
            runner: false,
            swap: None,
            disk: None,
            gpu: None,
            gpu_memory: None,
            app: None,
        }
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
            let programs = programs(&all, search, sorting);
            let line = |p: &Program| (p.key.name.clone(), p.processes.len(), p.load, p.memory);
            programs.iter().map(line).collect::<Vec<_>>()
        };
        let web = ("web".to_owned(), 2, Some(11.0), Some(300));
        let editor = ("Editor".to_owned(), 1, Some(9.0), Some(50));
        let system = ("web".to_owned(), 1, None, Some(1));
        let by_load = [web.clone(), editor.clone(), system.clone()];
        assert_eq!(lines("", Sorting::Load), by_load);
        assert_eq!(lines("", Sorting::Memory), by_load);
        assert_eq!(lines("", Sorting::Name), [editor.clone(), system, web]);
        assert_eq!(lines(" EDIT", Sorting::Load), [editor]);
    }

    #[test]
    fn unknown_scripts_are_not_put_together() {
        let mut all = [1, 2].map(|pid| process("python3", pid, None, 1, true));
        all.iter_mut().for_each(|process| process.runner = true);
        let programs = programs(&all, "", Sorting::Load);
        assert_eq!(programs.len(), 2);
        let choice = Choice::Program(programs[1].key.clone());
        assert_eq!(choice.of(&all), [programs[1].processes[0]]);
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
