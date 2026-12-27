//! Who is logged in, and what the programs of each user use.

use std::collections::BTreeMap;
use std::process::{Command, Stdio};

use sysmon_sensors::Process;

use crate::processes::Uses;

/// The numbers that Linux gives to people. Services have others.
const PEOPLE: std::ops::RangeInclusive<u32> = 1000..=60000;

/// Somebody with an account on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Account {
    number: u32,
    name: String,
    /// Whether they are logged in, and if so, whether they are the one at the screen.
    login: Option<bool>,
}

/// A line in the list.
#[derive(Debug, PartialEq)]
pub(crate) struct UserLine {
    pub(crate) name: String,
    pub(crate) state: &'static str,
    pub(crate) processes: usize,
    pub(crate) uses: Uses,
}

/// Asks the system who is logged in, and what the names are.
pub(crate) fn read() -> Vec<Account> {
    let ask = |arguments: &[&str]| {
        let command = Command::new("loginctl")
            .args(arguments)
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .output();
        let output = command.ok().filter(|output| output.status.success());
        output.map_or(String::new(), |output| {
            String::from_utf8_lossy(&output.stdout).into_owned()
        })
    };
    let users = ask(&["list-users", "--no-legend", "--no-pager"]);
    let numbers = users
        .lines()
        .filter_map(|line| line.split_whitespace().next());
    let mut arguments = vec!["show-user", "--no-pager", "--property=UID,State", "--"];
    arguments.extend(numbers);
    let states = match arguments.len() {
        // Without a number it would describe the service itself.
        ..=4 => String::new(),
        _ => ask(&arguments),
    };
    let names = std::fs::read("/etc/passwd").unwrap_or_default();
    accounts(&String::from_utf8_lossy(&names), &states)
}

/// `passwd` is the file with this name, `states` the output of `loginctl show-user`.
fn accounts(passwd: &str, states: &str) -> Vec<Account> {
    let mut logins = BTreeMap::new();
    for part in states.split("\n\n") {
        let get = |key: &str| part.lines().find_map(|line| line.strip_prefix(key));
        if let Some(number) = get("UID=").and_then(|number| number.parse::<u32>().ok()) {
            // Somebody who has left can still have services that run.
            let login = match get("State=") {
                Some("active") => Some(true),
                Some("online") => Some(false),
                _ => None,
            };
            logins.insert(number, login);
        }
    }
    let account = |line: &str| {
        let mut fields = line.split(':');
        let (name, number) = (fields.next()?, fields.nth(1)?.parse().ok()?);
        Some(Account {
            number,
            name: name.to_owned(),
            login: logins.get(&number).copied().flatten(),
        })
    };
    passwd.lines().filter_map(account).collect()
}

/// Everybody who is logged in or has running programs, and the system as the last line.
pub(crate) fn lines(accounts: &[Account], processes: &[Process]) -> Vec<UserLine> {
    let mut people: BTreeMap<u32, Vec<&Process>> = BTreeMap::new();
    let mut system = Vec::new();
    for process in processes {
        match process.user {
            Some(user) if PEOPLE.contains(&user) => {
                people.entry(user).or_default().push(process);
            }
            Some(_) => system.push(process),
            // It has just ended.
            None => {}
        }
    }
    let here = accounts.iter().filter(|account| account.login.is_some());
    for account in here.filter(|account| PEOPLE.contains(&account.number)) {
        people.entry(account.number).or_default();
    }
    let line = |name, state, processes: Vec<&Process>| UserLine {
        name,
        state,
        processes: processes.len(),
        uses: Uses::of(processes),
    };
    let mut lines = Vec::new();
    for (number, processes) in people {
        let account = accounts.iter().find(|account| account.number == number);
        let name = account.map_or(format!("User {number}"), |account| account.name.clone());
        let state = match account.and_then(|account| account.login) {
            Some(true) => "At the screen now",
            Some(false) => "Logged in",
            None => "Only programs in the background",
        };
        lines.push(line(name, state, processes));
    }
    lines.push(line("System".into(), "Linux and its services", system));
    lines
}

#[cfg(test)]
impl Account {
    pub(crate) fn with(number: u32, name: &str, login: Option<bool>) -> Self {
        let name = name.into();
        Self {
            number,
            name,
            login,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_logins() {
        let passwd = "root:x:0:0:root:/root:/bin/bash\nanna:x:1000:1000:Anna,,,:/home/anna:/bin/sh\n\
                      ben:x:1001:1001::/home/ben:/bin/sh\nodd\n";
        let states = "UID=1000\nState=active\n\nUID=1001\nState=lingering\n";
        let expected = [
            Account::with(0, "root", None),
            Account::with(1000, "anna", Some(true)),
            Account::with(1001, "ben", None),
        ];
        assert_eq!(accounts(passwd, states), expected);
    }

    #[test]
    fn who_is_here_is_shown_even_without_programs() {
        let accounts = [
            Account::with(1000, "anna", Some(false)),
            Account::with(1001, "ben", None),
        ];
        let lines = lines(&accounts, &[]);
        let names: Vec<_> = lines.iter().map(|line| (&*line.name, line.state)).collect();
        assert_eq!(
            names,
            [("anna", "Logged in"), ("System", "Linux and its services")]
        );
        // Nothing was measured, so nothing is claimed.
        assert_eq!(lines[0].uses.load, None);
    }
}
