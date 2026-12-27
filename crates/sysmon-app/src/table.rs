//! Measured values as a table, and the table as a file for LibreOffice and the like.

use std::collections::{HashMap, HashSet};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use jiff::Timestamp;
use jiff::tz::TimeZone;
use sysmon_sensors::{SensorKind, Snapshot};

use crate::heat::device;
use crate::history::{cpu_clock, cpu_temperature};

const MB: f64 = 1024.0 * 1024.0;

/// What one column contains.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Column {
    /// Stays the same as long as it is the same part of the computer.
    pub(crate) key: String,
    /// For people, with the unit.
    pub(crate) title: String,
}

/// All values of one moment, `None` where the computer does not tell it.
pub(crate) type Measured = Vec<(Column, Option<f32>)>;

/// Everything in a snapshot that is worth keeping.
pub(crate) fn measure(snapshot: &Snapshot) -> Measured {
    let mut all = Vec::new();
    let mut add = |key: String, title: String, value: Option<f64>| {
        all.push((Column { key, title }, value.map(|value| value as f32)));
    };
    let cpu = &snapshot.cpu;
    let temperature = cpu_temperature(&snapshot.sensors).map(|sensor| sensor.value);
    add(
        "cpu".into(),
        "CPU load (%)".into(),
        cpu.load.map(Into::into),
    );
    add("cpu clock".into(), "CPU clock (MHz)".into(), cpu_clock(cpu));
    let title = "CPU temperature (°C)";
    add("cpu temperature".into(), title.into(), temperature);
    if let Some(memory) = &snapshot.memory {
        let mb = |bytes: u64| Some(bytes as f64 / MB);
        add(
            "memory".into(),
            "Memory used (MB)".into(),
            mb(memory.used()),
        );
        add(
            "swap".into(),
            "Swap used (MB)".into(),
            mb(memory.swap_used()),
        );
    }
    for gpu in &snapshot.gpus {
        let name = gpu.name.as_deref().unwrap_or("Graphics card");
        let mut add = |what: &str, unit: &str, value: Option<f64>| {
            let key = format!("gpu {} {what}", gpu.id);
            add(key, format!("{name} {what} ({unit})"), value);
        };
        add("load", "%", gpu.load.map(Into::into));
        add("clock", "MHz", gpu.mhz.map(Into::into));
        add("temperature", "°C", gpu.temperature.map(Into::into));
        add(
            "memory",
            "MB",
            gpu.memory_used.map(|bytes| bytes as f64 / MB),
        );
        add("power", "W", gpu.power.map(Into::into));
    }
    for disk in &snapshot.disks {
        let mut add = |what: &str, unit: &str, value: Option<f64>| {
            let title = format!("Disk {} {what} ({unit})", disk.name);
            add(format!("disk {} {what}", disk.name), title, value);
        };
        add("busy", "%", disk.busy.map(Into::into));
        add("read", "MB/s", disk.read.map(|bytes| bytes / MB));
        add("write", "MB/s", disk.written.map(|bytes| bytes / MB));
    }
    for network in &snapshot.networks {
        let mut add = |what: &str, value: Option<f64>| {
            let title = format!("Network {} {what} (MB/s)", network.name);
            let value = value.map(|bytes| bytes / MB);
            add(format!("network {} {what}", network.name), title, value);
        };
        add("receive", network.received);
        add("send", network.sent);
    }
    for battery in &snapshot.batteries {
        let mut add = |what: &str, unit: &str, value: Option<f64>| {
            let title = format!("Battery {} {what} ({unit})", battery.name);
            add(format!("battery {} {what}", battery.name), title, value);
        };
        add("charge", "%", battery.percent.map(Into::into));
        add("power", "W", battery.power);
    }
    for sensor in &snapshot.sensors {
        let unit = match sensor.kind {
            SensorKind::Temperature => "°C",
            SensorKind::Fan => "rpm",
            SensorKind::Power => "W",
            SensorKind::Voltage => "V",
            SensorKind::Current => "A",
        };
        let title = format!("{}: {} ({unit})", device(sensor), sensor.label);
        let key = format!("sensor {}", sensor.id.as_str());
        add(key, title, Some(sensor.value));
    }
    all
}

/// Seconds since 1970.
pub(crate) fn now() -> i64 {
    let time = SystemTime::now().duration_since(UNIX_EPOCH);
    time.map_or(0, |time| time.as_secs() as i64)
}

/// Rows of values. New columns can come at any time.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Table {
    titles: Vec<String>,
    columns: HashMap<String, usize>,
    /// Seconds and the values. Columns that came later are missing at the end.
    rows: Vec<(i64, Vec<Option<f32>>)>,
    /// When second 0 was, in seconds since 1970.
    start: i64,
}

impl Table {
    pub(crate) fn add(&mut self, time: i64, measured: Measured) {
        let mut row = vec![None; self.titles.len()];
        for (column, value) in measured {
            let place = self.column(column);
            if row.len() <= place {
                row.resize(place + 1, None);
            }
            row[place] = value;
        }
        self.rows.push((time, row));
    }

    /// The seconds from the first to the last row, or nothing if it is empty.
    pub(crate) fn seconds(&self) -> Option<i64> {
        Some(self.rows.last()?.0 - self.rows.first()?.0 + 1)
    }

    /// The time of the last row.
    pub(crate) fn last(&self) -> Option<i64> {
        self.rows.last().map(|(time, _)| *time)
    }

    fn column(&mut self, column: Column) -> usize {
        if let Some(place) = self.columns.get(&column.key) {
            return *place;
        }
        let place = self.titles.len();
        // Two disks of the same type have the same title.
        let mut title = column.title.clone();
        let mut number = 2;
        while self.titles.contains(&title) {
            title = format!("{} #{number}", column.title);
            number += 1;
        }
        self.titles.push(title);
        self.columns.insert(column.key, place);
        place
    }

    /// Tells when second 0 was, if the rows do not count from 1970.
    pub(crate) fn set_start(&mut self, start: i64) {
        self.start = start;
    }

    /// The number of rows.
    pub(crate) fn len(&self) -> usize {
        self.rows.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Puts the rows in the order of time.
    pub(crate) fn sort(&mut self) {
        self.rows.sort_by_key(|(time, _)| *time);
    }

    /// Writes the table as text. Columns that are always empty are left out.
    fn write(
        &self,
        output: &mut impl Write,
        style: Style,
        clock: impl Fn(i64) -> String,
    ) -> io::Result<()> {
        let used: HashSet<usize> = self
            .rows
            .iter()
            .flat_map(|(_, row)| row.iter().enumerate())
            .filter_map(|(place, value)| value.map(|_| place))
            .collect();
        let columns: Vec<_> = (0..self.titles.len())
            .filter(|c| used.contains(c))
            .collect();
        let separator = style.separator();
        // Tells other programs that this is Unicode, for the sign of degrees.
        write!(output, "\u{feff}Time")?;
        for column in &columns {
            write!(output, "{separator}{}", quoted(&self.titles[*column]))?;
        }
        writeln!(output)?;
        for (time, row) in &self.rows {
            write!(output, "{}", clock(self.start + time))?;
            for column in &columns {
                let value = row.get(*column).copied().flatten();
                // A missing value stays empty. It is not 0.
                let text = value.map_or_else(String::new, |value| style.number(value));
                write!(output, "{separator}{text}")?;
            }
            writeln!(output)?;
        }
        Ok(())
    }
}

/// Always in quotes, so that names of devices can contain anything. A sign at the beginning that
/// could make it a formula is no danger behind a letter.
fn quoted(title: &str) -> String {
    let title = title.replace(|c: char| c.is_control(), " ");
    let formula = title.starts_with(['=', '+', '-', '@']);
    let before = if formula { "'" } else { "" };
    format!("\"{before}{}\"", title.replace('"', "\"\""))
}

/// How numbers are written in the user's country. A German LibreOffice would take `12.5` for a
/// day in May.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Style {
    Point,
    Comma,
}

impl Style {
    fn of_user() -> Self {
        let set = |name| std::env::var(name).ok().filter(|value| !value.is_empty());
        let locale = ["LC_ALL", "LC_NUMERIC", "LANG"].into_iter().find_map(set);
        Self::of(&locale.unwrap_or_default())
    }

    /// From a name like `de_AT.UTF-8`.
    fn of(locale: &str) -> Self {
        const COMMA: [&str; 32] = [
            "bg", "bs", "ca", "cs", "da", "de", "el", "es", "et", "eu", "fi", "fr", "gl", "hr",
            "hu", "id", "is", "it", "lt", "lv", "nb", "nl", "nn", "pl", "pt", "ro", "ru", "sk",
            "sl", "sv", "tr", "uk",
        ];
        const POINT: [&str; 13] = [
            "de_CH", "de_LI", "it_CH", "es_DO", "es_GT", "es_HN", "es_MX", "es_NI", "es_PA",
            "es_PE", "es_PR", "es_SV", "es_US",
        ];
        let name = locale.split(['.', '@']).next().unwrap_or_default();
        let language = name.split('_').next().unwrap_or_default();
        if COMMA.contains(&language) && !POINT.contains(&name) {
            Self::Comma
        } else {
            Self::Point
        }
    }

    fn separator(self) -> char {
        match self {
            Self::Point => ',',
            Self::Comma => ';',
        }
    }

    fn number(self, value: f32) -> String {
        let text = format!("{value:.3}");
        let text = text.trim_end_matches('0').trim_end_matches('.');
        match self {
            Self::Point => text.into(),
            Self::Comma => text.replace('.', ","),
        }
    }
}

/// How saving a table ended.
#[derive(Debug, PartialEq)]
pub(crate) enum Saved {
    /// With the path of the file.
    Yes(PathBuf),
    /// The user has closed the window. The table is not lost.
    Cancelled(Table),
    Failed(Table, String),
}

/// Asks the user for a place and saves the table there. Takes as long as the user does.
pub(crate) fn save(table: Table) -> Saved {
    let day = local_time("%Y-%m-%d %H-%M");
    let dialog = rfd::FileDialog::new()
        .set_title("Save the measured values")
        .add_filter("Table (CSV)", &["csv"])
        .set_file_name(format!("SysMon {}.csv", day(now())));
    match dialog.save_file() {
        Some(path) => save_to(table, path),
        None => Saved::Cancelled(table),
    }
}

fn local_time(pattern: &'static str) -> impl Fn(i64) -> String {
    let zone = TimeZone::system();
    move |time| {
        let time = Timestamp::from_second(time).unwrap_or(Timestamp::UNIX_EPOCH);
        time.to_zoned_datetime(zone.clone())
            .strftime(pattern)
            .to_string()
    }
}

/// The user was already asked whether an existing file may be replaced, but only for the name
/// that they have seen.
fn save_to(table: Table, chosen: PathBuf) -> Saved {
    let mut path = chosen;
    if path.extension().is_none() {
        path.as_mut_os_string().push(".csv");
        if path.symlink_metadata().is_ok() {
            let name = path.display();
            return Saved::Failed(table, format!("{name} exists already."));
        }
    }
    match write_file(&table, &path) {
        Ok(()) => Saved::Yes(path),
        Err(error) => Saved::Failed(table, error.to_string()),
    }
}

/// An old file stays complete until the new one is.
fn write_file(table: &Table, path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let folder = path.parent().unwrap_or(Path::new("/"));
    let new = tempfile::Builder::new()
        // The same as for any new file; the settings of the user still apply.
        .permissions(std::fs::Permissions::from_mode(0o666))
        .tempfile_in(folder)?;
    let mut output = io::BufWriter::new(new);
    let clock = local_time("%Y-%m-%d %H:%M:%S");
    table.write(&mut output, Style::of_user(), clock)?;
    let new = output.into_inner().map_err(|error| error.into_error())?;
    new.persist(path)?;
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use sysmon_sensors::{Cpu, Disk, Memory};

    use super::*;

    pub(crate) fn measured(values: &[(&str, Option<f32>)]) -> Measured {
        let column = |name: &str| Column {
            key: name.into(),
            title: format!("{name} title"),
        };
        values
            .iter()
            .map(|(n, value)| (column(n), *value))
            .collect()
    }

    pub(crate) fn text(table: &Table) -> String {
        let mut text = Vec::new();
        table
            .write(&mut text, Style::Point, |time| time.to_string())
            .unwrap();
        String::from_utf8(text).unwrap()
    }

    #[test]
    fn columns_may_come_and_go_and_missing_values_stay_empty() {
        let mut table = Table::default();
        table.add(1, measured(&[("a", Some(1.5)), ("never", None)]));
        table.add(2, measured(&[("b", Some(2.0)), ("a", None)]));
        table.add(3, measured(&[("a", Some(0.0))]));
        table.set_start(100);
        let expected = "\u{feff}Time,\"a title\",\"b title\"\n101,1.5,\n102,,2\n103,0,\n";
        assert_eq!(text(&table), expected);
    }

    #[test]
    fn devices_with_the_same_name_keep_their_own_columns() {
        let column = |key: &str| Column {
            key: key.into(),
            title: "=Disk \"X\"".into(),
        };
        let mut table = Table::default();
        table.add(1, vec![(column("1"), Some(1.0)), (column("2"), Some(2.0))]);
        let text = text(&table);
        assert!(text.contains("\"'=Disk \"\"X\"\"\",\"'=Disk \"\"X\"\" #2\""));
        assert!(text.ends_with("\n1,1,2\n"));
    }

    #[test]
    fn numbers_are_written_as_in_the_country_of_the_user() {
        for (locale, style) in [
            ("de_AT.UTF-8", Style::Comma),
            ("de_DE@euro", Style::Comma),
            ("de_CH.UTF-8", Style::Point),
            ("es_PE.UTF-8", Style::Point),
            ("es_ES.UTF-8", Style::Comma),
            ("en_US.UTF-8", Style::Point),
            ("C.UTF-8", Style::Point),
            ("", Style::Point),
        ] {
            assert_eq!(Style::of(locale), style, "{locale}");
        }
        assert_eq!(Style::Comma.number(12.5), "12,5");
        assert_eq!(Style::Point.number(1200.0), "1200");
        assert_eq!(Style::Point.number(0.0004), "0");
    }

    #[test]
    fn a_snapshot_gives_all_values_with_units() {
        let snapshot = Snapshot {
            cpu: Cpu {
                load: Some(40.0),
                ..Cpu::default()
            },
            memory: Some(Memory {
                total: 4 << 20,
                available: 1 << 20,
                swap_total: 0,
                swap_free: 0,
                ..Memory::default()
            }),
            disks: vec![Disk {
                name: "sda".into(),
                model: None,
                read: Some(MB * 2.5),
                written: None,
                busy: Some(7.0),
                ..Disk::default()
            }],
            ..Snapshot::default()
        };
        let found = measure(&snapshot);
        let value = |title: &str| {
            let column = found.iter().find(|(column, _)| column.title == title);
            column.unwrap_or_else(|| panic!("{title}")).1
        };
        assert_eq!(value("CPU load (%)"), Some(40.0));
        assert_eq!(value("CPU temperature (°C)"), None);
        assert_eq!(value("Memory used (MB)"), Some(3.0));
        assert_eq!(value("Disk sda read (MB/s)"), Some(2.5));
        assert_eq!(value("Disk sda write (MB/s)"), None);
    }

    #[test]
    fn a_table_is_saved_and_never_replaces_a_file_unasked() {
        let dir = tempfile::tempdir().unwrap();
        let mut table = Table::default();
        table.add(0, measured(&[("a", Some(1.0))]));
        let path = dir.path().join("values.csv");
        let without = dir.path().join("values");
        assert_eq!(
            save_to(table.clone(), without.clone()),
            Saved::Yes(path.clone())
        );
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("a title") && text.lines().count() == 2);
        // The user has only been asked about the name without the ending.
        let again = save_to(table.clone(), without);
        assert!(matches!(again, Saved::Failed(kept, _) if kept == table));
        assert_eq!(save_to(table.clone(), path.clone()), Saved::Yes(path));
        let nowhere = dir.path().join("missing/x.csv");
        assert!(matches!(save_to(table, nowhere), Saved::Failed(..)));
    }
}
