//! Decides when to warn, and shows warnings as messages of the desktop.

use std::collections::HashMap;
use std::process::{Command, Stdio};
use std::time::Duration;

use sysmon_sensors::Snapshot;

use crate::drives::DriveInfo;
use crate::format;
use crate::heat::hot_parts;
use crate::settings::Settings;

/// Something must be wrong for this long. Short peaks are normal.
const LASTING: Duration = Duration::from_secs(30);
/// It must be fine for this long before the same warning can come again.
const CALM: Duration = Duration::from_secs(10 * 60);
/// After a longer break the computer was in standby, and nobody knows what was in between.
const BREAK: Duration = Duration::from_secs(60);

/// Something the user should know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Problem {
    /// The same for the same problem at another time.
    key: String,
    title: String,
    text: String,
    urgent: bool,
}

/// Everything that is wrong at this moment and that the user wants to know.
pub(crate) fn problems(
    settings: Settings,
    snapshot: &Snapshot,
    drives: &[DriveInfo],
) -> Vec<Problem> {
    let mut problems = Vec::new();
    if !settings.warn {
        return problems;
    }
    if settings.heat {
        problems.extend(
            hot_parts(snapshot, settings.heat_limit)
                .into_iter()
                .map(|part| Problem {
                    key: format!("heat {}", part.name),
                    title: format!("{} is too hot", part.name),
                    text: format!(
                        "{}. Check that the fans are running and free of dust.",
                        part.value
                    ),
                    urgent: true,
                }),
        );
    }
    if let Some(memory) = snapshot.memory.as_ref().filter(|_| settings.memory)
        && memory.total > 0
        && percent(memory.used(), memory.total) >= settings.memory_limit.into()
    {
        problems.push(Problem {
            key: "memory".into(),
            title: "Memory is almost full".into(),
            text: format!(
                "{} of {} are used. Close programs that you do not need.",
                format::bytes(memory.used()),
                format::bytes(memory.total)
            ),
            urgent: false,
        });
    }
    let mut full = Vec::new();
    for DriveInfo { drive, space } in drives.iter().filter(|_| settings.drives) {
        let Some(space) = space.filter(|space| space.total > 0 && !space.read_only) else {
            continue;
        };
        if drive.is_network() || percent(space.available, space.total) >= settings.free_limit.into()
        {
            continue;
        }
        // Parts of one btrfs drive share its space.
        if full.contains(&&drive.source) {
            continue;
        }
        full.push(&drive.source);
        let name = match drive.point.file_name() {
            Some(name) => format!("Drive “{}”", format::name(name)),
            None => "The system drive".into(),
        };
        problems.push(Problem {
            key: format!("drive {}", drive.point.display()),
            title: format!("{name} is almost full"),
            text: format!(
                "{} of {} are free. SysMon shows what takes up the space.",
                format::bytes(space.available),
                format::bytes(space.total)
            ),
            urgent: false,
        });
    }
    problems
}

/// The values of the last days cannot be written.
pub(crate) fn unsaved(reason: &str) -> Problem {
    Problem {
        key: "unsaved".into(),
        title: "Values could not be saved".into(),
        text: format!(
            "{reason}. SysMon tries again every minute. Until then it keeps the values in memory, but \
             for the graphs only those of one day."
        ),
        urgent: false,
    }
}

fn percent(part: u64, all: u64) -> u64 {
    (u128::from(part) * 100 / u128::from(all.max(1))) as u64
}

/// What is known about one problem.
struct Course {
    wrong: bool,
    /// When it last became wrong or fine.
    since: Duration,
    warned: bool,
}

/// Remembers problems, so that each one is told once.
#[derive(Default)]
pub(crate) struct Watch {
    courses: HashMap<String, Course>,
    last: Duration,
}

impl Watch {
    /// Of the things that are wrong at `now`, those that the user must be told.
    pub(crate) fn due(&mut self, now: Duration, wrong: Vec<Problem>) -> Vec<Problem> {
        let awake = now.saturating_sub(self.last) <= BREAK;
        self.last = now;
        for (key, course) in &mut self.courses {
            let still = wrong.iter().any(|problem| problem.key == *key);
            if course.wrong != still || !awake {
                course.wrong = still;
                course.since = now;
            }
        }
        self.courses
            .retain(|_, course| course.wrong || (course.warned && now - course.since < CALM));
        let mut due: Vec<Problem> = Vec::new();
        for problem in wrong {
            let course = self.courses.entry(problem.key.clone()).or_insert(Course {
                wrong: true,
                since: now,
                warned: false,
            });
            // Two devices can have the same name, but different temperatures.
            let told = course.warned || due.iter().any(|other| other.key == problem.key);
            if !told && now - course.since >= LASTING {
                due.push(problem);
            }
        }
        due
    }

    /// The user has got this warning.
    pub(crate) fn told(&mut self, problem: &Problem) {
        if let Some(course) = self.courses.get_mut(&problem.key) {
            course.warned = true;
        }
    }
}

/// Shows a warning. Returns whether the desktop has accepted it.
pub(crate) fn show(problem: &Problem) -> bool {
    let status = Command::new("gdbus")
        .args(message(problem))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    status.is_ok_and(|status| status.success())
}

/// Shows a message that only proves that messages arrive.
pub(crate) fn test() -> bool {
    show(&Problem {
        key: String::new(),
        title: "This is a test".into(),
        text: "Warnings of SysMon look like this.".into(),
        urgent: false,
    })
}

/// The arguments for `gdbus`, which is there anyway for the file manager.
fn message(problem: &Problem) -> Vec<String> {
    // The text may contain simple HTML, but ours never does.
    let text = problem.text.replace('&', "&amp;");
    let text = text.replace('<', "&lt;").replace('>', "&gt;");
    let urgency = if problem.urgent { 2 } else { 1 };
    [
        "call",
        "--session",
        "--timeout=10",
        "--dest=org.freedesktop.Notifications",
        "--object-path=/org/freedesktop/Notifications",
        "--method=org.freedesktop.Notifications.Notify",
        "'SysMon'",
        "uint32 0",
        "'sysmon-desktop'",
        &quoted(&problem.title),
        &quoted(&text),
        "@as []",
        &format!("{{'urgency': <byte {urgency}>, 'desktop-entry': <'sysmon'>}}"),
        "int32 -1",
    ]
    .map(str::to_owned)
    .into()
}

/// A text as `gdbus` reads it.
fn quoted(text: &str) -> String {
    let mut quoted = String::from("'");
    for c in text.chars() {
        if matches!(c, '\'' | '\\') {
            quoted.push('\\');
        }
        quoted.push(if c.is_control() { ' ' } else { c });
    }
    quoted.push('\'');
    quoted
}

#[cfg(test)]
mod tests {
    use sysmon_scan::{Drive, Space};
    use sysmon_sensors::{Gpu, GpuMaker, Memory};

    use super::*;

    fn drive(point: &str, kind: &str, available: u64, read_only: bool) -> DriveInfo {
        DriveInfo {
            drive: Drive {
                point: point.into(),
                kind: kind.into(),
                source: "/dev/x".into(),
            },
            space: Some(Space {
                total: 1000,
                used: 1000 - available,
                available,
                read_only,
            }),
        }
    }

    fn full_and_hot() -> (Snapshot, Vec<DriveInfo>) {
        let snapshot = Snapshot {
            memory: Some(Memory {
                total: 100,
                available: 10,
                swap_total: 0,
                swap_free: 0,
                ..Memory::default()
            }),
            gpus: vec![Gpu {
                maker: GpuMaker::Nvidia,
                temperature: Some(99.0),
                ..Gpu::default()
            }],
            ..Snapshot::default()
        };
        (snapshot, vec![drive("/", "ext4", 99, false)])
    }

    fn titles(settings: Settings, snapshot: &Snapshot, drives: &[DriveInfo]) -> Vec<String> {
        let problems = problems(settings, snapshot, drives).into_iter();
        problems.map(|problem| problem.title).collect()
    }

    #[test]
    fn warns_of_heat_memory_and_drives_as_far_as_wanted() {
        let (snapshot, drives) = full_and_hot();
        let all = Settings::default();
        let [hot, memory, drive] = [
            "Graphics card is too hot",
            "Memory is almost full",
            "The system drive is almost full",
        ];
        assert_eq!(titles(all, &snapshot, &drives), [hot, memory, drive]);
        let without = |settings| titles(settings, &snapshot, &drives);
        assert_eq!(without(Settings { heat: false, ..all }), [memory, drive]);
        assert_eq!(
            without(Settings {
                memory: false,
                ..all
            }),
            [hot, drive]
        );
        assert_eq!(
            without(Settings {
                drives: false,
                ..all
            }),
            [hot, memory]
        );
        assert!(without(Settings { warn: false, ..all }).is_empty());
    }

    #[test]
    fn the_limits_of_the_user_count() {
        let (snapshot, drives) = full_and_hot();
        let own = Settings {
            heat_limit: Some(100),
            memory_limit: 95,
            free_limit: 5,
            ..Settings::default()
        };
        assert!(titles(own, &snapshot, &drives).is_empty());
        let mut snapshot = snapshot;
        snapshot.gpus[0].temperature = Some(70.0);
        let own = Settings {
            heat_limit: Some(70),
            ..own
        };
        assert_eq!(
            titles(own, &snapshot, &drives),
            ["Graphics card is too hot"]
        );
    }

    #[test]
    fn a_healthy_or_unknown_computer_gives_no_warning() {
        let snapshot = Snapshot {
            memory: Some(Memory {
                total: 100,
                available: 11,
                swap_total: 0,
                swap_free: 0,
                ..Memory::default()
            }),
            ..Snapshot::default()
        };
        let mut silent = drive("/mnt/silent", "ext4", 0, false);
        silent.space = None;
        let drives = [
            drive("/", "ext4", 100, false),
            drive("/media/dvd", "ext4", 0, true),
            drive("/mnt/nas", "nfs4", 0, false),
            silent,
        ];
        assert!(titles(Settings::default(), &snapshot, &drives).is_empty());
        assert!(titles(Settings::default(), &Snapshot::default(), &[]).is_empty());
    }

    fn wrong(key: &str) -> Vec<Problem> {
        vec![Problem {
            key: key.into(),
            title: String::new(),
            text: String::new(),
            urgent: false,
        }]
    }

    /// How many warnings come at this second. The user gets all of them.
    fn at(watch: &mut Watch, second: u64, problems: Vec<Problem>) -> usize {
        let due = watch.due(Duration::from_secs(second), problems);
        due.iter().for_each(|problem| watch.told(problem));
        due.len()
    }

    #[test]
    fn a_lasting_problem_is_told_once() {
        let mut watch = Watch::default();
        let warnings = (0..200).map(|i| at(&mut watch, i * 10, wrong("a")));
        let warnings: Vec<_> = warnings.collect();
        assert_eq!(warnings[..5], [0, 0, 0, 1, 0]);
        assert_eq!(warnings.iter().sum::<usize>(), 1);
        // Another one counts for itself.
        assert_eq!(at(&mut watch, 2000, [wrong("a"), wrong("b")].concat()), 0);
        assert_eq!(at(&mut watch, 2030, [wrong("a"), wrong("b")].concat()), 1);
    }

    #[test]
    fn two_devices_with_the_same_name_give_one_warning() {
        let mut watch = Watch::default();
        let both = || {
            let mut both = [wrong("a"), wrong("a")].concat();
            both[1].text = "warmer".into();
            both
        };
        assert_eq!(at(&mut watch, 0, both()), 0);
        assert_eq!(at(&mut watch, 30, both()), 1);
        assert_eq!(at(&mut watch, 40, both()), 0);
    }

    #[test]
    fn parts_of_one_drive_give_one_warning() {
        let mut drives = vec![
            drive("/", "btrfs", 0, false),
            drive("/home", "btrfs", 0, false),
        ];
        let found =
            |drives: &[DriveInfo]| titles(Settings::default(), &Snapshot::default(), drives).len();
        assert_eq!(found(&drives), 1);
        drives[1].drive.source = "/dev/y".into();
        assert_eq!(found(&drives), 2);
    }

    #[test]
    fn short_peaks_are_not_told() {
        let mut watch = Watch::default();
        for i in 0..100 {
            let problems = if i % 3 == 2 { vec![] } else { wrong("a") };
            assert_eq!(at(&mut watch, i * 10, problems), 0);
        }
    }

    #[test]
    fn the_same_warning_comes_again_only_after_a_calm_time() {
        let mut watch = Watch::default();
        let mut run = |seconds: std::ops::Range<u64>, bad: bool| -> usize {
            let steps = seconds.step_by(10);
            steps
                .map(|s| at(&mut watch, s, if bad { wrong("a") } else { vec![] }))
                .sum()
        };
        assert_eq!(run(0..100, true), 1);
        assert_eq!(run(100..600, false), 0);
        assert_eq!(run(600..900, true), 0, "too early");
        assert_eq!(run(900..1600, false), 0);
        assert_eq!(run(1600..1700, true), 1);
    }

    #[test]
    fn standby_does_not_count() {
        let mut watch = Watch::default();
        assert_eq!(at(&mut watch, 0, wrong("a")), 0);
        assert_eq!(at(&mut watch, 5000, wrong("a")), 0);
        assert_eq!(at(&mut watch, 5030, wrong("a")), 1);
    }

    #[test]
    fn a_warning_that_nobody_got_is_tried_again() {
        let mut watch = Watch::default();
        watch.due(Duration::ZERO, wrong("a"));
        for second in [30, 40] {
            assert_eq!(watch.due(Duration::from_secs(second), wrong("a")).len(), 1);
        }
    }

    #[test]
    fn names_cannot_break_out_of_the_message() {
        let problem = Problem {
            key: String::new(),
            title: "it's \\ a\nb".into(),
            text: "<b>&".into(),
            urgent: true,
        };
        let arguments = message(&problem);
        assert_eq!(arguments[9], r"'it\'s \\ a b'");
        assert_eq!(arguments[10], "'&lt;b&gt;&amp;'");
        assert!(arguments[12].contains("<byte 2>"));
    }
}
