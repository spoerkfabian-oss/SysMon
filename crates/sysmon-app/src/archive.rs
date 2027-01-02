//! The values of the last days, written by the background process: one line for each minute, in
//! one file for each day.
//!
//! Every line is JSON. A line with `columns` tells what the numbers in the next lines mean.

use std::collections::{HashMap, VecDeque};
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use rustix::fs::OFlags;
use serde_json::{Value, json};

use crate::table::{Column, Measured, Table};
use crate::usage::deletion;

const MINUTE: i64 = 60;
const DAY: i64 = 24 * 60 * MINUTE;
/// Older files are deleted.
pub(crate) const DAYS: i64 = 30;
/// So many minutes wait at most if they cannot be written.
const MOST_WAITING: usize = 24 * 60;
/// No file of SysMon is nearly as big: a day has about a megabyte.
const MOST_BYTES: u64 = 64 * 1024 * 1024;
const PREFIX: &str = "values-";
const ENDING: &str = ".jsonl";

/// Where the files are, or nothing if there is no home folder.
pub(crate) fn folder() -> Option<PathBuf> {
    let folder = |name| std::env::var_os(name).map(PathBuf::from);
    let folder = |name| folder(name).filter(|folder| folder.is_absolute());
    let data = folder("XDG_DATA_HOME").or_else(|| Some(folder("HOME")?.join(".local/share")))?;
    Some(data.join("sysmon-desktop/history"))
}

fn file(folder: &Path, day: i64) -> PathBuf {
    folder.join(format!("{PREFIX}{day}{ENDING}"))
}

/// The files of the archive with their days, counted from 1970. Anything else is left alone.
fn files(folder: &Path) -> Vec<(i64, PathBuf)> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let day = |entry: fs::DirEntry| {
        let name = entry.file_name();
        let name = name.to_str()?.strip_prefix(PREFIX)?;
        let day = name.strip_suffix(ENDING)?.parse().ok()?;
        Some((day, entry.path()))
    };
    entries.filter_map(day).collect()
}

/// Reads a file that SysMon has written. Links, anything that is no usual file and far too big ones
/// are not from SysMon and count as unreadable.
pub(crate) fn read_own(path: &Path) -> Option<String> {
    let facts = fs::symlink_metadata(path).ok()?;
    let text = (facts.is_file() && facts.len() <= MOST_BYTES).then(|| fs::read(path).ok())??;
    Some(String::from_utf8_lossy(&text).into_owned())
}

/// Deletes all files of the archive. They belong to SysMon, not to the user.
pub(crate) fn delete(folder: &Path) -> io::Result<()> {
    files(folder)
        .into_iter()
        .try_for_each(|(_, path)| fs::remove_file(path))
}

/// Deletes the files that are older than `DAYS`.
pub(crate) fn delete_old(folder: &Path, now: i64) -> io::Result<()> {
    let last = now.div_euclid(DAY) - DAYS;
    let old = files(folder).into_iter().filter(|(day, _)| *day <= last);
    old.into_iter()
        .try_for_each(|(_, path)| match fs::remove_file(path) {
            // The window and the program in the background may do this at the same time.
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        })
}

/// The values since this time.
pub(crate) fn load(folder: &Path, since: i64) -> Table {
    let mut table = Table::default();
    let mut files = files(folder);
    files.retain(|(day, _)| *day >= since.div_euclid(DAY));
    files.sort_unstable();
    for (_, path) in files {
        read(&read_own(&path).unwrap_or_default(), since, &mut table);
    }
    // The clock of the computer may have been changed.
    table.sort();
    table
}

/// Broken lines are skipped, for example the last one after a power failure.
fn read(text: &str, since: i64, table: &mut Table) {
    let mut columns: Vec<Column> = Vec::new();
    for line in text.lines() {
        let Ok(line) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if let Some(new) = line["columns"].as_array() {
            let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
            let column = |pair: &Value| Column {
                key: text(&pair[0]),
                title: text(&pair[1]),
            };
            columns = new.iter().map(column).collect();
        } else if let (Some(time), Some(values)) =
            (line["time"].as_i64(), line["values"].as_array())
            && time >= since
            // Else it is no moment in any calendar.
            && Timestamp::from_second(time).is_ok()
            && values.len() == columns.len()
        {
            let values = values.iter().map(|v| v.as_f64().map(|v| v as f32));
            table.add(time, columns.iter().cloned().zip(values).collect());
        }
    }
}

/// Collects values and writes the average of every minute.
pub(crate) struct Archive {
    folder: PathBuf,
    /// The minute that is collected, counted from 1970.
    minute: i64,
    columns: Vec<Column>,
    /// For each column the sum and the count of its values.
    sums: Vec<(f64, u32)>,
    places: HashMap<String, usize>,
    /// Minutes that are over, but not written yet. The oldest first.
    waiting: VecDeque<Minute>,
    /// The deletion that was noticed last.
    deletion: Option<String>,
    /// The file and the columns that were written last.
    written: Option<(PathBuf, Vec<Column>)>,
    /// Why the last writing failed, if it did.
    problem: Option<String>,
}

/// The averages of one minute.
struct Minute {
    /// Seconds since 1970.
    time: i64,
    columns: Vec<Column>,
    values: Vec<Option<f64>>,
}

impl Archive {
    pub(crate) fn new(folder: PathBuf) -> Self {
        Self {
            deletion: deletion(&folder),
            waiting: VecDeque::new(),
            folder,
            minute: 0,
            columns: Vec::new(),
            sums: Vec::new(),
            places: HashMap::new(),
            written: None,
            problem: None,
        }
    }

    /// Adds values. Writes the minute before if a new one has begun.
    pub(crate) fn add(&mut self, now: i64, measured: Measured) -> io::Result<()> {
        let minute = now.div_euclid(MINUTE);
        let result = if minute == self.minute {
            Ok(())
        } else {
            self.finish()
        };
        self.minute = minute;
        for (column, value) in measured {
            let place = *self.places.entry(column.key.clone()).or_insert_with(|| {
                self.columns.push(column);
                self.sums.push((0.0, 0));
                self.columns.len() - 1
            });
            if let Some(value) = value {
                let (sum, count) = &mut self.sums[place];
                *sum += f64::from(value);
                *count += 1;
            }
        }
        result
    }

    /// Writes what is there. What cannot be written waits for the next time.
    pub(crate) fn finish(&mut self) -> io::Result<()> {
        self.places.clear();
        let columns = std::mem::take(&mut self.columns);
        let sums = std::mem::take(&mut self.sums);
        // What the user has deleted must not come back.
        let deletion = deletion(&self.folder);
        if deletion != self.deletion {
            self.deletion = deletion;
            self.waiting.clear();
        }
        if sums.iter().any(|(_, count)| *count > 0) {
            let average = |(sum, count): (f64, u32)| {
                let average = sum / f64::from(count);
                (count > 0).then(|| (average * 1000.0).round() / 1000.0)
            };
            self.waiting.push_back(Minute {
                time: self.minute * MINUTE,
                columns,
                values: sums.into_iter().map(average).collect(),
            });
        }
        if self.waiting.len() > MOST_WAITING {
            self.waiting.pop_front();
        }
        self.problem = None;
        while let Some(minute) = self.waiting.pop_front() {
            if let Err(error) = self.write(&minute) {
                self.waiting.push_front(minute);
                self.problem = Some(error.to_string());
                return Err(error);
            }
        }
        Ok(())
    }

    /// Why the last writing failed, if it did.
    pub(crate) fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    fn write(&mut self, minute: &Minute) -> io::Result<()> {
        let Minute {
            time,
            columns,
            values,
        } = minute;
        let path = file(&self.folder, time.div_euclid(DAY));
        if self.written.as_ref().is_none_or(|(old, _)| *old != path) {
            fs::create_dir_all(&self.folder)?;
            delete_old(&self.folder, *time)?;
        }
        // Never through a link: it could lead to a file of the user. And never waits, as for the
        // other end of a pipe.
        let flags = OFlags::NOFOLLOW | OFlags::NONBLOCK;
        let mut output = File::options()
            .append(true)
            .create(true)
            .custom_flags(flags.bits() as i32)
            .open(&path)?;
        if !output.metadata()?.is_file() {
            return Err(io::Error::other("something else has the name of the file"));
        }
        let known = self
            .written
            .as_ref()
            .is_some_and(|(old, before)| *old == path && before == columns);
        let mut text = String::new();
        // The user may have deleted the file in the meantime.
        if !known || output.metadata()?.len() == 0 {
            let pairs: Vec<_> = columns.iter().map(|c| [&c.key, &c.title]).collect();
            // The line before may have been cut off by a power failure.
            text = format!("\n{}\n", json!({ "columns": pairs }));
        }
        text.push_str(&format!("{}\n", json!({ "time": time, "values": values })));
        // Only counts as written if everything was.
        self.written = None;
        output.write_all(text.as_bytes())?;
        self.written = Some((path, columns.clone()));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table::tests::{measured, text};

    const START: i64 = 20_000 * DAY;

    #[test]
    fn every_minute_becomes_one_average() {
        let dir = tempfile::tempdir().unwrap();
        let mut archive = Archive::new(dir.path().join("new/folder"));
        let folder = archive.folder.clone();
        archive
            .add(START, measured(&[("a", Some(1.0)), ("b", None)]))
            .unwrap();
        archive
            .add(START + 50, measured(&[("a", Some(2.0)), ("b", None)]))
            .unwrap();
        assert!(load(&folder, 0).is_empty(), "the minute is not over");
        archive
            .add(START + 60, measured(&[("b", Some(5.0))]))
            .unwrap();
        archive.finish().unwrap();
        let expected = format!(
            "\u{feff}Time,\"a title\",\"b title\"\n{START},1.5,\n{},,5\n",
            START + 60
        );
        assert_eq!(text(&load(&folder, 0)), expected);
        assert_eq!(load(&folder, START + 1).len(), 1);
        assert_eq!(load(&folder, START + 5 * DAY).len(), 0);
    }

    #[test]
    fn old_days_disappear_and_other_files_stay() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("my notes.txt"), "x").unwrap();
        let mut archive = Archive::new(dir.path().into());
        for day in [0, 1, DAYS] {
            archive
                .add(START + day * DAY, measured(&[("a", Some(1.0))]))
                .unwrap();
        }
        archive.finish().unwrap();
        let mut days: Vec<_> = files(dir.path()).iter().map(|(day, _)| *day).collect();
        days.sort_unstable();
        assert_eq!(days, [20_001, 20_000 + DAYS]);
        delete_old(dir.path(), START + (DAYS + 1) * DAY).unwrap();
        assert_eq!(files(dir.path()).len(), 1);
        delete(dir.path()).unwrap();
        assert!(files(dir.path()).is_empty());
        assert!(dir.path().join("my notes.txt").exists());

        // Goes on after the user has deleted everything.
        archive
            .add(START + DAYS * DAY + 60, measured(&[("a", Some(3.0))]))
            .unwrap();
        archive.finish().unwrap();
        assert_eq!(load(dir.path(), 0).len(), 1);
    }

    #[test]
    fn a_line_that_was_cut_off_costs_only_itself() {
        let dir = tempfile::tempdir().unwrap();
        let write = |time, value| {
            let mut archive = Archive::new(dir.path().into());
            archive.add(time, measured(&[("a", Some(value))])).unwrap();
            archive.finish().unwrap();
        };
        write(START, 1.0);
        let path = file(dir.path(), 20_000);
        let mut output = File::options().append(true).open(path).unwrap();
        output.write_all(b"{\"time\":17280").unwrap();
        write(START + 120, 2.0);
        assert_eq!(load(dir.path(), 0).len(), 2);
    }

    #[test]
    fn what_cannot_be_written_waits() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("history");
        let mut archive = Archive::new(folder.clone());
        // No folder can be made where a file is.
        fs::write(&folder, "").unwrap();
        let mut add =
            |minute: i64| archive.add(START + minute * 60, measured(&[("a", Some(minute as f32))]));
        add(0).unwrap();
        assert!(add(1).is_err() && add(2).is_err());
        fs::remove_file(&folder).unwrap();
        add(3).unwrap();
        let expected = format!(
            "\u{feff}Time,\"a title\"\n{START},0\n{},1\n{},2\n",
            START + 60,
            START + 120
        );
        assert_eq!(text(&load(&folder, 0)), expected);

        // What the user deletes meanwhile does not come back.
        let path = file(&folder, 20_000);
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(add(4).is_err());
        crate::usage::delete(&folder).unwrap();
        fs::remove_dir(&path).unwrap();
        add(5).unwrap();
        let expected = format!("\u{feff}Time,\"a title\"\n{},4\n", START + 240);
        assert_eq!(text(&load(&folder, 0)), expected);
    }

    #[test]
    fn a_pipe_in_place_of_a_file_does_not_block() {
        let dir = tempfile::tempdir().unwrap();
        crate::fake::pipe(&file(dir.path(), 0));
        let mut archive = Archive::new(dir.path().into());
        archive.add(0, measured(&[("a", Some(1.0))])).unwrap();
        assert!(archive.finish().is_err() && archive.problem().is_some());
        // Also if somebody reads it.
        let _reader = File::options()
            .read(true)
            .custom_flags(OFlags::NONBLOCK.bits() as i32)
            .open(file(dir.path(), 0))
            .unwrap();
        assert!(archive.finish().is_err());
    }

    #[test]
    fn links_are_neither_read_nor_written() {
        let dir = tempfile::tempdir().unwrap();
        let other = dir.path().join("a file of the user");
        let line = "{\"columns\":[[\"a\",\"b\"]]}\n{\"time\":1728000000,\"values\":[1]}\n";
        fs::write(&other, line).unwrap();
        let folder = dir.path().join("history");
        fs::create_dir(&folder).unwrap();
        let link = file(&folder, 20_000);
        std::os::unix::fs::symlink(&other, &link).unwrap();
        let mut archive = Archive::new(folder.clone());
        archive.add(START, measured(&[("a", Some(1.0))])).unwrap();
        assert!(archive.finish().is_err());
        assert_eq!(fs::read_to_string(&other).unwrap(), line);
        assert_eq!(read_own(&other).unwrap(), line);
        assert_eq!(read_own(&link), None);
        // Takes no room on the drive.
        let big = File::create(dir.path().join("big")).unwrap();
        big.set_len(MOST_BYTES + 1).unwrap();
        assert_eq!(read_own(&dir.path().join("big")), None);
    }

    #[test]
    fn forged_files_do_no_harm() {
        let dir = tempfile::tempdir().unwrap();
        let days = [i64::MIN, -1, 0, 5, i64::MAX];
        let times = [i64::MIN, -1, 0, 5 * DAY, i64::MAX];
        let mut text =
            String::from("[]\n7\nnull\n{\"columns\": 3}\n{\"columns\": [1, [], [\"a\"]]}\n");
        text += "{\"columns\": [[\"a\", \"A\"], [\"a\", \"B\"]]}\n";
        for time in times {
            text += &format!("{{\"time\": {time}, \"values\": [1e308, -1e308]}}\n");
        }
        text += "{\"time\": 1e300, \"values\": [1, 2]}\n";
        text += &"[".repeat(100_000);
        for day in days {
            fs::write(file(dir.path(), day), &text).unwrap();
        }
        for since in times {
            let table = load(dir.path(), since);
            table.seconds();
            crate::table::tests::text(&table);
        }
        delete_old(dir.path(), 100 * DAY).unwrap();
    }
}
