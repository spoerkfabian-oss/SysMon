//! More about a few processes, only read while somebody looks at them.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::parse;
use crate::process::ProcessId;
use crate::reader::{entries, file_name};

/// What some processes are and what they have open. Values of one process are those of the oldest,
/// which has usually started the others.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Details {
    /// The words with which it was started.
    pub command: Option<String>,
    /// The file of the program.
    pub program: Option<PathBuf>,
    /// The folder in which it works.
    pub folder: Option<PathBuf>,
    /// How long it has been running.
    pub running: Option<Duration>,
    /// The logical cores that it may use.
    pub cores: Vec<u32>,
    /// Threads of all of them.
    pub threads: Option<u32>,
    /// Open files of all of them, without devices and the like.
    pub files: BTreeSet<PathBuf>,
    /// Connections of all of them.
    pub connections: BTreeSet<Connection>,
    /// Whether Linux did not tell the files and connections of some.
    pub hidden: bool,
}

/// A connection to another computer or program.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Connection {
    /// The other side. `None` if it waits for others to connect.
    pub remote: Option<SocketAddr>,
    /// This side.
    pub local: SocketAddr,
    /// Whether it is UDP and not TCP.
    pub udp: bool,
}

impl Details {
    /// Reads them. This can take some milliseconds for programs with many open files.
    pub fn read(ids: &[ProcessId]) -> Self {
        Self::read_from(Path::new("/proc"), ids)
    }

    fn read_from(proc: &Path, ids: &[ProcessId]) -> Self {
        let mut details = Self::default();
        let mut sockets: HashMap<String, HashMap<u64, Connection>> = HashMap::new();
        let mut ids: Vec<_> = ids
            .iter()
            .filter(|id| ProcessId::find(proc, id.pid) == Some(**id))
            .collect();
        ids.sort_by_key(|id| (id.started, id.pid));
        for (place, id) in ids.iter().enumerate() {
            let folder = proc.join(id.pid.to_string());
            let text = |name: &str| {
                let bytes = fs::read(folder.join(name)).ok()?;
                Some(String::from_utf8_lossy(&bytes).into_owned())
            };
            let status = text("status").unwrap_or_default();
            if let Some(threads) =
                parse::status(&status, "Threads").and_then(|n| n.parse::<u32>().ok())
            {
                *details.threads.get_or_insert(0) += threads;
            }
            if place == 0 {
                let command = text("cmdline").map(|text| text.replace('\0', " "));
                details.command = command
                    .map(|text| text.trim().to_owned())
                    .filter(|text| !text.is_empty());
                details.program = fs::read_link(folder.join("exe")).ok();
                details.folder = fs::read_link(folder.join("cwd")).ok();
                let cores = parse::status(&status, "Cpus_allowed_list");
                details.cores = cores.map(parse::core_list).unwrap_or_default();
                let uptime = fs::read_to_string(proc.join("uptime")).ok();
                let ticks = rustix::param::clock_ticks_per_second() as f64;
                let started = Duration::from_secs_f64(id.started as f64 / ticks);
                details.running = uptime
                    .and_then(|text| parse::uptime(&text))
                    .and_then(|uptime| uptime.checked_sub(started));
            }
            let Ok(open) = fs::read_dir(folder.join("fd")) else {
                details.hidden = true;
                continue;
            };
            let mut inodes = HashSet::new();
            for link in open
                .flatten()
                .filter_map(|file| fs::read_link(file.path()).ok())
            {
                let name = link.to_string_lossy();
                if let Some(inode) = name.strip_prefix("socket:[") {
                    inodes.extend(inode.trim_end_matches(']').parse::<u64>());
                } else if is_file(&name) {
                    details.files.insert(link);
                }
            }
            if inodes.is_empty() {
                continue;
            }
            // Containers have networks of their own.
            let network = fs::read_link(folder.join("ns/net")).unwrap_or_default();
            let network = network.to_string_lossy().into_owned();
            let sockets = sockets.entry(network).or_insert_with(|| {
                let all = ["tcp", "tcp6", "udp", "udp6"].into_iter();
                let read = |name: &str| {
                    let text = text(&format!("net/{name}")).unwrap_or_default();
                    parse::sockets(&text, name.starts_with("udp"))
                };
                all.flat_map(read).collect()
            });
            let own = inodes.iter().filter_map(|inode| sockets.get(inode));
            details.connections.extend(own);
        }
        details
    }
}

/// Whether this is a file on a drive and not a device or something in the memory only.
fn is_file(name: &str) -> bool {
    let others = ["/dev/", "/proc/", "/sys/", "/memfd:"];
    name.starts_with('/') && !others.iter().any(|start| name.starts_with(start))
}

/// An address as in `/proc/net/tcp`, for example `0100007F:0035`.
pub(crate) fn address(text: &str) -> Option<SocketAddr> {
    let (address, port) = text.split_once(':')?;
    let port = u16::from_str_radix(port, 16).ok()?;
    let mut bytes = Vec::new();
    for start in (0..address.len()).step_by(8) {
        let word = u32::from_str_radix(address.get(start..start + 8)?, 16).ok()?;
        // Each word is written as the number that this computer sees in the memory.
        bytes.extend(word.to_ne_bytes());
    }
    let address = match <[u8; 4]>::try_from(bytes.as_slice()) {
        Ok(four) => IpAddr::V4(Ipv4Addr::from(four)),
        Err(_) => IpAddr::V6(Ipv6Addr::from(<[u8; 16]>::try_from(bytes.as_slice()).ok()?)),
    };
    Some(SocketAddr::new(address.to_canonical(), port))
}

/// The folders of the threads of a process, as numbers.
pub fn threads(id: ProcessId) -> Vec<u32> {
    if ProcessId::current(id.pid) != Some(id) {
        return Vec::new();
    }
    let folder = Path::new("/proc").join(id.pid.to_string()).join("task");
    let threads = entries(&folder);
    threads
        .iter()
        .filter_map(|path| file_name(path).parse().ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::net::TcpListener;

    use super::*;

    #[test]
    fn details_of_this_test_itself() {
        let id = ProcessId::current(std::process::id()).unwrap();
        let mut file = tempfile::NamedTempFile::new_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        file.write_all(b"x").unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let details = Details::read(&[id]);
        let program = std::env::current_exe().unwrap();
        assert_eq!(details.program.as_deref(), Some(program.as_path()));
        assert_eq!(details.folder, std::env::current_dir().ok());
        assert!(details.command.unwrap().contains("sysmon_sensors"));
        assert!(details.files.contains(file.path()), "{:?}", details.files);
        let connection = Connection {
            remote: None,
            local: listener.local_addr().unwrap(),
            udp: false,
        };
        assert!(details.connections.contains(&connection));
        assert!(!details.cores.is_empty() && !details.hidden);
        assert!(details.threads >= Some(1) && details.running.is_some());
        assert!(threads(id).contains(&id.pid));
        // Another process that has the same number.
        let other = ProcessId { started: 1, ..id };
        assert_eq!(Details::read(&[other]), Details::default());
        assert!(threads(other).is_empty());
    }

    #[test]
    fn only_real_files() {
        assert!(is_file("/home/a/film.mkv"));
        for name in [
            "/dev/null",
            "/memfd:x (deleted)",
            "pipe:[12]",
            "anon_inode:[eventfd]",
        ] {
            assert!(!is_file(name), "{name}");
        }
    }

    #[test]
    #[cfg(target_endian = "little")]
    fn addresses() {
        let of = |text| address(text).map(|address| address.to_string());
        assert_eq!(of("0100007F:0035").as_deref(), Some("127.0.0.1:53"));
        let six = "00000000000000000000000001000000:01BB";
        assert_eq!(of(six).as_deref(), Some("[::1]:443"));
        let mapped = "0000000000000000FFFF00000100007F:0050";
        assert_eq!(of(mapped).as_deref(), Some("127.0.0.1:80"));
        assert_eq!(of("0100:0035"), None);
        assert_eq!(of("nonsense"), None);
    }
}
