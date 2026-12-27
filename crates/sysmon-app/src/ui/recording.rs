//! The bar for recording values, above the hardware.

use egui::{Panel, RichText, Ui};

use super::{HOT, look};
use crate::state::{Action, Recording, State};
use crate::table::Table;

pub(super) fn bar(state: &State, ui: &mut Ui, actions: &mut Vec<Action>) {
    let panel = Panel::top("recording").show_separator_line(false);
    panel.frame(look::area()).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            match &state.recording {
                Recording::Off => {
                    if ui
                        .button("Record")
                        .on_hover_text(
                            "Notes all values, at most once per second, until you stop it.",
                        )
                        .clicked()
                    {
                        actions.push(Action::StartRecording);
                    }
                }
                Recording::Running(table) => {
                    if look::main_button(ui, "Stop and save …").clicked() {
                        actions.push(Action::StopRecording);
                    }
                    ui.label(RichText::new("Recording").color(HOT).strong());
                    let time = duration(table);
                    ui.label(format!("{time} – keep SysMon open"));
                }
                Recording::Unsaved(table) => {
                    if look::main_button(ui, "Save …").clicked() {
                        actions.push(Action::SaveRecording);
                    }
                    if ui.button("Discard").clicked() {
                        actions.push(Action::DiscardRecording);
                    }
                    let time = duration(table);
                    ui.label(format!("The recording ({time}) is not saved yet."));
                }
                Recording::Saving => {
                    ui.spinner();
                    ui.label("Saving …");
                }
            }
            pause(state, ui, actions);
            if ui
                .add_enabled(!state.exporting, egui::Button::new("Save the last days …"))
                .on_hover_text("One row for each minute. SysMon notes them in the background.")
                .clicked()
            {
                actions.push(Action::ExportHistory);
            }
            let mini = ui.button("Mini window");
            let help = "All loads in a small window that stays on top of the others.";
            if mini.on_hover_text(help).clicked() {
                actions.push(Action::OpenMini);
            }
        });
        if let Some(message) = &state.table_message {
            ui.horizontal_wrapped(|ui| {
                match message {
                    Ok(text) => ui.label(text),
                    Err(text) => ui.colored_label(ui.visuals().warn_fg_color, text),
                };
                if ui.button("OK").clicked() {
                    actions.push(Action::CloseTableMessage);
                }
            });
        }
    });
}

/// Holds the values on the screen, or lets them go on.
pub(super) fn pause(state: &State, ui: &mut Ui, actions: &mut Vec<Action>) {
    if state.paused {
        if look::main_button(ui, "Continue values").clicked() {
            actions.push(Action::Pause(false));
        }
        ui.label("The values on the screen stand still.");
    } else {
        let button = ui.button("Pause values");
        let button = button.on_hover_text("Holds all values and graphs, to look at them calmly.");
        if button.clicked() {
            actions.push(Action::Pause(true));
        }
    }
}

/// Asks before the window is closed without the recording.
pub(super) fn dialog(state: &State, ui: &mut Ui, actions: &mut Vec<Action>) {
    if !state.closing {
        return;
    }
    let modal = egui::Modal::new(egui::Id::unique("closing")).show(ui.ctx(), |ui| {
        ui.set_width(400.0);
        ui.heading("Close without saving the recording?");
        ui.add_space(6.0);
        ui.label("The recorded values would be lost.");
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let keep = ui.button("Keep SysMon open");
            // So that the Enter key never loses anything by accident.
            if ui.memory(|memory| memory.focused().is_none()) {
                keep.request_focus();
            }
            if keep.clicked() {
                actions.push(Action::KeepOpen);
            }
            if look::danger_button(ui, "Close anyway").clicked() {
                actions.push(Action::CloseAnyway);
            }
        });
    });
    if modal.should_close() {
        actions.push(Action::KeepOpen);
    }
}

/// Like `1:02:03`.
fn duration(table: &Table) -> String {
    let seconds = table.seconds().unwrap_or(0);
    let (hours, minutes) = (seconds / 3600, seconds / 60 % 60);
    format!("{hours}:{minutes:02}:{:02}", seconds % 60)
}
