//! The keys Ctrl+Shift+Esc, which open SysMon from everywhere.
//!
//! The desktop listens to the keys, not SysMon. It keeps a list of the user's own keys in its
//! settings (GNOME, which Zorin OS and Ubuntu use). Nothing there is changed without a click.

use std::process::{Command, Stdio};

use crate::background;

const KEYS: &str = "<Primary><Shift>Escape";
const LIST: [&str; 2] = [
    "org.gnome.settings-daemon.plugins.media-keys",
    "custom-keybindings",
];
const OURS: &str =
    "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/sysmon-desktop/";
/// Where the keys of the desktop itself are.
const OTHERS: [&str; 5] = [
    "org.gnome.settings-daemon.plugins.media-keys",
    "org.gnome.desktop.wm.keybindings",
    "org.gnome.shell.keybindings",
    "org.gnome.mutter.keybindings",
    "org.gnome.mutter.wayland.keybindings",
];

/// Whether the keys open SysMon, or why that cannot be.
pub(crate) fn is_on() -> Result<bool, String> {
    Ok(entries()?.iter().any(|entry| entry == OURS))
}

/// Lets the keys open SysMon, or no longer.
pub(crate) fn switch(on: bool) -> Result<bool, String> {
    let mut entries = entries()?;
    entries.retain(|entry| entry != OURS);
    let ours = format!("{}.custom-keybinding:{OURS}", LIST[0]);
    if on {
        let own = |entry: &String| {
            let place = format!("{}.custom-keybinding:{entry}", LIST[0]);
            gsettings(&["get", &place, "binding"]).unwrap_or_default()
        };
        let desktop = |schema: &&str| gsettings(&["list-recursively", schema]).unwrap_or_default();
        let taken = entries.iter().map(own).chain(OTHERS.iter().map(desktop));
        if taken.into_iter().any(|text| has_keys(&text)) {
            return Err("Ctrl+Shift+Esc already does something else on your desktop.".into());
        }
        let program = background::path().map_err(|error| error.to_string())?;
        let program = program
            .to_str()
            .ok_or("SysMon is in a folder with a strange name.")?;
        let command = format!("{} --tab processes", quoted(program));
        // The entry comes into the list only when it is complete.
        for (name, value) in [("name", "SysMon"), ("command", &command), ("binding", KEYS)] {
            gsettings(&["set", &ours, name, &quoted(value)])?;
        }
        entries.push(OURS.into());
    }
    let texts: Vec<_> = entries.iter().map(|entry| quoted(entry)).collect();
    let list = match texts.is_empty() {
        true => "@as []".into(),
        false => format!("[{}]", texts.join(", ")),
    };
    gsettings(&["set", LIST[0], LIST[1], &list])?;
    if !on {
        // It is not in the list any more, so a rest of it would do nothing.
        let _ = gsettings(&["reset-recursively", &ours]);
    }
    Ok(on)
}

fn entries() -> Result<Vec<String>, String> {
    Ok(texts(&gsettings(&["get", LIST[0], LIST[1]])?))
}

fn gsettings(arguments: &[&str]) -> Result<String, String> {
    const MISSING: &str = "Your desktop does not offer this.";
    let output = Command::new("gsettings")
        .args(arguments)
        .stdin(Stdio::null())
        .output();
    let output = output.map_err(|_| MISSING)?;
    if !output.status.success() {
        return Err(MISSING.into());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// A text as `gsettings` reads it.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// The texts in a list like `['a', 'b']`.
fn texts(list: &str) -> Vec<String> {
    let mut texts = Vec::new();
    let mut letters = list.chars();
    while let Some(quote) = letters.find(|c| matches!(c, '\'' | '"')) {
        let mut text = String::new();
        while let Some(letter) = letters.next().filter(|letter| *letter != quote) {
            match letter {
                '\\' => text.extend(letters.next()),
                letter => text.push(letter),
            }
        }
        texts.push(text);
    }
    texts
}

/// Whether one of the texts in this output means Ctrl+Shift+Esc.
fn has_keys(output: &str) -> bool {
    texts(output).iter().any(|text| {
        let text = text.to_lowercase();
        let Some(held) = text.strip_suffix("escape") else {
            return false;
        };
        let mut held: Vec<_> = held.split_terminator('>').collect();
        held.sort_unstable();
        matches!(held[..], ["<control" | "<ctrl" | "<primary", "<shift"])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_are_read() {
        assert!(texts("@as []\n").is_empty());
        assert_eq!(texts("['/a/', \"it's\", 'b\\'c']"), ["/a/", "it's", "b'c"]);
        assert_eq!(texts(&quoted("a'b\\c")), ["a'b\\c"]);
    }

    #[test]
    fn the_same_keys_are_found_in_every_spelling() {
        assert!(has_keys(&quoted(KEYS)));
        assert!(has_keys(
            "org.gnome.x close ['<Alt>F4', '<Shift><Control>Escape']"
        ));
        for other in [
            "'<Shift>Escape'",
            "'<Primary><Shift><Alt>Escape'",
            "'Escape'",
            "@as []",
        ] {
            assert!(!has_keys(other), "{other}");
        }
    }
}
