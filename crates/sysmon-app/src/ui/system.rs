//! What starts after logging in, the services and the users.

use std::time::Duration;

use egui::{
    Align, Button, CentralPanel, Checkbox, Label, Layout, Rect, RichText, ScrollArea, Sense,
    TextEdit, Ui, UiBuilder, vec2,
};
use sysmon_sensors::Snapshot;

use super::hardware::speed;
use super::{keys, look, menu, processes, recording};
use crate::autostart::Entry;
use crate::format;
use crate::peaks::{self, Part, Peak};
use crate::processes::Choice;
use crate::services::{Condition, Order, Scope, Service, ServiceId};
use crate::state::{Action, State};
use crate::system::{Period, Section, System};
use crate::{usage, users};

const ROW: f32 = 42.0;
const RED: egui::Color32 = egui::Color32::from_rgb(240, 100, 90);

/// The row that chooses what the tab shows.
pub(super) fn sections(state: &State, ui: &mut Ui, actions: &mut Vec<Action>) {
    ui.horizontal_wrapped(|ui| {
        for (section, text) in [
            (Section::Programs, "Programs"),
            (Section::Peaks, "Peaks"),
            (Section::Login, "At login"),
            (Section::Services, "Services"),
            (Section::Users, "Users"),
            (Section::History, "Last days"),
        ] {
            if ui
                .selectable_label(state.system.section == section, text)
                .clicked()
            {
                actions.push(Action::ShowSection(section));
            }
        }
        if matches!(
            state.system.section,
            Section::Programs | Section::Peaks | Section::Users
        ) {
            ui.add_space(12.0);
            recording::pause(state, ui, actions);
        }
    });
    ui.add_space(4.0);
}

pub(super) fn show(state: &State, ui: &mut Ui, actions: &mut Vec<Action>) {
    CentralPanel::default().frame(look::area()).show(ui, |ui| {
        sections(state, ui, actions);
        let system = &state.system;
        processes::message(&state.processes, ui, actions);
        if let Some(problem) = &system.message {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(ui.visuals().warn_fg_color, problem);
                if ui.button("OK").clicked() {
                    actions.push(Action::CloseSystemMessage);
                }
            });
        }
        if let Some(work) = &system.working {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(work);
            });
        }
        match system.section {
            // Has a page of its own.
            Section::Programs => {}
            Section::Peaks => peaks(state, ui, actions),
            Section::Login => login(system, ui, actions),
            Section::Services => services(system, ui, actions),
            Section::Users => people(state, ui),
            Section::History => last_days(state, ui, actions),
        }
    });
    if let Some((service, order)) = &state.system.asking {
        dialog(service, *order, ui, actions);
    }
}

/// A line of a list: a title, or something with a name.
enum Line<'a, T> {
    Title(String),
    Item(&'a T),
}

/// Sorts the items into parts with titles, and leaves out empty parts.
fn parts<'a, T>(parts: Vec<(&str, Vec<&'a T>)>) -> Vec<Line<'a, T>> {
    let mut lines = Vec::new();
    for (title, items) in parts {
        if !items.is_empty() {
            lines.push(Line::Title(format!("{title} ({})", items.len())));
            lines.extend(items.into_iter().map(Line::Item));
        }
    }
    lines
}

/// Draws the lines that are visible. `right` adds what stands at the right edge, `texts` gives the
/// name, a note behind it and the smaller line below.
fn list<'a, T>(
    lines: &[Line<'a, T>],
    ui: &mut Ui,
    texts: impl Fn(&T) -> (String, &'static str, String),
    mut right: impl FnMut(&T, &mut Ui),
) -> Option<&'a T> {
    let mut opened = None;
    ui.spacing_mut().item_spacing.y = 0.0;
    let area = ScrollArea::vertical().auto_shrink(false);
    area.show_rows(ui, ROW, lines.len(), |ui, range| {
        for number in range {
            let size = vec2(ui.available_width(), ROW);
            let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
            let Some(line) = lines.get(number) else {
                continue;
            };
            let inner = rect.shrink2(vec2(8.0, 0.0));
            let item = match line {
                Line::Title(title) => {
                    let place = UiBuilder::new().max_rect(inner.with_min_y(rect.top() + 10.0));
                    let text = RichText::new(title).font(look::title_font(look::TITLE));
                    ui.new_child(place).label(text.strong());
                    continue;
                }
                Line::Item(item) => item,
            };
            let fill = match response.contains_pointer() {
                true => look::HOVERED,
                false => look::STRIPE,
            };
            if menu::wanted(&response) {
                opened = Some(*item);
            }
            let filled = rect.with_max_y(rect.bottom() - 2.0);
            ui.painter().rect_filled(filled, 0.0, fill);
            let row = Layout::right_to_left(Align::Center);
            let place = UiBuilder::new().max_rect(inner).layout(row).id_salt(number);
            let mut child = ui.new_child(place);
            child.spacing_mut().item_spacing.x = 8.0;
            right(item, &mut child);
            let left = child.min_rect().left() - 12.0;
            let place =
                Rect::from_min_max(inner.min + vec2(0.0, 3.0), egui::pos2(left, rect.bottom()));
            let place = UiBuilder::new().max_rect(place).id_salt((number, "text"));
            let mut child = ui.new_child(place);
            let (name, note, below) = texts(item);
            child.horizontal(|ui| {
                if !note.is_empty() {
                    ui.weak(RichText::new(note).size(look::SMALL));
                }
                ui.add(Label::new(RichText::new(name).strong()).truncate());
            });
            let below = RichText::new(below).size(look::SMALL).weak();
            child.add(Label::new(below).truncate());
        }
    });
    opened
}

fn clean(text: &str) -> String {
    format::name(text.as_ref())
}

/// A time of a few minutes at most.
fn short(time: Duration) -> String {
    match time.as_secs() {
        seconds @ ..60 => format!("{seconds} seconds"),
        _ => format::long(time),
    }
}

fn peaks(state: &State, ui: &mut Ui, actions: &mut Vec<Action>) {
    ui.weak(
        "Which programs suddenly used more in the last 5 minutes, the biggest rise first. Linux does not \
         tell which program uses the network.",
    );
    ui.add_space(4.0);
    let (peaks, seen) = (&state.found_peaks, state.peaks_seen());
    if seen < peaks::LENGTH {
        let seen = short(seen);
        ui.weak(format!("SysMon has been watching for {seen}."));
    }
    if peaks.is_empty() {
        ui.label("No program has used much more so far.");
        return;
    }
    let of = |part: Part| peaks.iter().filter(|peak| peak.part == part).collect();
    let lines = parts(vec![
        ("CPU", of(Part::Cpu)),
        ("Memory", of(Part::Memory)),
        ("Disk", of(Part::Disk)),
    ]);
    let value = |peak: &Peak, value: f64| match peak.part {
        Part::Cpu => format::optional(Some(value), 1, "%"),
        Part::Memory => format::bytes(value as u64),
        Part::Disk => speed(Some(value)),
    };
    let texts = |peak: &Peak| {
        let (from, to) = (value(peak, peak.from), value(peak, peak.to));
        let when = match peak.age.as_secs() {
            0..10 => "just now".to_owned(),
            _ => format!("{} ago", short(peak.age)),
        };
        let note = if peak.running { "" } else { "has ended" };
        (
            clean(&peak.name),
            note,
            format!("from {from} to {to}, {when}"),
        )
    };
    let opened = list(&lines, ui, texts, |peak, ui| {
        ui.strong(format!("+ {}", value(peak, peak.to - peak.from)));
    });
    if let Some(peak) = opened.filter(|peak| peak.running) {
        let choice = Choice::Program(peak.key.clone());
        actions.push(Action::OpenMenu(choice));
    }
}

fn login(system: &System, ui: &mut Ui, actions: &mut Vec<Action>) {
    ui.weak(
        "These programs start by themselves after you log in. Switching one off deletes nothing, \
         and it counts from the next login.",
    );
    ui.add_space(4.0);
    let Some(entries) = &system.login else {
        ui.weak("Looking for programs …");
        return;
    };
    let of = |wanted: fn(&Entry) -> bool| entries.iter().filter(|entry| wanted(entry)).collect();
    let lines = parts(vec![
        ("Your programs", of(|entry| !entry.shared)),
        (
            "Came with the system",
            of(|entry| entry.shared && !entry.needed),
        ),
        ("Needed by the desktop", of(|entry| entry.needed)),
    ]);
    if lines.is_empty() {
        ui.label("Nothing starts by itself.");
        return;
    }
    let texts = |entry: &Entry| {
        let below = entry.comment.as_ref().unwrap_or(&entry.command);
        (clean(&entry.name), "", clean(below))
    };
    let opened = list(&lines, ui, texts, |entry, ui| {
        if entry.needed {
            ui.weak(if entry.on { "On" } else { "Off" });
            return;
        }
        let mut on = entry.on;
        let text = if on { "On" } else { "Off" };
        let tick = ui.add_enabled(system.working.is_none(), Checkbox::new(&mut on, text));
        if tick.on_hover_text(clean(&entry.command)).changed() {
            actions.push(Action::SwitchLogin(entry.file.clone(), on));
        }
    });
    let opened = opened.map(|entry| entry.file.clone());
    menu::show(ui, "login", opened, |file: &String, ui| {
        // It may have been switched meanwhile.
        let Some(entry) = entries.iter().find(|entry| entry.file == *file) else {
            ui.weak("This entry is gone.");
            return;
        };
        ui.label(RichText::new(clean(&entry.name)).strong());
        ui.separator();
        let possible = match (entry.needed, &system.working) {
            (true, _) => Err("The desktop needs it."),
            (false, Some(_)) => Err("Please wait …"),
            (false, None) => Ok(()),
        };
        let switch = if entry.on { "Switch off" } else { "Switch on" };
        if menu::item(ui, switch, possible) {
            actions.push(Action::SwitchLogin(entry.file.clone(), !entry.on));
        }
        ui.separator();
        name_items(&entry.name, Some(&entry.command), ui, actions);
    });
}

fn services(system: &System, ui: &mut Ui, actions: &mut Vec<Action>) {
    ui.weak(
        "Services work in the background. Linux may ask for your password when you change one.",
    );
    ui.add_space(4.0);
    let services = match &system.services {
        None => {
            ui.weak("Looking for services …");
            return;
        }
        Some(Err(problem)) => {
            ui.label(format!("The services could not be read: {problem}"));
            return;
        }
        Some(Ok(services)) => services,
    };
    let mut search = system.search.clone();
    let field = TextEdit::singleline(&mut search)
        .id(keys::search_field())
        .hint_text("Search")
        .desired_width(200.0);
    if ui.add(field).changed() {
        actions.push(Action::SearchServices(search));
    }
    ui.add_space(4.0);
    let search = system.search.trim().to_lowercase();
    let fits = |text: &str| text.to_lowercase().contains(&search);
    let fitting = |service: &&Service| fits(&service.title) || fits(&service.id.name);
    let of = |wanted: &[Condition]| {
        let fitting = services.iter().filter(fitting);
        fitting
            .filter(|service| wanted.contains(&service.condition))
            .collect()
    };
    let lines = parts(vec![
        ("Ended with an error", of(&[Condition::Failed])),
        ("Running", of(&[Condition::Running, Condition::Changing])),
        ("Not running", of(&[Condition::Stopped])),
        ("Did their work and ended", of(&[Condition::Done])),
    ]);
    if lines.is_empty() {
        ui.weak("No service has this name.");
        return;
    }
    let texts = |service: &Service| {
        let note = match service.id.scope {
            Scope::User => "yours",
            Scope::System => "",
        };
        let start = match service.at_start {
            Some(true) if service.id.scope == Scope::User => "  ·  starts when you log in",
            Some(true) => "  ·  starts with the computer",
            Some(false) => "  ·  does not start by itself",
            None => "",
        };
        (
            clean(&service.title),
            note,
            format!("{}{start}", clean(&service.id.name)),
        )
    };
    let opened = list(&lines, ui, texts, |service, ui| {
        // From right to left, so that the usual order is seen.
        for order in service.orders().iter().rev() {
            let button = Button::new(word(*order));
            if ui.add_enabled(system.working.is_none(), button).clicked() {
                actions.push(Action::AskOrder(service.id.clone(), *order));
            }
        }
        match service.condition {
            Condition::Failed => {
                ui.colored_label(RED, "Error");
            }
            Condition::Changing => {
                ui.weak("Please wait …");
            }
            Condition::Running => {
                if let Some(reason) = service.protection() {
                    ui.weak("needed").on_hover_text(reason);
                }
                if let Some(bytes) = service.memory {
                    ui.label(format::bytes(bytes));
                }
            }
            Condition::Done | Condition::Stopped => {}
        }
    });
    let opened = opened.map(|service| service.id.clone());
    menu::show(ui, "service", opened, |id: &ServiceId, ui| {
        // It may have been started or stopped meanwhile.
        let Some(service) = services.iter().find(|service| service.id == *id) else {
            ui.weak("This service is gone.");
            return;
        };
        ui.label(RichText::new(clean(&service.title)).strong());
        ui.separator();
        let possible = match &system.working {
            Some(_) => Err("Please wait …"),
            None => Ok(()),
        };
        for order in service.orders() {
            if menu::item(ui, word(*order), possible) {
                actions.push(Action::AskOrder(service.id.clone(), *order));
            }
        }
        if service.orders().is_empty() {
            let reason = service.protection();
            let reason = reason.unwrap_or("It cannot be started or stopped by hand.");
            menu::item(ui, word(Order::Stop), Err(reason));
            ui.set_max_width(230.0);
            ui.add(Label::new(RichText::new(reason).size(look::SMALL).weak()).wrap());
        }
        ui.separator();
        name_items(&service.id.name, None, ui, actions);
    });
}

/// The last lines of the menus: what can be done with a name.
fn name_items(name: &str, command: Option<&str>, ui: &mut Ui, actions: &mut Vec<Action>) {
    if menu::item(ui, "Copy name", Ok(())) {
        actions.push(Action::CopyText(name.to_owned()));
    }
    if let Some(command) = command
        && menu::item(ui, "Copy command", Ok(()))
    {
        actions.push(Action::CopyText(command.to_owned()));
    }
    if menu::item(ui, "Search with Google", Ok(())) {
        actions.push(Action::SearchWeb(name.to_owned()));
    }
}

fn word(order: Order) -> &'static str {
    match order {
        Order::Start => "Start …",
        Order::Stop => "Stop …",
        Order::Restart => "Restart …",
    }
}

fn people(state: &State, ui: &mut Ui) {
    ui.weak("Who is logged in, and what all programs of each user use together.");
    ui.add_space(4.0);
    let nothing = Snapshot::default();
    let snapshot = state.snapshot.as_ref().unwrap_or(&nothing);
    if snapshot.processes.is_empty() {
        ui.weak("Looking for programs …");
        return;
    }
    let users = users::lines(&state.system.accounts, &snapshot.processes);
    let lines: Vec<_> = users.iter().map(Line::Item).collect();
    let texts = |user: &users::UserLine| {
        let word = if user.processes == 1 {
            "process"
        } else {
            "processes"
        };
        let state = format!("{}  ·  {} {word}", user.state, user.processes);
        (clean(&user.name), "", state)
    };
    list(&lines, ui, texts, |user, ui| {
        let uses = &user.uses;
        let memory = uses.memory.map_or(format::MISSING.into(), format::bytes);
        for (name, value) in [
            ("Disk", speed(uses.disk)),
            ("Memory", memory),
            ("CPU", format::optional(uses.load, 1, "%")),
        ] {
            ui.allocate_ui(vec2(96.0, ROW), |ui| {
                ui.set_min_width(96.0);
                ui.strong(value);
                ui.weak(RichText::new(name).size(look::SMALL));
            });
        }
    });
}

fn last_days(state: &State, ui: &mut Ui, actions: &mut Vec<Action>) {
    let system = &state.system;
    ui.weak(
        "What your programs have used, counted by a small part of SysMon that also works while this \
         window is closed. It looks every 10 seconds. Programs that end before that may be missing.",
    );
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        for (period, text) in Period::ALL {
            let chosen = system.period == period;
            if ui.selectable_label(chosen, text).clicked() {
                actions.push(Action::ShowPeriod(period));
            }
        }
        if !state.settings.usage {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "Switched off in the settings, so nothing new is added.",
            );
        }
    });
    ui.add_space(4.0);
    let Some(days) = &system.usage else {
        ui.weak("Reading …");
        return;
    };
    let today = usage::today();
    let all = usage::lines(days, &state.processes.apps, today, system.period.days());
    if all.is_empty() {
        ui.weak("Nothing was kept yet. The first values come after a few minutes.");
        return;
    }
    let of = |wanted: fn(&usage::Line) -> bool| all.iter().filter(|line| wanted(line)).collect();
    let lines = parts(vec![
        ("Apps", of(|line| line.app.is_some())),
        (
            "Your other programs",
            of(|line| line.app.is_none() && line.own),
        ),
        ("System", of(|line| !line.own)),
    ]);
    let texts = |line: &usage::Line| {
        let open = Duration::from_secs_f64(line.amounts.open);
        (
            clean(&line.name),
            "",
            format!("open for {}", format::long(open)),
        )
    };
    list(&lines, ui, texts, |line, ui| {
        let disk = line.amounts.disk.map(|bytes| format::bytes(bytes as u64));
        let work = format::long(Duration::from_secs_f64(line.amounts.cpu));
        for (name, value) in [
            ("Disk", disk.unwrap_or(format::MISSING.into())),
            ("CPU time", work),
        ] {
            ui.allocate_ui(vec2(112.0, ROW), |ui| {
                ui.set_min_width(112.0);
                ui.strong(value);
                ui.weak(RichText::new(name).size(look::SMALL));
            });
        }
    });
}

fn dialog(service: &Service, order: Order, ui: &mut Ui, actions: &mut Vec<Action>) {
    let modal = egui::Modal::new(egui::Id::unique("service")).show(ui.ctx(), |ui| {
        ui.set_width(440.0);
        let verb = match order {
            Order::Start => "Start",
            Order::Stop => "Stop",
            Order::Restart => "Restart",
        };
        ui.heading(format!("{verb} “{}”?", clean(&service.title)));
        ui.add_space(6.0);
        ui.weak(clean(&service.id.name));
        if order == Order::Stop && !service.can_start() {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "You cannot start it again by hand. It only comes back when the system or another \
                 program starts it, at the latest after the next start of the computer if it is \
                 needed then.",
            );
        }
        ui.label(match (order, service.at_start, service.id.scope) {
            (Order::Stop, ..) if !service.can_start() => "What needs it stops working.",
            (Order::Start, ..) => {
                "It works in the background until you stop it or the computer shuts down."
            }
            (Order::Restart, ..) => "What needs it stops working for a moment.",
            (Order::Stop, Some(true), Scope::System) => {
                "What needs it stops working until you start it again. It also starts again with \
                 the computer."
            }
            (Order::Stop, Some(true), Scope::User) => {
                "What needs it stops working until you start it again. It also starts again when \
                 you log in."
            }
            (Order::Stop, ..) => "What needs it stops working until you start it again.",
        });
        let warning = warning(&service.id.name).filter(|_| order != Order::Start);
        if let Some(warning) = warning {
            ui.colored_label(ui.visuals().warn_fg_color, warning);
        }
        if service.id.scope == Scope::System {
            ui.label("Linux asks for your password.");
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let cancel = ui.button("Cancel");
            // So that the Enter key never stops anything by accident.
            if ui.memory(|memory| memory.focused().is_none()) {
                cancel.request_focus();
            }
            if cancel.clicked() {
                actions.push(Action::CancelOrder);
            }
            let text = format!("{verb} service");
            let agree = match order {
                Order::Start => look::main_button(ui, &text),
                Order::Stop | Order::Restart => look::danger_button(ui, &text),
            };
            if agree.clicked() {
                actions.push(Action::ConfirmOrder);
            }
        });
    });
    if modal.should_close() {
        actions.push(Action::CancelOrder);
    }
}

/// What will be missed at once.
fn warning(name: &str) -> Option<&'static str> {
    const NETWORK: [&str; 4] = ["NetworkManager", "wpa_supplicant", "iwd", "networking"];
    const SOUND: [&str; 3] = ["pipewire", "wireplumber", "pulseaudio"];
    const GUARDS: [&str; 6] = [
        "ufw",
        "firewalld",
        "nftables",
        "apparmor",
        "clamav",
        "fail2ban",
    ];
    const INSTALLERS: [&str; 6] = [
        "fwupd",
        "packagekit",
        "unattended-upgrades",
        "apt-daily",
        "snapd",
        "dpkg",
    ];
    let one_of = |names: &[&str]| names.iter().any(|start| name.starts_with(start));
    if one_of(&NETWORK) {
        Some("You will have no network and no internet.")
    } else if one_of(&SOUND) {
        Some("You will hear no sound.")
    } else if one_of(&GUARDS) {
        Some("Your computer will be less protected against attacks.")
    } else if one_of(&INSTALLERS) {
        Some(
            "It may be installing something right now. Interrupting that can damage the system, and \
             with firmware even the computer.",
        )
    } else if one_of(&["bluetooth"]) {
        Some("A keyboard or mouse with Bluetooth will stop working.")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dangerous_services_have_a_warning() {
        for (name, part) in [
            ("ufw.service", "less protected"),
            ("fwupd.service", "firmware"),
            ("apt-daily-upgrade.service", "installing"),
            ("NetworkManager.service", "no internet"),
        ] {
            assert!(warning(name).unwrap().contains(part), "{name}");
        }
        assert_eq!(warning("cups.service"), None);
    }
}
