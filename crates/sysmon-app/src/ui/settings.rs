//! The settings window.

use egui::Ui;

use super::look;
use crate::settings::{
    Corner, FIRST, FREE_LIMITS, HEAT_LIMITS, INTERVALS, LENGTHS, MEMORY_LIMITS, SIZES, Settings,
};
use crate::state::{Action, SettingsGroup, SettingsWindow, State};
use crate::{archive, format};

const GROUPS: [(SettingsGroup, &str); 7] = [
    (SettingsGroup::Look, "Look"),
    (SettingsGroup::Measuring, "Measuring"),
    (SettingsGroup::Warnings, "Warnings"),
    (SettingsGroup::Kept, "Last days"),
    (SettingsGroup::Windows, "Windows and keys"),
    (SettingsGroup::Expert, "Expert"),
    (SettingsGroup::Timesaver, "Timesaver"),
];

pub(super) fn dialog(state: &State, ui: &mut Ui, actions: &mut Vec<Action>) {
    let Some(window) = &state.settings_window else {
        return;
    };
    let modal = egui::Modal::new(egui::Id::unique("settings")).show(ui.ctx(), |ui| {
        let screen = ui.ctx().content_rect().size();
        ui.set_width((screen.x - 60.0).clamp(300.0, 620.0));
        ui.heading("Settings");
        ui.add_space(6.0);
        let mut settings = state.settings;
        // On a small screen the buttons below must stay reachable. Always the same height, so that
        // nothing jumps between the groups.
        let height = (screen.y - 170.0).clamp(80.0, 370.0);
        ui.horizontal_top(|ui| {
            ui.set_height(height);
            ui.vertical(|ui| {
                ui.set_width(140.0);
                let list = ui.layout().with_cross_justify(true);
                ui.with_layout(list, |ui| {
                    for (group, name) in GROUPS {
                        if ui.selectable_label(window.group == group, name).clicked() {
                            actions.push(Action::ShowSettings(group));
                        }
                    }
                });
            });
            ui.add_space(8.0);
            let area = egui::ScrollArea::vertical().id_salt(window.group);
            area.auto_shrink(false).show(ui, |ui| {
                ui.vertical(|ui| show(window, &mut settings, ui, actions));
            });
        });
        if settings != state.settings {
            actions.push(Action::ChangeSettings(settings));
        }
        match &window.message {
            Some(Ok(text)) => {
                ui.label(text);
            }
            Some(Err(text)) => {
                ui.colored_label(ui.visuals().warn_fg_color, text);
            }
            None => {}
        }
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            if window.asks_usual {
                ui.label("Bring back the usual settings?");
                if ui.button("No").clicked() {
                    actions.push(Action::AskUsual(false));
                }
                if look::main_button(ui, "Yes, bring them back").clicked() {
                    actions.push(Action::AskUsual(false));
                    actions.push(Action::ChangeSettings(state.settings.usual()));
                }
                return;
            }
            if ui.button("Close").clicked() {
                actions.push(Action::CloseSettings);
            }
            let button = ui.button("Usual settings …");
            let button = button.on_hover_text(
                "Brings everything back as it was in the beginning, except “Last days” and \
                 “Timesaver”.",
            );
            if button.clicked() {
                actions.push(Action::AskUsual(true));
            }
        });
    });
    if modal.should_close() {
        actions.push(Action::CloseSettings);
    }
}

/// A row of values with their names, one of them chosen.
fn choice<T: PartialEq>(
    ui: &mut Ui,
    value: &mut T,
    choices: impl IntoIterator<Item = (T, String)>,
) {
    ui.horizontal_wrapped(|ui| {
        for (choice, name) in choices {
            ui.selectable_value(value, choice, name);
        }
    });
}

fn percent(choices: &[u8]) -> impl Iterator<Item = (u8, String)> {
    choices.iter().map(|value| (*value, format!("{value}%")))
}

/// What belongs to the chosen group.
fn show(window: &SettingsWindow, settings: &mut Settings, ui: &mut Ui, actions: &mut Vec<Action>) {
    const GAP: f32 = 10.0;
    match window.group {
        SettingsGroup::Look => {
            ui.label("Size of the text and everything else:");
            choice(ui, &mut settings.size, percent(&SIZES));
            ui.add_space(GAP);
            ui.label("Temperatures:");
            let units = [(false, "°C".into()), (true, "°F".into())];
            choice(ui, &mut settings.fahrenheit, units);
            ui.weak("Saved tables always have °C.");
            ui.add_space(GAP);
            ui.label("SysMon starts with:");
            let first = FIRST.map(|(tab, name)| (tab, name.to_owned()));
            choice(ui, &mut settings.first, first);
            ui.add_space(GAP);
            ui.checkbox(&mut settings.system_bar, "Title bar of the system");
            ui.weak(
                "The usual frame around the window, instead of SysMon's own buttons at the top \
                 right.",
            );
            ui.add_space(GAP);
            ui.weak("“Graphs …” at the top right of a hardware page chooses what is shown there.");
        }
        SettingsGroup::Measuring => {
            ui.label("Measure:");
            let intervals = INTERVALS.map(|(interval, name)| (interval, name.to_owned()));
            choice(ui, &mut settings.interval, intervals);
            ui.weak("Slower needs less power. Faster shows short peaks.");
            ui.add_space(GAP);
            ui.label("The graphs show the last:");
            let name = |minutes| match minutes {
                1 => "Minute".to_owned(),
                _ => format!("{minutes} minutes"),
            };
            let lengths = LENGTHS.map(|minutes| (minutes, name(minutes)));
            choice(ui, &mut settings.length, lengths);
            ui.weak("A longer graph fills up from now on.");
        }
        SettingsGroup::Warnings => warnings(settings, ui, actions),
        SettingsGroup::Kept => {
            let text = format!("Keep the values of the last {} days", archive::DAYS);
            ui.checkbox(&mut settings.history, text);
            ui.weak(
                "Temperatures, loads and so on, one average for each minute, only on this \
                 computer. “Save the last days …” in the tab “Hardware” makes a table of them.",
            );
            ui.add_space(GAP);
            let text = format!(
                "Keep what each program used in the last {} days",
                archive::DAYS
            );
            ui.checkbox(&mut settings.usage, text);
            ui.weak(
                "Its name, work and disk use, only on this computer. You find it in the tab \
                 “Processes” under “Last days”.",
            );
            ui.add_space(GAP);
            if window.asks_delete {
                ui.horizontal(|ui| {
                    ui.label("Delete all of this for good?");
                    if ui.button("Keep them").clicked() {
                        actions.push(Action::KeepHistory);
                    }
                    if look::danger_button(ui, "Delete").clicked() {
                        actions.push(Action::DeleteHistory);
                    }
                });
            } else if ui.button("Delete the kept values …").clicked() {
                actions.push(Action::AskDeleteHistory);
            }
        }
        SettingsGroup::Windows => windows(window, settings, ui, actions),
        SettingsGroup::Expert => {
            ui.checkbox(&mut settings.expert, "Show functions for experts");
            ui.weak(
                "The tab “Processes” then shows more about a program that you click: its threads \
                 and what they wait for, the libraries that it has loaded, and a button that saves \
                 its memory for finding errors.",
            );
        }
        SettingsGroup::Timesaver => {
            ui.checkbox(&mut settings.timesaver, "Let Timesaver measure SysMon");
            ui.weak(
                "Timesaver is our tool for finding slow places. While it shows “Live” on this \
                 computer, SysMon tells it how long its own work takes, and nothing else.",
            );
        }
    }
}

fn windows(
    window: &SettingsWindow,
    settings: &mut Settings,
    ui: &mut Ui,
    actions: &mut Vec<Action>,
) {
    const GAP: f32 = 10.0;
    if ui.button("Open the mini window").clicked() {
        actions.push(Action::OpenMini);
    }
    ui.weak("All loads in a small window that stays on top of the others.");
    ui.add_space(GAP);
    ui.checkbox(&mut settings.icon, "Icon beside the clock");
    ui.weak(
        "Shows the most important values and opens SysMon. For this, a small part of SysMon runs \
         without a window.",
    );
    ui.add_space(GAP);
    let mut keys = matches!(window.shortcut, Some(Ok(true)));
    let known = matches!(window.shortcut, Some(Ok(_)));
    let tick = egui::Checkbox::new(&mut keys, "Ctrl+Shift+Esc opens SysMon");
    if ui.add_enabled(known, tick).changed() {
        actions.push(Action::SwitchShortcut(keys));
    }
    match &window.shortcut {
        Some(Err(problem)) => ui.colored_label(ui.visuals().warn_fg_color, problem),
        _ => {
            ui.weak("Adds these keys to the keyboard settings of your desktop, or takes them out.")
        }
    };
    ui.add_space(GAP);
    ui.label("Small display over other windows and games:");
    let corners = Corner::ALL.map(|corner| (Some(corner), corner.name().to_owned()));
    let choices = [(None, "Off".to_owned())].into_iter().chain(corners);
    choice(ui, &mut settings.overlay, choices);
    ui.weak(
        "Shows load and temperature. It takes no clicks and stays when SysMon is closed. \
         A few games in full screen cover it; then choose “borderless window” in the game.",
    );
    ui.add_space(GAP);
    ui.weak(
        "Keys in SysMon: Ctrl+Tab for the next tab, Ctrl+F to search, Delete to end the chosen \
         program or to move the chosen file to the trash (it asks first).",
    );
}

fn warnings(settings: &mut Settings, ui: &mut Ui, actions: &mut Vec<Action>) {
    ui.checkbox(&mut settings.warn, "Warn me, also when SysMon is closed");
    ui.weak(
        "Warnings appear as messages of your desktop, once for each problem that lasts longer than \
         30 seconds. For this, a small part of SysMon runs without a window.",
    );
    ui.add_space(6.0);
    ui.add_enabled_ui(settings.warn, |ui| {
        ui.checkbox(&mut settings.heat, "Something is too hot");
        ui.indent("heat", |ui| {
            ui.add_enabled_ui(settings.heat, |ui| {
                let limits = HEAT_LIMITS.map(|limit| (Some(limit), format::degrees(Some(limit))));
                let maker = [(None, "As the maker says".to_owned())];
                let choices = maker.into_iter().chain(limits);
                choice(ui, &mut settings.heat_limit, choices);
                ui.weak("Your own limit counts for the processor and the graphics card.");
            });
        });
        ui.checkbox(&mut settings.drives, "Too little of a drive is free");
        ui.indent("drives", |ui| {
            ui.add_enabled_ui(settings.drives, |ui| {
                ui.label("Less than:");
                choice(ui, &mut settings.free_limit, percent(&FREE_LIMITS));
            });
        });
        ui.checkbox(&mut settings.memory, "The memory is almost full");
        ui.indent("memory", |ui| {
            ui.add_enabled_ui(settings.memory, |ui| {
                ui.label("At least this much is used:");
                choice(ui, &mut settings.memory_limit, percent(&MEMORY_LIMITS));
            });
        });
    });
    ui.add_space(6.0);
    if ui.button("Show a test message").clicked() {
        actions.push(Action::TestWarning);
    }
}
