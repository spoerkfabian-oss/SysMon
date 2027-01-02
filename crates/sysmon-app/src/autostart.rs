//! Programs that start when the user logs in, from the `autostart` folders of the desktop.
//!
//! Switching one off never deletes it. A file of the user gets a line that says so, and one of the
//! system is covered by a file with the same name in the folder of the user, as the desktops want it.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::apps::{desktop_values, read_small};

/// Covers a file of the system. Only a file that is exactly this is ever taken away again.
const COVER: &str = "\
# Written by SysMon: this program is switched off. SysMon removes this file when you switch it on.
[Desktop Entry]
Type=Application
Name=Switched off
Hidden=true
X-GNOME-Autostart-enabled=false
";

/// Says that a program is off, for all desktops and for older parts of GNOME.
const KEYS: [&str; 2] = ["Hidden", "X-GNOME-Autostart-enabled"];

/// Where the files are.
#[derive(Debug, Clone)]
pub(crate) struct Folders {
    own: PathBuf,
    /// The first one counts if a file is in several.
    shared: Vec<PathBuf>,
    /// The names of the running desktop, for example `GNOME`.
    desktops: Vec<String>,
}

impl Folders {
    pub(crate) fn find() -> Option<Self> {
        let folder = |name: &str| std::env::var_os(name).map(PathBuf::from);
        let own = folder("XDG_CONFIG_HOME").filter(|path| path.is_absolute());
        let own = own.or_else(|| Some(folder("HOME")?.join(".config")))?;
        let shared = std::env::var_os("XDG_CONFIG_DIRS").filter(|dirs| !dirs.is_empty());
        let shared = shared.unwrap_or(OsString::from("/etc/xdg"));
        let desktops = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        Some(Self {
            own: own.join("autostart"),
            shared: std::env::split_paths(&shared)
                .filter(|path| path.is_absolute())
                .map(|path| path.join("autostart"))
                .collect(),
            desktops: desktops.split(':').map(str::to_owned).collect(),
        })
    }
}

/// A program that starts after logging in, or could.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Entry {
    /// The name of its file.
    pub(crate) file: String,
    pub(crate) name: String,
    pub(crate) comment: Option<String>,
    pub(crate) command: String,
    pub(crate) on: bool,
    /// Whether it came with the system and not from the user.
    pub(crate) shared: bool,
    /// Whether the desktop itself needs it.
    pub(crate) needed: bool,
}

/// All programs for this desktop, sorted by name.
pub(crate) fn list(folders: &Folders) -> Vec<Entry> {
    let mut files: BTreeMap<String, Vec<(bool, String)>> = BTreeMap::new();
    let all = folders.shared.iter().map(|folder| (true, folder));
    for (shared, folder) in std::iter::once((false, &folders.own)).chain(all) {
        for file in fs::read_dir(folder).into_iter().flatten().flatten() {
            let Ok(name) = file.file_name().into_string() else {
                continue;
            };
            if !name.ends_with(".desktop") {
                continue;
            }
            // A link without its file is no program.
            if let Ok(text) = read_small(&file.path()) {
                let text = String::from_utf8_lossy(&text).into_owned();
                files.entry(name).or_default().push((shared, text));
            }
        }
    }
    let entries = files.into_iter();
    let entries = entries.filter_map(|(file, texts)| entry(file, &texts, &folders.desktops));
    let mut entries: Vec<_> = entries.collect();
    entries.sort_by_cached_key(|entry| (entry.name.to_lowercase(), entry.file.clone()));
    entries
}

/// `texts` are the files with this name, the one that counts first.
fn entry(file: String, texts: &[(bool, String)], desktops: &[String]) -> Option<Entry> {
    let (_, first) = texts.first()?;
    let first = desktop_values(first);
    // One without a command covers the others, but starts nothing itself.
    let on = is_on(&first) && first.contains_key("Exec");
    let values = |text| Some(desktop_values(text)).filter(|values| values.contains_key("Exec"));
    let (shared, values) = texts
        .iter()
        .find_map(|(shared, text)| Some((*shared, values(text)?)))?;
    let get = |key| {
        values
            .get(key)
            .copied()
            .filter(|text: &&str| !text.is_empty())
    };
    let among = |key| {
        let names = get(key)?.split(';').collect::<Vec<_>>();
        Some(desktops.iter().any(|own| names.contains(&own.as_str())))
    };
    if among("OnlyShowIn") == Some(false) || among("NotShowIn") == Some(true) {
        return None;
    }
    if get("TryExec").is_some_and(|program| !exists(program)) {
        return None;
    }
    // The last phase is the one of usual apps.
    let phase = |(key, value): (&&str, &&str)| match *key {
        "X-GNOME-Autostart-Phase" => *value != "Applications",
        "X-GNOME-HiddenUnderSystemd" => true,
        key => key.eq_ignore_ascii_case("X-KDE-autostart-phase") && *value != "2",
    };
    Some(Entry {
        name: get("Name").unwrap_or(&file).to_owned(),
        comment: get("Comment").map(str::to_owned),
        command: get("Exec")?.to_owned(),
        on,
        shared: shared || texts.iter().any(|(shared, _)| *shared),
        needed: shared && values.iter().any(phase),
        file,
    })
}

fn is_on(values: &HashMap<&str, &str>) -> bool {
    let [hidden, enabled] = KEYS.map(|key| values.get(key).copied());
    hidden != Some("true") && enabled != Some("false")
}

fn exists(program: &str) -> bool {
    let folders = std::env::var_os("PATH").unwrap_or_default();
    // An absolute path replaces the folder.
    std::env::split_paths(&folders).any(|folder| folder.join(program).is_file())
}

/// Switches a program on or off.
pub(crate) fn switch(folders: &Folders, file: &str, on: bool) -> io::Result<()> {
    let path = folders.own.join(file);
    if path.parent() != Some(folders.own.as_path()) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let read = |path: &Path| {
        let text = String::from_utf8(read_small(path)?);
        text.map_err(|_| io::Error::from(io::ErrorKind::InvalidData))
    };
    let own = match read(&path) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    let mut shared = folders.shared.iter().map(|folder| folder.join(file));
    let shared = shared.find_map(|path| read(&path).ok());
    let starts = |text: &str| desktop_values(text).contains_key("Exec");
    let text = match (own, shared) {
        (None, None) => return Err(io::ErrorKind::NotFound.into()),
        (Some(own), _) if starts(&own) => switched(&own, on),
        (_, _) if !on => COVER.to_owned(),
        // SysMon has written this file itself, and nobody has changed it since.
        (Some(own), Some(shared)) if own == COVER && is_on(&desktop_values(&shared)) => {
            return fs::remove_file(&path);
        }
        // Without a command it would only cover the one of the system.
        (own, Some(shared)) => {
            let mut text = switched(&shared, true);
            for line in own
                .iter()
                .filter(|own| *own != COVER)
                .flat_map(|own| own.lines())
            {
                text += &format!("# {line}\n");
            }
            text
        }
        (Some(_), None) => return Err(io::ErrorKind::InvalidData.into()),
    };
    fs::create_dir_all(&folders.own)?;
    write(&path, &text)
}

/// Never leaves half a file. A link becomes a file, so that what it points to stays as it is.
fn write(path: &Path, text: &str) -> io::Result<()> {
    let folder = path.parent().unwrap_or(Path::new("/"));
    let mut new = tempfile::NamedTempFile::new_in(folder)?;
    new.write_all(text.as_bytes())?;
    if let Ok(old) = fs::metadata(path)
        && old.is_file()
    {
        new.as_file().set_permissions(old.permissions())?;
    }
    new.persist(path)?;
    Ok(())
}

/// The same file, but on or off. Everything else in it stays.
fn switched(text: &str, on: bool) -> String {
    let mut new = String::new();
    let mut inside = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            inside = trimmed == "[Desktop Entry]";
            new += line;
            new.push('\n');
            if inside && !on {
                new += "Hidden=true\nX-GNOME-Autostart-enabled=false\n";
            }
            continue;
        }
        let key = trimmed.split_once('=').map(|(key, _)| key.trim());
        if inside && key.is_some_and(|key| KEYS.contains(&key)) {
            continue;
        }
        new += line;
        new.push('\n');
    }
    new
}

#[cfg(test)]
impl Folders {
    pub(crate) fn below(dir: &Path) -> Self {
        let folders = Self {
            own: dir.join("own/autostart"),
            shared: vec![dir.join("shared")],
            desktops: vec!["zorin".into(), "GNOME".into()],
        };
        fs::create_dir_all(&folders.own).unwrap();
        fs::create_dir_all(&folders.shared[0]).unwrap();
        folders
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLOUD: &str = "[Desktop Entry]\nType=Application\nName=Cloud\nExec=cloud --quiet\n\
                         Comment=Keeps files\n\n[Desktop Action x]\nHidden=true\n";

    fn states(folders: &Folders) -> Vec<(String, bool)> {
        let entries = list(folders).into_iter();
        entries.map(|entry| (entry.name, entry.on)).collect()
    }

    #[test]
    fn a_program_of_the_user_is_switched_off_and_on() {
        let dir = tempfile::tempdir().unwrap();
        let folders = Folders::below(dir.path());
        let original = dir.path().join("cloud.desktop");
        fs::write(&original, CLOUD).unwrap();
        let link = folders.own.join("cloud.desktop");
        std::os::unix::fs::symlink(&original, &link).unwrap();
        assert_eq!(states(&folders), [("Cloud".into(), true)]);
        switch(&folders, "cloud.desktop", false).unwrap();
        assert_eq!(states(&folders), [("Cloud".into(), false)]);
        assert_eq!(fs::read_to_string(&original).unwrap(), CLOUD);
        switch(&folders, "cloud.desktop", true).unwrap();
        assert_eq!(states(&folders), [("Cloud".into(), true)]);
        assert_eq!(fs::read_to_string(&link).unwrap(), CLOUD);
        assert!(switch(&folders, "../cloud.desktop", false).is_err());
    }

    #[test]
    fn a_program_of_the_system_is_covered_and_uncovered() {
        let dir = tempfile::tempdir().unwrap();
        let mut folders = Folders::below(dir.path());
        folders.own = dir.path().join("not there yet/autostart");
        let file = folders.shared[0].join("cloud.desktop");
        fs::write(&file, CLOUD).unwrap();
        switch(&folders, "cloud.desktop", false).unwrap();
        let entry = &list(&folders)[0];
        assert!(!entry.on && entry.shared && entry.command == "cloud --quiet");
        // What others have written also covers it, but starts nothing after taking the lines away.
        let own = folders.own.join("cloud.desktop");
        let changed = format!("{COVER}Comment=mine\n");
        for text in [changed.as_str(), "", "[Desktop Entry]\nHidden=true\n"] {
            fs::write(&own, text).unwrap();
            assert_eq!(states(&folders), [("Cloud".into(), false)]);
            switch(&folders, "cloud.desktop", true).unwrap();
            assert_eq!(states(&folders), [("Cloud".into(), true)]);
            let new = fs::read_to_string(&own).unwrap();
            assert_eq!(desktop_values(&new).get("Exec"), Some(&"cloud --quiet"));
            assert_eq!(new.contains("# Comment=mine"), text == changed);
        }
        fs::write(&own, COVER).unwrap();
        switch(&folders, "cloud.desktop", true).unwrap();
        assert!(!own.exists());
        assert_eq!(states(&folders), [("Cloud".into(), true)]);
        assert_eq!(fs::read_to_string(&file).unwrap(), CLOUD);
    }

    #[test]
    fn one_that_the_system_has_switched_off_can_be_switched_on() {
        let dir = tempfile::tempdir().unwrap();
        let folders = Folders::below(dir.path());
        let off = switched(CLOUD, false);
        fs::write(folders.shared[0].join("cloud.desktop"), off).unwrap();
        for on in [true, false, true] {
            switch(&folders, "cloud.desktop", on).unwrap();
            assert_eq!(states(&folders), [("Cloud".into(), on)]);
        }
        assert!(switch(&folders, "unknown.desktop", false).is_err());
    }

    #[test]
    fn only_what_this_desktop_starts() {
        let dir = tempfile::tempdir().unwrap();
        let folders = Folders::below(dir.path());
        let write = |name: &str, more: &str| {
            let text = format!("[Desktop Entry]\nName={name}\nExec=x\n{more}\n");
            fs::write(folders.shared[0].join(format!("{name}.desktop")), text).unwrap();
        };
        write("kde", "OnlyShowIn=KDE;");
        write("not here", "NotShowIn=XFCE;GNOME;");
        write("missing", "TryExec=/nonexistent/program");
        write("shell", "OnlyShowIn=Unity;GNOME;\nTryExec=sh");
        write("part", "X-GNOME-Autostart-Phase=Initialization");
        write(
            "old",
            "X-GNOME-Autostart-enabled=false\nX-GNOME-Autostart-Phase=Applications",
        );
        fs::write(folders.shared[0].join("empty.desktop"), "").unwrap();
        let entries = list(&folders);
        let found: Vec<_> = entries.iter().map(|e| (&*e.name, e.on, e.needed)).collect();
        assert_eq!(
            found,
            [
                ("old", false, false),
                ("part", true, true),
                ("shell", true, false)
            ]
        );
    }

    #[test]
    fn a_pipe_does_not_block_the_list() {
        let dir = tempfile::tempdir().unwrap();
        let folders = Folders::below(dir.path());
        for folder in std::iter::once(&folders.own).chain(&folders.shared) {
            fs::create_dir_all(folder).unwrap();
        }
        crate::fake::pipe(&folders.own.join("a.desktop"));
        fs::write(folders.shared[0].join("a.desktop"), CLOUD).unwrap();
        assert_eq!(states(&folders), [("Cloud".into(), true)]);
        // What is there is unknown, so it is not replaced.
        assert!(switch(&folders, "a.desktop", false).is_err());
    }

    #[test]
    fn a_link_to_nothing_switches_off() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = tempfile::tempdir().unwrap();
        let folders = Folders::below(dir.path());
        fs::create_dir_all(&folders.own).unwrap();
        fs::create_dir_all(&folders.shared[0]).unwrap();
        fs::write(folders.shared[0].join("a.desktop"), CLOUD).unwrap();
        let own = folders.own.join("a.desktop");
        symlink("/dev/null", &own).unwrap();
        assert_eq!(states(&folders), [("Cloud".into(), false)]);
        switch(&folders, "a.desktop", true).unwrap();
        assert_eq!(states(&folders), [("Cloud".into(), true)]);
        // Not open for everybody, like the device is.
        let rights = own.metadata().unwrap().permissions().mode();
        assert_eq!(rights & 0o022, 0);
    }
}
