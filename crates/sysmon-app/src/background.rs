//! The part of SysMon that warns. It has no window and runs until the user logs out.
//!
//! It is a process of its own, started by the desktop after the login and by every window. Only one
//! runs at a time, and only this one warns, so no warning comes twice.

use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use anyhow::{Context as _, Result};
use rustix::fs::{FlockOperation, flock};
use rustix::io::Errno;
use winit::platform::x11::EventLoopBuilderExtX11 as _;

use crate::archive::{self, Archive};
use crate::settings::Settings;
use crate::tray::Tray;
use crate::usage::{self, Usage};
use crate::warnings::{Watch, problems, show, unsaved};
use crate::{drives, format, monitor, table};

const OPTION: &str = "--background";
const INTERVAL: Duration = Duration::from_secs(10);
/// So often it looks whether the icon was switched on or off.
const GLANCE: Duration = Duration::from_secs(2);
/// A longer time between two samples was standby.
pub(crate) const STANDBY: Duration = Duration::from_secs(30);
const _: () = assert!(STANDBY.as_secs() > INTERVAL.as_secs());
/// NVIDIA's tool takes more time than everything else together.
const NVIDIA: Duration = Duration::from_secs(15);

/// Starts the process that warns and keeps values. It ends at once if there is one already.
pub(crate) fn start() -> io::Result<()> {
    spawn(&[OPTION])
}

/// Where the program is that a new part of SysMon starts with.
pub(crate) fn path() -> io::Result<PathBuf> {
    Ok(program(&std::env::current_exe()?).0)
}

/// Starts a part of SysMon that goes on without this process.
pub(crate) fn spawn(options: &[&str]) -> io::Result<()> {
    let mut child = Command::new(path()?)
        .args(options)
        // Else a drive that the window was started from could not be ejected.
        .current_dir("/")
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

/// Works until the user logs out or has switched off everything that it does.
pub(crate) fn run() -> Result<()> {
    let file = Settings::file().context("there is no home folder")?;
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let runtime = runtime.context("there is no desktop (XDG_RUNTIME_DIR is missing)")?;
    // Belongs to this process until it ends, also if it crashes.
    let lock_path = runtime.join("sysmon-desktop.lock");
    let Some(only) = lock(&lock_path)? else {
        return Ok(());
    };
    let screen = Screen::find(&runtime, |name| std::env::var_os(name));
    let screen = screen.context("there is no desktop")?;
    let mut source = monitor::Source::new(NVIDIA);
    source.set_pause(STANDBY);
    let news = drives::start(egui::Context::default());
    let mut drives = Vec::new();
    let mut watch = Watch::default();
    let mut archive = None;
    let mut programs = None;
    let mut icon: Option<Tray> = None;
    // After logging out the lock file is gone. The next login has a new one and its own process.
    while screen.is_there() && is_same(&only, &lock_path) {
        let settings = Settings::load(&file);
        if !settings.needs_background() {
            break;
        }
        format::use_fahrenheit(settings.fahrenheit);
        if was_replaced() {
            // After an update the new version takes over, after a removal nobody.
            finish(&mut archive);
            finish_programs(&mut programs);
            return replace(OPTION);
        }
        if let Some(newest) = news.try_iter().last() {
            drives = newest;
        }
        source.watch_processes(settings.usage);
        let snapshot = source.sample();
        if settings.history {
            let kept = archive.get_or_insert_with(|| archive::folder().map(Archive::new));
            if let Some(kept) = kept {
                // What could not be written is tried again. The user is told below.
                let _ = kept.add(table::now(), table::measure(&snapshot));
            }
        } else {
            finish(&mut archive);
        }
        if settings.usage {
            let today = usage::today();
            let kept = programs
                .get_or_insert_with(|| archive::folder().map(|folder| Usage::new(folder, today)));
            if let Some(kept) = kept {
                let _ = kept.add(today, &snapshot);
            }
        } else {
            finish_programs(&mut programs);
        }
        if let Some(icon) = &icon {
            icon.update(&snapshot);
        }
        let mut wrong = problems(settings, &snapshot, &drives);
        let values = archive.as_ref().and_then(Option::as_ref);
        let values = values.and_then(Archive::problem);
        let uses = programs.as_ref().and_then(Option::as_ref);
        let failed = values.or_else(|| uses.and_then(Usage::problem));
        wrong.extend(failed.filter(|_| settings.warn).map(unsaved));
        for problem in watch.due(snapshot.time, wrong) {
            if show(&problem) {
                watch.told(&problem);
            }
        }
        for _ in 0..INTERVAL.as_secs() / GLANCE.as_secs() {
            if Settings::load(&file).icon {
                if icon.is_none() {
                    icon = Tray::start();
                    if let Some(icon) = &icon {
                        icon.update(&snapshot);
                    }
                }
            } else if let Some(icon) = icon.take() {
                icon.stop();
            }
            thread::sleep(GLANCE);
        }
    }
    finish(&mut archive);
    finish_programs(&mut programs);
    Ok(())
}

/// Writes what is not written yet and stops keeping values.
fn finish(archive: &mut Option<Option<Archive>>) {
    if let Some(Some(mut archive)) = archive.take() {
        let _ = archive.finish();
    }
}

/// The same for what the programs use.
fn finish_programs(programs: &mut Option<Option<Usage>>) {
    if let Some(Some(mut programs)) = programs.take() {
        let _ = programs.finish();
    }
}

/// Whether an update has replaced or removed the program since it was started.
pub(crate) fn was_replaced() -> bool {
    std::env::current_exe().is_ok_and(|running| program(&running).1)
}

/// Goes on as the new version, if there is one.
pub(crate) fn replace(option: &str) -> Result<()> {
    let (program, replaced) = program(&std::env::current_exe()?);
    if replaced && program.exists() {
        return Err(Command::new(program).arg(option).exec().into());
    }
    Ok(())
}

/// Makes a window an X11 program, if the desktop has that beside Wayland. Returns whether it is one.
/// Programs that it starts are not touched by this.
pub(crate) fn prefer_x11(options: &mut eframe::NativeOptions) -> bool {
    let x11 = std::env::var_os("DISPLAY").is_some_and(|display| !display.is_empty());
    if x11 {
        options.event_loop_builder = Some(Box::new(|builder| {
            builder.with_x11();
        }));
    }
    x11
}

/// Where the program is, and whether its file was replaced or removed since it was started.
fn program(running: &Path) -> (PathBuf, bool) {
    match running.as_os_str().as_bytes().strip_suffix(b" (deleted)") {
        Some(path) => (OsStr::from_bytes(path).into(), true),
        None => (running.into(), false),
    }
}

/// `None` if another process has the lock.
pub(crate) fn lock(path: &Path) -> io::Result<Option<File>> {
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

/// Whether the path still leads to this open file.
fn is_same(file: &File, path: &Path) -> bool {
    let (Ok(file), Ok(there)) = (file.metadata(), path.metadata()) else {
        return false;
    };
    (file.dev(), file.ino()) == (there.dev(), there.ino())
}

/// The desktop, which is gone after logging out. Linux does not end other programs then.
struct Screen(Vec<Socket>);

/// The door to the desktop. The login screen or somebody else can open a new one with the same name.
struct Socket {
    path: PathBuf,
    /// The file and when it was made, if it could be seen at the start.
    id: Option<(u64, i64, i64)>,
}

impl Socket {
    fn new(path: PathBuf) -> Self {
        let id = Self::id(&path);
        Self { path, id }
    }

    fn id(path: &Path) -> Option<(u64, i64, i64)> {
        let data = path.metadata().ok()?;
        Some((data.ino(), data.mtime(), data.mtime_nsec()))
    }

    fn is_there(&self) -> bool {
        self.id.is_some()
            && Self::id(&self.path) == self.id
            && UnixStream::connect(&self.path).is_ok()
    }
}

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
        let sockets: Vec<_> = wayland.into_iter().chain(x11).map(Socket::new).collect();
        (!sockets.is_empty()).then_some(Self(sockets))
    }

    fn is_there(&self) -> bool {
        self.0.iter().any(Socket::is_there)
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
        let second = lock(&path).unwrap().unwrap();
        assert!(is_same(&second, &path));
        std::fs::remove_file(&path).unwrap();
        assert!(!is_same(&second, &path));
        let _new = lock(&path).unwrap().unwrap();
        assert!(!is_same(&second, &path));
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
        // The next user of the computer. Both files exist for a moment, so that they surely differ.
        let _listener = UnixListener::bind(dir.path().join("new")).unwrap();
        std::fs::rename(dir.path().join("new"), dir.path().join("wayland-0")).unwrap();
        assert!(UnixStream::connect(dir.path().join("wayland-0")).is_ok());
        assert!(!screen.is_there());

        let x11 = find("DISPLAY", ":7.0").unwrap();
        assert_eq!(x11.0[0].path, Path::new("/tmp/.X11-unix/X7"));
        assert!(find("DISPLAY", "").is_none());
    }
}
