//! Finds out which package a program comes from. Asks only this computer.

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use sysmon_sensors::ProcessId;

use crate::apps::read_small;

/// Where the program of a process comes from, in words, or nothing if nobody knows.
pub(crate) fn find(id: ProcessId, program: &Path) -> Option<String> {
    let folder = Path::new("/proc").join(id.pid.to_string());
    // The program itself can have put anything there.
    if let Ok(text) = read_small(&folder.join("root/.flatpak-info"))
        && let Some(name) = flatpak(&String::from_utf8_lossy(&text))
    {
        return Some(format!("{name} (Flatpak)"));
    }
    let program = program.to_string_lossy();
    let program = program.strip_suffix(" (deleted)").unwrap_or(&program);
    if let Some(name) = by_path(program) {
        return Some(name);
    }
    // The list of this system says nothing about programs in a container.
    let place = |path: &Path| path.metadata().ok().map(|data| (data.dev(), data.ino()));
    let root = place(&folder.join("root/"));
    if root.is_some() && root != place(Path::new("/")) {
        return None;
    }
    let mut answered = false;
    for path in names(program) {
        let output = ask(&["-S", &escaped(&path)])?;
        answered = true;
        let Some(package) = owner(&output, &path) else {
            continue;
        };
        let version = ask(&["-W", "-f=${Version}", package]).unwrap_or_default();
        return Some(format!("{package} {}", version.trim()).trim().to_owned());
    }
    answered.then(|| "None. It was not installed with a package of the system.".into())
}

/// The answer of the system's list of packages, which is empty for something unknown.
fn ask(arguments: &[&str]) -> Option<String> {
    let output = Command::new("dpkg-query")
        .args(arguments)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The name in the file that Flatpak puts into each of its apps.
fn flatpak(text: &str) -> Option<&str> {
    text.lines().find_map(|line| line.strip_prefix("name="))
}

/// Packages that are recognised by their place.
fn by_path(program: &str) -> Option<String> {
    if let Some(rest) = program.strip_prefix("/snap/") {
        return Some(format!("{} (Snap)", rest.split('/').next()?));
    }
    program
        .contains("/.mount_")
        .then(|| "An AppImage, which needs no package.".into())
}

/// The list may know a file by its old place, because `/bin` and `/lib` now lead to `/usr`.
fn names(program: &str) -> Vec<String> {
    let old = program.strip_prefix("/usr").filter(|rest| {
        let starts = ["/bin/", "/sbin/", "/lib"];
        starts.iter().any(|start| rest.starts_with(start))
    });
    [Some(program), old]
        .into_iter()
        .flatten()
        .map(str::to_owned)
        .collect()
}

/// Some signs have a meaning for the program that is asked.
fn escaped(path: &str) -> String {
    let mut escaped = String::new();
    for letter in path.chars() {
        if matches!(letter, '*' | '?' | '[' | '\\') {
            escaped.push('\\');
        }
        escaped.push(letter);
    }
    escaped
}

/// The first package that has exactly this file.
fn owner<'a>(output: &'a str, path: &str) -> Option<&'a str> {
    let line = output.lines().find_map(|line| {
        let packages = line.strip_suffix(path)?.strip_suffix(": ")?;
        (!packages.starts_with("diversion by ")).then_some(packages)
    })?;
    line.split(", ").next()
}

/// What was found out for a program, so that it is not asked again each second.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Source {
    pub(crate) program: PathBuf,
    pub(crate) text: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_read() {
        let output = "diversion by a from: /usr/bin/x\nlibx:amd64, y: /usr/bin/x\nz: /usr/bin/xy\n";
        assert_eq!(owner(output, "/usr/bin/x"), Some("libx:amd64"));
        assert_eq!(owner(output, "/usr/bin/xy"), Some("z"));
        assert_eq!(owner("", "/usr/bin/x"), None);
        let info = "[Application]\nname=org.gimp.GIMP\nruntime=x\n";
        assert_eq!(flatpak(info), Some("org.gimp.GIMP"));
    }

    #[test]
    fn places_and_names() {
        let snap = by_path("/snap/firefox/123/usr/lib/firefox/firefox");
        assert_eq!(snap.as_deref(), Some("firefox (Snap)"));
        assert!(by_path("/tmp/.mount_Krita/usr/bin/krita").is_some());
        assert_eq!(by_path("/usr/bin/a"), None);
        assert_eq!(names("/usr/bin/a"), ["/usr/bin/a", "/bin/a"]);
        assert_eq!(names("/usr/share/a"), ["/usr/share/a"]);
        assert_eq!(escaped("/a[1]*"), "/a\\[1]\\*");
    }
}
