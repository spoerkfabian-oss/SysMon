//! Everything about updates: the button beside the tabs, news and the question.

use egui::{Color32, RichText, Ui};

use super::ACCENT;
use crate::format;
use crate::state::{Action, Asked, State, Update};

pub(super) fn button(state: &State, ui: &mut Ui, actions: &mut Vec<Action>) {
    let busy = |ui: &mut Ui, text: &str| {
        ui.weak(text);
        ui.spinner();
    };
    match &state.update {
        Update::None => {
            if ui.button("Check for updates").clicked() {
                actions.push(Action::CheckUpdate(Asked::ByUser));
            }
        }
        Update::Available(_) | Update::Asking(_) => {
            if main_button(ui, "Update available").clicked() {
                actions.push(Action::AskUpdate);
            }
        }
        Update::Checking => busy(ui, "Looking for updates …"),
        Update::Downloading(_) => busy(ui, "Downloading the update …"),
        Update::Ready(_) | Update::Installing => busy(ui, "SysMon closes for the update …"),
    }
}

fn main_button(ui: &mut Ui, text: &str) -> egui::Response {
    let text = RichText::new(text).color(Color32::WHITE);
    ui.add(egui::Button::new(text).fill(ACCENT.gamma_multiply(0.6)))
}

pub(super) fn message(state: &State, ui: &mut Ui, actions: &mut Vec<Action>) {
    let Some(message) = &state.update_message else {
        return;
    };
    ui.horizontal_wrapped(|ui| {
        match message {
            Ok(text) => ui.label(text),
            Err(text) => ui.colored_label(ui.visuals().warn_fg_color, text),
        };
        if ui.button("OK").clicked() {
            actions.push(Action::CloseUpdateMessage);
        }
    });
}

pub(super) fn dialog(state: &State, ui: &mut Ui, actions: &mut Vec<Action>) {
    // One question at a time.
    let (Update::Asking(release), None) = (&state.update, &state.trash) else {
        return;
    };
    let modal = egui::Modal::new(egui::Id::unique("update")).show(ui.ctx(), |ui| {
        ui.set_width(440.0);
        ui.heading("Install the update?");
        ui.add_space(6.0);
        let size = format::bytes(release.size);
        ui.label(format!("SysMon build {} ({size})", release.build));
        ui.add_space(6.0);
        ui.label(
            "SysMon downloads the update, closes and asks for your password. The installation \
             takes about a minute, then SysMon starts again.",
        );
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let cancel = ui.button("Not now");
            if ui.memory(|memory| memory.focused().is_none()) {
                cancel.request_focus();
            }
            if cancel.clicked() {
                actions.push(Action::CancelUpdate);
            }
            if main_button(ui, "Install").clicked() {
                actions.push(Action::ConfirmUpdate);
            }
        });
    });
    if modal.should_close() {
        actions.push(Action::CancelUpdate);
    }
}
