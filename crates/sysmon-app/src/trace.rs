//! Shows Timesaver, our tool for finding slow places, how long the work of SysMon takes.
//!
//! The client of Timesaver has its own thread, which wakes up even if nobody listens. So it is
//! only started while Timesaver is open, which can be seen without connecting to it.

use std::fs;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use trace_client::{
    Config, DEFAULT_PORT, Handle, Name, Session, ThreadToken, begin_zone, set_program,
};

use crate::settings::Store;
use crate::update;

const INTERVAL: Duration = Duration::from_secs(2);
/// SysMon measures little, so a small buffer for each thread is enough.
const CONFIG: Config = Config {
    events_per_thread: 4096,
};

/// The fixed name of a long step of work. Never contains names of files or programs.
pub(crate) type Step = &'static Name;

/// Makes a [`Step`] from a text.
macro_rules! step {
    ($text:literal) => {{
        static NAME: trace_client::Name = trace_client::Name::new($text);
        &NAME
    }};
}
pub(crate) use step;

/// Decides whether there is a session with Timesaver.
#[derive(Default)]
pub(crate) struct Tracer {
    /// Grows with every session.
    number: AtomicU64,
    live: Mutex<Live>,
}

/// What belongs to the session of now.
#[derive(Default)]
struct Live {
    handle: Option<Handle>,
    /// Lines in Timesaver for work in the background that nobody uses now. Every job has a thread
    /// of its own; without using lines again, a long session would have hundreds of them.
    free: Vec<ThreadToken>,
}

impl Tracer {
    /// Looks for Timesaver until the program ends, as far as the settings allow it.
    pub(crate) fn start(self: &Arc<Self>, settings: Arc<Store>) {
        // The viewer lists several programs by name and build.
        let build = update::build().map_or_else(|| "local".into(), |build| build.to_string());
        set_program("SysMon", &build);
        let tracer = Arc::clone(self);
        thread::spawn(move || {
            let mut session = None;
            loop {
                tracer.check(&mut session, DEFAULT_PORT, &settings);
                thread::sleep(INTERVAL);
            }
        });
    }

    /// Starts or ends the session if something has changed.
    fn check(&self, session: &mut Option<Session>, port: u16, settings: &Store) {
        let listens = || {
            let table = fs::read_to_string("/proc/net/tcp").unwrap_or_default();
            listens(&table, port)
        };
        // Another window may have changed the settings, so ask the file.
        let wanted = listens() && settings.load().timesaver;
        if wanted == session.is_some() {
            return;
        }
        // Without a session nothing is measured. That is no problem of the user.
        *session = wanted
            .then(|| Session::connect(SocketAddr::from((Ipv4Addr::LOCALHOST, port)), CONFIG).ok())
            .flatten();
        let handle = session.as_ref().map(|session| session.handle().clone());
        self.use_handle(handle);
    }

    fn use_handle(&self, handle: Option<Handle>) {
        let mut live = self.live.lock().unwrap_or_else(PoisonError::into_inner);
        let new = handle.is_some();
        *live = Live {
            handle,
            free: Vec::new(),
        };
        if new {
            self.number.fetch_add(1, Relaxed);
        }
    }

    /// Does the work of a thread in the background and shows it to Timesaver as this step.
    pub(crate) fn measure<T>(&self, step: Step, work: impl FnOnce() -> T) -> T {
        let live = || self.live.lock().unwrap_or_else(PoisonError::into_inner);
        let (number, mut line) = {
            let mut live = live();
            let Some(handle) = live.handle.clone() else {
                drop(live);
                return work();
            };
            let free = live.free.pop();
            let line = free.unwrap_or_else(|| handle.prepare_thread("Background work"));
            (self.number.load(Relaxed), line)
        };
        let result = {
            let _scope = line.enter();
            let _zone = begin_zone(step);
            work()
        };
        let mut live = live();
        // A line belongs to its session.
        if live.handle.is_some() && self.number.load(Relaxed) == number {
            live.free.push(line);
        }
        result
    }
}

/// A thread that is measured.
pub(crate) struct Traced {
    tracer: Arc<Tracer>,
    name: &'static str,
    /// The last session it has joined.
    joined: u64,
}

impl Traced {
    pub(crate) fn new(tracer: Arc<Tracer>, name: &'static str) -> Self {
        Self {
            tracer,
            name,
            joined: 0,
        }
    }

    /// Joins a new session. Call it on the thread before each round of work.
    pub(crate) fn follow(&mut self) {
        let number = self.tracer.number.load(Relaxed);
        if number == self.joined {
            return;
        }
        // Never waits; else it is tried again in the next round.
        if let Ok(live) = self.tracer.live.try_lock() {
            if let Some(handle) = &live.handle {
                handle.register_thread(self.name);
            }
            self.joined = number;
        }
    }
}

/// Whether a program on this computer waits for connections at `127.0.0.1` and this port,
/// according to the content of `/proc/net/tcp`.
fn listens(table: &str, port: u16) -> bool {
    /// How Linux writes "waits for connections" there.
    const LISTEN: &str = "0A";
    let address = format!("0100007F:{port:04X}");
    table.lines().skip(1).any(|line| {
        let mut words = line.split_ascii_whitespace().skip(1);
        words.next() == Some(&address) && words.nth(1) == Some(LISTEN)
    })
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::io::Write;
    use std::net::TcpListener;

    use trace_client::{frame_mark, zone};
    use trace_format::TraceReader;

    use super::*;
    use crate::app::App;
    use crate::settings::Settings;
    use crate::state::{Action, Tab};

    #[test]
    fn a_waiting_viewer_is_recognised() {
        let table = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:BAB8 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 132 1 0 100 0 0 10 0
   1: 0100007F:B18B 0100007F:BAB9 01 00000000:00000000 00:00000000 00000000  1000        0 133 1 0 100 0 0 10 0
   2: 0100007F:BAB9 0100007F:B18B 01 00000000:00000000 00:00000000 00000000  1000        0 134 1 0 100 0 0 10 0";
        assert!(listens(table, 47800));
        assert!(!listens(table, 47801), "only a connection");
        assert!(!listens(table, 47802));
        assert!(!listens("", 47800));
    }

    /// What a viewer gets from one session with some work in it.
    fn watch(
        viewer: TcpListener,
        session: &mut Option<Session>,
        thread: &mut Traced,
        end: impl FnOnce(&mut Option<Session>, TcpListener),
    ) -> Vec<u8> {
        let (mut stream, _) = viewer.accept().unwrap();
        while !session.as_ref().unwrap().handle().is_connected() {
            thread::yield_now();
        }
        thread.follow();
        {
            zone!("Test work");
        }
        frame_mark!();
        end(session, viewer);
        assert!(session.is_none());
        let mut trace = Vec::new();
        stream.read_to_end(&mut trace).unwrap();
        trace
    }

    /// Keeps what a session writes.
    #[derive(Clone, Default)]
    struct Written(Arc<Mutex<Vec<u8>>>);

    impl Write for Written {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Written {
        /// Everything in the recording as text. The bytes themselves are compressed.
        fn read(&self) -> String {
            let bytes = self.0.lock().unwrap();
            let mut reader = TraceReader::new(bytes.as_slice()).unwrap();
            let chunks = std::iter::from_fn(|| reader.next_chunk().unwrap());
            chunks.map(|chunk| format!("{chunk:?}\n")).collect()
        }
    }

    #[test]
    fn long_steps_have_names_and_use_the_same_line_again() {
        let secret = tempfile::Builder::new().prefix("secret").tempdir().unwrap();
        std::fs::write(secret.path().join("secret.txt"), "x").unwrap();
        let mut app = App::new(&egui::Context::default());
        let written = Written::default();
        let session = Session::start_with(written.clone(), CONFIG).unwrap();
        let tracer = app.tracer();
        tracer.use_handle(Some(session.handle().clone()));

        app.scan(secret.path());
        app.finish_scan();
        assert!(app.state.view.is_some());
        let free = || tracer.live.lock().unwrap().free.len();
        // The result arrives a moment before the thread is done.
        let wait = || {
            while free() == 0 {
                thread::yield_now();
            }
        };
        wait();
        // Two kinds of work that the program starts in the background.
        app.act(Action::FindDuplicates);
        app.finish_duplicates();
        wait();
        app.act(Action::SelectTab(Tab::Processes));
        app.finish_jobs();
        // One after the other on different threads, then two at the same time.
        for _ in 0..3 {
            let tracer = Arc::clone(&tracer);
            let work = move || tracer.measure(step!("First step"), || ());
            thread::spawn(work).join().unwrap();
        }
        assert_eq!(free(), 1);
        tracer.measure(step!("Second step"), || {
            let tracer = Arc::clone(&tracer);
            let work = move || tracer.measure(step!("Third step"), || 3);
            assert_eq!(thread::spawn(work).join().unwrap(), 3);
        });
        assert_eq!(free(), 2);

        // Work that outlives its session leaves nothing behind for the next one.
        tracer.measure(step!("Long step"), || tracer.use_handle(None));
        assert_eq!(free(), 0);
        assert_eq!(tracer.measure(step!("Unseen step"), || 5), 5);
        session.finish().unwrap();
        let trace = written.read();
        for name in [
            "Scan",
            "Look for duplicates",
            "Look for apps",
            "First step",
            "Second step",
            "Third step",
        ] {
            assert!(trace.contains(name), "{name}: {trace}");
        }
        assert_eq!(trace.matches("Background work").count(), 2, "{trace}");
        assert!(!trace.contains("Unseen step"));
        assert!(!trace.contains("secret"), "no names of files");
    }

    #[test]
    fn measures_only_while_somebody_watches_and_the_user_allows_it() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        let settings = Store::new(file.clone());
        // Another window changes the file.
        let allow = |timesaver| {
            let other = Store::new(file.clone());
            other.change(
                Settings::load(&file),
                Settings {
                    timesaver,
                    ..Settings::default()
                },
            );
            other.save().unwrap();
        };
        let viewer = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = viewer.local_addr().unwrap().port();
        let tracer = Arc::new(Tracer::default());
        let mut thread = Traced::new(Arc::clone(&tracer), "Test thread");
        let mut session = None;
        let complete = |trace: &[u8]| {
            let has = |name: &str| {
                trace
                    .windows(name.len())
                    .any(|part| part == name.as_bytes())
            };
            has("Test thread") && has("Test work")
        };

        allow(false);
        tracer.check(&mut session, port, &settings);
        assert!(session.is_none(), "not allowed");
        allow(true);
        tracer.check(&mut session, port, &settings);
        let trace = watch(
            viewer.try_clone().unwrap(),
            &mut session,
            &mut thread,
            |session, _| {
                allow(false);
                tracer.check(session, port, &settings);
            },
        );
        assert!(complete(&trace));

        // The same thread joins the next session. This one ends because the viewer is closed.
        allow(true);
        tracer.check(&mut session, port, &settings);
        let trace = watch(viewer, &mut session, &mut thread, |session, viewer| {
            drop(viewer);
            // A program that another test is starting just now holds a copy for a moment.
            while session.is_some() {
                tracer.check(session, port, &settings);
                thread::yield_now();
            }
        });
        assert!(complete(&trace));
    }
}
