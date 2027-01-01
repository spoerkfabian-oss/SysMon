//! The menu of the right mouse button for a running program.

use std::collections::BTreeSet;

use egui::{RichText, Ui};
use sysmon_sensors::Snapshot;

use super::{look, menu};
use crate::control::{Control, saver_cores};
use crate::format;
use crate::processes::{Choice, ProgramKey, must_not_pause, protection};
use crate::state::{Action, Copied, State};

/// Shows it, if it was opened in this frame or before.
pub(super) fn show(state: &State, ui: &Ui, actions: &mut Vec<Action>) {
    let opened = actions.iter().find_map(|action| match action {
        Action::OpenMenu(choice) => Some(choice.clone()),
        _ => None,
    });
    menu::show(ui, "program", opened, |choice: &Choice, ui| {
        content(state, choice, ui, actions);
    });
}

fn content(state: &State, choice: &Choice, ui: &mut Ui, actions: &mut Vec<Action>) {
    let list = &state.processes;
    let nothing = Snapshot::default();
    let snapshot = state.snapshot.as_ref().unwrap_or(&nothing);
    let chosen = choice.of(&snapshot.processes, &list.apps);
    let Some(name) = list.name_of(choice, &chosen) else {
        ui.weak("This program has ended.");
        return;
    };
    let mut item = |ui: &mut Ui, text: &str, possible: Result<(), &str>, action: Action| {
        if menu::item(ui, text, possible) {
            actions.push(action);
        }
    };
    ui.label(RichText::new(format::name(name.as_ref())).strong());
    ui.separator();
    item(ui, "Show details", Ok(()), Action::ShowDetails);
    ui.separator();

    let protected = protection(&chosen);
    let allowed = match protected {
        Some(reason) => Err(reason),
        None if list.controlling || list.ending.is_some() => Err("Please wait …"),
        None => Ok(()),
    };
    if chosen.iter().any(|process| process.paused) {
        item(ui, "Continue", allowed, Action::Control(Control::Continue));
    } else {
        let needed = "Others would wait for it, so it cannot be paused.";
        let pause = match must_not_pause(&chosen) {
            true => allowed.and(Err(needed)),
            false => allowed,
        };
        item(ui, "Pause", pause, Action::Control(Control::Pause));
    }
    if chosen.iter().any(|process| process.nice > 0) {
        let usual = Action::Control(Control::UsualPriority);
        item(ui, "Usual priority …", allowed, usual);
    } else {
        let lower = Action::Control(Control::LowerPriority);
        item(ui, "Lower priority", allowed, lower);
    }
    // They are read after the click, which takes a moment.
    let details = list
        .details
        .as_ref()
        .filter(|_| list.selected.as_ref() == Some(choice));
    let all: BTreeSet<u32> = snapshot.cpu.cores.iter().map(|core| core.number).collect();
    if all.len() > 1 {
        let cores: BTreeSet<u32> = details.map_or_else(BTreeSet::new, |details| {
            details.cores.iter().copied().collect()
        });
        let saver = saver_cores(&all);
        let possible = match cores.is_empty() {
            true => allowed.and(Err("Reading more …")),
            false => allowed,
        };
        if cores == saver {
            let action = Action::Control(Control::Cores(all));
            item(ui, "Saver mode off", possible, action);
        } else {
            let action = Action::Control(Control::Cores(saver));
            item(ui, "Saver mode", possible, action);
        }
    }
    ui.separator();

    let file = match details {
        None => Err("Reading more …"),
        Some(details) if details.program.is_none() => Err("Linux does not tell where it is."),
        Some(_) => Ok(()),
    };
    item(ui, "Show program file", file, Action::ShowProgramFile);
    ui.menu_button("Copy", |ui| {
        item(ui, "Name", Ok(()), Action::CopyOfProgram(Copied::Name));
        let numbers = match chosen.len() {
            1 => "Process number",
            _ => "Process numbers",
        };
        item(ui, numbers, Ok(()), Action::CopyOfProgram(Copied::Numbers));
        item(ui, "Path", file, Action::CopyOfProgram(Copied::Path));
    });
    item(ui, "Search with Google", Ok(()), Action::SearchProgram);
    ui.separator();

    let app = chosen.first().and_then(|process| list.apps.of(process));
    // Always the whole app, and another part of it may be protected.
    let whole = app.map(|id| {
        let whole = Choice::Program(ProgramKey::App(id.to_owned()));
        protection(&whole.of(&snapshot.processes, &list.apps))
    });
    let restart = match whole {
        _ if list.restarting => Err("Please wait …"),
        Some(Some(reason)) => allowed.and(Err(reason)),
        Some(None) => allowed,
        None => allowed.and(Err("Only apps from your menu can be opened again.")),
    };
    item(ui, "Restart …", restart, Action::AskRestart);
    item(ui, "End program …", allowed, Action::AskEnd);
    if let Some(reason) = protected {
        ui.set_max_width(230.0);
        ui.add(egui::Label::new(RichText::new(reason).size(look::SMALL).weak()).wrap());
    }
}
