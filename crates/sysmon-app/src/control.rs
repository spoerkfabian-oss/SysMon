//! Pauses programs, slows them down and chooses their cores.

use std::collections::BTreeSet;
use std::path::Path;
use std::process::{Command, Stdio};

use rustix::io::Errno;
use rustix::process::{Pid, Signal, getpriority_process, setpriority_process};
use rustix::thread::{CpuSet, sched_setaffinity};
use sysmon_sensors::{ProcessId, threads};

use crate::processes::send;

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

/// The programs that ask for the password and change the priority.
const RAISE: [&str; 2] = ["/usr/bin/pkexec", "/usr/bin/renice"];

/// Changes all of these processes. The error is for the user.
pub(crate) fn control(ids: &[ProcessId], control: &Control) -> Result<(), String> {
    control_with(ids, control, RAISE.map(Path::new))
}

fn control_with(ids: &[ProcessId], control: &Control, raise: [&Path; 2]) -> Result<(), String> {
    let result = match control {
        Control::Pause => signal(ids, Signal::STOP),
        Control::Continue => signal(ids, Signal::CONT),
        Control::LowerPriority => {
            for_threads(ids, |thread| setpriority_process(Some(thread), LOWER))
        }
        Control::UsualPriority => {
            match for_threads(ids, |thread| setpriority_process(Some(thread), 0)) {
                // Only an administrator may take it back.
                Err(Errno::ACCESS | Errno::PERM) => return raise_priority(ids, raise),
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

fn raise_priority(ids: &[ProcessId], [pkexec, renice]: [&Path; 2]) -> Result<(), String> {
    let threads: Vec<_> = ids.iter().flat_map(|id| threads(*id)).collect();
    let status = Command::new(pkexec)
        .arg(renice)
        .args(["-n", "0", "-p"])
        .args(threads.iter().map(u32::to_string))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    match status.map(|status| status.code()) {
        Ok(Some(127)) => Err("Nothing was changed: Linux did not allow it.".into()),
        Ok(Some(126)) => Err("Nothing was changed: the password was not entered.".into()),
        // `renice` also fails if one of many threads has ended meanwhile, which does no harm.
        Ok(Some(_)) => {
            let low = |thread: &u32| {
                let thread = i32::try_from(*thread).ok().and_then(Pid::from_raw);
                thread.is_some_and(|thread| getpriority_process(Some(thread)).is_ok_and(|n| n > 0))
            };
            match threads.iter().any(low) {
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
    use std::os::unix::fs::PermissionsExt;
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
    fn the_password_is_asked_for_with_the_threads_only() {
        let dir = tempfile::tempdir().unwrap();
        let (_child, id) = Sleeper::new();
        for (code, good) in [(0, true), (1, true), (126, false), (127, false)] {
            let pkexec = dir.path().join(format!("pkexec{code}"));
            let asked = dir.path().join("asked");
            let script = format!(
                "#!/bin/sh\necho \"$@\" > '{}'\nexit {code}\n",
                asked.display()
            );
            fs::write(&pkexec, script).unwrap();
            fs::set_permissions(&pkexec, fs::Permissions::from_mode(0o755)).unwrap();
            let result = raise_priority(&[id], [&pkexec, Path::new("/usr/bin/renice")]);
            assert_eq!(result.is_ok(), good, "{result:?}");
            let asked = fs::read_to_string(asked).unwrap();
            assert_eq!(asked, format!("/usr/bin/renice -n 0 -p {}\n", id.pid));
        }
        control(&[id], &Control::LowerPriority).unwrap();
        let nothing = [Path::new("/bin/true"), Path::new("/usr/bin/renice")];
        assert!(raise_priority(&[id], nothing).is_err(), "it is still low");
    }

    #[test]
    fn a_quarter_of_the_cores_saves_power() {
        assert_eq!(saver_cores(&(0..16).collect()), (12..16).collect());
        assert_eq!(saver_cores(&(0..2).collect()), BTreeSet::from([1]));
    }
}
