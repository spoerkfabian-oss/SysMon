//! Updates from the releases on GitHub.
//!
//! The package is downloaded into a file without a name, which no other user can reach and which
//! disappears by itself. `packaging/run-update` then waits for the end of SysMon and hands the
//! file to `packaging/install-update`, which checks it again as administrator.

use std::fs::File;
use std::io::{self, PipeWriter, Read, Seek, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use sha2::{Digest, Sha256};
use thiserror::Error;
use ureq::Agent;

use crate::format;

const LATEST: &str = "https://api.github.com/repos/spoerkfabian-oss/SysMon/releases/latest";
/// The newest ones, for the news of those between.
const ALL: &str = "https://api.github.com/repos/spoerkfabian-oss/SysMon/releases?per_page=30";
/// Files from anywhere else are not downloaded.
const FILES: &str = "https://github.com/spoerkfabian-oss/SysMon/releases/download/";
const PACKAGE: &str = "SysMon-linux-amd64.deb";
pub(crate) const PROGRAM: &str = "/opt/sysmon-desktop/sysmon";
const INSTALLER: &str = "/opt/sysmon-desktop/install-update";
/// Exists while the system knows the package.
const PACKAGE_LIST: &str = "/var/lib/dpkg/info/sysmon-desktop.list";
pub(crate) const PKEXEC: &str = "/usr/bin/pkexec";
const SCRIPT: &str = include_str!("../../../packaging/run-update");
const MAX_ANSWER: u64 = 1024 * 1024;
/// The same limit as in `install-update`.
const MAX_PACKAGE: u64 = 100 * 1024 * 1024;

/// Where this copy of the program comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Origin {
    /// The `.deb`, with its build number. Only this one updates itself.
    Package(u32),
    /// The unpacked `.tar.gz`.
    Folder,
    /// Not built by the release workflow.
    Local,
}

/// The number of this build, if it was made by the release workflow.
pub(crate) fn build() -> Option<u32> {
    option_env!("SYSMON_BUILD").and_then(|build| build.parse().ok())
}

pub(crate) fn origin() -> Origin {
    let program = std::env::current_exe().unwrap_or_default();
    find_origin(build(), &program, Path::new(PACKAGE_LIST).exists())
}

fn find_origin(build: Option<u32>, program: &Path, package_known: bool) -> Origin {
    match build {
        None => Origin::Local,
        Some(build) if program == Path::new(PROGRAM) && package_known => Origin::Package(build),
        Some(_) => Origin::Folder,
    }
}

/// A newer version that can be installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Release {
    pub(crate) build: u32,
    /// Size of the package in bytes.
    pub(crate) size: u64,
    /// What is new, one line each.
    pub(crate) news: Vec<String>,
    url: String,
    sha256: String,
}

/// Why there is no update.
#[derive(Debug, Error)]
pub(crate) enum UpdateError {
    #[error("GitHub could not be reached ({0}).")]
    Network(#[from] ureq::Error),
    #[error("The download stopped ({0}).")]
    Io(#[from] io::Error),
    #[error("GitHub gave an answer that SysMon does not understand.")]
    Answer,
    #[error("The newest version has no package that can be checked and installed here.")]
    NoPackage,
    #[error("The downloaded file is damaged. Nothing was installed.")]
    Damaged,
}

#[cfg(test)]
impl Release {
    /// A release whose download fails at once, without any network.
    pub(crate) fn unreachable(build: u32) -> Self {
        Self {
            build,
            size: 9 * 1024 * 1024,
            news: vec!["The first news".into()],
            url: "http://127.0.0.1:1/".into(),
            sha256: String::new(),
        }
    }
}

/// Asks GitHub for a version that is newer than `own`.
pub(crate) fn check(own: u32) -> Result<Option<Release>, UpdateError> {
    let agent = agent(true);
    let text = |address| {
        let mut answer = agent.get(address).call()?;
        let body = answer.body_mut().with_config().limit(MAX_ANSWER);
        body.read_to_string()
    };
    let latest = match text(LATEST) {
        // Nothing has been published yet.
        Err(ureq::Error::StatusCode(404)) => return Ok(None),
        answer => answer?,
    };
    let mut release = parse_release(&latest, own)?;
    if let Some(release) = release.as_mut().filter(|release| release.build > own + 1)
        // The update works without them, too.
        && let Ok(all) = text(ALL)
    {
        release.news.extend(news_between(&all, own, release.build));
        release.news.truncate(MOST_NEWS);
    }
    Ok(release)
}

/// The news of the releases between these two, the newest first.
fn news_between(json: &str, own: u32, newest: u32) -> Vec<String> {
    let all: Vec<serde_json::Value> = serde_json::from_str(json).unwrap_or_default();
    let between = all.iter().filter_map(|release| {
        let build = build_of(release).filter(|build| (own + 1..newest).contains(build))?;
        let public = release["draft"] != true && release["prerelease"] != true;
        public.then(|| (build, news(release["body"].as_str().unwrap_or_default())))
    });
    let mut between: Vec<_> = between.collect();
    between.sort_by_key(|(build, _)| std::cmp::Reverse(*build));
    between.into_iter().flat_map(|(_, news)| news).collect()
}

fn build_of(release: &serde_json::Value) -> Option<u32> {
    let tag = release["tag_name"].as_str()?;
    tag.strip_prefix("build-")?.parse().ok()
}

fn parse_release(json: &str, own: u32) -> Result<Option<Release>, UpdateError> {
    let answer: serde_json::Value = serde_json::from_str(json).map_err(|_| UpdateError::Answer)?;
    let build = build_of(&answer).ok_or(UpdateError::Answer)?;
    if build <= own {
        return Ok(None);
    }
    let files = answer["assets"].as_array().ok_or(UpdateError::Answer)?;
    let package = files.iter().find(|file| file["name"] == PACKAGE);
    let release = package.and_then(|file| {
        let sha256 = file["digest"].as_str()?.strip_prefix("sha256:")?;
        let url = file["browser_download_url"].as_str()?;
        let size = file["size"].as_u64()?;
        let valid = sha256.len() == 64
            && sha256.bytes().all(|b| b.is_ascii_hexdigit())
            && url.starts_with(FILES)
            && (1..=MAX_PACKAGE).contains(&size);
        valid.then(|| Release {
            build,
            size,
            news: news(answer["body"].as_str().unwrap_or_default()),
            url: url.into(),
            sha256: sha256.to_ascii_lowercase(),
        })
    });
    release.map(Some).ok_or(UpdateError::NoPackage)
}

/// So many lines of news are shown at most.
const MOST_NEWS: usize = 40;

/// The lines of a list in the notes of a release.
fn news(notes: &str) -> Vec<String> {
    const LETTERS: usize = 200;
    let lines = notes.lines().filter_map(|line| line.strip_prefix("- "));
    let short = |line: &str| {
        let text: String = line.trim().chars().take(LETTERS).collect();
        format::name(text.as_ref())
    };
    lines.map(short).take(MOST_NEWS).collect()
}

fn agent(https_only: bool) -> Agent {
    let config = Agent::config_builder()
        .https_only(https_only)
        .user_agent("sysmon-desktop")
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_global(Some(Duration::from_secs(15 * 60)));
    config.build().into()
}

/// A downloaded package with the right checksum.
#[derive(Debug)]
pub(crate) struct Package {
    file: File,
    sha256: String,
}

impl PartialEq for Package {
    fn eq(&self, other: &Self) -> bool {
        self.sha256 == other.sha256
    }
}

#[cfg(test)]
impl Package {
    pub(crate) fn empty() -> Self {
        Self {
            file: tempfile::tempfile().unwrap(),
            sha256: String::new(),
        }
    }
}

pub(crate) fn download(release: &Release) -> Result<Package, UpdateError> {
    download_with(&agent(true), release)
}

fn download_with(agent: &Agent, release: &Release) -> Result<Package, UpdateError> {
    let answer = agent.get(&release.url).call()?;
    // One byte more shows that the file is too long.
    let mut source = answer.into_body().into_reader().take(release.size + 1);
    let mut file = tempfile::tempfile()?;
    let mut hasher = Sha256::new();
    let mut size = 0;
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let count = match source.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.into()),
        };
        hasher.update(&buffer[..count]);
        file.write_all(&buffer[..count])?;
        size += count as u64;
    }
    let sha256: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if size != release.size || sha256 != release.sha256 {
        return Err(UpdateError::Damaged);
    }
    file.rewind()?;
    Ok(Package { file, sha256 })
}

/// Keeps the installation waiting. It starts when this is dropped, at the latest when the
/// program ends.
#[derive(Debug)]
pub(crate) struct Waiting(#[expect(dead_code, reason = "only its end matters")] PipeWriter);

/// Prepares the installation. SysMon must close now; it is started again afterwards.
pub(crate) fn install(package: Package) -> io::Result<Waiting> {
    install_with(package, [PKEXEC, INSTALLER, PROGRAM].map(Path::new))
}

fn install_with(package: Package, [pkexec, installer, program]: [&Path; 3]) -> io::Result<Waiting> {
    let (reader, writer) = io::pipe()?;
    Command::new("/bin/sh")
        .args(["-c", SCRIPT, "sysmon-update"])
        .args([pkexec, installer])
        .arg(&package.sha256)
        .arg(program)
        .current_dir("/")
        .stdin(package.file)
        .stdout(reader)
        .stderr(Stdio::null())
        // Closing the terminal in which SysMon was started must not stop it.
        .process_group(0)
        .spawn()?;
    Ok(Waiting(writer))
}

/// What the user is told after an attempt to install.
pub(crate) fn explain_result(code: i32) -> Result<&'static str, String> {
    match code {
        0 => Ok("SysMon was updated."),
        126 => Err("The update was not installed, because the password was not entered.".into()),
        127 => Err("The update was not installed, because Linux did not allow it.".into()),
        3..=5 => Err(format!(
            "The update was not installed, because the package was refused (error {code})."
        )),
        _ => Err(format!(
            "The update could not be installed (error {code}). Please download the .deb package \
             from SysMon's page on GitHub and open it; that also shows the reason."
        )),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::net::TcpListener;
    use std::os::unix::fs::PermissionsExt;
    use std::thread;

    use super::*;

    const DIGEST: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    fn answer(change: impl Fn(&mut serde_json::Value)) -> Result<Option<Release>, UpdateError> {
        // Shortened answer of GitHub for a release of this kind.
        let mut json = serde_json::json!({
            "tag_name": "build-12",
            "draft": false,
            "prerelease": false,
            "assets": [
                { "name": "SysMon-linux-x86_64.tar.gz", "size": 5 },
                {
                    "name": PACKAGE,
                    "size": 3,
                    "digest": format!("sha256:{DIGEST}"),
                    "browser_download_url": format!("{FILES}build-12/{PACKAGE}"),
                },
            ],
        });
        change(&mut json);
        parse_release(&json.to_string(), 11)
    }

    #[test]
    fn a_newer_release_is_offered() {
        let release = answer(|_| {}).unwrap().unwrap();
        assert_eq!((release.build, release.size), (12, 3));
        assert_eq!(release.sha256, DIGEST);
    }

    #[test]
    fn the_news_come_from_the_list_in_the_notes() {
        let news = |notes: &str| {
            let release = answer(|json| json["body"] = notes.into());
            release.unwrap().unwrap().news
        };
        let notes = "What is new:\r\n- One\r\n- Two\r\n\r\nDownload the .deb.";
        assert_eq!(news(notes), ["One", "Two"]);
        assert!(news("Only a sentence").is_empty());
        let long = news(&format!("- {}\n", "ä".repeat(500)).repeat(50));
        assert_eq!((long.len(), long[0].chars().count()), (40, 200));
    }

    #[test]
    fn who_skips_releases_sees_the_news_of_all() {
        let release = |tag: &str, text: &str, draft: bool| serde_json::json!({ "tag_name": tag, "body": format!("- {text}"), "draft": draft });
        let all = serde_json::json!([
            release("build-12", "newest", false),
            release("build-9", "nine", false),
            release("build-11", "eleven", false),
            release("build-10", "secret", true),
            release("build-8", "own", false),
            release("v1", "strange", false),
        ]);
        assert_eq!(news_between(&all.to_string(), 8, 12), ["eleven", "nine"]);
        assert!(news_between("{}", 8, 12).is_empty());
    }

    #[test]
    fn the_same_or_an_older_release_is_not_offered() {
        for tag in ["build-11", "build-3"] {
            assert_eq!(answer(|json| json["tag_name"] = tag.into()).unwrap(), None);
        }
    }

    #[test]
    fn a_release_that_cannot_be_checked_is_refused() {
        let other = "https://example.com/SysMon-linux-amd64.deb";
        for (field, value) in [
            ("name", "other.deb".into()),
            ("digest", serde_json::Value::Null),
            ("digest", "sha256:12".into()),
            ("digest", format!("sha512:{DIGEST}").into()),
            ("size", 0.into()),
            ("size", (MAX_PACKAGE + 1).into()),
            ("browser_download_url", other.into()),
        ] {
            let result = answer(|json| json["assets"][1][field] = value.clone());
            assert!(matches!(result, Err(UpdateError::NoPackage)), "{field}");
        }
    }

    #[test]
    fn a_strange_answer_is_an_error() {
        for text in ["", "[]", "{}", r#"{"tag_name":"v1.0","assets":[]}"#] {
            let result = parse_release(text, 1);
            assert!(matches!(result, Err(UpdateError::Answer)), "{text}");
        }
    }

    #[test]
    fn only_the_installed_package_updates_itself() {
        let installed = Path::new(PROGRAM);
        assert_eq!(find_origin(Some(4), installed, true), Origin::Package(4));
        assert_eq!(find_origin(Some(4), installed, false), Origin::Folder);
        let elsewhere = Path::new("/home/me/SysMon/sysmon");
        assert_eq!(find_origin(Some(4), elsewhere, true), Origin::Folder);
        assert_eq!(find_origin(None, installed, true), Origin::Local);
    }

    /// Answers one request with this text, from this computer.
    fn serve(body: &'static str, announced: usize) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut byte = [0];
            while !request.ends_with(b"\r\n\r\n") {
                stream.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
            }
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {announced}\r\n\r\n");
            // The other side may hang up early.
            let _ = stream.write_all((head + body).as_bytes());
        });
        format!("http://{address}/file")
    }

    fn fetch(body: &'static str, announced: usize) -> Result<Package, UpdateError> {
        let release = Release {
            build: 12,
            size: 3,
            news: Vec::new(),
            url: serve(body, announced),
            sha256: DIGEST.into(),
        };
        // Without the proxy of the computer that runs the tests.
        let config = Agent::config_builder().proxy(None);
        download_with(&config.build().into(), &release)
    }

    #[test]
    fn a_good_download_is_ready_to_read() {
        let mut package = fetch("abc", 3).unwrap();
        let mut text = String::new();
        package.file.read_to_string(&mut text).unwrap();
        assert_eq!(text, "abc");
    }

    #[test]
    fn a_wrong_download_is_refused() {
        for (body, announced) in [("abd", 3), ("ab", 2), ("abcabc", 6)] {
            let result = fetch(body, announced);
            assert!(matches!(result, Err(UpdateError::Damaged)), "{body}");
        }
        assert!(matches!(fetch("ab", 3), Err(UpdateError::Io(_))), "cut off");
    }

    #[test]
    fn only_encrypted_connections_are_used() {
        assert!(
            agent(true)
                .get("http://127.0.0.1:1/")
                .call()
                .is_err_and(|error| matches!(error, ureq::Error::RequireHttpsOnly(_)))
        );
    }

    /// Runs the script with fake programs in a folder with a difficult name. Returns what they
    /// have written.
    fn run_script(code: i32) -> (String, String) {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path().join("it's a \"folder\" $HOME");
        fs::create_dir(&dir).unwrap();
        let program = |name: &str, text: String| {
            let path = dir.join(name);
            fs::write(
                &path,
                format!("#!/bin/sh\ncd \"$(dirname \"$0\")\"\n{text}\n"),
            )
            .unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
            path
        };
        let pkexec = program(
            "pkexec",
            format!("{{ echo \"$@\"; cat; }} > asked\nexit {code}"),
        );
        // Opening the pipe for writing waits for the reader below.
        let sysmon = program("sysmon", "echo \"$@\" > started".into());
        let started = dir.join("started");
        rustix::fs::mknodat(
            rustix::fs::CWD,
            &started,
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
            0,
        )
        .unwrap();
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(b"abc").unwrap();
        file.rewind().unwrap();
        let package = Package {
            file,
            sha256: DIGEST.into(),
        };
        let waiting = install_with(package, [&pkexec, Path::new("/x/install"), &sysmon]).unwrap();
        drop(waiting);
        let started = fs::read_to_string(started).unwrap();
        (fs::read_to_string(dir.join("asked")).unwrap(), started)
    }

    #[test]
    fn the_script_installs_and_starts_the_program_again() {
        let (asked, started) = run_script(0);
        assert_eq!(
            asked,
            format!("--disable-internal-agent /x/install {DIGEST}\nabc")
        );
        assert_eq!(started, "--update-result 0\n");
    }

    #[test]
    fn a_failure_is_reported_to_the_new_program() {
        assert_eq!(run_script(126).1, "--update-result 126\n");
        assert!(explain_result(126).unwrap_err().contains("password"));
        assert!(explain_result(127).unwrap_err().contains("did not allow"));
        assert!(explain_result(5).unwrap_err().contains("refused (error 5)"));
        assert!(explain_result(100).unwrap_err().contains("open it"));
        assert!(explain_result(0).is_ok());
    }
}
