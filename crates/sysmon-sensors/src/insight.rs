//! What a few processes do inside: their threads and the libraries that they have loaded. Only read
//! while an expert looks at it.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rustix::time::{ClockId, clock_gettime};

use crate::parse;
use crate::process::ProcessId;
use crate::reader::{entries, file_name};

/// The inside of some processes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Insight {
    /// Threads of all of them. The first one is the main thread of the oldest process.
    pub threads: Vec<Thread>,
    /// Libraries of all of them.
    pub libraries: BTreeSet<Library>,
    /// Whether Linux did not tell the libraries of some.
    pub hidden: bool,
    /// Time since the start of the computer.
    time: Duration,
}

/// A part of a program that runs beside the others.
#[derive(Debug, Clone, PartialEq)]
pub struct Thread {
    /// Its number.
    pub id: u32,
    /// Name, cut after 15 bytes.
    pub name: String,
    /// How long it has used the processor since it was started.
    pub used: Duration,
    /// Load in percent of one core since the last look.
    pub load: Option<f32>,
    /// The letter that Linux has for what it does: `R` for running, `S` for waiting and so on.
    pub state: char,
    /// The part of Linux in which it waits, if Linux tells that.
    pub waits_in: Option<String>,
}

/// A file with program code that others use.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Library {
    /// Where it is, or was.
    pub path: PathBuf,
    /// Whether the file was replaced or removed since. The program still uses the old one.
    pub replaced: bool,
}

impl Insight {
    /// Reads it. This can take some milliseconds for programs with many threads.
    pub fn read(ids: &[ProcessId]) -> Self {
        let time = clock_gettime(ClockId::Boottime);
        let mut insight = Self {
            time: time.try_into().unwrap_or_default(),
            ..Self::default()
        };
        let mut ids: Vec<_> = ids
            .iter()
            .filter(|id| ProcessId::current(id.pid) == Some(**id))
            .collect();
        ids.sort_by_key(|id| (id.started, id.pid));
        for id in ids {
            let folder = Path::new("/proc").join(id.pid.to_string());
            let tasks = entries(&folder.join("task"));
            let mut threads: Vec<_> = tasks.iter().filter_map(|task| thread(task)).collect();
            threads.sort_by_key(|thread| (thread.id != id.pid, thread.id));
            insight.threads.extend(threads);
            let maps = fs::read(folder.join("maps"));
            let Ok(maps) = maps else {
                insight.hidden = true;
                continue;
            };
            let program = fs::read_link(folder.join("exe")).ok();
            let program = program.as_deref().map(library);
            let maps = parse::maps(&String::from_utf8_lossy(&maps));
            let code = maps.iter().filter(|part| part.execute);
            let files = code.filter(|part| part.path.starts_with('/'));
            let files = files.map(|part| library(Path::new(&part.path)));
            let others = files.filter(|file| Some(file) != program.as_ref());
            insight.libraries.extend(others);
        }
        insight
    }

    /// Finds out the load of the threads since an earlier look.
    pub fn compare(&mut self, before: &Self) {
        let passed = self.time.saturating_sub(before.time).as_secs_f32();
        if passed <= 0.0 {
            return;
        }
        let before: HashMap<_, _> = before.threads.iter().map(|t| (t.id, t.used)).collect();
        for thread in &mut self.threads {
            // Less than before means another thread with the same number.
            let used = before.get(&thread.id).copied();
            let used = used.and_then(|used| thread.used.checked_sub(used));
            thread.load = used.map(|used| used.as_secs_f32() / passed * 100.0);
        }
    }
}

fn thread(folder: &Path) -> Option<Thread> {
    let stat = fs::read(folder.join("stat")).ok()?;
    let stat = parse::process_stat(&String::from_utf8_lossy(&stat))?;
    let ticks = rustix::param::clock_ticks_per_second() as f64;
    let waits_in = fs::read_to_string(folder.join("wchan")).unwrap_or_default();
    Some(Thread {
        id: file_name(folder).parse().ok()?,
        name: stat.name,
        used: Duration::from_secs_f64(stat.ticks as f64 / ticks),
        load: None,
        state: stat.state,
        // Linux writes 0 if it is not waiting, or if it does not want to tell.
        waits_in: Some(waits_in.trim().to_owned())
            .filter(|name| !matches!(name.as_str(), "" | "0")),
    })
}

fn library(path: &Path) -> Library {
    let text = path.to_string_lossy();
    match text.strip_suffix(" (deleted)") {
        Some(old) => Library {
            path: old.into(),
            replaced: true,
        },
        None => Library {
            path: path.into(),
            replaced: false,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_inside_of_this_test_itself() {
        let id = ProcessId::current(std::process::id()).unwrap();
        let mut insight = Insight::read(&[id]);
        assert_eq!(insight.threads[0].id, id.pid, "the main thread is first");
        assert!(insight.threads.len() > 1 && !insight.hidden);
        let has = |part: &str| {
            let mut paths = insight.libraries.iter().map(|library| &library.path);
            paths.any(|path| path.to_string_lossy().contains(part))
        };
        assert!(has("libc.so"));
        let program = std::env::current_exe().unwrap();
        assert!(!has(&program.to_string_lossy()));

        let mut before = insight.clone();
        assert!(insight.threads.iter().all(|thread| thread.load.is_none()));
        insight.compare(&before);
        assert!(insight.threads[0].load.is_none(), "no time has passed");
        before.time -= Duration::from_secs(2);
        before.threads.truncate(1);
        insight.threads[0].used = before.threads[0].used + Duration::from_secs(1);
        insight.compare(&before);
        assert_eq!(insight.threads[0].load, Some(50.0));
        assert_eq!(insight.threads[1].load, None, "a new one");

        let other = ProcessId { started: 1, ..id };
        assert!(Insight::read(&[other]).threads.is_empty());
    }

    #[test]
    fn a_replaced_library_is_recognised() {
        let old = library(Path::new("/usr/lib/a.so (deleted)"));
        assert!(old.replaced && old.path == Path::new("/usr/lib/a.so"));
        assert!(!library(Path::new("/usr/lib/a.so")).replaced);
    }
}
