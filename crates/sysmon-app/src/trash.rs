//! Moves files to the trash. This is the only place that changes files of the user.
//!
//! The work is done by `gio trash`, the same as in the file manager. If it fails, nothing else is
//! tried; SysMon never deletes.

use std::ffi::{OsStr, OsString};
use std::io::{self, ErrorKind};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::SystemTime;

use sysmon_scan::{DuplicateFile, mount_points, same_content};

/// The program and its first arguments; the path is added as the last one.
pub(crate) fn command() -> Vec<OsString> {
    ["gio", "trash", "--"].map(OsString::from).to_vec()
}

/// Something that may be moved to the trash, as it was when the user was asked.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Checked {
    path: PathBuf,
    home: PathBuf,
    identity: Identity,
    /// If it goes as a duplicate, all files of its group with their paths.
    copies: Option<Vec<(DuplicateFile, PathBuf)>>,
}

/// Tells whether there is still the same thing at a path.
#[derive(Debug, Clone, PartialEq)]
struct Identity {
    device: u64,
    inode: u64,
    folder: bool,
    /// Size on the disk, length and time of the last change. Only for files, because folders
    /// change all the time.
    content: Option<(u64, u64, Option<SystemTime>)>,
}

impl Checked {
    /// It goes only because there is another file with the same content.
    pub(crate) fn only_with_copy(
        mut self,
        copies: Vec<(DuplicateFile, PathBuf)>,
    ) -> Result<Self, Refusal> {
        if !has_copy(&copies, &self.path) {
            return Err(Refusal::LastCopy);
        }
        self.copies = Some(copies);
        Ok(self)
    }

    /// Bytes on the disk for a file, `None` for a folder.
    pub(crate) fn file_size(&self) -> Option<u64> {
        self.identity.content.map(|(size, ..)| size)
    }
}

/// Whether the file and another one of its group are still as they were when compared.
fn has_copy(copies: &[(DuplicateFile, PathBuf)], path: &Path) -> bool {
    let unchanged = copies.iter().filter(|(file, path)| file.is_unchanged(path));
    let (itself, others): (Vec<_>, Vec<_>) = unchanged.partition(|(_, found)| found == path);
    !itself.is_empty() && !others.is_empty()
}

/// Makes sure that another file of the group really has the same content right now. `compare` reads
/// both completely, because a program can change a file and set its old time again.
fn find_equal_copy(
    copies: &[(DuplicateFile, PathBuf)],
    path: &Path,
    compare: impl Fn(&Path, &Path) -> io::Result<bool>,
) -> Result<(), Refusal> {
    if !has_copy(copies, path) {
        return Err(Refusal::LastCopy);
    }
    let mut refusal = Refusal::LastCopy;
    for (file, other) in copies {
        if other == path || !file.is_unchanged(other) {
            continue;
        }
        match compare(path, other) {
            // Nothing happened while they were read.
            Ok(true) if file.is_unchanged(other) => return Ok(()),
            Ok(_) => {}
            Err(_) => refusal = Refusal::Unreadable,
        }
    }
    Err(refusal)
}

/// Why something is not moved to the trash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// It is gone.
    Missing,
    /// It is something else than before.
    Changed,
    /// The whole system.
    System,
    /// The home folder or a folder around it.
    Home,
    /// Another drive is mounted there or inside.
    Drive,
    /// The trash itself or something in it.
    Trash,
    /// Not everything could be checked.
    Unknown,
    /// It was to go as a duplicate, but there is no other unchanged copy any more.
    LastCopy,
    /// It was to go as a duplicate, but the files could not be read to compare them.
    Unreadable,
}

/// What came out of moving something.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Outcome {
    /// It is in the trash.
    Moved,
    /// It is gone, but the program reported an error.
    Gone,
    /// Nothing was done.
    Refused(Refusal),
    /// It is still there. With the message of the program.
    Failed(String),
}

/// Checks whether something may be moved to the trash. `folder` is what the scan has found there.
pub(crate) fn check(path: &Path, folder: bool, home: Option<&Path>) -> Result<Checked, Refusal> {
    let mounts = mount_points().map_err(|_| Refusal::Unknown)?;
    let home = home.ok_or(Refusal::Unknown)?;
    let home = home.canonicalize().map_err(|_| Refusal::Unknown)?;
    let trash = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    let trash = trash.filter(|data| data.is_absolute());
    let trash = trash.map_or_else(
        || home.join(".local/share/Trash"),
        |data| data.join("Trash"),
    );
    // The trash can be a link to another place.
    let real_trash = trash.canonicalize().unwrap_or_else(|_| trash.clone());
    allowed(path, &home, &[&trash, &real_trash], &mounts)?;
    let identity = identity(path)?;
    if identity.folder != folder {
        return Err(Refusal::Changed);
    }
    Ok(Checked {
        path: path.to_path_buf(),
        home,
        identity,
        copies: None,
    })
}

fn allowed(path: &Path, home: &Path, trash: &[&Path], mounts: &[PathBuf]) -> Result<(), Refusal> {
    let normal = |part: Component| matches!(part, Component::RootDir | Component::Normal(_));
    if !path.is_absolute() || !path.components().all(normal) {
        return Err(Refusal::Unknown);
    }
    let Some(parent) = path.parent() else {
        return Err(Refusal::System);
    };
    if home.starts_with(path) {
        return Err(Refusal::Home);
    }
    if mounts.iter().any(|mount| mount.starts_with(path)) {
        return Err(Refusal::Drive);
    }
    // Other drives have their trash in `.Trash` or `.Trash-1000` at the top.
    let is_trash = |part: Component| {
        let name = part.as_os_str().as_bytes();
        name == b".Trash" || name.starts_with(b".Trash-")
    };
    let touches = |trash: &&Path| path.starts_with(trash) || trash.starts_with(path);
    if trash.iter().any(touches) || path.components().any(is_trash) {
        return Err(Refusal::Trash);
    }
    // If a folder on the way was replaced by a link, this would be another file.
    match parent.canonicalize() {
        Ok(real) if real == parent => Ok(()),
        Ok(_) => Err(Refusal::Changed),
        Err(error) if error.kind() == ErrorKind::NotFound => Err(Refusal::Missing),
        Err(_) => Err(Refusal::Unknown),
    }
}

fn identity(path: &Path) -> Result<Identity, Refusal> {
    const BLOCK: u64 = 512;
    // Does not follow a symbolic link.
    let data = path
        .symlink_metadata()
        .map_err(|error| match error.kind() {
            ErrorKind::NotFound | ErrorKind::NotADirectory => Refusal::Missing,
            _ => Refusal::Unknown,
        })?;
    let content = (data.blocks() * BLOCK, data.len(), data.modified().ok());
    Ok(Identity {
        device: data.dev(),
        inode: data.ino(),
        folder: data.is_dir(),
        content: (!data.is_dir()).then_some(content),
    })
}

/// Checks everything again and moves it. May take a while.
pub(crate) fn move_there(checked: &Checked, command: &[OsString]) -> Outcome {
    let path = &checked.path;
    let same = || match check(path, checked.identity.folder, Some(&checked.home)) {
        Ok(now) if now.identity == checked.identity && now.home == checked.home => Ok(()),
        Ok(_) => Err(Refusal::Changed),
        Err(refusal) => Err(refusal),
    };
    if let Err(refusal) = same() {
        return Outcome::Refused(refusal);
    }
    if let Some(copies) = &checked.copies {
        if let Err(refusal) = find_equal_copy(copies, path, same_content) {
            return Outcome::Refused(refusal);
        }
        // Comparing takes a while, so once more.
        if let Err(refusal) = same() {
            return Outcome::Refused(refusal);
        }
    }
    let Some((program, arguments)) = command.split_first() else {
        return Outcome::Failed(String::new());
    };
    let output = Command::new(program)
        .args(arguments)
        .arg(path)
        .stdin(Stdio::null())
        .output();
    let output = match output {
        Ok(output) => output,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            let program = OsStr::to_string_lossy(program);
            return Outcome::Failed(format!("The program “{program}” is missing."));
        }
        Err(error) => return Outcome::Failed(error.to_string()),
    };
    // Only believe it if the file is really gone. A program may have made a new one at once.
    let gone = match identity(path) {
        Ok(now) => (now.device, now.inode) != (checked.identity.device, checked.identity.inode),
        Err(refusal) => refusal == Refusal::Missing,
    };
    match (gone, output.status.success()) {
        (true, true) => Outcome::Moved,
        (true, false) => Outcome::Gone,
        (false, _) => Outcome::Failed(String::from_utf8_lossy(&output.stderr).trim().to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;

    use tempfile::TempDir;

    use super::*;

    /// A home folder with a file, and a place that plays the trash.
    fn home() -> (TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().canonicalize().unwrap();
        fs::create_dir_all(path.join("home/docs")).unwrap();
        fs::write(path.join("home/docs/file"), "text").unwrap();
        (dir, path)
    }

    fn shell(script: &str) -> Vec<OsString> {
        ["sh", "-c", script, "sh"].map(OsString::from).to_vec()
    }

    #[test]
    fn important_places_are_refused() {
        let (_dir, base) = home();
        let home = base.join("home");
        let trash = home.join(".local/share/Trash");
        fs::create_dir_all(trash.join("files")).unwrap();
        fs::create_dir_all(base.join("usb/.Trash-1000/files")).unwrap();
        let mounts = [PathBuf::from("/"), base.join("usb/stick")];
        let ask = |path: &Path| allowed(path, &home, &[&trash], &mounts);
        assert_eq!(ask(Path::new("/")), Err(Refusal::System));
        assert_eq!(ask(&home), Err(Refusal::Home));
        assert_eq!(ask(&base), Err(Refusal::Home));
        assert_eq!(ask(&base.join("usb/stick")), Err(Refusal::Drive));
        assert_eq!(ask(&base.join("usb")), Err(Refusal::Drive));
        assert_eq!(ask(&trash), Err(Refusal::Trash));
        assert_eq!(ask(&trash.join("files/a")), Err(Refusal::Trash));
        assert_eq!(ask(&home.join(".local")), Err(Refusal::Trash));
        let other = base.join("usb/.Trash-1000/files/a");
        assert_eq!(ask(&other), Err(Refusal::Trash));
        assert_eq!(ask(Path::new("docs")), Err(Refusal::Unknown));
        assert_eq!(ask(&home.join("docs/../docs/file")), Err(Refusal::Unknown));
        assert_eq!(ask(&home.join("gone/file")), Err(Refusal::Missing));
        symlink(home.join("docs"), home.join("link")).unwrap();
        assert_eq!(ask(&home.join("link/file")), Err(Refusal::Changed));
        assert_eq!(ask(&home.join("link")), Ok(()), "the link itself");
        assert_eq!(ask(&home.join("docs/file")), Ok(()));
        assert_eq!(ask(&home.join("docs")), Ok(()));
    }

    #[test]
    fn without_a_home_folder_nothing_is_moved() {
        let (_dir, base) = home();
        let file = base.join("home/docs/file");
        assert_eq!(check(&file, false, None), Err(Refusal::Unknown));
        let missing = base.join("missing");
        assert_eq!(check(&file, false, Some(&missing)), Err(Refusal::Unknown));
    }

    #[test]
    fn moves_exactly_the_given_path() {
        let (_dir, base) = home();
        let home = base.join("home");
        let name = "docs/a 'b' $(touch x); -c";
        fs::write(home.join(name), "text").unwrap();
        let checked = check(&home.join(name), false, Some(&home)).unwrap();
        let script = format!("mv -- \"$1\" '{}'", base.join("trashed").display());
        assert_eq!(move_there(&checked, &shell(&script)), Outcome::Moved);
        assert!(base.join("trashed").exists() && home.join("docs/file").exists());
    }

    #[test]
    fn a_folder_that_comes_back_at_once_was_still_moved() {
        let (_dir, base) = home();
        let home = base.join("home");
        let checked = check(&home.join("docs"), true, Some(&home)).unwrap();
        let script = format!("mv \"$1\" '{}' && mkdir \"$1\"", base.join("t").display());
        assert_eq!(move_there(&checked, &shell(&script)), Outcome::Moved);
        assert!(base.join("t/file").exists());
    }

    /// Leaves an empty file in the trash of the user who runs it.
    #[test]
    #[ignore = "uses the real trash"]
    fn the_real_program_moves_a_file() {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        let dir = tempfile::tempdir_in(&home).unwrap();
        let file = dir.path().canonicalize().unwrap().join("sysmon test ä");
        fs::write(&file, "").unwrap();
        let checked = check(&file, false, Some(&home)).unwrap();
        assert_eq!(move_there(&checked, &command()), Outcome::Moved);
    }

    #[test]
    fn a_failure_is_reported_and_nothing_else_is_tried() {
        let (_dir, base) = home();
        let home = base.join("home");
        let file = home.join("docs/file");
        let checked = check(&file, false, Some(&home)).unwrap();
        let failed = |text: &str| Outcome::Failed(text.into());
        let outcome = move_there(&checked, &shell("echo no >&2; exit 1"));
        assert_eq!(outcome, failed("no"));
        assert_eq!(move_there(&checked, &shell("exit 0")), failed(""));
        let outcome = move_there(&checked, &["sysmon-no-such-program".into()]);
        assert!(matches!(outcome, Outcome::Failed(text) if text.contains("missing")));
        assert!(file.exists());
        let outcome = move_there(&checked, &shell("mv \"$1\" \"$1.x\"; exit 1"));
        assert_eq!(outcome, Outcome::Gone);
    }

    #[test]
    fn the_trash_is_recognised_behind_a_link() {
        let (_dir, base) = home();
        let home = base.join("home");
        fs::create_dir_all(base.join("data/Trash/files")).unwrap();
        fs::write(base.join("data/Trash/files/x"), "").unwrap();
        fs::create_dir_all(home.join(".local/share")).unwrap();
        symlink(base.join("data/Trash"), home.join(".local/share/Trash")).unwrap();
        for (path, folder) in [("data/Trash", true), ("data/Trash/files/x", false)] {
            let result = check(&base.join(path), folder, Some(&home));
            assert_eq!(result, Err(Refusal::Trash), "{path}");
        }
    }

    #[test]
    fn a_file_that_changed_after_the_question_stays() {
        let (_dir, base) = home();
        let home = base.join("home");
        let file = home.join("docs/file");
        let checked = check(&file, false, Some(&home)).unwrap();
        let never = shell("rm -r \"$1\"");
        fs::write(&file, "other text").unwrap();
        let changed = Outcome::Refused(Refusal::Changed);
        assert_eq!(move_there(&checked, &never), changed);
        fs::remove_file(&file).unwrap();
        let missing = Outcome::Refused(Refusal::Missing);
        assert_eq!(move_there(&checked, &never), missing);
        fs::create_dir(&file).unwrap();
        assert_eq!(move_there(&checked, &never), changed);
        assert!(file.exists());
        assert_eq!(check(&file, false, Some(&home)), Err(Refusal::Changed));
    }

    #[test]
    fn a_duplicate_goes_only_if_another_file_really_has_the_same_content() {
        let (_dir, base) = home();
        let home = base.join("home");
        let (one, two) = (home.join("docs/one"), home.join("docs/two"));
        let content = vec![7; sysmon_scan::SMALLEST_DUPLICATE as usize];
        for file in [&one, &two] {
            fs::write(file, &content).unwrap();
        }
        let tree = sysmon_scan::start(home.clone()).wait().unwrap().tree;
        let found = sysmon_scan::find_duplicates(sysmon_scan::candidates(&tree)).wait();
        let files = found.groups[0].files.iter();
        let copies: Vec<_> = files
            .map(|file| (file.clone(), tree.path(file.node)))
            .collect();
        let checked = check(&one, false, Some(&home)).unwrap();
        let checked = checked.only_with_copy(copies).unwrap();
        // A program changes the other one, but neither its length nor its time.
        let time = two.metadata().unwrap().modified().unwrap();
        let rewrite = |last: u8| {
            let mut content = content.clone();
            *content.last_mut().unwrap() = last;
            fs::write(&two, content).unwrap();
            let file = fs::File::options().write(true).open(&two).unwrap();
            file.set_modified(time).unwrap();
        };
        let away = shell("mv \"$1\" \"$1.moved\"");
        rewrite(8);
        let refused = Outcome::Refused(Refusal::LastCopy);
        assert_eq!(move_there(&checked, &away), refused);
        assert!(one.exists());
        rewrite(7);
        let broken = |_: &Path, _: &Path| Err(io::Error::other("the drive is broken"));
        let copies = checked.copies.as_ref().unwrap();
        let answer = find_equal_copy(copies, &one, broken);
        assert_eq!(answer, Err(Refusal::Unreadable));
        assert_eq!(move_there(&checked, &away), Outcome::Moved);
    }

    /// Runs the real program with a home folder of its own.
    #[test]
    #[ignore = "needs gio"]
    fn the_real_program_takes_exactly_what_was_chosen() {
        use std::os::unix::ffi::OsStringExt;
        // `gio` takes nothing from folders like /tmp.
        let around = PathBuf::from(std::env::var_os("HOME").unwrap());
        let dir = tempfile::tempdir_in(around).unwrap();
        let home = dir.path().canonicalize().unwrap();
        let mut command: Vec<OsString> = ["env", "-u", "XDG_DATA_HOME"].map(Into::into).into();
        let mut set = OsString::from("HOME=");
        set.push(&home);
        command.push(set);
        command.extend(super::command());
        let names: Vec<OsString> = vec![
            "-rf".into(),
            "--help".into(),
            "a\nb".into(),
            " ".into(),
            "*".into(),
            "%2e%2e".into(),
            "trash:".into(),
            "file:".into(),
            "~".into(),
            "$(touch x)".into(),
            OsString::from_vec(vec![0xff, b'/' + 1, 0xfe]),
        ];
        let count = names.len();
        fs::write(home.join("keep"), "text").unwrap();
        fs::create_dir(home.join("full")).unwrap();
        fs::write(home.join("full/inside"), "text").unwrap();
        let listed = || {
            let entries = fs::read_dir(&home).unwrap().map(|entry| entry.unwrap());
            let mut names: Vec<_> = entries.map(|entry| entry.file_name()).collect();
            names.retain(|name| name != ".local");
            names.sort();
            names
        };
        let before = listed();
        for name in names {
            let path = home.join(&name);
            for kind in 0..4 {
                match kind {
                    0 => fs::write(&path, "text").unwrap(),
                    1 => fs::create_dir(&path).unwrap(),
                    2 => symlink(home.join("full"), &path).unwrap(),
                    _ => fs::hard_link(home.join("keep"), &path).unwrap(),
                }
                let checked = check(&path, kind == 1, Some(&home)).unwrap();
                assert_eq!(move_there(&checked, &command), Outcome::Moved, "{name:?}");
                assert_eq!(listed(), before, "{name:?} {kind}");
                assert!(home.join("full/inside").exists());
            }
        }
        // Nothing was deleted.
        let trash = home.join(".local/share/Trash/files");
        assert_eq!(fs::read_dir(trash).unwrap().count(), 4 * count);
        // The trash has no room for the longest names. Then the file stays.
        let path = home.join("x".repeat(255));
        fs::write(&path, "text").unwrap();
        let checked = check(&path, false, Some(&home)).unwrap();
        let outcome = move_there(&checked, &command);
        assert!(matches!(outcome, Outcome::Failed(_)) && path.exists());
    }
}
