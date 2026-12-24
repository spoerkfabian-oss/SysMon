//! Looks for new versions, downloads them, checks them and hands them to the package manager.
//!
//! Releases are called `build-<n>`. A program that was not built by the release workflow has no
//! number and never asks.

use std::fs::{self, DirBuilder, File};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context as _, Result, bail, ensure};
use rustix::fs::{FlockOperation, flock};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// The page for people.
pub(crate) const PAGE: &str = "https://github.com/spoerkfabian-oss/sysmon/releases/latest";
const PACKAGE: &str = "sysmon-desktop";
const FILE: &str = "SysMon-linux-amd64.deb";
/// No package will ever be this big.
const MAX_SIZE: u64 = 200 << 20;

/// The number of this build.
pub(crate) fn own_build() -> Option<u32> {
    option_env!("SYSMON_BUILD")?.parse().ok()
}

/// A version on GitHub.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Release {
    pub(crate) build: u32,
    /// The package for this computer.
    package: Option<Package>,
}

#[derive(Debug, Clone, PartialEq)]
struct Package {
    address: String,
    size: u64,
    sha256: String,
}

/// Where releases come from. Tests use their own.
#[derive(Debug, Clone)]
pub(crate) struct Source {
    api: String,
    /// Every download address must start like this.
    files: String,
    /// The folder for downloads. Only the user may read it.
    pub(crate) folder: Option<PathBuf>,
}

impl Source {
    pub(crate) fn github() -> Self {
        let absolute = |name: &str| {
            let path = std::env::var_os(name).map(PathBuf::from)?;
            path.is_absolute().then_some(path)
        };
        let cache = absolute("XDG_CACHE_HOME").or_else(|| Some(absolute("HOME")?.join(".cache")));
        Self {
            api: "https://api.github.com/repos/spoerkfabian-oss/sysmon/releases/latest".into(),
            files: "https://github.com/spoerkfabian-oss/sysmon/releases/download/".into(),
            folder: cache.map(|cache| cache.join("sysmon-desktop-update")),
        }
    }

    /// Finds nothing and asks nobody.
    #[cfg(test)]
    pub(crate) fn nowhere() -> Self {
        Self {
            api: "http://127.0.0.1:9/".into(),
            files: "http://127.0.0.1:9/".into(),
            folder: None,
        }
    }

    /// `None` if the tag is not the one of a release.
    #[cfg(test)]
    pub(crate) fn release_for_tests(tag: &str) -> Option<Release> {
        let page = "https://github.com/spoerkfabian-oss/sysmon";
        let text = tests::answer(page, tag, b"x").replace("/files/", "/releases/download/");
        Self::github().parse(&text)
    }

    fn agent(&self) -> ureq::Agent {
        let config = ureq::Agent::config_builder()
            .https_only(self.api.starts_with("https:"))
            .user_agent("SysMon")
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .timeout_global(Some(Duration::from_secs(1800)));
        config.build().into()
    }

    /// The newest release if it is newer than `own`. `None` also if nothing was released yet.
    pub(crate) fn newer(&self, own: u32) -> Result<Option<Release>> {
        let mut answer = match self.agent().get(&self.api).call() {
            Err(ureq::Error::StatusCode(404)) => return Ok(None),
            answer => answer.context("GitHub does not answer")?,
        };
        let text = answer.body_mut().read_to_string()?;
        let release = self.parse(&text).context("unknown answer from GitHub")?;
        Ok(Some(release).filter(|release| release.build > own))
    }

    fn parse(&self, text: &str) -> Option<Release> {
        let release: Value = serde_json::from_str(text).ok()?;
        let build = release["tag_name"].as_str()?.strip_prefix("build-")?;
        let mut files = release["assets"].as_array()?.iter();
        let package = files.find(|file| file["name"] == FILE).and_then(|file| {
            let sha256 = file["digest"].as_str()?.strip_prefix("sha256:")?;
            let address = file["browser_download_url"].as_str()?;
            Some(Package {
                address: address.starts_with(&self.files).then(|| address.into())?,
                size: file["size"].as_u64().filter(|size| *size <= MAX_SIZE)?,
                sha256: sha256.to_ascii_lowercase(),
            })
        });
        Some(Release {
            build: build.parse().ok()?,
            package,
        })
    }

    /// Downloads the package and checks it. Returns where it is.
    pub(crate) fn download(&self, release: &Release) -> Result<PathBuf> {
        let package = release.package.as_ref().context("no package")?;
        let folder = self.private_folder()?;
        let part = folder.join("download.part");
        // The system gives it back when this program ends, however that happens.
        let lock = File::create(folder.join("lock"))?;
        flock(&lock, FlockOperation::NonBlockingLockExclusive)
            .context("another download is running")?;
        let mut file = File::create(&part)?;
        let result = self.fetch(package, &mut file);
        let target = folder.join(package_name(release.build));
        let result = result.and_then(|()| Ok(fs::rename(&part, &target)?));
        if let Err(error) = result {
            // The error is more important than what is left of the file.
            let _ = fs::remove_file(&part);
            return Err(error);
        }
        Ok(target)
    }

    fn fetch(&self, package: &Package, file: &mut File) -> Result<()> {
        let answer = self.agent().get(&package.address).call()?;
        // One byte more, so that a longer file is noticed.
        let mut body = answer.into_body().into_reader().take(package.size + 1);
        let (mut hash, mut size) = (Sha256::new(), 0);
        let mut buffer = vec![0; 64 << 10];
        loop {
            let count = body.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            size += count as u64;
            hash.update(&buffer[..count]);
            file.write_all(&buffer[..count])?;
        }
        ensure!(size == package.size, "the download is not complete");
        let hash = hash.finalize();
        let hash: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();
        ensure!(hash == package.sha256, "the checksum is wrong");
        file.sync_all()?;
        Ok(())
    }

    /// Creates the folder. In a folder that others may write to, they could swap the package.
    fn private_folder(&self) -> Result<PathBuf> {
        let folder = self.folder.clone().context("no folder for downloads")?;
        if let Some(cache) = folder.parent() {
            fs::create_dir_all(cache)?;
        }
        if let Err(error) = DirBuilder::new().mode(0o700).create(&folder)
            && !folder.symlink_metadata().is_ok_and(|data| data.is_dir())
        {
            bail!("{}: {error}", folder.display());
        }
        fs::set_permissions(&folder, PermissionsExt::from_mode(0o700))?;
        Ok(folder)
    }

    /// Removes packages that are installed by now. Returns whether the last update failed; that is
    /// said only once.
    pub(crate) fn clean_up(&self, own: u32) -> bool {
        let Some(folder) = &self.folder else {
            return false;
        };
        for file in fs::read_dir(folder).into_iter().flatten().flatten() {
            let name = file.file_name();
            // A newer one may be waiting for its installation right now.
            if build_of(&name.to_string_lossy()).is_some_and(|build| build <= own) {
                // It is tried again at the next start.
                let _ = fs::remove_file(file.path());
            }
        }
        fs::remove_file(folder.join(FAILED)).is_ok()
    }
}

/// This file says that the last update failed.
const FAILED: &str = "failed";

fn package_name(build: u32) -> String {
    format!("build-{build}.deb")
}

fn build_of(name: &str) -> Option<u32> {
    let number = name.strip_prefix("build-")?.strip_suffix(".deb")?;
    number.parse().ok()
}

/// Whether the package manager has installed this program, so that it can also replace it.
pub(crate) fn is_package(program: &Path, root: &Path) -> bool {
    let list = format!("var/lib/dpkg/info/{PACKAGE}.list");
    program.starts_with(root.join("opt").join(PACKAGE)) && root.join(list).exists()
}

impl Release {
    /// Whether it has the file for a package installation.
    pub(crate) fn has_package(&self) -> bool {
        self.package.is_some()
    }
}

/// Waits until the program is closed, installs the package and starts the program again.
/// The arguments are its process number, the package, the file for failures and the program.
const INSTALL: &str = r#"
tries=0
while kill -0 "$1" 2>/dev/null; do
    tries=$((tries + 1))
    if [ "$tries" -gt 300 ]; then
        : > "$3"
        rm -f -- "$2"
        exit 1
    fi
    sleep 0.2
done
pkexec /usr/bin/apt-get -o DPkg::Lock::Timeout=300 install -y --no-install-recommends "$2" ||
    : > "$3"
rm -f -- "$2"
exec "$4"
"#;

/// Starts the installation. The program must close now.
pub(crate) fn install(package: &Path, program: &Path) -> Result<()> {
    installer(std::process::id(), package, program)?.spawn()?;
    Ok(())
}

fn installer(process: u32, package: &Path, program: &Path) -> Result<Command> {
    let folder = package.parent().context("no folder")?;
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", INSTALL, "sysmon-update"])
        .arg(process.to_string())
        .args([package, &folder.join(FAILED), program])
        .current_dir("/")
        .stdin(Stdio::null())
        // So that it survives the end of this program and of its terminal.
        .process_group(0);
    Ok(command)
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    const CONTENT: &[u8] = b"the new package";

    fn source(server: &str, folder: &Path) -> Source {
        Source {
            api: format!("{server}/latest"),
            files: format!("{server}/files/"),
            folder: Some(folder.join("cache/update")),
        }
    }

    pub(super) fn answer(server: &str, tag: &str, content: &[u8]) -> String {
        let hash = Sha256::digest(content);
        let hash: String = hash.iter().map(|byte| format!("{byte:02X}")).collect();
        serde_json::json!({
            "tag_name": tag,
            "assets": [
                { "name": "SysMon-linux-x86_64.tar.gz" },
                {
                    "name": FILE,
                    "size": content.len(),
                    "digest": format!("sha256:{hash}"),
                    "browser_download_url": format!("{server}/files/{tag}/{FILE}"),
                },
            ],
        })
        .to_string()
    }

    /// Answers a few questions on this computer: the release, and files with `content`.
    fn serve(tag: &'static str, promised: &[u8], content: Vec<u8>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let server = format!("http://{}", listener.local_addr().unwrap());
        let release = answer(&server, tag, promised).into_bytes();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
                let question = lines.next().unwrap().unwrap();
                while lines.next().is_some_and(|line| !line.unwrap().is_empty()) {}
                let body = match question.contains("/latest") {
                    true => &release,
                    false => &content,
                };
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(head.as_bytes()).unwrap();
                // The other side may stop early.
                let _ = stream.write_all(body);
            }
        });
        server
    }

    #[test]
    fn a_newer_release_is_downloaded_and_checked() {
        let dir = tempfile::tempdir().unwrap();
        let server = serve("build-7", CONTENT, CONTENT.to_vec());
        let source = source(&server, dir.path());
        assert_eq!(source.newer(7).unwrap(), None);
        let release = source.newer(6).unwrap().unwrap();
        assert_eq!(release.build, 7);
        let package = source.download(&release).unwrap();
        assert_eq!(fs::read(&package).unwrap(), CONTENT);
        let mode = fs::metadata(package.parent().unwrap())
            .unwrap()
            .permissions();
        assert_eq!(mode.mode() & 0o777, 0o700);
        // It stays until it is installed.
        assert!(!source.clean_up(6));
        assert!(package.exists());
        source.clean_up(7);
        assert!(!package.exists());
    }

    #[test]
    fn a_changed_or_cut_download_is_thrown_away() {
        for content in [
            &b"the bad package"[..],
            b"the new",
            b"the new package and more",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let server = serve("build-7", CONTENT, content.to_vec());
            let source = source(&server, dir.path());
            let release = source.newer(1).unwrap().unwrap();
            assert!(source.download(&release).is_err());
            let folder = source.folder.unwrap();
            let left = fs::read_dir(folder).unwrap().flatten();
            let left: Vec<_> = left.map(|file| file.file_name()).collect();
            assert_eq!(left, ["lock"]);
        }
    }

    #[test]
    fn only_one_download_at_a_time() {
        let dir = tempfile::tempdir().unwrap();
        let server = serve("build-7", CONTENT, CONTENT.to_vec());
        let source = source(&server, dir.path());
        let release = source.newer(1).unwrap().unwrap();
        let folder = source.private_folder().unwrap();
        // Left over from a crash.
        fs::write(folder.join("download.part"), "half").unwrap();
        let lock = File::create(folder.join("lock")).unwrap();
        flock(&lock, FlockOperation::LockExclusive).unwrap();
        assert!(source.download(&release).is_err());
        assert_eq!(fs::read(folder.join("download.part")).unwrap(), b"half");
        drop(lock);
        let package = source.download(&release).unwrap();
        assert_eq!(fs::read(package).unwrap(), CONTENT);
    }

    #[test]
    fn strange_releases_are_not_offered() {
        let source = Source::github();
        let good = answer(
            "https://github.com/spoerkfabian-oss/sysmon",
            "build-3",
            b"x",
        );
        let has_package = |text: &str| source.parse(text).map(|release| release.has_package());
        assert_eq!(has_package(&good), Some(false), "a foreign address");
        let good = good.replace("/sysmon/files/", "/sysmon/releases/download/");
        assert_eq!(has_package(&good), Some(true));
        assert_eq!(has_package(&good.replace("sha256:", "md5:")), Some(false));
        assert_eq!(has_package(&good.replace("build-3", "test-3")), None);
        assert_eq!(has_package("not JSON"), None);
    }

    #[test]
    fn only_the_package_updates_itself() {
        let root = tempfile::tempdir().unwrap();
        let program = root.path().join("opt/sysmon-desktop/sysmon");
        assert!(!is_package(&program, root.path()));
        let info = root.path().join("var/lib/dpkg/info");
        fs::create_dir_all(&info).unwrap();
        fs::write(info.join("sysmon-desktop.list"), "").unwrap();
        assert!(is_package(&program, root.path()));
        assert!(!is_package(
            &root.path().join("home/me/sysmon"),
            root.path()
        ));
    }

    /// Runs the script with a false `pkexec`. Returns what that was asked to do.
    fn run_installer(dir: &Path, source: &Source, code: u32) -> String {
        let folder = source.private_folder().unwrap();
        let script = |name: &str, text: &str| {
            let path = dir.join(name);
            fs::write(&path, format!("#!/bin/sh\n{text}\n")).unwrap();
            fs::set_permissions(&path, PermissionsExt::from_mode(0o755)).unwrap();
            path
        };
        let log = dir.join("log");
        script(
            "pkexec",
            &format!("echo \"$@\" >> '{}'; exit {code}", log.display()),
        );
        let program = script(
            "it's sysmon",
            &format!("echo started >> '{}'", log.display()),
        );
        let package = folder.join(package_name(9));
        fs::write(&package, CONTENT).unwrap();
        // A process that is already gone.
        let mut gone = Command::new("true").spawn().unwrap();
        gone.wait().unwrap();
        let mut command = installer(gone.id(), &package, &program).unwrap();
        let path = format!("{}:/usr/bin:/bin", dir.display());
        assert!(command.env("PATH", path).status().unwrap().success());
        assert!(!package.exists());
        fs::read_to_string(log).unwrap()
    }

    #[test]
    fn the_package_is_installed_and_the_program_started_again() {
        let dir = tempfile::tempdir().unwrap();
        let source = source("http://x", dir.path());
        let log = run_installer(dir.path(), &source, 0);
        let package = source.folder.as_ref().unwrap().join("build-9.deb");
        let expected = format!(
            "/usr/bin/apt-get -o DPkg::Lock::Timeout=300 install -y --no-install-recommends {}\n\
             started\n",
            package.display()
        );
        assert_eq!(log, expected);
        assert!(!source.clean_up(8));
    }

    #[test]
    fn a_failure_is_told_once() {
        let dir = tempfile::tempdir().unwrap();
        let source = source("http://x", dir.path());
        // The user closed the question for the password.
        let log = run_installer(dir.path(), &source, 126);
        assert!(log.ends_with("started\n"));
        assert!(source.clean_up(8));
        assert!(!source.clean_up(8));
    }

    /// Installs a real package: `UPDATE=new.deb cargo test -p sysmon-app -- --ignored real_update`
    /// as root in a container where an older package is installed.
    #[test]
    #[ignore = "changes the installed programs"]
    fn real_update() {
        let content = fs::read(std::env::var_os("UPDATE").unwrap()).unwrap();
        let build = || fs::read_to_string("/opt/sysmon-desktop/build.txt").unwrap();
        let own: u32 = build().trim().parse().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let server = serve("build-999999", &content.clone(), content);
        let source = source(&server, dir.path());
        assert!(is_package(
            Path::new("/opt/sysmon-desktop/sysmon"),
            Path::new("/")
        ));
        let release = source.newer(own).unwrap().unwrap();
        let package = source.download(&release).unwrap();
        // Asks for no password.
        let fake = dir.path().join("pkexec");
        fs::write(&fake, "#!/bin/sh\nexec \"$@\"\n").unwrap();
        fs::set_permissions(&fake, PermissionsExt::from_mode(0o755)).unwrap();
        // The script waits for this process.
        let mut program = Command::new("sleep").arg("0.3").spawn().unwrap();
        let id = program.id();
        thread::spawn(move || program.wait());
        let mut command = installer(id, &package, Path::new("/bin/true")).unwrap();
        let path = format!(
            "{}:{}",
            dir.path().display(),
            std::env::var("PATH").unwrap()
        );
        assert!(command.env("PATH", path).status().unwrap().success());
        assert!(!source.clean_up(own), "no failure");
        assert!(build().trim().parse::<u32>().unwrap() > own);
    }
}
