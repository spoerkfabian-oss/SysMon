//! Pauses programs, slows them down and chooses their cores.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::Path;
use std::process::{Command, Stdio};

use rustix::io::Errno;
use rustix::process::{Pid, Signal, getpriority_process, setpriority_process};
use rustix::thread::{CpuSet, sched_setaffinity};
use sysmon_sensors::{ProcessId, threads};

use crate::dump::{asking_user, can_ask, check_owner};
use crate::processes::send;
use crate::update::{PKEXEC, PROGRAM};

/// Lets others go first, but still gets everything that nobody else wants.
const LOWER: i32 = 10;

/// What can be changed about a running program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Control {
    Pause,
    Continue,
    LowerPriority,
    /// Linux may ask for the password here.
    UsualPriority,
    /// It may only use these logical cores.
    Cores(BTreeSet<u32>),
}

/// Starts SysMon only to set the usual priority. Processes follow.
pub(crate) const OPTION: &str = "--usual-priority";

/// Changes all of these processes. The error is for the user.
pub(crate) fn control(ids: &[ProcessId], control: &Control) -> Result<(), String> {
    let asking = can_ask().then(|| [PKEXEC, PROGRAM].map(Path::new));
    control_with(ids, control, asking)
}

/// `asking` are the programs that ask for the password and change the priority, if there are any.
fn control_with(
    ids: &[ProcessId],
    control: &Control,
    asking: Option<[&Path; 2]>,
) -> Result<(), String> {
    let result = match control {
        Control::Pause => signal(ids, Signal::STOP),
        Control::Continue => signal(ids, Signal::CONT),
        Control::LowerPriority => {
            // Parts that are lower already stay so. Only an administrator could raise them.
            set_priority(ids, LOWER, |now| now < LOWER)
        }
        Control::UsualPriority => {
            match set_priority(ids, 0, |now| now > 0) {
                // Only an administrator may take it back.
                Err(Errno::ACCESS | Errno::PERM) => {
                    return match asking {
                        Some(asking) => raise_priority(ids, asking),
                        None => Err("Only the installed package of SysMon can do this.".into()),
                    };
                }
                result => result,
            }
        }
        Control::Cores(cores) => {
            let mut set = CpuSet::new();
            for core in cores {
                let core = *core as usize;
                if core < CpuSet::MAX_CPU {
                    set.set(core);
                }
            }
            for_threads(ids, |thread| sched_setaffinity(Some(thread), &set))
        }
    };
    result.map_err(|error| match error {
        Errno::PERM | Errno::ACCESS => "Linux did not allow this.".into(),
        error => format!("This did not work ({error})."),
    })
}

fn signal(ids: &[ProcessId], signal: Signal) -> Result<(), Errno> {
    let mut result = Ok(());
    for id in ids {
        match send(*id, signal) {
            Ok(_) | Err(Errno::SRCH) => {}
            Err(error) => result = Err(error),
        }
    }
    result
}

/// Gives a new priority to all threads whose priority now is one of those that `wanted` names.
fn set_priority(ids: &[ProcessId], new: i32, wanted: impl Fn(i32) -> bool) -> Result<(), Errno> {
    for_threads(ids, |thread| match getpriority_process(Some(thread))? {
        now if wanted(now) => setpriority_process(Some(thread), new),
        _ => Ok(()),
    })
}

/// Linux keeps these values for each thread and not for the whole process.
fn for_threads(ids: &[ProcessId], change: impl Fn(Pid) -> Result<(), Errno>) -> Result<(), Errno> {
    let mut result = Ok(());
    // The second time finds threads that were started meanwhile by one that was not changed yet.
    for _ in 0..2 {
        for thread in ids.iter().flat_map(|id| threads(*id)) {
            let Some(thread) = i32::try_from(thread).ok().and_then(Pid::from_raw) else {
                continue;
            };
            match change(thread) {
                Ok(()) | Err(Errno::SRCH) => {}
                Err(error) => result = Err(error),
            }
        }
    }
    result
}

/// The other side: sets the usual priority with the rights of an administrator. Whoever has ended
/// while the password was entered is left out, also if another process has its number now.
pub(crate) fn usual_priority(ids: &[OsString]) -> anyhow::Result<()> {
    let user = asking_user()?;
    let ids = ids
        .iter()
        .filter_map(|id| ProcessId::from_text(id.to_str()?));
    Ok(usual_priority_of(ids, user)?)
}

fn usual_priority_of(ids: impl Iterator<Item = ProcessId>, user: u32) -> Result<(), Errno> {
    let own: Vec<_> = ids.filter(|id| check_owner(*id, user).is_ok()).collect();
    set_priority(&own, 0, |now| now > 0)
}

/// Asks for the password and lets another SysMon do it.
fn raise_priority(ids: &[ProcessId], [pkexec, program]: [&Path; 2]) -> Result<(), String> {
    let status = Command::new(pkexec)
        .arg(program)
        .arg(OPTION)
        .args(ids.iter().map(|id| id.to_text()))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    match status.map(|status| status.code()) {
        Ok(Some(127)) => Err("Nothing was changed: Linux did not allow it.".into()),
        Ok(Some(126)) => Err("Nothing was changed: the password was not entered.".into()),
        // It may have failed for a program that has ended meanwhile, which does no harm.
        Ok(Some(_)) => {
            let low = |thread: u32| {
                let thread = i32::try_from(thread).ok().and_then(Pid::from_raw);
                thread.is_some_and(|thread| getpriority_process(Some(thread)).is_ok_and(|n| n > 0))
            };
            match ids.iter().flat_map(|id| threads(*id)).any(low) {
                true => Err("The priority could not be changed.".into()),
                false => Ok(()),
            }
        }
        Ok(None) => Err("Nothing was changed.".into()),
        Err(error) => Err(format!("Linux could not ask for the password ({error}).")),
    }
}

/// The cores for the saver mode: a quarter of all. The last ones, because processors with cores of
/// different speed have the slow ones there.
pub(crate) fn saver_cores(all: &BTreeSet<u32>) -> BTreeSet<u32> {
    let count = (all.len() / 4).max(1);
    all.iter().rev().take(count).copied().collect()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::process::Child;

    use sysmon_sensors::{Details, parse};

    use super::*;
    use crate::processes::end;

    struct Sleeper(Child);

    impl Sleeper {
        fn new() -> (Self, ProcessId) {
            let child = Command::new("sleep").arg("60").spawn().unwrap();
            let id = ProcessId::current(child.id()).unwrap();
            (Self(child), id)
        }
    }

    impl Drop for Sleeper {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn stat(id: ProcessId) -> parse::ProcessStat {
        let text = fs::read_to_string(format!("/proc/{}/stat", id.pid)).unwrap();
        parse::process_stat(&text).unwrap()
    }

    /// The state changes a moment after the signal.
    fn becomes(id: ProcessId, paused: bool) -> bool {
        (0..1_000_000).any(|_| {
            std::thread::yield_now();
            stat(id).paused == paused
        })
    }

    #[test]
    fn a_program_can_be_paused_continued_and_ended_while_paused() {
        let (_child, id) = Sleeper::new();
        control(&[id], &Control::Pause).unwrap();
        assert!(becomes(id, true));
        control(&[id], &Control::Continue).unwrap();
        assert!(becomes(id, false));
        control(&[id], &Control::Pause).unwrap();
        assert!(becomes(id, true));
        let ended = end(&[id], false);
        assert!(ended.remaining.is_empty(), "a paused one must hear it too");
    }

    #[test]
    fn cores_and_priority_of_a_program() {
        let (_child, id) = Sleeper::new();
        let all = Details::read(&[id]).cores;
        let one = BTreeSet::from([all[0]]);
        control(&[id], &Control::Cores(one)).unwrap();
        assert_eq!(Details::read(&[id]).cores, all[..1]);
        control(&[id], &Control::Cores(all.iter().copied().collect())).unwrap();
        assert_eq!(Details::read(&[id]).cores, all);
        assert!(control(&[id], &Control::Cores(BTreeSet::new())).is_err());
        control(&[id], &Control::LowerPriority).unwrap();
        assert_eq!(stat(id).nice, LOWER);
    }

    #[test]
    fn the_password_is_asked_for_exactly_these_processes() {
        let dir = tempfile::tempdir().unwrap();
        let (_child, id) = Sleeper::new();
        for (code, good) in [(0, true), (1, true), (126, false), (127, false)] {
            let pkexec = dir.path().join(format!("pkexec{code}"));
            let asked = dir.path().join("asked");
            let script = format!("echo \"$@\" > '{}'\nexit {code}", asked.display());
            crate::fake::script(&pkexec, &script);
            let result = raise_priority(&[id], [&pkexec, Path::new("/x/sysmon")]);
            assert_eq!(result.is_ok(), good, "{result:?}");
            let asked = fs::read_to_string(asked).unwrap();
            assert_eq!(asked, format!("/x/sysmon {OPTION} {}\n", id.to_text()));
        }
        control(&[id], &Control::LowerPriority).unwrap();
        let nothing = [Path::new("/bin/true"), Path::new("/x/sysmon")];
        assert!(raise_priority(&[id], nothing).is_err(), "it is still low");
    }

    #[test]
    fn only_the_same_process_of_the_same_user_gets_its_priority_back() {
        let (_child, id) = Sleeper::new();
        let user = rustix::process::getuid().as_raw();
        // Another process that has the number now.
        let (_other, newer) = Sleeper::new();
        let old = ProcessId::from_text(&format!("{}:1", newer.pid)).unwrap();
        for id in [id, newer] {
            control(&[id], &Control::LowerPriority).unwrap();
        }
        // The tests may run without the rights for this, so only who is left out is certain.
        let _ = usual_priority_of([old].into_iter(), user);
        let _ = usual_priority_of([id].into_iter(), user + 1);
        assert_eq!((stat(id).nice, stat(newer).nice), (LOWER, LOWER));
        let allowed = usual_priority_of([id].into_iter(), user).is_ok();
        assert_eq!(stat(id).nice, if allowed { 0 } else { LOWER });
    }

    #[test]
    fn a_lower_priority_never_raises_one() {
        let (_child, id) = Sleeper::new();
        let thread = i32::try_from(id.pid).ok().and_then(Pid::from_raw);
        setpriority_process(thread, 15).unwrap();
        control(&[id], &Control::LowerPriority).unwrap();
        assert_eq!(stat(id).nice, 15);
    }

    #[test]
    fn a_quarter_of_the_cores_saves_power() {
        assert_eq!(saver_cores(&(0..16).collect()), (12..16).collect());
        assert_eq!(saver_cores(&(0..2).collect()), BTreeSet::from([1]));
    }
}
