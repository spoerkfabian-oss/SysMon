//! Draws the window. Reads the state and returns what the user wants; never changes anything.

mod disk;
mod graph;
mod handbook;
mod hardware;
mod keys;
mod look;
mod menu;
mod mini;
mod pages;
mod processes;
mod program;
mod program_menu;
mod recording;
mod sensors;
mod settings;
mod system;
#[cfg(test)]
mod tests;
mod update;
mod window_bar;

use egui::{Align, Color32, Layout, Panel, RichText, Ui, vec2};

use crate::heat::hot_parts;
use crate::state::{Action, Heat, State, Tab};
use crate::system::Section;

pub(crate) use disk::Cache;
pub(crate) use look::apply;
use look::{HOT, WARM};
pub(crate) use mini::wanted_size;

/// Draws one frame and returns the actions of the user.
pub(crate) fn show(state: &State, cache: &mut Cache, ui: &mut Ui) -> Vec<Action> {
    if state.mini {
        return mini::show(state, ui);
    }
    let mut actions = Vec::new();
    keys::read(state, ui, &mut actions);
    ui.painter().rect_filled(ui.max_rect(), 0.0, look::BACK);
    let tabs = Panel::top("tabs").show_separator_line(false);
    // Without a title bar of the system, this row is the title bar.
    let own_bar = !state.settings.system_bar;
    tabs.frame(egui::Frame::NONE).show(ui, |ui| {
        let size = vec2(ui.available_width(), window_bar::HEIGHT);
        let row = Layout::left_to_right(Align::Center);
        ui.allocate_ui_with_layout(size, row, |ui| {
            ui.add_space(9.0);
            // In the smallest window there is room for a sign only.
            let narrow = ui.available_width() < 720.0;
            for (tab, text) in [
                (Tab::Disk, "Disk space"),
                (Tab::Hardware, "Hardware"),
                (Tab::Processes, "Processes"),
                (Tab::Handbook, if narrow { "?" } else { "Handbook" }),
            ] {
                if tab == Tab::Handbook {
                    // It explains the others and is not one of them.
                    ui.add_space(if narrow { 8.0 } else { 24.0 });
                }
                let mut text = RichText::new(text).font(look::title_font(look::TITLE));
                let limit = state.settings.heat_limit;
                let hot = state.snapshot.as_ref().map(|s| hot_parts(s, limit));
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
                if own_bar {
                    window_bar::buttons(ui);
                } else {
                    ui.add_space(3.0);
                }
                update::button(state, ui, &mut actions);
                if ui.button("Settings …").clicked() {
                    actions.push(Action::OpenSettings);
                }
                if own_bar {
                    window_bar::handle(ui);
                }
            });
        });
        for (news, close) in [
            (&state.update_message, Action::CloseUpdateMessage),
            (&state.table_message, Action::CloseTableMessage),
        ] {
            if let Some(news) = news {
                look::bare().show(ui, |ui| message(news, close, ui, &mut actions));
            }
        }
    });
    match state.tab {
        Tab::Disk => disk::show(state, cache, ui, &mut actions),
        Tab::Hardware => hardware::show(state, ui, &mut actions),
        Tab::Processes if state.system.section == Section::Programs => {
            processes::show(state, cache, ui, &mut actions);
        }
        Tab::Processes => system::show(state, ui, &mut actions),
        Tab::Handbook => handbook::show(state, ui, &mut actions),
    }
    update::dialog(state, ui, &mut actions);
    settings::dialog(state, ui, &mut actions);
    recording::dialog(state, ui, &mut actions);
    processes::end_dialog(&state.processes, ui, &mut actions);
    program_menu::show(state, ui, &mut actions);
    program::dump_dialog(&state.processes, ui, &mut actions);
    if own_bar {
        window_bar::frame(ui);
    }
    actions
}

/// Good news or a problem, until the user has read it.
fn message(news: &Result<String, String>, close: Action, ui: &mut Ui, actions: &mut Vec<Action>) {
    ui.horizontal_wrapped(|ui| {
        match news {
            Ok(text) => ui.label(text),
            Err(text) => ui.colored_label(ui.visuals().warn_fg_color, text),
        };
        if ui.button("OK").clicked() {
            actions.push(close);
        }
    });
}

pub(crate) fn heat_color(heat: Heat, ui: &Ui) -> Color32 {
    match heat {
        Heat::Normal => ui.visuals().text_color(),
        Heat::Warm => WARM,
        Heat::Hot => HOT,
    }
}

/// The arrow of something that can be opened. Drawn, because the font has no such sign.
fn triangle(center: egui::Pos2, open: bool, color: Color32) -> egui::Shape {
    let corners = if open {
        [vec2(-4.0, -2.0), vec2(4.0, -2.0), vec2(0.0, 3.0)]
    } else {
        [vec2(-2.0, -4.0), vec2(3.0, 0.0), vec2(-2.0, 4.0)]
    };
    let points = corners.map(|corner| center + corner).to_vec();
    egui::Shape::convex_polygon(points, color, egui::Stroke::NONE)
}
