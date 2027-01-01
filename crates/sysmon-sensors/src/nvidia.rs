//! Asks NVIDIA's own tool for the values of its cards.

use std::ffi::OsStr;
use std::fs;
use std::io::{self, ErrorKind, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::parse;
use crate::power::{Power, SPARING_INTERVAL, power};
use crate::snapshot::{Gpu, GpuId};

const TIMEOUT: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(20);

/// Reads NVIDIA cards on its own thread, because the tool can be slow or hang.
pub struct NvidiaWatcher {
    latest: Arc<Mutex<Vec<Gpu>>>,
    stopped: Arc<AtomicBool>,
}

impl NvidiaWatcher {
    /// Starts to watch, with this time between two questions, or more if a card must be left alone.
    /// Without NVIDIA's driver there are simply no cards.
    pub fn start(interval: Duration) -> Self {
        let latest = Arc::default();
        let stopped = Arc::default();
        let watcher = Self {
            latest: Arc::clone(&latest),
            stopped: Arc::clone(&stopped),
        };
        thread::spawn(move || {
            watch(&latest, &stopped, interval, Path::new("/sys"), "nvidia-smi");
        });
        watcher
    }

    /// The last values, empty if there are none.
    pub fn latest(&self) -> Vec<Gpu> {
        let latest = self.latest.lock();
        latest.unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl Drop for NvidiaWatcher {
    fn drop(&mut self) {
        self.stopped.store(true, Relaxed);
    }
}

fn watch(
    latest: &Mutex<Vec<Gpu>>,
    stopped: &AtomicBool,
    interval: Duration,
    sys: &Path,
    program: &str,
) {
    while !stopped.load(Relaxed) {
        let gpus;
        let rest = rest(sys);
        // Asking would wake up a sleeping laptop card and empty the battery.
        if let Rest::Asleep(cards) = &rest {
            let old = latest
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            let asleep = |gpu| Gpu {
                asleep: true,
                ..gpu
            };
            gpus = without_values(cards, &old).map(asleep).collect();
        } else {
            let arguments = [parse::NVIDIA_QUERY, "--format=csv,noheader,nounits"];
            match ask(latest, sys, program, &arguments, TIMEOUT) {
                Some(answer) => gpus = answer,
                // Nobody can ask a card that was shown as sleeping.
                None => {
                    latest
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .clear();
                    return;
                }
            }
        }
        *latest.lock().unwrap_or_else(PoisonError::into_inner) = gpus;
        thread::sleep(match rest {
            Rest::Sparing => SPARING_INTERVAL.max(interval),
            Rest::Normal | Rest::Asleep(_) => interval,
        });
    }
}

/// The cards as the tool describes them, or nothing if there is no such tool.
fn ask(
    latest: &Mutex<Vec<Gpu>>,
    sys: &Path,
    program: &str,
    arguments: &[&str],
    timeout: Duration,
) -> Option<Vec<Gpu>> {
    match run(program, arguments, timeout) {
        Ok(Answer::Text(text)) => Some(parse::nvidia_smi(&text)),
        Ok(Answer::TimedOut(mut child)) => {
            let cards: Vec<_> = cards(sys).into_iter().map(|(id, _)| id).collect();
            let mut latest = latest.lock().unwrap_or_else(PoisonError::into_inner);
            let silent = |gpu| Gpu {
                silent: true,
                ..gpu
            };
            let silent: Vec<_> = without_values(&cards, &latest).map(silent).collect();
            latest.clone_from(&silent);
            drop(latest);
            // A process that hangs in the driver cannot even be killed. Wait here, so that there is
            // never a second one.
            let _ = child.kill();
            let _ = child.wait();
            Some(silent)
        }
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Ok(Answer::Failed) | Err(_) => Some(Vec::new()),
    }
}

/// How much the NVIDIA cards must be left alone. The tool always asks all of them.
#[derive(Debug, PartialEq)]
enum Rest {
    /// Not at all.
    Normal,
    /// One of them could fall asleep.
    Sparing,
    /// These are all cards, and all are switched off to save power.
    Asleep(Vec<GpuId>),
}

/// All NVIDIA cards that the system knows, without asking the driver.
fn cards(sys: &Path) -> Vec<(GpuId, Power)> {
    let devices = fs::read_dir(sys.join("bus/pci/devices"));
    let devices = devices.into_iter().flatten().flatten();
    devices
        .filter_map(|device| {
            let path = device.path();
            let read = |name: &str| fs::read_to_string(path.join(name)).ok();
            let nvidia = read("vendor")?.trim() == "0x10de";
            let graphics = read("class")?.starts_with("0x03");
            let id = GpuId::parse(&device.file_name().to_string_lossy())?;
            (nvidia && graphics).then(|| (id, power(&path)))
        })
        .collect()
}

fn rest(sys: &Path) -> Rest {
    let cards = cards(sys);
    if !cards.is_empty() && cards.iter().all(|(_, power)| *power == Power::Asleep) {
        Rest::Asleep(cards.into_iter().map(|(id, _)| id).collect())
    } else if cards.iter().any(|(_, power)| *power != Power::Normal) {
        Rest::Sparing
    } else {
        Rest::Normal
    }
}

/// Only the cards themselves. Their names are known if they had values before.
fn without_values(cards: &[GpuId], old: &[Gpu]) -> impl Iterator<Item = Gpu> {
    let card = |id: &GpuId| Gpu {
        id: *id,
        name: old
            .iter()
            .find(|gpu| gpu.id == *id)
            .and_then(|gpu| gpu.name.clone()),
        ..Gpu::default()
    };
    cards.iter().map(card)
}

enum Answer {
    Text(String),
    Failed,
    TimedOut(Child),
}

fn run(program: impl AsRef<OsStr>, arguments: &[&str], timeout: Duration) -> io::Result<Answer> {
    let mut child = Command::new(program)
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let start = Instant::now();
    // The answer is far smaller than the buffer of the pipe, so reading it later is fine.
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if start.elapsed() >= timeout {
            return Ok(Answer::TimedOut(child));
        }
        thread::sleep(POLL);
    };
    let mut text = String::new();
    if let Some(mut output) = child.stdout.take() {
        output.read_to_string(&mut text)?;
    }
    // Errors also arrive as normal text.
    Ok(if status.success() {
        Answer::Text(text)
    } else {
        Answer::Failed
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gives_the_text_only_after_success() {
        let long = Duration::from_secs(60);
        let answer = run("sh", &["-c", "echo hello"], long).unwrap();
        assert!(matches!(answer, Answer::Text(text) if text == "hello\n"));
        let answer = run("sh", &["-c", "echo error; exit 9"], long).unwrap();
        assert!(matches!(answer, Answer::Failed));
        let missing = run("sysmon-no-such-program", &[], long);
        assert!(missing.is_err_and(|error| error.kind() == ErrorKind::NotFound));
    }

    #[test]
    fn does_not_wait_for_a_program_that_hangs() {
        let answer = run("sleep", &["1000"], Duration::ZERO).unwrap();
        let Answer::TimedOut(mut child) = answer else {
            panic!("should time out");
        };
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[test]
    fn cards_that_can_sleep_are_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let card = |bus: u8, vendor: &str, main: &str, status: &str| {
            let name = format!("0000:{bus:02x}:00.0");
            let device = dir.path().join("bus/pci/devices").join(name);
            fs::create_dir_all(device.join("power")).unwrap();
            for (file, text) in [
                ("vendor", vendor),
                ("class", "0x030000\n"),
                ("boot_vga", main),
                ("power/control", "auto\n"),
                ("power/runtime_status", status),
            ] {
                fs::write(device.join(file), text).unwrap();
            }
        };
        card(0, "0x8086\n", "1", "active\n");
        assert_eq!(rest(dir.path()), Rest::Normal, "no NVIDIA card at all");
        card(1, "0x10de\n", "0", "suspended\n");
        let id = GpuId::parse("0000:01:00.0").unwrap();
        assert_eq!(rest(dir.path()), Rest::Asleep(vec![id]));
        card(2, "0x10de\n", "1", "active\n");
        assert_eq!(rest(dir.path()), Rest::Sparing);
        card(1, "0x10de\n", "0", "active\n");
        assert_eq!(rest(dir.path()), Rest::Sparing);
    }

    #[test]
    fn without_the_tool_no_card_stays_asleep_forever() {
        let dir = tempfile::tempdir().unwrap();
        let latest = Mutex::new(vec![Gpu {
            asleep: true,
            ..Gpu::default()
        }]);
        let stopped = AtomicBool::new(false);
        watch(
            &latest,
            &stopped,
            Duration::ZERO,
            dir.path(),
            "sysmon-no-such-program",
        );
        assert!(latest.into_inner().unwrap().is_empty());
    }

    #[test]
    fn a_sleeping_card_keeps_its_name_but_no_values() {
        let id = GpuId::parse("0000:01:00.0").unwrap();
        let awake = Gpu {
            id,
            name: Some("GTX".into()),
            load: Some(5.0),
            ..Gpu::default()
        };
        let expected = Gpu {
            load: None,
            ..awake.clone()
        };
        let cards = |old: &[Gpu]| without_values(&[id], old).collect::<Vec<_>>();
        assert_eq!(cards(&[awake]), [expected]);
        assert_eq!(cards(&[])[0].name, None);
    }

    #[test]
    fn a_card_without_an_answer_keeps_its_name_but_no_values() {
        let dir = tempfile::tempdir().unwrap();
        let device = dir.path().join("bus/pci/devices/0000:01:00.0");
        fs::create_dir_all(&device).unwrap();
        fs::write(device.join("vendor"), "0x10de\n").unwrap();
        fs::write(device.join("class"), "0x030000\n").unwrap();
        let known = Gpu {
            id: GpuId::parse("0000:01:00.0").unwrap(),
            name: Some("GTX".into()),
            load: Some(5.0),
            ..Gpu::default()
        };
        let silent = Gpu {
            load: None,
            silent: true,
            ..known.clone()
        };
        let latest = Mutex::new(vec![known]);
        // Nobody answers at once, so this has to count as hanging.
        let answer = ask(&latest, dir.path(), "sleep", &["1000"], Duration::ZERO);
        assert_eq!(answer, Some(vec![silent.clone()]));
        assert_eq!(latest.into_inner().unwrap(), [silent]);
        let nobody = Mutex::default();
        let answer = ask(&nobody, dir.path(), "sleep", &["1000"], Duration::ZERO);
        assert_eq!(answer.unwrap()[0].name, None, "but it is there");
    }
}
