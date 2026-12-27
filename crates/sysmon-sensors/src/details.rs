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
    /// The oldest of them.
    pub oldest: Option<ProcessId>,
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
        let mut sockets = Sockets::default();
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
                details.oldest = Some(**id);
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
                if let Some(inode) = socket(&name) {
                    inodes.insert(inode);
                } else if is_file(&name) {
                    details.files.insert(link);
                }
            }
            details.connections.extend(sockets.of(&folder, &inodes));
        }
        details
    }
}

/// All connections of the computer, by the network that they belong to.
#[derive(Default)]
struct Sockets(HashMap<PathBuf, HashMap<u64, Connection>>);

impl Sockets {
    /// Those with these numbers. `folder` is that of the process in `/proc`.
    fn of(&mut self, folder: &Path, inodes: &HashSet<u64>) -> Vec<Connection> {
        if inodes.is_empty() {
            return Vec::new();
        }
        // Containers have networks of their own.
        let network = fs::read_link(folder.join("ns/net")).unwrap_or_default();
        let all = self.0.entry(network).or_insert_with(|| {
            let read = |name: &str| {
                let text = fs::read_to_string(folder.join("net").join(name));
                parse::sockets(&text.unwrap_or_default(), name.starts_with("udp"))
            };
            ["tcp", "tcp6", "udp", "udp6"]
                .into_iter()
                .flat_map(read)
                .collect()
        });
        inodes
            .iter()
            .filter_map(|inode| all.get(inode).copied())
            .collect()
    }
}

/// The number of a socket, from what an open file leads to.
fn socket(name: &str) -> Option<u64> {
    name.strip_prefix("socket:[")?
        .strip_suffix(']')?
        .parse()
        .ok()
}

/// The connections of each of these processes, without those that have none.
pub fn connections(ids: &[ProcessId]) -> HashMap<ProcessId, BTreeSet<Connection>> {
    let mut sockets = Sockets::default();
    let mut all = HashMap::new();
    for id in ids {
        if ProcessId::current(id.pid) != Some(*id) {
            continue;
        }
        let folder = Path::new("/proc").join(id.pid.to_string());
        let files = fs::read_dir(folder.join("fd"))
            .into_iter()
            .flatten()
            .flatten();
        let links = files.filter_map(|file| fs::read_link(file.path()).ok());
        let inodes = links
            .filter_map(|link| socket(&link.to_string_lossy()))
            .collect();
        let own: BTreeSet<_> = sockets.of(&folder, &inodes).into_iter().collect();
        if !own.is_empty() {
            all.insert(*id, own);
        }
    }
    all
}

/// The addresses of the network devices, by the names of these. Without those that only count
/// inside the same cable, which every device has.
pub fn addresses() -> Vec<(String, IpAddr)> {
    let all = nix::ifaddrs::getifaddrs().into_iter().flatten();
    let address = |device: nix::ifaddrs::InterfaceAddress| {
        let address = device.address?;
        let four = address
            .as_sockaddr_in()
            .map(|address| IpAddr::V4(address.ip()));
        let six = || Some(IpAddr::V6(address.as_sockaddr_in6()?.ip()));
        let address = four.or_else(six)?;
        let local = matches!(address, IpAddr::V6(six) if six.is_unicast_link_local());
        (!local).then_some((device.interface_name, address))
    };
    all.filter_map(address).collect()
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
        let all = connections(&[id]);
        assert!(all[&id].contains(&connection));
        // Every computer can talk to itself.
        let here = ("lo".to_owned(), IpAddr::V4(Ipv4Addr::LOCALHOST));
        assert!(addresses().contains(&here));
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
    fn addresses_are_text_of_numbers() {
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
