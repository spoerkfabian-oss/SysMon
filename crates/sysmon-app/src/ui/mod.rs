//! Draws the window. Reads the state and returns what the user wants; never changes anything.

mod disk;
mod graph;
mod hardware;
mod sensors;
#[cfg(test)]
mod tests;
mod update;

use egui::{Align, Color32, Layout, Panel, RichText, Ui};

use crate::state::{Action, Heat, State, Tab};

pub(crate) use disk::Cache;

const ACCENT: Color32 = Color32::from_rgb(64, 150, 255);
const WARM: Color32 = Color32::from_rgb(245, 180, 60);
const HOT: Color32 = Color32::from_rgb(245, 85, 75);

/// Sets colours and sizes for the whole window.
pub(crate) fn set_style(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        style.visuals.selection.bg_fill = ACCENT.gamma_multiply(0.6);
    });
}

/// Draws one frame and returns the actions of the user.
pub(crate) fn show(state: &State, cache: &mut Cache, ui: &mut Ui) -> Vec<Action> {
    let mut actions = Vec::new();
    Panel::top("tabs").show(ui, |ui| {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            for (tab, text) in [(Tab::Disk, "Disk space"), (Tab::Hardware, "Hardware")] {
                let mut text = RichText::new(text).size(16.0);
                let hot = state.snapshot.as_ref().map(hardware::hot_parts);
                if tab == Tab::Hardware
                    && state.tab != tab
                    && hot.is_some_and(|hot| !hot.is_empty())
                {
                    text = text.color(HOT);
                }
                if ui.selectable_label(state.tab == tab, text).clicked() {
                    actions.push(Action::SelectTab(tab));
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                update::button(state, ui, &mut actions);
            });
        });
        update::message(state, ui, &mut actions);
        ui.add_space(4.0);
    });
    match state.tab {
        Tab::Disk => disk::show(state, cache, ui, &mut actions),
        Tab::Hardware => hardware::show(state, ui, &mut actions),
    }
    update::dialog(state, ui, &mut actions);
    actions
}

fn heat_color(heat: Heat, ui: &Ui) -> Color32 {
    match heat {
        Heat::Normal => ui.visuals().text_color(),
        Heat::Warm => WARM,
        Heat::Hot => HOT,
    }
}
