//! Shows files in the file manager of the system.

use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::{Command, Stdio};

use sysmon_sensors::ProcessId;

/// Opens the file manager. May take a while. The error is a message for the user.
pub(crate) fn show(path: &Path) -> Result<(), String> {
    let Ok(data) = path.symlink_metadata() else {
        return Err("This no longer exists. Scan the folder again.".into());
    };
    // This opens the folder around it and marks the file.
    let shown = run(
        "gdbus",
        &[
            "call",
            "--session",
            "--dest=org.freedesktop.FileManager1",
            "--object-path=/org/freedesktop/FileManager1",
            "--method=org.freedesktop.FileManager1.ShowItems",
            &format!("['{}']", uri(path)),
            "",
        ],
    );
    if shown {
        return Ok(());
    }
    // Never open a file itself, because that could start a program.
    let folder = if data.is_dir() {
        Some(path)
    } else {
        path.parent()
    };
    let opened = folder.is_some_and(|folder| run("xdg-open", &[&uri(folder)]));
    if opened {
        Ok(())
    } else {
        Err("The file manager cannot be opened.".into())
    }
}

/// Shows the file of this running program.
pub(crate) fn show_program(id: ProcessId, path: &Path) -> Result<(), String> {
    let running = Path::new("/proc").join(id.pid.to_string()).join("exe");
    if !same_file(&running, path) {
        // Packages like Flatpak have folders of their own, where the same path means another file.
        return Err(
            "The file is inside the package of the app, or an update has replaced it, so it \
             cannot be shown."
                .into(),
        );
    }
    show(path)
}

fn same_file(a: &Path, b: &Path) -> bool {
    let number = |path: &Path| {
        let data = path.metadata().ok()?;
        Some((data.dev(), data.ino()))
    };
    number(a).is_some_and(|a| number(b) == Some(a))
}

fn run(program: &str, arguments: &[&str]) -> bool {
    let status = Command::new(program)
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    status.is_ok_and(|status| status.success())
}

/// The path as an address. Every unusual byte is written as `%` and two digits, so quotes in a
/// name are harmless.
fn uri(path: &Path) -> String {
    let mut uri = String::from("file://");
    for byte in path.as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(byte) {
            uri.push(char::from(*byte));
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    uri
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use super::*;

    #[test]
    fn addresses_have_no_special_characters() {
        let path = Path::new(OsStr::from_bytes(b"/a b/it's \xff[1]%.txt"));
        assert_eq!(uri(path), "file:///a%20b/it%27s%20%FF%5B1%5D%25.txt");
        assert_eq!(uri(Path::new("/ä")), "file:///%C3%A4");
    }

    #[test]
    fn a_missing_file_gives_a_message() {
        assert!(show(Path::new("/no/such/file")).is_err());
    }
}
