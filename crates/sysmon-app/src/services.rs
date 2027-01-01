//! The services of systemd: what runs in the background, and starting and stopping it.

use std::collections::HashMap;
use std::process::{Command, Stdio};

/// Who runs a service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Scope {
    System,
    /// Only for the user who is logged in.
    User,
}

/// A service by its name, for example `bluetooth.service`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct ServiceId {
    pub(crate) scope: Scope,
    pub(crate) name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Condition {
    /// It ended with an error.
    Failed,
    Running,
    /// Just being started or stopped.
    Changing,
    /// It had something to do once.
    Done,
    Stopped,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Service {
    pub(crate) id: ServiceId,
    /// What it is, in words.
    pub(crate) title: String,
    pub(crate) condition: Condition,
    /// Whether it starts with the computer. `None` if other services decide that.
    pub(crate) at_start: Option<bool>,
    /// Bytes.
    pub(crate) memory: Option<u64>,
    can_start: bool,
    can_stop: bool,
}

/// What can be done with a service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Order {
    Start,
    Stop,
    Restart,
}

impl Service {
    /// Why it cannot be changed here, if so.
    pub(crate) fn protection(&self) -> Option<&'static str> {
        const STARTS: [&str; 29] = [
            // Among these are services that switch the computer off or end the session.
            "systemd-",
            "rescue",
            "emergency",
            "debug-shell",
            "dbus",
            "polkit",
            "user@",
            "user-runtime-dir@",
            "getty@",
            "init",
            "gdm",
            "sddm",
            "lightdm",
            "lxdm",
            "greetd",
            "display-manager",
            "accounts-daemon",
            "gnome-session",
            "gnome-shell",
            "gnome-keyring",
            "gnome-terminal",
            "org.gnome.Shell",
            "org.gnome.SettingsDaemon",
            "plasma-",
            "xdg-desktop-portal",
            // They belong to going to sleep. Alone they would freeze the picture.
            "nvidia-suspend",
            "nvidia-hibernate",
            "nvidia-resume",
            "nvidia-persistenced",
        ];
        if STARTS.iter().any(|start| self.id.name.starts_with(start)) {
            Some("Your desktop or the whole system needs it.")
        } else if self.condition == Condition::Running && !self.can_stop {
            Some("The system does not allow stopping it.")
        } else {
            None
        }
    }

    /// Whether the user can start it again after stopping it.
    pub(crate) fn can_start(&self) -> bool {
        self.can_start
    }

    /// What makes sense now. Services that others start, for example while the computer shuts down,
    /// are never started here. They can only be stopped if they cannot be started by hand at all,
    /// because then the question says so.
    pub(crate) fn orders(&self) -> &'static [Order] {
        if self.protection().is_some() {
            return &[];
        }
        if !self.can_start {
            return match self.condition {
                Condition::Running => &[Order::Stop],
                _ => &[],
            };
        }
        match (self.condition, self.at_start) {
            (Condition::Running, Some(_)) => &[Order::Restart, Order::Stop],
            (Condition::Running, None) => &[Order::Restart],
            (Condition::Failed | Condition::Stopped, Some(_)) => &[Order::Start],
            _ => &[],
        }
    }
}

fn systemctl(scope: Scope) -> Command {
    let mut command = Command::new("systemctl");
    if scope == Scope::User {
        command.arg("--user");
    }
    command
        .arg("--no-pager")
        .env("LC_ALL", "C")
        .stdin(Stdio::null());
    command
}

fn ask(scope: Scope, arguments: &[&str]) -> Result<String, String> {
    let output = systemctl(scope).args(arguments).output();
    let output = output.map_err(|error| format!("systemctl: {error}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(reason(&String::from_utf8_lossy(&output.stderr)))
    }
}

/// The first line that says something.
fn reason(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty());
    line.unwrap_or("unknown reason").to_owned()
}

/// All services of the system and of the user, sorted by their titles.
pub(crate) fn list() -> Result<Vec<Service>, String> {
    let mut all = list_of(Scope::System)?;
    // Without a desktop, the user has none.
    all.extend(list_of(Scope::User).unwrap_or_default());
    all.sort_by_cached_key(|service| (service.title.to_lowercase(), service.id.name.clone()));
    Ok(all)
}

fn list_of(scope: Scope) -> Result<Vec<Service>, String> {
    let files = ask(
        scope,
        &[
            "list-unit-files",
            "--type=service",
            "--no-legend",
            "--plain",
        ],
    )?;
    let properties = "--property=Id,Description,LoadState,ActiveState,SubState,UnitFileState,\
                      MemoryCurrent,CanStart,CanStop,RefuseManualStart,RefuseManualStop";
    // The pattern stands for all that are loaded, also those without a file of their own.
    let mut arguments = vec!["show", properties, "--", "*.service"];
    arguments.extend(installed(&files));
    let mut services = parse(&ask(scope, &arguments)?, scope);
    services.sort_by(|a, b| a.id.name.cmp(&b.id.name));
    services.dedup_by(|a, b| a.id == b.id);
    Ok(services)
}

/// The names in the output of `systemctl list-unit-files`, without those that only stand for others.
fn installed(text: &str) -> impl Iterator<Item = &str> {
    text.lines().filter_map(|line| {
        let mut words = line.split_whitespace();
        let (name, state) = (words.next()?, words.next()?);
        let real = !name.contains("@.") && !matches!(state, "alias" | "masked" | "generated");
        (real && name.ends_with(".service")).then_some(name)
    })
}

/// The output of `systemctl show`: one part for each service, with an empty line between them.
fn parse(text: &str, scope: Scope) -> Vec<Service> {
    let service = |part: &str| {
        let values = part.lines().filter_map(|line| line.split_once('='));
        let values: HashMap<_, _> = values.collect();
        let get = |key| values.get(key).copied();
        if get("LoadState")? != "loaded" {
            return None;
        }
        let name = get("Id")?;
        let title = get("Description").filter(|title| !title.is_empty());
        Some(Service {
            title: title.unwrap_or(name).to_owned(),
            id: ServiceId {
                scope,
                name: name.to_owned(),
            },
            condition: match (get("ActiveState")?, get("SubState")) {
                ("failed", _) => Condition::Failed,
                ("active" | "reloading", Some("exited")) => Condition::Done,
                ("active" | "reloading", _) => Condition::Running,
                ("activating" | "deactivating", _) => Condition::Changing,
                _ => Condition::Stopped,
            },
            at_start: match get("UnitFileState") {
                Some("enabled" | "enabled-runtime") => Some(true),
                Some("disabled") => Some(false),
                _ => None,
            },
            // Without a number, it says so in words.
            memory: get("MemoryCurrent").and_then(|bytes| bytes.parse().ok()),
            can_start: get("CanStart") == Some("yes") && get("RefuseManualStart") != Some("yes"),
            can_stop: get("CanStop") == Some("yes") && get("RefuseManualStop") != Some("yes"),
        })
    };
    text.split("\n\n").filter_map(service).collect()
}

/// Starts or stops a service and waits for it. The desktop asks for the password if needed.
pub(crate) fn order(id: &ServiceId, order: Order) -> Result<(), String> {
    let word = match order {
        Order::Start => "start",
        Order::Stop => "stop",
        Order::Restart => "restart",
    };
    ask(id.scope, &[word, "--", &id.name])
        .map(drop)
        .map_err(explain)
}

fn explain(reason: String) -> String {
    let refused = [
        "Access denied",
        "authentication required",
        "Permission denied",
    ];
    match refused.iter().any(|text| reason.contains(text)) {
        true => "Nothing was changed: the password was not entered.".into(),
        false => format!("This did not work: {reason}"),
    }
}

#[cfg(test)]
impl Service {
    pub(crate) fn with(name: &str, title: &str, condition: Condition) -> Self {
        Self {
            id: ServiceId {
                scope: Scope::System,
                name: name.into(),
            },
            title: title.into(),
            condition,
            at_start: Some(true),
            memory: Some(12 << 20),
            can_start: true,
            can_stop: true,
        }
    }

    /// It cannot be started by hand.
    pub(crate) fn only_others_start_it(mut self) -> Self {
        self.can_start = false;
        self.at_start = None;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn services_are_read() {
        let text = "\
MemoryCurrent=2514944
Id=cron.service
Description=Regular background program processing daemon
LoadState=loaded
ActiveState=active
SubState=running
UnitFileState=enabled
CanStart=yes
CanStop=yes
RefuseManualStart=no
RefuseManualStop=no

MemoryCurrent=[not set]
Id=ldconfig.service
Description=Rebuild Dynamic Linker Cache
LoadState=loaded
ActiveState=active
SubState=exited
UnitFileState=static
CanStart=yes
CanStop=yes
RefuseManualStart=no

Id=gone.service
LoadState=not-found
ActiveState=inactive

Id=dbus.service
Description=
LoadState=loaded
ActiveState=failed
SubState=failed
CanStart=yes
CanStop=yes
RefuseManualStart=yes
";
        let services = parse(text, Scope::System);
        let [cron, once, bus] = services.as_slice() else {
            panic!("{services:?}");
        };
        assert_eq!(
            (cron.condition, cron.memory),
            (Condition::Running, Some(2_514_944))
        );
        assert_eq!(cron.at_start, Some(true));
        assert_eq!(cron.orders(), [Order::Restart, Order::Stop]);
        assert_eq!((once.condition, once.memory), (Condition::Done, None));
        assert_eq!((once.at_start, once.orders().len()), (None, 0));
        assert_eq!(
            (bus.title.as_str(), bus.condition),
            ("dbus.service", Condition::Failed)
        );
        assert!(bus.orders().is_empty() && bus.protection().is_some());
        // Starting one of these would switch the computer off or end the session.
        for name in [
            "systemd-poweroff.service",
            "systemd-exit.service",
            "rescue.service",
        ] {
            let mut service = Service::with(name, "", Condition::Stopped);
            assert!(service.orders().is_empty(), "{name}");
            service.id.name = "other.service".into();
            assert_eq!(service.orders(), [Order::Start]);
            service.at_start = None;
            assert!(service.orders().is_empty(), "others start it");
        }
    }

    #[test]
    fn what_cannot_be_started_by_hand_can_still_be_stopped() {
        let service = |condition| Service::with("a.service", "", condition).only_others_start_it();
        assert_eq!(service(Condition::Running).orders(), [Order::Stop]);
        assert!(service(Condition::Stopped).orders().is_empty());
        let mut forbidden = service(Condition::Running);
        forbidden.can_stop = false;
        assert!(forbidden.orders().is_empty());
        let bus = Service::with("dbus.service", "", Condition::Running).only_others_start_it();
        assert!(bus.orders().is_empty());
    }

    #[test]
    fn only_services_that_exist_themselves() {
        let text = "cron.service enabled enabled\ngetty@.service enabled enabled\n\
                    sshd.service alias -\nx11-common.service masked enabled\nodd\n";
        assert_eq!(installed(text).collect::<Vec<_>>(), ["cron.service"]);
    }

    #[test]
    fn a_refused_password_is_no_mystery() {
        let text = "Failed to stop cron.service: Access denied\nSee system logs";
        assert!(explain(reason(text)).contains("password"));
        assert!(explain(reason("\nJob failed.")).ends_with("Job failed."));
    }

    /// Needs a computer with systemd, so only by hand: `SERVICE` is started and stopped.
    #[test]
    #[ignore]
    fn a_real_service() {
        let name = std::env::var("SERVICE").unwrap();
        let find = || {
            list()
                .unwrap()
                .into_iter()
                .find(|s| s.id.name == name)
                .unwrap()
        };
        let id = find().id;
        for (what, wanted) in [
            (Order::Start, Condition::Running),
            (Order::Restart, Condition::Running),
            (Order::Stop, Condition::Stopped),
        ] {
            order(&id, what).unwrap();
            println!("{:?}", find());
            assert_eq!(find().condition, wanted);
        }
        println!("{} services", list().unwrap().len());
    }
}
