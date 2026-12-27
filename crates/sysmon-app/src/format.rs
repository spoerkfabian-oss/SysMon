//! Numbers as English text.

use std::cell::Cell;

use sysmon_sensors::SensorKind;

thread_local! {
    /// Whether this thread writes temperatures in °F. Only the one that draws does.
    static FAHRENHEIT: Cell<bool> = const { Cell::new(false) };
}

/// From now on this thread writes temperatures in °F, or no longer.
pub(crate) fn use_fahrenheit(on: bool) {
    FAHRENHEIT.set(on);
}

/// What stands in place of a value that the computer does not tell.
pub(crate) const MISSING: &str = "–";

/// Bytes with a fitting unit, for example `1.5 GB`. Counts in steps of 1024, like WizTree.
pub(crate) fn bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = "B";
    for next in UNITS {
        // Would be shown as 1024.
        if value < 1023.95 {
            break;
        }
        value /= 1024.0;
        unit = next;
    }
    format!("{} {unit}", decimal(value, 1))
}

/// A number with this many decimal places.
pub(crate) fn decimal(value: f64, digits: usize) -> String {
    format!("{value:.digits$}")
}

/// A whole number with commas, for example `1,234,567`.
pub(crate) fn count(number: u64) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// A number of files, for example `1 file`.
pub(crate) fn files(number: u64) -> String {
    let word = if number == 1 { "file" } else { "files" };
    format!("{} {word}", count(number))
}

/// A long time, for example `2 d 3 h 4 min`.
pub(crate) fn long(time: std::time::Duration) -> String {
    let minutes = time.as_secs() / 60;
    let (days, hours, minutes) = (minutes / 1440, minutes / 60 % 24, minutes % 60);
    match (days, hours) {
        (0, 0) => format!("{minutes} min"),
        (0, _) => format!("{hours} h {minutes} min"),
        _ => format!("{days} d {hours} h {minutes} min"),
    }
}

/// A value with its unit, or a dash.
pub(crate) fn optional(value: Option<impl Into<f64>>, digits: usize, unit: &str) -> String {
    value.map_or(MISSING.into(), |value| {
        let space = if unit == "%" { "" } else { " " };
        format!("{}{space}{unit}", decimal(value.into(), digits))
    })
}

/// A temperature in the unit that the user wants. `value` is always in °C.
pub(crate) fn degrees(value: Option<impl Into<f64>>) -> String {
    let value = value.map(Into::into);
    match FAHRENHEIT.get() {
        true => optional(value.map(|value| value * 1.8 + 32.0), 0, "°F"),
        false => optional(value, 0, "°C"),
    }
}

/// The value of a sensor with its unit.
pub(crate) fn sensor(kind: SensorKind, value: f64) -> String {
    let (digits, unit) = match kind {
        SensorKind::Temperature => return degrees(Some(value)),
        SensorKind::Fan => (0, "rpm"),
        SensorKind::Power => (1, "W"),
        SensorKind::Voltage => (3, "V"),
        SensorKind::Current => (2, "A"),
    };
    optional(Some(value), digits, unit)
}

/// A file name that is safe to draw: without line breaks and invisible characters, so that
/// different names look different.
pub(crate) fn name(name: &std::ffi::OsStr) -> String {
    let unsafe_char = |c: char| {
        c.is_control()
            || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{feff}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    name.to_string_lossy().replace(unsafe_char, "\u{fffd}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temperatures_in_both_units() {
        assert_eq!(degrees(Some(37.5)), "38 °C");
        use_fahrenheit(true);
        assert_eq!(sensor(SensorKind::Temperature, 100.0), "212 °F");
        assert_eq!(degrees(None::<f32>), MISSING);
        use_fahrenheit(false);
    }

    #[test]
    fn long_times() {
        let long = |minutes: u64| long(std::time::Duration::from_secs(minutes * 60 + 59));
        assert_eq!(long(4), "4 min");
        assert_eq!(long(64), "1 h 4 min");
        assert_eq!(long(1440 * 2 + 5), "2 d 0 h 5 min");
    }

    #[test]
    fn bytes_get_a_fitting_unit() {
        for (value, text) in [
            (0, "0 B"),
            (1023, "1023 B"),
            (1024, "1.0 KB"),
            (1_048_575, "1.0 MB"),
            (1_610_612_736, "1.5 GB"),
            (u64::MAX, "16384.0 PB"),
        ] {
            assert_eq!(bytes(value), text);
        }
    }

    #[test]
    fn numbers_in_english() {
        assert_eq!(count(1_234_567), "1,234,567");
        assert_eq!(count(999), "999");
        assert_eq!((files(1), files(2)), ("1 file".into(), "2 files".into()));
        assert_eq!(optional(Some(3.25f32), 2, "W"), "3.25 W");
        assert_eq!(optional(Some(42.4f32), 0, "%"), "42%");
        assert_eq!(optional(None::<f32>, 2, "W"), MISSING);
        assert_eq!(sensor(SensorKind::Fan, 1210.0), "1210 rpm");
    }

    #[test]
    fn names_cannot_break_the_window() {
        assert_eq!(name("a\nb\u{202e}c".as_ref()), "a\u{fffd}b\u{fffd}c");
        assert_eq!(name("a\u{200b}".as_ref()), "a\u{fffd}");
    }
}
