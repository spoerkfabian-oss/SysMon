//! The part of SysMon that warns. It has no window and runs until the user logs out.
//!
//! It is a process of its own, started by the desktop after the login and by every window. Only one
//! runs at a time, and only this one warns, so no warning comes twice.

use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use anyhow::{Context as _, Result};
use rustix::fs::{FlockOperation, flock};
use rustix::io::Errno;

use crate::settings::Settings;
use crate::warnings::{Watch, problems, show};
use crate::{drives, monitor};

const OPTION: &str = "--background";
const INTERVAL: Duration = Duration::from_secs(10);
/// NVIDIA's tool takes more time than everything else together.
const NVIDIA: Duration = Duration::from_secs(15);

/// Starts the process that warns. It ends at once if there is one already.
pub(crate) fn start() -> io::Result<()> {
    let mut child = Command::new(program(&std::env::current_exe()?).0)
        .arg(OPTION)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // So that closing a terminal does not end it.
        .process_group(0)
        .spawn()?;
    // Takes note of its end, else Linux would keep its number until the window closes.
    thread::spawn(move || child.wait());
    Ok(())
}

/// Warns until the user logs out or switches off all warnings.
pub(crate) fn run() -> Result<()> {
    let settings = Settings::file().context("there is no home folder")?;
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let runtime = runtime.context("there is no desktop (XDG_RUNTIME_DIR is missing)")?;
    // Belongs to this process until it ends, also if it crashes.
    let Some(_only) = lock(&runtime.join("sysmon-desktop.lock"))? else {
        return Ok(());
    };
    let screen = Screen::find(&runtime, |name| std::env::var_os(name));
    let screen = screen.context("there is no desktop")?;
    let mut source = monitor::Source::new(NVIDIA);
    let news = drives::start(egui::Context::default());
    let mut drives = Vec::new();
    let mut watch = Watch::default();
    while screen.is_there() {
        let settings = Settings::load(&settings);
        if !settings.any() {
            break;
        }
        let (program, replaced) = program(&std::env::current_exe()?);
        if replaced {
            // After an update the new version takes over, after a removal nobody.
            if !program.exists() {
                break;
            }
            return Err(Command::new(program).arg(OPTION).exec().into());
        }
        if let Some(newest) = news.try_iter().last() {
            drives = newest;
        }
        let snapshot = source.sample();
        let wrong = problems(settings, &snapshot, &drives);
        for problem in watch.due(snapshot.time, wrong) {
            if show(&problem) {
                watch.told(&problem);
            }
        }
        thread::sleep(INTERVAL);
    }
    Ok(())
}

/// Where the program is, and whether its file was replaced or removed since it was started.
fn program(running: &Path) -> (PathBuf, bool) {
    match running.as_os_str().as_bytes().strip_suffix(b" (deleted)") {
        Some(path) => (OsStr::from_bytes(path).into(), true),
        None => (running.into(), false),
    }
}

/// `None` if another process has the lock.
fn lock(path: &Path) -> io::Result<Option<File>> {
    let mut options = File::options();
    let file = options
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    match flock(&file, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => Ok(Some(file)),
        Err(Errno::WOULDBLOCK) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// The desktop, which is gone after logging out. Linux does not end other programs then.
struct Screen(Vec<PathBuf>);

impl Screen {
    fn find(runtime: &Path, variable: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<Self> {
        let set = |name| variable(name).filter(|value| !value.is_empty());
        let wayland = set("WAYLAND_DISPLAY").map(|name| runtime.join(name));
        let x11 = set("DISPLAY").and_then(|name| {
            // For example `:0` or `:0.0`.
            let name = String::from_utf8(name.into_vec()).ok()?;
            let number = name.strip_prefix(':')?.split('.').next()?.to_owned();
            Some(Path::new("/tmp/.X11-unix").join(format!("X{number}")))
        });
        let sockets: Vec<_> = wayland.into_iter().chain(x11).collect();
        (!sockets.is_empty()).then_some(Self(sockets))
    }

    fn is_there(&self) -> bool {
        self.0.iter().any(|path| UnixStream::connect(path).is_ok())
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixListener;

    use super::*;

    #[test]
    fn only_one_can_have_the_lock() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lock");
        let first = lock(&path).unwrap();
        assert!(first.is_some());
        assert!(lock(&path).unwrap().is_none());
        drop(first);
        assert!(lock(&path).unwrap().is_some());
    }

    #[test]
    fn a_replaced_program_is_noticed() {
        let path = PathBuf::from("/opt/sysmon-desktop/sysmon");
        assert_eq!(program(&path), (path.clone(), false));
        let old = Path::new("/opt/sysmon-desktop/sysmon (deleted)");
        assert_eq!(program(old), (path, true));
    }

    #[test]
    fn the_end_of_the_desktop_is_noticed() {
        let dir = tempfile::tempdir().unwrap();
        let find = |name: &'static str, value: &'static str| {
            Screen::find(dir.path(), move |asked| {
                (asked == name).then(|| value.into())
            })
        };
        let listener = UnixListener::bind(dir.path().join("wayland-0")).unwrap();
        let screen = find("WAYLAND_DISPLAY", "wayland-0").unwrap();
        assert!(screen.is_there());
        drop(listener);
        assert!(!screen.is_there());

        let x11 = find("DISPLAY", ":7.0").unwrap();
        assert_eq!(x11.0, [Path::new("/tmp/.X11-unix/X7")]);
        assert!(find("DISPLAY", "").is_none());
    }
}
