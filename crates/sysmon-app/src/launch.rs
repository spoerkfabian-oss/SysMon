//! Starts apps and opens the browser, apart from SysMon.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

/// Something that is opened for the user.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Launch {
    /// An app from the menu of the desktop.
    App {
        /// The name of its `.desktop` file without the ending.
        id: String,
        file: PathBuf,
    },
    /// Looks for these words on the internet.
    Search(String),
}

/// Opens it. May take a while. The error is a message for the user.
pub(crate) fn launch(launch: &Launch) -> Result<(), String> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let number = now.map_or(0, |time| time.as_nanos());
    let command = command(launch, number);
    // Without the group of its own it still works, for example where systemd is missing.
    if run(&command) || run(command.get(SCOPE..).unwrap_or_default()) {
        return Ok(());
    }
    Err(match launch {
        Launch::App { .. } => "It could not be opened again. Please open it from the menu.".into(),
        Launch::Search(_) => "The browser cannot be opened.".into(),
    })
}

/// How many words come before the command itself.
const SCOPE: usize = 7;

/// The words of the command. Each app gets a group of its own, named as desktops do it. Else Linux
/// would count it as a part of SysMon.
fn command(launch: &Launch, number: u128) -> Vec<String> {
    let (name, order, what) = match launch {
        Launch::App { id, file } => (escape(id), "launch", file.display().to_string()),
        Launch::Search(text) => ("search".into(), "open", address(text)),
    };
    let unit = format!("--unit=app-sysmon-{name}-{number}.scope");
    let scope = [
        "systemd-run",
        "--user",
        "--scope",
        "--quiet",
        "--collect",
        "--slice=app.slice",
        &unit,
    ];
    let words = scope.into_iter().chain(["gio", order, &what]);
    words.map(str::to_owned).collect()
}

fn run(words: &[String]) -> bool {
    let Some((program, arguments)) = words.split_first() else {
        return false;
    };
    let status = Command::new(program)
        .args(arguments)
        .current_dir(
            std::env::var_os("HOME")
                .as_deref()
                .map_or(Path::new("/"), Path::new),
        )
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    status.is_ok_and(|status| status.success())
}

/// Writes unusual letters as systemd does: a dash is `\x2d`.
fn escape(text: &str) -> String {
    encode(text, b"_.", "\\x", false)
}

fn address(text: &str) -> String {
    let words = encode(text.trim(), b"-._~", "%", true);
    format!("https://www.google.com/search?q={words}")
}

/// Keeps letters, digits and `usual`. All other bytes become `mark` and two digits.
fn encode(text: &str, usual: &[u8], mark: &str, upper: bool) -> String {
    let mut encoded = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || usual.contains(&byte) {
            encoded.push(char::from(byte));
        } else if upper {
            encoded.push_str(&format!("{mark}{byte:02X}"));
        } else {
            encoded.push_str(&format!("{mark}{byte:02x}"));
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_gets_a_group_with_its_name() {
        let app = Launch::App {
            id: "google-chrome".into(),
            file: "/usr/share/applications/google-chrome.desktop".into(),
        };
        let words = command(&app, 5);
        assert_eq!(
            words[..SCOPE].last().unwrap(),
            "--unit=app-sysmon-google\\x2dchrome-5.scope"
        );
        // The same group is found again in the list of programs.
        let group = "0::/user.slice/app.slice/app-sysmon-google\\x2dchrome-5.scope";
        assert_eq!(
            sysmon_sensors::parse::cgroup_app(group).as_deref(),
            Some("google-chrome")
        );
        assert_eq!(
            words[SCOPE..],
            [
                "gio",
                "launch",
                "/usr/share/applications/google-chrome.desktop"
            ]
        );
    }

    #[test]
    fn a_name_cannot_change_the_address() {
        let words = command(&Launch::Search(" a&b=ü #1/../ ".into()), 1);
        assert_eq!(
            words[SCOPE..],
            [
                "gio",
                "open",
                "https://www.google.com/search?q=a%26b%3D%C3%BC%20%231%2F..%2F"
            ]
        );
    }
}
