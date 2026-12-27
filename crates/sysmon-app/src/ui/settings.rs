//! The settings window.

use egui::Ui;

use super::look;
use crate::archive;
use crate::settings::Corner;
use crate::state::{Action, State};

pub(super) fn dialog(state: &State, ui: &mut Ui, actions: &mut Vec<Action>) {
    let Some(window) = &state.settings_window else {
        return;
    };
    let modal = egui::Modal::new(egui::Id::unique("settings")).show(ui.ctx(), |ui| {
        ui.set_width(440.0);
        ui.heading("Settings");
        ui.add_space(6.0);
        let mut settings = state.settings;
        // On a small screen the buttons below must stay reachable.
        let height = (ui.ctx().content_rect().height() - 150.0).max(100.0);
        let area = egui::ScrollArea::vertical().max_height(height);
        area.show(ui, |ui| {
        ui.checkbox(&mut settings.warn, "Warn me, also when SysMon is closed");
        ui.indent("kinds", |ui| {
            ui.add_enabled_ui(settings.warn, |ui| {
                ui.checkbox(&mut settings.heat, "Something is too hot");
                ui.checkbox(&mut settings.drives, "Less than 10% of a drive is free");
                ui.checkbox(&mut settings.memory, "90% of the memory is used");
            });
        });
        ui.add_space(6.0);
        ui.weak(
            "Warnings appear as messages of your desktop, once for each problem that lasts longer \
             than 30 seconds. For this, a small part of SysMon runs without a window.",
        );
        ui.add_space(10.0);
        let text = format!("Keep the values of the last {} days", archive::DAYS);
        ui.checkbox(&mut settings.history, text);
        ui.weak(
            "Temperatures, loads and so on, one average for each minute, only on this computer. \
             “Save the last days …” in the tab “Hardware” makes a table of them.",
        );
        ui.add_space(6.0);
        let text = format!("Keep what each program used in the last {} days", archive::DAYS);
        ui.checkbox(&mut settings.usage, text);
        ui.weak(
            "Its name, work and disk use, only on this computer. You find it in the tab \
             “Processes” under “Last days”.",
        );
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
        ui.add_space(10.0);
        ui.label("Small display over other windows and games:");
        ui.horizontal(|ui| {
            ui.selectable_value(&mut settings.overlay, None, "Off");
            for corner in Corner::ALL {
                ui.selectable_value(&mut settings.overlay, Some(corner), corner.name());
            }
        });
        ui.weak(
            "Shows load and temperature. It takes no clicks and stays when SysMon is closed. A few \
             games in full screen cover it; then choose “borderless window” in the game.",
        );
        ui.add_space(10.0);
        ui.checkbox(&mut settings.timesaver, "Let Timesaver measure SysMon");
        ui.weak(
            "Timesaver is our tool for finding slow places. While it shows “Live” on this computer, \
             SysMon tells it how long its own work takes, and nothing else.",
        );
        ui.add_space(10.0);
        ui.checkbox(&mut settings.system_bar, "Title bar of the system");
        ui.weak("The usual frame around the window, instead of SysMon's own buttons at the top right.");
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
        ui.horizontal(|ui| {
            if ui.button("Close").clicked() {
                actions.push(Action::CloseSettings);
            }
            if ui.button("Show a test message").clicked() {
                actions.push(Action::TestWarning);
            }
        });
    });
    if modal.should_close() {
        actions.push(Action::CloseSettings);
    }
}
