//! What each program has used on each of the last days, written by the background process: one file
//! for each day, only on this computer.
//!
//! Only names and sums are kept, never commands, files or window titles.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use jiff::civil::Date;
use jiff::{Timestamp, ToSpan, ZonedDateTime};
use serde_json::{Value, json};
use sysmon_sensors::{Process, Snapshot};

use crate::apps::Apps;
use crate::archive::{DAYS, read_own};
use crate::background::STANDBY;

const PREFIX: &str = "programs-";
const ENDING: &str = ".json";
/// The file is written again after this time.
const WRITE: Duration = Duration::from_secs(60);
/// Written at every deletion, so that the background process forgets what it has not written yet.
const DELETED: &str = "deleted";

/// What tells programs apart. Which app it belongs to is found out later, by the window.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Key {
    /// The desktop's name for the app.
    app: Option<String>,
    name: String,
    own: bool,
    runner: bool,
}

impl Key {
    fn of(process: &Process) -> Self {
        Self {
            app: process.app.clone(),
            name: process.name.clone(),
            own: process.own,
            runner: process.runner,
        }
    }
}

/// What was used since the start of the day.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Amounts {
    /// Seconds of work of one core.
    pub(crate) cpu: f64,
    /// Bytes read from and written to disks. Only known for the user's own programs.
    pub(crate) disk: Option<f64>,
    /// Seconds that it was open.
    pub(crate) open: f64,
}

impl Amounts {
    /// Both at the same time, so the longer one says how long they were open.
    fn beside(self, other: Self) -> Self {
        Self {
            open: self.open.max(other.open),
            ..self.after(other)
        }
    }

    /// Both one after the other.
    fn after(self, other: Self) -> Self {
        let disk = self.disk.into_iter().chain(other.disk);
        Self {
            cpu: self.cpu + other.cpu,
            disk: disk.reduce(|a, b| a + b),
            open: self.open + other.open,
        }
    }

    /// So little that it only makes the list long.
    fn is_little(self) -> bool {
        self.cpu < 1.0 && self.disk.unwrap_or(0.0) < 1e6
    }
}

/// The programs of one day.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Day(HashMap<Key, Amounts>);

impl Day {
    /// Broken entries are skipped.
    fn read(text: &str) -> Self {
        let json: Value = serde_json::from_str(text).unwrap_or_default();
        let entry = |entry: &Value| {
            // No computer does more in a day. Bigger ones could not even be shown as a time.
            let possible = 0.0..=1e15;
            let number = |name: &str| entry[name].as_f64().filter(|n| possible.contains(n));
            let key = Key {
                app: entry["app"].as_str().map(str::to_owned),
                name: entry["name"].as_str()?.to_owned(),
                own: entry["own"] == true,
                runner: entry["runner"] == true,
            };
            let amounts = Amounts {
                cpu: number("cpu")?,
                disk: number("disk"),
                open: number("open")?,
            };
            Some((key, amounts))
        };
        let entries = json["programs"].as_array().into_iter().flatten();
        Self(entries.filter_map(entry).collect())
    }

    fn text(&self) -> String {
        let entry = |(key, amounts): (&Key, &Amounts)| {
            json!({
                "app": key.app,
                "name": key.name,
                "own": key.own,
                "runner": key.runner,
                "cpu": amounts.cpu.round(),
                "disk": amounts.disk.map(f64::round),
                "open": amounts.open.round(),
            })
        };
        let entries = self.0.iter().filter(|(_, amounts)| !amounts.is_little());
        let entries: Vec<_> = entries.map(entry).collect();
        json!({ "programs": entries }).to_string()
    }

    fn add(&mut self, processes: &[Process], cores: usize, elapsed: Duration) {
        let seconds = elapsed.as_secs_f64();
        let mut now: HashMap<Key, Amounts> = HashMap::new();
        for process in processes {
            let load = f64::from(process.load.unwrap_or(0.0));
            let amounts = Amounts {
                cpu: load / 100.0 * cores as f64 * seconds,
                disk: process.disk.map(|speed| speed * seconds),
                open: seconds,
            };
            let all = now.entry(Key::of(process)).or_default();
            *all = all.beside(amounts);
        }
        let apps = now.keys().filter(|key| key.app.is_some());
        let apps: HashSet<_> = apps.map(|key| key.name.clone()).collect();
        for (key, mut amounts) in now {
            // The same program, once from the menu and once from somewhere else. The time counts only
            // for the first one, so that both can be added up later.
            if key.app.is_none() && apps.contains(&key.name) {
                amounts.open = 0.0;
            }
            let all = self.0.entry(key).or_default();
            *all = all.after(amounts);
        }
    }
}

fn file(folder: &Path, day: Date) -> PathBuf {
    folder.join(format!("{PREFIX}{day}{ENDING}"))
}

/// The files with their days. Anything else is left alone.
fn files(folder: &Path) -> Vec<(Date, PathBuf)> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let day = |entry: fs::DirEntry| {
        let name = entry.file_name();
        let name = name.to_str()?.strip_prefix(PREFIX)?;
        let day = name.strip_suffix(ENDING)?.parse().ok()?;
        Some((day, entry.path()))
    };
    entries.filter_map(day).collect()
}

/// The day where the user is.
pub(crate) fn today() -> Date {
    ZonedDateTime::now().date()
}

/// The first day of a time that ends today.
fn first_day(today: Date, days: i64) -> Date {
    today.saturating_sub((days - 1).days())
}

/// Writes a file in one step, so that nobody ever reads half of it. A link there is replaced.
fn replace(file: &Path, text: &str) -> io::Result<()> {
    let folder = file.parent().unwrap_or(Path::new("/"));
    let mut new = tempfile::NamedTempFile::new_in(folder)?;
    new.write_all(text.as_bytes())?;
    new.persist(file)?;
    Ok(())
}

/// Deletes all of these files. They belong to SysMon, not to the user.
pub(crate) fn delete(folder: &Path) -> io::Result<()> {
    if folder.exists() {
        // Different each time. This comes first, so that nothing is written again in between.
        replace(&folder.join(DELETED), &Timestamp::now().to_string())?;
    }
    remove(files(folder))
}

/// The last deletion, or nothing if there was none.
pub(crate) fn deletion(folder: &Path) -> Option<String> {
    read_own(&folder.join(DELETED))
}

/// Deletes the files that are older than `DAYS`.
pub(crate) fn delete_old(folder: &Path, today: Date) -> io::Result<()> {
    let mut old = files(folder);
    old.retain(|(day, _)| *day < first_day(today, DAYS));
    remove(old)
}

fn remove(files: Vec<(Date, PathBuf)>) -> io::Result<()> {
    files
        .into_iter()
        .try_for_each(|(_, path)| match fs::remove_file(path) {
            // The window and the program in the background may do this at the same time.
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        })
}

/// All days that were kept.
pub(crate) fn load(folder: &Path) -> Vec<(Date, Day)> {
    let read = |(day, path): (Date, PathBuf)| Some((day, Day::read(&read_own(&path)?)));
    files(folder).into_iter().filter_map(read).collect()
}

/// What a program has used on some days together.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Line {
    pub(crate) name: String,
    /// The app in the menu, if it is one.
    pub(crate) app: Option<String>,
    /// Whether it belongs to the user.
    pub(crate) own: bool,
    pub(crate) amounts: Amounts,
}

/// The programs of the last `count` days, those with the most work first.
pub(crate) fn lines(days: &[(Date, Day)], apps: &Apps, today: Date, count: i64) -> Vec<Line> {
    let mut all: HashMap<(Option<String>, String, bool), Amounts> = HashMap::new();
    let wanted = first_day(today, count)..=today;
    for (_, day) in days.iter().filter(|(day, _)| wanted.contains(day)) {
        let mut programs: HashMap<_, Amounts> = HashMap::new();
        for (key, amounts) in &day.0 {
            let mut amounts = *amounts;
            if key.app.is_some() {
                // The time when it was open, but not started from the menu.
                let other = Key {
                    app: None,
                    ..key.clone()
                };
                amounts.open += day.0.get(&other).map_or(0.0, |other| other.open);
            }
            let app = key
                .own
                .then(|| apps.find(key.app.as_deref(), &key.name, key.runner));
            let app = app.flatten().map(str::to_owned);
            let known = app.as_deref().and_then(|id| apps.get(id));
            let name = known.map_or(&key.name, |app| &app.name).clone();
            let program = programs.entry((app, name, key.own)).or_default();
            *program = program.beside(amounts);
        }
        for (key, amounts) in programs {
            let program = all.entry(key).or_default();
            *program = program.after(amounts);
        }
    }
    let line = |((app, name, own), amounts)| Line {
        name,
        app,
        own,
        amounts,
    };
    let mut lines: Vec<_> = all.into_iter().map(line).collect();
    lines.sort_by(|a, b| {
        let cpu = b.amounts.cpu.total_cmp(&a.amounts.cpu);
        cpu.then_with(|| (&a.name, a.own).cmp(&(&b.name, b.own)))
    });
    lines
}

/// Adds up what the programs use and writes it from time to time.
pub(crate) struct Usage {
    folder: PathBuf,
    date: Date,
    day: Day,
    /// Days that are over, but could not be written yet. The oldest first.
    waiting: VecDeque<(Date, Day)>,
    /// The time of the last sample.
    last: Option<Duration>,
    /// The time of the last writing, or of the start.
    written: Option<Duration>,
    /// Whether there is a file for this day.
    has_file: bool,
    /// The deletion that was noticed last.
    deletion: Option<String>,
    /// Why the last writing failed, if it did.
    problem: Option<String>,
}

impl Usage {
    /// Goes on with what was written today.
    pub(crate) fn new(folder: PathBuf, today: Date) -> Self {
        let mut usage = Self {
            folder,
            date: today,
            day: Day::default(),
            waiting: VecDeque::new(),
            last: None,
            written: None,
            has_file: false,
            deletion: None,
            problem: None,
        };
        usage.deletion = deletion(&usage.folder);
        usage.open(today);
        usage
    }

    fn open(&mut self, today: Date) {
        let text = read_own(&file(&self.folder, today));
        self.has_file = text.is_some();
        self.day = Day::read(&text.unwrap_or_default());
        self.date = today;
    }

    pub(crate) fn add(&mut self, today: Date, snapshot: &Snapshot) -> io::Result<()> {
        self.notice_deletion();
        let now = snapshot.time;
        let mut result = Ok(());
        if today != self.date {
            result = self.finish();
            if result.is_err() {
                let day = std::mem::take(&mut self.day);
                self.waiting.push_back((self.date, day));
                if self.waiting.len() > DAYS as usize {
                    self.waiting.pop_front();
                }
            }
            self.open(today);
            self.written = Some(now);
        }
        if let Some(last) = self.last.replace(now) {
            let elapsed = now.saturating_sub(last);
            if elapsed <= STANDBY {
                let cores = snapshot.cpu.cores.len();
                self.day.add(&snapshot.processes, cores, elapsed);
            }
        }
        let written = *self.written.get_or_insert(now);
        if now.saturating_sub(written) >= WRITE {
            self.written = Some(now);
            result = result.and(self.finish());
        }
        result
    }

    /// What the user has deleted must not come back.
    fn notice_deletion(&mut self) {
        let deletion = deletion(&self.folder);
        if deletion != self.deletion {
            self.deletion = deletion;
            self.day = Day::default();
            self.waiting.clear();
            self.has_file = false;
        }
    }

    /// Writes what is there. What cannot be written stays for the next time.
    pub(crate) fn finish(&mut self) -> io::Result<()> {
        let result = self.write_all();
        self.problem = result.as_ref().err().map(io::Error::to_string);
        result
    }

    /// Why the last writing failed, if it did.
    pub(crate) fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    fn write_all(&mut self) -> io::Result<()> {
        self.notice_deletion();
        fs::create_dir_all(&self.folder)?;
        if !self.has_file {
            delete_old(&self.folder, self.date)?;
        }
        while let Some((date, day)) = self.waiting.front() {
            self.write(*date, day)?;
            self.waiting.pop_front();
        }
        self.write(self.date, &self.day)?;
        self.has_file = true;
        Ok(())
    }

    fn write(&self, date: Date, day: &Day) -> io::Result<()> {
        replace(&file(&self.folder, date), &day.text())
    }
}

#[cfg(test)]
impl Day {
    /// Own programs with their hours of work, bytes and hours that they were open.
    pub(crate) fn with(programs: &[(&str, f64, Option<f64>, f64)]) -> Self {
        let entry = |(name, cpu, disk, open): &(&str, f64, Option<f64>, f64)| {
            let key = Key {
                app: None,
                name: (*name).to_owned(),
                own: disk.is_some(),
                runner: false,
            };
            let amounts = Amounts {
                cpu: cpu * 3600.0,
                disk: *disk,
                open: open * 3600.0,
            };
            (key, amounts)
        };
        Self(programs.iter().map(entry).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;
    use sysmon_sensors::{Core, Cpu, ProcessId};

    fn process(pid: u32, name: &str, app: Option<&str>, load: f32) -> Process {
        Process {
            id: ProcessId::current(std::process::id())
                .unwrap()
                .with_pid(pid),
            parent: 1,
            paused: false,
            nice: 0,
            user: Some(1000),
            memory: None,
            swap: None,
            gpu: Vec::new(),
            gpu_memory: None,
            runner: false,
            name: name.into(),
            app: app.map(str::to_owned),
            load: Some(load),
            disk: Some(1e6),
            own: true,
        }
    }

    /// With four cores.
    fn sample(second: u64, processes: &[Process]) -> Snapshot {
        Snapshot {
            time: Duration::from_secs(second),
            cpu: Cpu {
                cores: (0..4)
                    .map(|number| Core {
                        number,
                        load: None,
                        mhz: None,
                    })
                    .collect(),
                ..Cpu::default()
            },
            processes: processes.to_vec(),
            ..Snapshot::default()
        }
    }

    const TODAY: Date = date(2026, 12, 27);

    #[test]
    fn adds_up_and_goes_on_after_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        // Two processes of the same app. A quarter of the whole processor is one core.
        let processes = [
            process(1, "web", Some("web.app"), 25.0),
            process(2, "web", Some("web.app"), 0.0),
            process(3, "idle", None, 0.0),
        ];
        let mut idle = processes[2].clone();
        idle.disk = None;
        let processes = [processes[0].clone(), processes[1].clone(), idle];
        let mut usage = Usage::new(dir.path().into(), TODAY);
        usage.add(TODAY, &sample(10, &processes)).unwrap();
        usage.add(TODAY, &sample(20, &processes)).unwrap();
        assert_eq!(load(dir.path()), [], "not written all the time");
        usage.finish().unwrap();
        let mut usage = Usage::new(dir.path().into(), TODAY);
        usage.add(TODAY, &sample(30, &processes)).unwrap();
        // Standby does not count.
        usage.add(TODAY, &sample(400, &processes)).unwrap();

        let days = load(dir.path());
        assert_eq!(days.len(), 1, "written after a while");
        let apps = Apps::with("web.app", "other", "Web Browser");
        let lines = lines(&days, &apps, TODAY, 1);
        assert_eq!(lines.len(), 1, "without those that did nothing");
        assert_eq!(lines[0].name, "Web Browser");
        let expected = Amounts {
            cpu: 10.0,
            disk: Some(20e6),
            open: 10.0,
        };
        assert_eq!(lines[0].amounts, expected);
    }

    #[test]
    fn what_was_deleted_does_not_come_back() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("values-1.jsonl"), "").unwrap();
        let mut usage = Usage::new(dir.path().into(), TODAY);
        let processes = [process(1, "web", None, 100.0)];
        usage.add(TODAY, &sample(10, &processes)).unwrap();
        usage.add(TODAY, &sample(20, &processes)).unwrap();
        usage.finish().unwrap();
        delete(dir.path()).unwrap();
        assert!(dir.path().join("values-1.jsonl").exists(), "only its own");
        usage.finish().unwrap();
        let empty = [(TODAY, Day::default())];
        assert_eq!(load(dir.path()), empty);
        usage.add(TODAY, &sample(30, &processes)).unwrap();
        usage.finish().unwrap();
        let days = load(dir.path());
        let lines = lines(&days, &Apps::default(), TODAY, 1);
        assert_eq!(lines[0].amounts.cpu, 40.0, "only what came later");
    }

    #[test]
    fn a_deletion_never_changes_the_target_of_a_link() {
        let dir = tempfile::tempdir().unwrap();
        let other = dir.path().join("a file of the user");
        fs::write(&other, "mine").unwrap();
        let folder = dir.path().join("history");
        fs::create_dir(&folder).unwrap();
        std::os::unix::fs::symlink(&other, folder.join(DELETED)).unwrap();
        assert_eq!(deletion(&folder), None);
        delete(&folder).unwrap();
        assert_eq!(fs::read_to_string(&other).unwrap(), "mine");
        assert!(deletion(&folder).is_some());
    }

    #[test]
    fn a_deletion_counts_before_anything_was_written() {
        let dir = tempfile::tempdir().unwrap();
        let mut usage = Usage::new(dir.path().into(), TODAY);
        let processes = [process(1, "web", None, 100.0)];
        usage.add(TODAY, &sample(10, &processes)).unwrap();
        usage.add(TODAY, &sample(20, &processes)).unwrap();
        delete(dir.path()).unwrap();
        // What comes after it counts.
        usage.add(TODAY, &sample(25, &processes)).unwrap();
        usage.finish().unwrap();
        let lines = lines(&load(dir.path()), &Apps::default(), TODAY, 1);
        assert_eq!(lines[0].amounts.cpu, 20.0);
    }

    #[test]
    fn the_time_that_a_program_was_open() {
        let apps = Apps::with("web.app", "web", "Web Browser");
        let menu = process(1, "web", Some("web.app"), 50.0);
        let terminal = process(2, "web", None, 50.0);
        let mut day = Day::default();
        let ten = Duration::from_secs(10);
        day.add(std::slice::from_ref(&menu), 4, ten);
        day.add(std::slice::from_ref(&terminal), 4, ten);
        day.add(&[menu, terminal], 4, ten);
        let lines = lines(&[(TODAY, day)], &apps, TODAY, 1);
        assert_eq!(lines.len(), 1);
        assert_eq!((lines[0].amounts.open, lines[0].amounts.cpu), (30.0, 80.0));
    }

    #[test]
    fn every_day_has_its_file_and_old_ones_go() {
        let dir = tempfile::tempdir().unwrap();
        for day in [date(2026, 11, 27), date(2026, 11, 28)] {
            fs::write(file(dir.path(), day), "{}").unwrap();
        }
        let mut usage = Usage::new(dir.path().into(), TODAY);
        let processes = [process(1, "web", None, 100.0)];
        usage.add(TODAY, &sample(10, &processes)).unwrap();
        usage.add(TODAY, &sample(20, &processes)).unwrap();
        let tomorrow = TODAY.tomorrow().unwrap();
        usage.add(tomorrow, &sample(30, &processes)).unwrap();
        usage.finish().unwrap();
        let mut days: Vec<_> = load(dir.path()).into_iter().map(|(day, _)| day).collect();
        days.sort_unstable();
        assert_eq!(days, [TODAY, tomorrow]);
    }

    #[test]
    fn a_day_that_cannot_be_written_waits() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("history");
        let mut usage = Usage::new(folder.clone(), TODAY);
        // No folder can be made where a file is.
        fs::write(&folder, "").unwrap();
        let processes = [process(1, "web", None, 100.0)];
        usage.add(TODAY, &sample(10, &processes)).unwrap();
        usage.add(TODAY, &sample(20, &processes)).unwrap();
        let tomorrow = TODAY.tomorrow().unwrap();
        assert!(usage.add(tomorrow, &sample(30, &processes)).is_err());
        assert!(usage.problem().is_some());
        fs::remove_file(&folder).unwrap();
        usage.finish().unwrap();
        assert!(usage.problem().is_none());
        let mut days = load(&folder);
        days.sort_by_key(|(day, _)| *day);
        let open = |(day, _): &(Date, Day)| {
            let lines = lines(&days, &Apps::default(), *day, 1);
            (*day, lines[0].amounts.open)
        };
        let open: Vec<_> = days.iter().map(open).collect();
        assert_eq!(open, [(TODAY, 10.0), (tomorrow, 10.0)]);
    }

    #[test]
    fn only_the_wanted_days_count() {
        let day = |hours| Day::with(&[("web", hours, Some(0.0), hours)]);
        let days = [
            (TODAY, day(1.0)),
            (date(2026, 12, 21), day(2.0)),
            (date(2026, 12, 20), day(4.0)),
        ];
        let hours = |count| {
            let lines = lines(&days, &Apps::default(), TODAY, count);
            lines[0].amounts.cpu / 3600.0
        };
        assert_eq!((hours(1), hours(7), hours(30)), (1.0, 3.0, 7.0));
        assert_eq!(Day::read("broken"), Day::default());
    }

    #[test]
    fn forged_files_do_no_harm() {
        let dir = tempfile::tempdir().unwrap();
        let day: Date = "2027-01-02".parse().unwrap();
        for name in ["-9999-01-01", "9999-12-31", "2027-01-02"] {
            let text = r#"{"programs": [
                {"name": "a", "cpu": 1e308, "disk": 1e308, "open": 1e308},
                {"name": "a", "app": "x", "cpu": 1e308, "disk": 1e308, "open": 1e308},
                {"name": "", "cpu": -5, "open": 1}, 7, {"name": 3}]}"#;
            fs::write(dir.path().join(format!("{PREFIX}{name}{ENDING}")), text).unwrap();
        }
        let days = load(dir.path());
        for count in [1, 7, DAYS] {
            for line in lines(&days, &Apps::default(), day, count) {
                crate::format::bytes(line.amounts.disk.unwrap() as u64);
                crate::format::long(Duration::from_secs_f64(line.amounts.open));
            }
        }
        delete_old(dir.path(), day).unwrap();
    }
}
