//! The tab with the running programs.

use egui::{
    Align2, Button, CentralPanel, FontId, Rect, Role, ScrollArea, Sense, TextEdit, Ui, WidgetInfo,
    pos2, vec2,
};
use sysmon_sensors::Process;

use super::{look, triangle};
use crate::format;
use crate::processes::{Choice, Program, Sorting, programs, protection};
use crate::state::{Action, Ending, ProcessList, State};

const ROW: f32 = 24.0;
/// Width of a column with numbers.
const NUMBER: f32 = 100.0;
const ARROW: f32 = 20.0;
/// Very wide lines are hard to follow.
const WIDTH: f32 = 760.0;

pub(super) fn show(state: &State, ui: &mut Ui, actions: &mut Vec<Action>) {
    let snapshot = state.snapshot.as_ref();
    let processes = snapshot.map_or(&[][..], |snapshot| &snapshot.processes);
    CentralPanel::default().frame(look::area()).show(ui, |ui| {
        page(&state.processes, processes, ui, actions);
    });
}

fn page(list: &ProcessList, processes: &[Process], ui: &mut Ui, actions: &mut Vec<Action>) {
    toolbar(list, processes, ui, actions);
    if let Some(message) = &list.message {
        ui.horizontal_wrapped(|ui| {
            match message {
                Ok(text) => ui.label(text),
                Err(text) => ui.colored_label(ui.visuals().warn_fg_color, text),
            };
            if ui.button("OK").clicked() {
                actions.push(Action::CloseProcessMessage);
            }
        });
    }
    ui.add_space(4.0);
    if processes.is_empty() {
        ui.weak("Looking for programs …");
        return;
    }
    head(list.sorting, ui, actions);
    let programs = programs(processes, &list.search, list.sorting);
    if programs.is_empty() {
        ui.weak("No running program has this name.");
    }
    let mut lines = Vec::new();
    for program in &programs {
        let open = program.processes.len() > 1 && list.open.contains(&program.key);
        lines.push(Line::Program(program, open));
        if open {
            lines.extend(program.processes.iter().map(|process| Line::One(process)));
        }
    }
    ui.spacing_mut().item_spacing.y = 0.0;
    ScrollArea::vertical()
        .id_salt("processes")
        .auto_shrink(false)
        .show_rows(ui, ROW, lines.len(), |ui, range| {
            for number in range {
                if let Some(line) = lines.get(number) {
                    line.show(list, number, ui, actions);
                }
            }
        });
    if let Some(ending) = list.ending.as_ref().filter(|ending| !ending.running) {
        dialog(ending, ui, actions);
    }
}

fn toolbar(list: &ProcessList, processes: &[Process], ui: &mut Ui, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        let mut search = list.search.clone();
        let field = TextEdit::singleline(&mut search)
            .hint_text("Search")
            .desired_width(200.0);
        if ui.add(field).changed() {
            actions.push(Action::SearchProcesses(search));
        }
        let chosen = list.selected.as_ref().map(|choice| choice.of(processes));
        let chosen = chosen.unwrap_or_default();
        let reason = match chosen.is_empty() {
            true => Some("Click a program in the list first."),
            false => protection(&chosen),
        };
        let button = ui.add_enabled(
            reason.is_none() && list.ending.is_none(),
            Button::new("End program …"),
        );
        let button = button.on_disabled_hover_text(reason.unwrap_or("Please wait …"));
        if button.clicked() {
            actions.push(Action::AskEnd);
        }
        if list.ending.as_ref().is_some_and(|ending| ending.running) {
            ui.spinner();
            ui.label("Ending …");
        } else if let (Some(process), Some(reason)) = (chosen.first(), reason) {
            ui.weak(format!("{}: {reason}", process.name));
        }
    });
}

/// The places of the columns in a line: name, processor, memory.
fn columns(rect: Rect) -> [Rect; 3] {
    let number = NUMBER.min(rect.width() / 4.0);
    let (first, second) = (rect.right() - 2.0 * number, rect.right() - number);
    let part = |left: f32, right: f32| Rect::from_x_y_ranges(left..=right, rect.y_range());
    [
        part(rect.left(), first),
        part(first, second),
        part(second, rect.right()),
    ]
}

fn line_size(ui: &Ui) -> egui::Vec2 {
    vec2(ui.available_width().min(WIDTH), ROW)
}

fn head(sorting: Sorting, ui: &mut Ui, actions: &mut Vec<Action>) {
    let (rect, _) = ui.allocate_exact_size(line_size(ui), Sense::hover());
    let titles = [
        ("Name", Sorting::Name),
        ("CPU", Sorting::Load),
        ("Memory", Sorting::Memory),
    ];
    for (place, (name, own)) in columns(rect).into_iter().zip(titles) {
        let response = ui.interact(place, ui.scope_id().with(name), Sense::click());
        let chosen = sorting == own;
        response.widget_info(|| {
            WidgetInfo::selected(Role::Button, true, chosen, format!("Sort by {name}"))
        });
        let color = match chosen || response.hovered() {
            true => ui.visuals().strong_text_color(),
            false => ui.visuals().weak_text_color(),
        };
        let (at, align) = match own {
            Sorting::Name => (place.left_center() + vec2(ARROW, 0.0), Align2::LEFT_CENTER),
            _ => (place.right_center() - vec2(8.0, 0.0), Align2::RIGHT_CENTER),
        };
        let font = FontId::proportional(look::BODY);
        let text = ui.painter().text(at, align, name, font, color);
        if chosen {
            let center = match own {
                Sorting::Name => text.right_center() + vec2(9.0, 0.0),
                _ => text.left_center() - vec2(9.0, 0.0),
            };
            ui.painter().add(triangle(center, true, color));
        }
        if response.clicked() {
            actions.push(Action::SortProcesses(own));
        }
    }
}

enum Line<'a> {
    /// A program and whether its processes are shown.
    Program(&'a Program<'a>, bool),
    One(&'a Process),
}

impl Line<'_> {
    fn show(&self, list: &ProcessList, number: usize, ui: &mut Ui, actions: &mut Vec<Action>) {
        let (rect, response) = ui.allocate_exact_size(line_size(ui), Sense::click());
        let (choice, text, load, memory) = match self {
            Self::Program(program, _) => {
                let mut text = program.key.name.clone();
                if program.processes.len() > 1 {
                    text = format!("{text} ({})", program.processes.len());
                }
                let choice = Choice::Program(program.key.clone());
                (choice, text, program.load, program.memory)
            }
            Self::One(process) => {
                let text = format!("Process {}", process.id.pid);
                (Choice::One(process.id), text, process.load, process.memory)
            }
        };
        let text = format::name(text.as_ref());
        let chosen = list.selected.as_ref() == Some(&choice);
        response.widget_info(|| WidgetInfo::selected(Role::Button, true, chosen, &text));
        let fill = if chosen {
            Some(look::SELECTED)
        } else if response.hovered() {
            Some(look::HOVERED)
        } else {
            number.is_multiple_of(2).then_some(look::STRIPE)
        };
        if let Some(fill) = fill {
            ui.painter().rect_filled(rect, 0.0, fill);
        }
        let [name, cpu, ram] = columns(rect);
        let own = match self {
            Self::Program(program, _) => program.key.own,
            Self::One(process) => process.own,
        };
        let (strong, weak) = (
            ui.visuals().strong_text_color(),
            ui.visuals().weak_text_color(),
        );
        let indent = match self {
            Self::Program(..) => ARROW,
            Self::One(_) => 2.0 * ARROW,
        };
        let painter = ui.painter().with_clip_rect(name.intersect(ui.clip_rect()));
        let font = FontId::proportional(look::BODY);
        let at = name.left_center() + vec2(indent, 0.0);
        let color = if own { strong } else { weak };
        let end = painter.text(at, Align2::LEFT_CENTER, &text, font.clone(), color);
        if !own && matches!(self, Self::Program(..)) {
            let at = pos2(end.right() + 8.0, at.y);
            let small = FontId::proportional(look::SMALL);
            painter.text(at, Align2::LEFT_CENTER, "system", small, weak);
        }
        for (place, value) in [
            (cpu, format::optional(load, 1, "%")),
            (ram, memory.map_or(format::MISSING.into(), format::bytes)),
        ] {
            let at = place.right_center() - vec2(8.0, 0.0);
            let color = ui.visuals().text_color();
            ui.painter()
                .text(at, Align2::RIGHT_CENTER, value, font.clone(), color);
        }
        let mut arrow_clicked = false;
        if let Self::Program(program, open) = self
            && program.processes.len() > 1
        {
            let place = Rect::from_min_size(rect.min, vec2(ARROW, ROW));
            let id = ui.scope_id().with(("arrow", &program.key));
            let arrow = ui.interact(place, id, Sense::click());
            let action = if *open { "Collapse" } else { "Expand" };
            arrow.widget_info(|| {
                let label = format!("{action}: {}", program.key.name);
                WidgetInfo::labeled(Role::Button, true, label)
            });
            let color = if arrow.hovered() { strong } else { weak };
            ui.painter().add(triangle(place.center(), *open, color));
            arrow_clicked = arrow.clicked();
            if arrow_clicked {
                actions.push(Action::ToggleProgram(program.key.clone()));
            }
        }
        if response.clicked() && !arrow_clicked {
            actions.push(Action::SelectProcess(choice));
        }
    }
}

fn dialog(ending: &Ending, ui: &mut Ui, actions: &mut Vec<Action>) {
    let modal = egui::Modal::new(egui::Id::unique("end")).show(ui.ctx(), |ui| {
        ui.set_width(440.0);
        let name = format::name(ending.name.as_ref());
        let (heading, text, button) = match ending.force {
            false => (
                format!("End “{name}”?"),
                "The program is asked to close. Work that is not saved can be lost.",
                "End program",
            ),
            true => (
                format!("“{name}” does not react. Force it to end?"),
                "It gets no chance to save anything. Work that is not saved is lost.",
                "Force to end",
            ),
        };
        ui.heading(heading);
        ui.add_space(6.0);
        let numbers: Vec<_> = ending.ids.iter().map(|id| id.pid.to_string()).collect();
        let numbers = match numbers.as_slice() {
            [one] => format!("Process {one}"),
            [start @ .., _] if start.len() >= 8 => format!("{} processes", numbers.len()),
            _ => format!("{} processes: {}", numbers.len(), numbers.join(", ")),
        };
        ui.weak(numbers);
        ui.label(text);
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let cancel = ui.button("Cancel");
            // So that the Enter key never ends anything by accident.
            if ui.memory(|memory| memory.focused().is_none()) {
                cancel.request_focus();
            }
            if cancel.clicked() {
                actions.push(Action::CancelEnd);
            }
            if look::danger_button(ui, button).clicked() {
                actions.push(Action::ConfirmEnd);
            }
        });
    });
    if modal.should_close() {
        actions.push(Action::CancelEnd);
    }
}
