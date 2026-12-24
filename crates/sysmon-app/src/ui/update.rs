//! The upper right corner and the question before an update.

use egui::{Align, Color32, Layout, RichText, Ui};

use super::ACCENT;
use crate::state::{Action, State, Update};

/// Shows a new version, or a small menu. Nothing for programs that were built by hand.
pub(super) fn corner(state: &State, ui: &mut Ui, actions: &mut Vec<Action>) {
    let Some(installed) = state.installed else {
        return;
    };
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        match &state.update {
            Update::Nothing => {
                let text = RichText::new(format!("Build {}", installed.build)).weak();
                ui.menu_button(text, |ui| {
                    if ui.button("Check for updates").clicked() {
                        actions.push(Action::CheckUpdate);
                        ui.close();
                    }
                });
            }
            Update::Checking { .. } => {
                ui.weak("Looking for updates …");
            }
            Update::Available(_) | Update::Asking(_) => {
                let text = RichText::new("Update available").color(Color32::WHITE);
                let button = egui::Button::new(text).fill(ACCENT.gamma_multiply(0.7));
                if ui.add(button).clicked() {
                    actions.push(Action::AskUpdate);
                }
            }
            Update::Downloading => {
                ui.weak("Downloading the update …");
                ui.spinner();
            }
        }
    });
}

/// Asks before the program closes and installs something.
pub(super) fn question(state: &State, ui: &mut Ui, actions: &mut Vec<Action>) {
    let (Update::Asking(release), Some(installed)) = (&state.update, state.installed) else {
        return;
    };
    let modal = egui::Modal::new(egui::Id::unique("update")).show(ui.ctx(), |ui| {
        ui.set_width(440.0);
        ui.heading(format!("Build {} is available", release.build));
        ui.weak(format!("You have build {}.", installed.build));
        ui.add_space(6.0);
        let (text, button, action) = if installed.package {
            (
                "SysMon closes and asks for your password. The installation takes about a minute, \
                 then SysMon starts again.",
                "Update now",
                Action::ConfirmUpdate,
            )
        } else {
            (
                "This copy was not installed as a package, so it cannot update itself. You can \
                 download the new version by hand.",
                "Open download page",
                Action::OpenDownloadPage,
            )
        };
        ui.label(text);
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let text = RichText::new(button).color(Color32::WHITE);
            let yes = egui::Button::new(text).fill(ACCENT.gamma_multiply(0.7));
            if ui.add(yes).clicked() {
                actions.push(action);
            }
            if ui.button("Later").clicked() {
                actions.push(Action::CancelUpdate);
            }
        });
    });
    if modal.should_close() {
        actions.push(Action::CancelUpdate);
    }
}
