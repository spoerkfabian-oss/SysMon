//! The content of the mini window.

use egui::{Align, CentralPanel, Layout, Panel, ScrollArea, Ui, Vec2, vec2};

use super::{hardware, look, window_bar};
use crate::state::{Action, State};

/// Height of the row below the list.
const BOTTOM: f32 = 36.0;

/// The size where everything fits, or nothing if that is not known yet. Many parts scroll.
pub(crate) fn wanted_size(state: &State) -> Option<Vec2> {
    let parts = hardware::parts(state).len();
    let list = (parts as f32 * (hardware::ENTRY + hardware::GAP)).min(520.0);
    (parts > 0).then(|| vec2(250.0, window_bar::HEIGHT + list + BOTTOM + 16.0))
}

pub(super) fn show(state: &State, ui: &mut Ui) -> Vec<Action> {
    let mut actions = Vec::new();
    ui.painter().rect_filled(ui.max_rect(), 0.0, look::BACK);
    let own_bar = !state.settings.system_bar;
    if own_bar {
        let bar = Panel::top("mini bar").show_separator_line(false);
        bar.frame(egui::Frame::NONE).show(ui, |ui| {
            let size = vec2(ui.available_width(), window_bar::HEIGHT);
            let row = Layout::right_to_left(Align::Center);
            ui.allocate_ui_with_layout(size, row, |ui| {
                window_bar::small_buttons(ui);
                window_bar::handle(ui);
            });
        });
    }
    let bottom = Panel::bottom("mini buttons").exact_size(BOTTOM);
    let bottom = bottom.show_separator_line(false).frame(look::area());
    bottom.show(ui, |ui| {
        ui.horizontal_centered(|ui| {
            let open = ui.button("Open SysMon");
            if open.on_hover_text("Opens the big window").clicked() {
                actions.push(Action::OpenWindow);
            }
            let mut settings = state.settings;
            let tick = egui::Checkbox::new(&mut settings.mini_on_top, "On top");
            let help = "Other windows do not cover this one.";
            let impossible = "Your desktop does not let programs do this. Press Alt+Space in this \
                              window and choose “Always on Top”.";
            let ticked = ui.add_enabled(state.can_stay_on_top, tick);
            let ticked = ticked
                .on_hover_text(help)
                .on_disabled_hover_text(impossible);
            if ticked.changed() {
                actions.push(Action::StayOnTop(settings.mini_on_top));
            }
        });
    });
    CentralPanel::default().frame(look::area()).show(ui, |ui| {
        if let Some(Err(problem)) = &state.table_message {
            ui.colored_label(ui.visuals().warn_fg_color, problem);
            if ui.button("OK").clicked() {
                actions.push(Action::CloseTableMessage);
            }
        }
        let parts = hardware::parts(state);
        let Some(snapshot) = state.snapshot.as_ref().filter(|_| !parts.is_empty()) else {
            ui.weak("Reading the sensors …");
            return;
        };
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = hardware::GAP;
            for part in &parts {
                part.show(state, snapshot.time, false, ui);
            }
        });
    });
    if own_bar {
        window_bar::frame(ui);
    }
    actions
}
