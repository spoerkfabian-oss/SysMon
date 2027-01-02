//! Saves the memory of a process in a file (a "core file") that debuggers like `gdb` can read.
//!
//! Only reads the process. The file is for the user alone, because it can contain passwords.
//!
//! Many systems let only an administrator read the memory of another program. Then `pkexec` asks for
//! the password and starts SysMon a second time, only to read this one process. That one sends the
//! memory through a pipe. It never writes a file; that is done here, with the rights of the user.

use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread;

use anyhow::{Context as _, anyhow};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::{AtFlags, CWD, Mode, OFlags, linkat};
use rustix::io::Errno;
use sysmon_sensors::ProcessId;
use sysmon_sensors::parse::{self, Mapping, maps};

use crate::background;
use crate::update::{PKEXEC, PROGRAM};

/// Starts the part that only reads the memory of a process.
pub(crate) const OPTION: &str = "--send-memory";

/// So much is read at once.
const PIECE: u64 = 1 << 20;
/// A core file cannot have more parts than this.
const MOST_PARTS: usize = 65_000;
/// So much must stay free on the drive.
const RESERVE: u64 = 500 << 20;

/// Lets a running dump end early.
#[derive(Default)]
pub(crate) struct Stop {
    stopped: AtomicBool,
    running: Mutex<()>,
}

impl Stop {
    pub(crate) fn stop(&self) {
        self.stopped.store(true, Ordering::Relaxed);
    }

    /// The same, and waits until the unfinished file is gone.
    pub(crate) fn stop_and_wait(&self) {
        self.stop();
        drop(self.running.lock().unwrap_or_else(PoisonError::into_inner));
    }

    fn check(&self) -> io::Result<()> {
        match self.stopped.load(Ordering::Relaxed) {
            true => Err(io::ErrorKind::Interrupted.into()),
            false => Ok(()),
        }
    }
}

/// A piece of the memory that is saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Part {
    start: u64,
    end: u64,
    /// As a core file has it: 1 execute, 2 write, 4 read.
    rights: u32,
    /// Pieces of the same area have only wanted memory between them.
    area: usize,
}

/// The open memory of a process.
struct Memory {
    file: File,
    parts: Vec<Part>,
    /// Bytes that are really in use.
    used: u64,
}

impl Memory {
    fn open(id: ProcessId, stop: &Stop) -> io::Result<Self> {
        let folder = Path::new("/proc").join(id.pid.to_string());
        // From here on this file belongs to the process, also if its number is given to another one.
        let file = File::open(folder.join("mem"))?;
        let pages = File::open(folder.join("pagemap"))?;
        let text = std::fs::read(folder.join("maps"))?;
        if ProcessId::current(id.pid) != Some(id) {
            return Err(io::ErrorKind::NotFound.into());
        }
        let size = rustix::param::page_size() as u64;
        let mut runs = Vec::new();
        for (area, mapping, wanted) in areas(&maps(&String::from_utf8_lossy(&text))) {
            used_pages(&pages, (area, mapping), wanted, size, stop, &mut runs)?;
        }
        let used = runs.iter().map(|part| part.end - part.start).sum();
        Ok(Self {
            file,
            parts: join(runs),
            used,
        })
    }
}

/// Which pages of a mapping are saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wanted {
    /// All that are in use.
    Used,
    /// Only those that the program has changed. The others are in the file.
    Changed,
}

/// Leaves out what is in files anyway, and devices, where reading could do something.
fn wanted(mapping: &Mapping) -> Option<Wanted> {
    let path = mapping.path.as_str();
    let is = |starts: &[&str]| starts.iter().any(|start| path.starts_with(start));
    if !mapping.read || is(&["[v", "anon_inode:", "socket:"]) {
        None
    } else if is(&["/dev/shm/", "/memfd:", "/SYSV", "/dev/zero"]) || !path.starts_with('/') {
        Some(Wanted::Used)
    } else {
        // Also without the right to write: the start of a program changes some parts and then locks
        // them.
        (!mapping.shared && !is(&["/dev/"])).then_some(Wanted::Changed)
    }
}

/// The mappings that are saved, each with the number of its area. Neighbours of the same kind are one
/// area. Some programs have more mappings than a core file can have parts.
fn areas(mappings: &[Mapping]) -> Vec<(usize, &Mapping, Wanted)> {
    let mut areas: Vec<(usize, &Mapping, Wanted)> = Vec::new();
    for mapping in mappings {
        let Some(kind) = wanted(mapping) else {
            continue;
        };
        let rights = |of: &Mapping| (of.read, of.write, of.execute);
        let number = areas.last().map_or(0, |(number, last, last_kind)| {
            let same = last.end == mapping.start
                && rights(last) == rights(mapping)
                && (*last_kind, kind) == (Wanted::Used, Wanted::Used);
            number + usize::from(!same)
        });
        areas.push((number, mapping, kind));
    }
    areas
}

/// Finds the pages that are in the memory or in the swap space. Programs reserve much more.
fn used_pages(
    pages: &File,
    (area, mapping): (usize, &Mapping),
    wanted: Wanted,
    size: u64,
    stop: &Stop,
    runs: &mut Vec<Part>,
) -> io::Result<()> {
    /// In the memory, or in the swap space.
    const USED: u64 = 0b11 << 62;
    /// Still the same as in the file.
    const FILE: u64 = 1 << 61;
    let rights =
        u32::from(mapping.execute) | u32::from(mapping.write) << 1 | u32::from(mapping.read) << 2;
    let mut last: Option<Part> = None;
    let mut buffer = vec![0; 64 * 1024];
    let mut page = mapping.start / size;
    let end = mapping.end / size;
    while page < end {
        stop.check()?;
        let length = buffer.len().min(((end - page) * 8) as usize);
        let read = pages.read_at(&mut buffer[..length], page * 8)?;
        let entries = buffer[..read].as_chunks::<8>().0;
        if entries.is_empty() {
            break;
        }
        for entry in entries {
            let start = page * size;
            page += 1;
            let entry = u64::from_ne_bytes(*entry);
            let same = wanted == Wanted::Changed && entry & FILE != 0;
            if entry & USED == 0 || same {
                continue;
            }
            match &mut last {
                Some(part) if part.end == start => part.end += size,
                _ => runs.extend(last.replace(Part {
                    start,
                    end: start + size,
                    rights,
                    area,
                })),
            }
        }
    }
    runs.extend(last);
    Ok(())
}

/// Joins pieces of the same area that lie close together until there are few enough. The gaps are saved as zeros,
/// which take no space on the drive.
fn join(runs: Vec<Part>) -> Vec<Part> {
    if runs.len() <= MOST_PARTS {
        return runs;
    }
    let mut gap = PIECE;
    loop {
        let mut parts: Vec<Part> = Vec::new();
        for run in &runs {
            match parts.last_mut() {
                Some(last) if run.start - last.end <= gap && last.area == run.area => {
                    last.end = run.end;
                }
                _ => parts.push(*run),
            }
        }
        if parts.len() <= MOST_PARTS || gap > 1 << 46 {
            return parts;
        }
        gap *= 4;
    }
}

/// How many bytes a dump would have, or why there cannot be one. `None` if that is only known after
/// the password.
pub(crate) fn size(id: ProcessId) -> Result<Option<u64>, String> {
    match Memory::open(id, &Stop::default()) {
        Ok(memory) => Ok(Some(memory.used)),
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied && can_ask() => Ok(None),
        Err(error) => Err(explain(&error)),
    }
}

/// Only the installed program is started with more rights. Other programs of the user could have
/// changed one in their own folders.
pub(crate) fn can_ask() -> bool {
    let installed = background::path().is_ok_and(|path| path == Path::new(PROGRAM));
    installed && Path::new(PKEXEC).exists()
}

fn explain(error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::PermissionDenied => {
            "On this computer, Linux lets only an administrator save the memory of a program. \
             SysMon can ask for the password if it was installed with the .deb package."
                .into()
        }
        io::ErrorKind::NotFound => "The program has ended.".into(),
        _ => format!("The memory could not be saved ({error})."),
    }
}

/// Asks for a place and saves the memory there. The answer is `None` if the user has changed their
/// mind.
pub(crate) fn save(id: ProcessId, name: &str, stop: &Stop) -> Result<Option<PathBuf>, String> {
    stop.stopped.store(false, Ordering::Relaxed);
    let dialog = rfd::FileDialog::new()
        .set_title("Save the memory")
        .set_file_name(format!("{} {}.core", name.replace('/', "_"), id.pid));
    let Some(path) = dialog.save_file() else {
        return Ok(None);
    };
    let result = match write(id, &path, stop) {
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied && can_ask() => {
            let asking = [PKEXEC, PROGRAM].map(Path::new);
            write_as_admin(id, &path, stop, asking)
        }
        result => result,
    };
    match result {
        Ok(()) => Ok(Some(path)),
        Err(error) if error.kind() == io::ErrorKind::Interrupted => Ok(None),
        Err(error) => Err(explain(&error)),
    }
}

pub(crate) fn write(id: ProcessId, path: &Path, stop: &Stop) -> io::Result<()> {
    let _running = stop.running.lock().unwrap_or_else(PoisonError::into_inner);
    stop.check()?;
    let memory = Memory::open(id, stop)?;
    store(path, memory.used, |output| copy(&memory, output, stop))
}

/// Asks for the password and saves what the other SysMon sends.
fn write_as_admin(
    id: ProcessId,
    path: &Path,
    stop: &Stop,
    [pkexec, program]: [&Path; 2],
) -> io::Result<()> {
    let child = Command::new(pkexec)
        .arg(program)
        .args([OPTION, &id.to_text()])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut helper = Helper(Some(child));
    let Some((mut input, mut errors)) = helper.pipes() else {
        return Err(io::ErrorKind::BrokenPipe.into());
    };
    // Waits for the password. SysMon can be closed meanwhile, so this does not count as running.
    wait_for(&input, stop)?;
    let mut used = [0; 8];
    let begun = input.read_exact(&mut used);
    let running = stop.running.lock().unwrap_or_else(PoisonError::into_inner);
    let mut finish = |input| {
        // Ends the other one if it still wants to send something.
        drop(input);
        let mut text = String::new();
        // Its message is short, so it never waits for this.
        let _ = errors.read_to_string(&mut text);
        let status = helper.wait()?;
        match status.code() {
            Some(0) => Ok(()),
            Some(126) => Err(io::Error::other("the password was not entered")),
            Some(127) => Err(io::Error::other("Linux did not allow it")),
            _ => {
                let mut lines = text.lines().rev();
                let reason = lines.find_map(|line| line.strip_prefix("Error: "));
                Err(io::Error::other(
                    reason.unwrap_or("Linux gave no reason").to_owned(),
                ))
            }
        }
    };
    if begun.is_err() {
        finish(input)?;
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    let result = store(path, u64::from_ne_bytes(used), |output| {
        let mut buffer = vec![0; PIECE as usize];
        loop {
            stop.check()?;
            match input.read(&mut buffer)? {
                // Without this, half of the memory could look like all of it.
                0 => return finish(input),
                count => output.write_all(&buffer[..count])?,
            }
        }
    });
    drop(running);
    result
}

/// Returns when there is something to read, or at the end. Fails if the user does not want it any more.
fn wait_for(input: &impl AsFd, stop: &Stop) -> io::Result<()> {
    let pause = Timespec {
        tv_sec: 0,
        tv_nsec: 100_000_000,
    };
    loop {
        stop.check()?;
        let mut input = [PollFd::new(input, PollFlags::IN)];
        match poll(&mut input, Some(&pause)) {
            Ok(0) | Err(Errno::INTR) => {}
            Ok(_) => return Ok(()),
            Err(error) => return Err(error.into()),
        }
    }
}

/// The password window and the SysMon behind it.
struct Helper(Option<Child>);

impl Helper {
    fn pipes(&mut self) -> Option<(ChildStdout, ChildStderr)> {
        let child = self.0.as_mut()?;
        child.stdout.take().zip(child.stderr.take())
    }

    fn wait(&mut self) -> io::Result<ExitStatus> {
        let mut child = self.0.take().ok_or(io::ErrorKind::NotFound)?;
        child.wait()
    }
}

impl Drop for Helper {
    /// It ends by itself, at the latest when it cannot send anything any more. Only the password
    /// window can stay open, so nobody waits for it here.
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            thread::spawn(move || child.wait());
        }
    }
}

/// The other side: reads the memory with the rights of an administrator and sends it. First how much
/// is in use, then the file.
pub(crate) fn send(id: &OsStr) -> anyhow::Result<()> {
    let id = id.to_str().and_then(ProcessId::from_text);
    let id = id.context("this is no process")?;
    let user = asking_user()?;
    let output = io::stdout().as_fd().try_clone_to_owned()?;
    send_to(id, user, &mut File::from(output)).map_err(|error| match error.kind() {
        io::ErrorKind::PermissionDenied => anyhow!("Linux forbids it even for an administrator"),
        io::ErrorKind::NotFound => anyhow!("the program has ended"),
        _ => error.into(),
    })
}

/// The user who has entered the password for this process.
pub(crate) fn asking_user() -> anyhow::Result<u32> {
    let user = std::env::var("PKEXEC_UID").ok();
    let user = user.and_then(|user| user.parse().ok());
    user.context("only SysMon itself starts this")
}

/// An error if this process has ended or does not belong to this user.
pub(crate) fn check_owner(id: ProcessId, user: u32) -> io::Result<()> {
    let status = std::fs::read(format!("/proc/{}/status", id.pid))?;
    let status = String::from_utf8_lossy(&status);
    if ProcessId::current(id.pid) != Some(id) {
        return Err(io::ErrorKind::NotFound.into());
    }
    // Four numbers: started by, with the rights of, and two more.
    let users = parse::status(&status, "Uid").unwrap_or_default();
    let mut users = users.split_ascii_whitespace().peekable();
    if users.peek().is_none() || !users.all(|one| one.parse() == Ok(user)) {
        return Err(io::Error::other("it is not your own program"));
    }
    Ok(())
}

fn send_to(id: ProcessId, user: u32, output: &mut impl Write) -> io::Result<()> {
    let stop = Stop::default();
    let memory = Memory::open(id, &stop)?;
    // Checked while the memory is already open, so that it is the same process.
    check_owner(id, user)?;
    output.write_all(&memory.used.to_ne_bytes())?;
    copy(&memory, output, &stop)
}

/// Makes the file. If anything goes wrong, there is none.
fn store(
    path: &Path,
    used: u64,
    fill: impl FnOnce(&mut Sparse) -> io::Result<()>,
) -> io::Result<()> {
    store_file(path, used, fill).map_err(|error| match error.kind() {
        // Else it would look as if the memory could not be read.
        io::ErrorKind::PermissionDenied => {
            io::Error::other("Linux does not let you write this file there")
        }
        _ => error,
    })
}

fn store_file(
    path: &Path,
    used: u64,
    fill: impl FnOnce(&mut Sparse) -> io::Result<()>,
) -> io::Result<()> {
    let folder = path.parent().unwrap_or(Path::new("/"));
    let space = rustix::fs::statvfs(folder)?;
    if space.f_bavail * space.f_frsize < used.saturating_add(RESERVE) {
        return Err(io::Error::other("there is not enough space on the drive"));
    }
    // Only the user may read it. Without a name it disappears if anything goes wrong, even if
    // SysMon is killed. Not every drive can do that.
    let flags = OFlags::TMPFILE | OFlags::WRONLY | OFlags::CLOEXEC;
    if let Ok(file) = rustix::fs::open(folder, flags, Mode::RUSR | Mode::WUSR) {
        let file = File::from(file);
        Sparse::fill(&file, fill)?;
        let nameless = format!("/proc/self/fd/{}", file.as_raw_fd());
        let named = tempfile::Builder::new().make_in(folder, |name| {
            linkat(CWD, &nameless, CWD, name, AtFlags::SYMLINK_FOLLOW)?;
            Ok(())
        })?;
        named.persist(path)?;
    } else {
        let file = tempfile::NamedTempFile::new_in(folder)?;
        Sparse::fill(file.as_file(), fill)?;
        file.persist(path)?;
    }
    Ok(())
}

/// Writes a file from the start to the end, but leaves out zeros, so that they take no space.
struct Sparse<'a> {
    file: &'a File,
    place: u64,
}

impl<'a> Sparse<'a> {
    fn fill(file: &'a File, fill: impl FnOnce(&mut Self) -> io::Result<()>) -> io::Result<()> {
        let mut sparse = Self { file, place: 0 };
        fill(&mut sparse)?;
        file.set_len(sparse.place)
    }
}

impl Write for Sparse<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        /// Drives keep files in blocks of this size.
        const BLOCK: u64 = 4096;
        let mut rest = bytes;
        while !rest.is_empty() {
            let length = (BLOCK - self.place % BLOCK).min(rest.len() as u64);
            let (block, after) = rest.split_at(length as usize);
            if block.iter().any(|byte| *byte != 0) {
                self.file.write_all_at(block, self.place)?;
            }
            self.place += length;
            rest = after;
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn copy(memory: &Memory, output: &mut impl Write, stop: &Stop) -> io::Result<()> {
    if memory.parts.is_empty() {
        return Err(io::Error::other("it has no memory yet"));
    }
    let parts = u16::try_from(memory.parts.len()).ok();
    let parts = parts.filter(|parts| usize::from(*parts) <= MOST_PARTS);
    let parts = parts.ok_or_else(|| io::Error::other("it is in too many pieces"))?;
    let page = rustix::param::page_size() as u64;
    let first = (HEAD + PART * u64::from(parts)).next_multiple_of(page);
    let mut head = head(parts).to_vec();
    let mut place = first;
    for part in &memory.parts {
        head.extend(part_head(part, place, page));
        place += part.end - part.start;
    }
    head.resize(first as usize, 0);
    output.write_all(&head)?;
    let mut buffer = vec![0; PIECE as usize];
    for part in &memory.parts {
        let mut from = part.start;
        while from < part.end {
            stop.check()?;
            let length = (part.end - from).min(PIECE);
            let piece = &mut buffer[..length as usize];
            read(&memory.file, from, piece, page)?;
            output.write_all(piece)?;
            from += length;
        }
    }
    Ok(())
}

/// Reads this part of the memory. What the program has given back meanwhile becomes zeros. Fails if
/// the program has ended, because then nothing more would come.
fn read(memory: &impl FileExt, from: u64, piece: &mut [u8], page: u64) -> io::Result<()> {
    let mut done = 0;
    while done < piece.len() {
        let at = from + done as u64;
        match memory.read_at(&mut piece[done..], at) {
            Ok(0) => return Err(io::Error::other("the program has ended meanwhile")),
            Ok(count) => done += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => {
                let rest = (page - at % page) as usize;
                let end = piece.len().min(done + rest);
                piece[done..end].fill(0);
                done = end;
            }
        }
    }
    Ok(())
}

/// Sizes of the head of an ELF file and of the description of a part.
const HEAD: u64 = 64;
const PART: u64 = 56;

/// The start of an ELF file of the kind "core".
fn head(parts: u16) -> [u8; HEAD as usize] {
    let machine: u16 = if cfg!(target_arch = "aarch64") {
        183
    } else {
        62
    };
    let order = if cfg!(target_endian = "little") { 1 } else { 2 };
    let mut head = [0; HEAD as usize];
    head[..7].copy_from_slice(&[0x7f, b'E', b'L', b'F', 2, order, 1]);
    head[16..18].copy_from_slice(&4u16.to_ne_bytes());
    head[18..20].copy_from_slice(&machine.to_ne_bytes());
    head[20..24].copy_from_slice(&1u32.to_ne_bytes());
    head[32..40].copy_from_slice(&HEAD.to_ne_bytes());
    head[52..54].copy_from_slice(&(HEAD as u16).to_ne_bytes());
    head[54..56].copy_from_slice(&(PART as u16).to_ne_bytes());
    head[56..58].copy_from_slice(&parts.to_ne_bytes());
    head
}

fn part_head(part: &Part, place: u64, page: u64) -> [u8; PART as usize] {
    let length = part.end - part.start;
    let mut head = [0; PART as usize];
    head[..4].copy_from_slice(&1u32.to_ne_bytes());
    head[4..8].copy_from_slice(&part.rights.to_ne_bytes());
    for (number, value) in [place, part.start, 0, length, length, page]
        .into_iter()
        .enumerate()
    {
        let start = 8 + number * 8;
        head[start..start + 8].copy_from_slice(&value.to_ne_bytes());
    }
    head
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn part(start: u64, end: u64, area: usize) -> Part {
        Part {
            start,
            end,
            rights: 6,
            area,
        }
    }

    #[test]
    fn the_memory_of_this_test_is_saved() {
        let id = ProcessId::current(std::process::id()).unwrap();
        let secret: Vec<u8> = (0..20_000u32).map(|n| (n * 7919 % 251) as u8).collect();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.core");
        write(id, &path, &Stop::default()).unwrap();
        let mode = path.metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);

        let file = File::open(&path).unwrap();
        let mut head = [0; HEAD as usize];
        file.read_exact_at(&mut head, 0).unwrap();
        assert_eq!(&head[..4], b"\x7fELF");
        let count = u16::from_ne_bytes([head[56], head[57]]);
        // Where the file says that this address is.
        let address = secret.as_ptr() as u64;
        let place = (0..u64::from(count)).find_map(|number| {
            let mut part = [0; PART as usize];
            file.read_exact_at(&mut part, HEAD + number * PART).unwrap();
            let value = |at: usize| u64::from_ne_bytes(part[at..at + 8].try_into().unwrap());
            let (place, start, length) = (value(8), value(16), value(32));
            let inside = (start..start + length).contains(&address);
            inside.then(|| place + address - start)
        });
        let mut found = vec![0; secret.len()];
        file.read_exact_at(&mut found, place.unwrap()).unwrap();
        assert_eq!(found, secret);
        assert!(size(id).unwrap() > Some(0));
    }

    #[test]
    fn the_memory_comes_from_the_one_with_more_rights() {
        let id = ProcessId::current(std::process::id()).unwrap();
        let user = rustix::process::getuid().as_raw();
        let dir = tempfile::tempdir().unwrap();
        let sent = dir.path().join("sent");
        send_to(id, user, &mut File::create(&sent).unwrap()).unwrap();
        let refused = send_to(id, user + 1, &mut io::sink()).unwrap_err();
        assert!(refused.to_string().contains("not your own"));

        // Stands for the password window and the SysMon behind it.
        let pkexec = dir.path().join("pkexec");
        let ask = |script: &str, stop: &Stop| {
            crate::fake::script(&pkexec, script);
            let path = dir.path().join("a.core");
            let result = write_as_admin(id, &path, stop, [&pkexec, &sent]);
            result.map_err(|error| error.to_string()).map(|()| path)
        };
        let go = Stop::default();
        let check = format!("[ \"$2 $3\" = \"{OPTION} {}\" ] || exit 9", id.to_text());
        for (end, expected) in [
            ("exit 126", "the password was not entered"),
            ("exit 127", "Linux did not allow it"),
            ("cat \"$1\"; echo 'Error: it broke' >&2; exit 1", "it broke"),
        ] {
            assert_eq!(ask(&format!("{check}\n{end}"), &go).unwrap_err(), expected);
        }
        let stopped = Stop::default();
        stopped.stop();
        assert!(ask("cat \"$1\"", &stopped).is_err());
        assert!(!dir.path().join("a.core").exists());

        let path = ask(&format!("{check}\ncat \"$1\""), &go).unwrap();
        let sent = std::fs::read(&sent).unwrap();
        assert!(std::fs::read(&path).unwrap() == sent[8..]);
        let mode = path.metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(
            dir.path().read_dir().unwrap().count(),
            3,
            "nothing else is left"
        );

        // The password window stays open, but the user cancels in SysMon.
        let (window, answer) = (dir.path().join("window"), dir.path().join("answer"));
        for pipe in [&window, &answer] {
            let done = Command::new("mkfifo").arg(pipe).status().unwrap();
            assert!(done.success());
        }
        let script = format!(
            "echo > '{}'\nread x < '{}'",
            window.display(),
            answer.display()
        );
        thread::scope(|scope| {
            let waiting = scope.spawn(|| ask(&script, &go));
            std::fs::read(&window).unwrap();
            go.stop();
            assert!(waiting.join().unwrap().is_err());
        });
        std::fs::write(&answer, "\n").unwrap();
    }

    #[test]
    fn a_refused_place_does_not_look_like_refused_memory() {
        let refused = |_: &mut Sparse| Err(io::ErrorKind::PermissionDenied.into());
        let dir = tempfile::tempdir().unwrap();
        let error = store(&dir.path().join("a"), 0, refused).unwrap_err();
        assert!(explain(&error).contains("write this file"));
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    }

    #[test]
    fn a_stopped_dump_leaves_nothing_behind() {
        let id = ProcessId::current(std::process::id()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let stop = Stop::default();
        stop.stop();
        let error = write(id, &dir.path().join("a.core"), &stop).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
        let other = ProcessId::current(1).unwrap().with_pid(id.pid);
        assert!(size(other).is_err(), "another process with this number");
    }

    #[test]
    fn only_memory_that_is_in_no_file() {
        for (line, expected) in [
            ("rw-p 00000000 00:00 0 ", Some(Wanted::Used)),
            ("rw-p 00000000 00:00 0 [heap]", Some(Wanted::Used)),
            (
                "rw-s 00000000 00:01 5 /memfd:x (deleted)",
                Some(Wanted::Used),
            ),
            ("rw-p 00000000 08:01 5 /usr/lib/a.so", Some(Wanted::Changed)),
            ("r--p 00000000 08:01 5 /usr/lib/a.so", Some(Wanted::Changed)),
            ("---p 00000000 00:00 0 ", None),
            ("r--p 00000000 00:00 0 [vvar]", None),
            ("rw-s 00000000 08:01 5 /home/a/film", None),
            ("rw-s 00000000 00:05 5 /dev/dri/card0", None),
        ] {
            let mapping = &maps(&format!("1000-2000 {line}"))[0];
            assert_eq!(wanted(mapping), expected, "{line}");
        }
    }

    #[test]
    fn a_program_that_ends_meanwhile_gives_no_file() {
        let mut child = Command::new("cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        // Its answer shows that it has really started. Before that it shares the memory of this test.
        child.stdin.as_mut().unwrap().write_all(b"a").unwrap();
        let output = child.stdout.as_mut().unwrap();
        output.read_exact(&mut [0]).unwrap();
        let id = ProcessId::current(child.id()).unwrap();
        let stop = Stop::default();
        let memory = Memory::open(id, &stop).unwrap();
        child.kill().unwrap();
        child.wait().unwrap();
        let mut file = tempfile::tempfile().unwrap();
        assert!(copy(&memory, &mut file, &stop).is_err());
        let empty = Memory {
            parts: Vec::new(),
            ..memory
        };
        assert!(copy(&empty, &mut file, &stop).is_err());
        assert!(size(id).unwrap_err().contains("has ended"));
    }

    #[test]
    fn memory_that_was_given_back_becomes_zeros() {
        #[derive(Default)]
        struct Holes(AtomicBool);
        impl FileExt for Holes {
            fn read_at(&self, buffer: &mut [u8], at: u64) -> io::Result<usize> {
                if (10..20).contains(&at) {
                    return Err(io::ErrorKind::Other.into());
                }
                // Every second time something comes in between.
                if !self.0.fetch_xor(true, Ordering::Relaxed) {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                buffer[0] = 7;
                Ok(1)
            }
            fn write_at(&self, _: &[u8], _: u64) -> io::Result<usize> {
                Err(io::ErrorKind::Unsupported.into())
            }
        }
        let mut piece = [1; 25];
        read(&Holes::default(), 5, &mut piece, 10).unwrap();
        let expected = |place: usize| if (5..15).contains(&place) { 0 } else { 7 };
        assert_eq!(piece, std::array::from_fn(expected));
    }

    #[test]
    fn only_too_many_pieces_are_joined() {
        let few = vec![part(0, 10, 1), part(20, 30, 1)];
        assert_eq!(join(few.clone()), few);
        let many = |number: u64| part(number * 20, number * 20 + 10, 1);
        let mut runs: Vec<_> = (0..100_000).map(many).collect();
        // Something that nobody wants can lie before the next area.
        runs.push(part(2_000_010, 2_000_020, 2));
        let joined = [part(0, 1_999_990, 1), part(2_000_010, 2_000_020, 2)];
        assert_eq!(join(runs), joined);
        let far = (0..100_000).map(|n| part(n * 2 * PIECE, n * 2 * PIECE + 1, 1));
        assert!(join(far.collect()).len() <= MOST_PARTS);
    }

    #[test]
    fn neighbours_of_the_same_kind_are_one_area() {
        let text = "\
1000-2000 rw-p 00000000 00:00 0 
2000-3000 rw-p 00000000 00:00 0 [anon:x]
3000-4000 r--p 00000000 00:00 0 
4000-5000 ---p 00000000 00:00 0 
5000-6000 r--p 00000000 00:00 0 
6000-7000 r--p 00000000 08:01 5 /usr/lib/a.so
";
        let mappings = maps(text);
        let numbers: Vec<_> = areas(&mappings).iter().map(|area| area.0).collect();
        assert_eq!(numbers, [0, 0, 1, 2, 3]);
    }
}
