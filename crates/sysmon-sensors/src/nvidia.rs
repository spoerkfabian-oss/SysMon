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
use crate::snapshot::Gpu;

const INTERVAL: Duration = Duration::from_secs(2);
const TIMEOUT: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(20);

/// Reads NVIDIA cards on its own thread, because the tool can be slow or hang.
pub struct NvidiaWatcher {
    latest: Arc<Mutex<Vec<Gpu>>>,
    stopped: Arc<AtomicBool>,
}

impl NvidiaWatcher {
    /// Starts to watch. Without NVIDIA's driver there are simply no cards.
    pub fn start() -> Self {
        let latest = Arc::default();
        let stopped = Arc::default();
        let watcher = Self {
            latest: Arc::clone(&latest),
            stopped: Arc::clone(&stopped),
        };
        thread::spawn(move || watch(&latest, &stopped));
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

fn watch(latest: &Mutex<Vec<Gpu>>, stopped: &AtomicBool) {
    while !stopped.load(Relaxed) {
        let mut gpus = Vec::new();
        // Asking would wake up a sleeping laptop card and empty the battery.
        if !asleep(Path::new("/sys")) {
            let arguments = [parse::NVIDIA_QUERY, "--format=csv,noheader,nounits"];
            match run("nvidia-smi", &arguments, TIMEOUT) {
                Ok(Answer::Text(text)) => gpus = parse::nvidia_smi(&text),
                Ok(Answer::Failed) => {}
                Ok(Answer::TimedOut(mut child)) => {
                    // A process that hangs in the driver cannot even be killed. Wait here, so
                    // that there is never a second one.
                    latest
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .clear();
                    let _ = child.kill();
                    let _ = child.wait();
                }
                Err(error) if error.kind() == ErrorKind::NotFound => return,
                Err(_) => {}
            }
        }
        *latest.lock().unwrap_or_else(PoisonError::into_inner) = gpus;
        thread::sleep(INTERVAL);
    }
}

/// Whether there are NVIDIA cards and all of them are switched off to save power.
fn asleep(sys: &Path) -> bool {
    let devices = fs::read_dir(sys.join("bus/pci/devices"));
    let mut cards = devices
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|device| {
            let read = |name: &str| fs::read_to_string(device.path().join(name)).ok();
            let nvidia = read("vendor")?.trim() == "0x10de";
            let graphics = read("class")?.starts_with("0x03");
            (nvidia && graphics).then(|| read("power/runtime_status"))
        });
    let suspended = |status: Option<String>| status.is_some_and(|s| s.trim() == "suspended");
    cards.next().is_some_and(suspended) && cards.all(suspended)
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
    fn asleep_only_if_all_cards_are_off() {
        let dir = tempfile::tempdir().unwrap();
        let card = |name: &str, vendor: &str, status: &str| {
            let device = dir.path().join("bus/pci/devices").join(name);
            fs::create_dir_all(device.join("power")).unwrap();
            fs::write(device.join("vendor"), vendor).unwrap();
            fs::write(device.join("class"), "0x030000\n").unwrap();
            fs::write(device.join("power/runtime_status"), status).unwrap();
        };
        card("0", "0x8086\n", "active\n");
        assert!(!asleep(dir.path()), "no NVIDIA card at all");
        card("1", "0x10de\n", "suspended\n");
        assert!(asleep(dir.path()));
        card("2", "0x10de\n", "active\n");
        assert!(!asleep(dir.path()));
    }
}
