//! The window for switching warnings on and off.

use egui::Ui;

use crate::state::{Action, State};

pub(super) fn dialog(state: &State, ui: &mut Ui, actions: &mut Vec<Action>) {
    let Some(warnings) = &state.warnings else {
        return;
    };
    let modal = egui::Modal::new(egui::Id::unique("warnings")).show(ui.ctx(), |ui| {
        ui.set_width(440.0);
        ui.heading("Warnings");
        ui.add_space(6.0);
        let mut settings = state.settings;
        ui.checkbox(&mut settings.warn, "Warn me, also when SysMon is closed");
        ui.indent("kinds", |ui| {
            ui.add_enabled_ui(settings.warn, |ui| {
                ui.checkbox(&mut settings.heat, "Something is too hot");
                ui.checkbox(&mut settings.drives, "Less than 10% of a drive is free");
                ui.checkbox(&mut settings.memory, "90% of the memory is used");
            });
        });
        if settings != state.settings {
            actions.push(Action::ChangeSettings(settings));
        }
        ui.add_space(6.0);
        ui.weak(
            "Warnings appear as messages of your desktop, once for each problem that lasts longer \
             than 30 seconds. For this, a small part of SysMon runs without a window.",
        );
        match &warnings.message {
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
                actions.push(Action::CloseWarnings);
            }
            if ui.button("Show a test message").clicked() {
                actions.push(Action::TestWarning);
            }
        });
    });
    if modal.should_close() {
        actions.push(Action::CloseWarnings);
    }
}
