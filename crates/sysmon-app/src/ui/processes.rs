//! The tab with the running programs.

use std::collections::HashMap;
use std::sync::Arc;

use egui::{
    Align2, Button, CentralPanel, FontId, Panel, Rect, Role, ScrollArea, Sense, TextEdit,
    TextureHandle, TextureOptions, Ui, WidgetInfo, pos2, vec2,
};
use sysmon_sensors::{Process, Snapshot};

use super::disk::Cache;
use super::hardware::speed;
use super::{keys, look, menu, program, system, triangle};
use crate::apps::Apps;
use crate::format;
use crate::history::sum;
use crate::processes::{
    Branch, Choice, Program, ProgramKey, Sorting, Uses, programs, protection, tree,
};
use crate::state::{Action, Ending, Kinds, ProcessList, State};

const ROW: f32 = 24.0;
/// Width of a column with numbers, and how wide it may become if there is room.
const NUMBER: f32 = 98.0;
const WIDE_NUMBER: f32 = 160.0;
/// The names need at least this width before columns are left out.
const NAME: f32 = 230.0;
const HEAD: f32 = 42.0;
const ICON: f32 = 18.0;
const ARROW: f32 = 20.0;
/// How far a process in the tree stands to the right of the one that started it.
const STEP: f32 = 16.0;
/// This speed gets the strongest colour.
const FAST: f64 = 200e6;

/// The icons of the apps, ready to be drawn.
#[derive(Default)]
pub(crate) struct AppIcons {
    /// Which apps they are from.
    apps: Arc<Apps>,
    icons: HashMap<String, Option<TextureHandle>>,
}

impl AppIcons {
    fn get(&mut self, apps: &Arc<Apps>, id: &str, ui: &Ui) -> Option<&TextureHandle> {
        if !Arc::ptr_eq(&self.apps, apps) {
            self.apps = Arc::clone(apps);
            self.icons.clear();
        }
        let icon = self.icons.entry(id.to_owned()).or_insert_with(|| {
            let image = apps.get(id)?.icon.clone()?;
            Some(ui.ctx().load_texture(id, image, TextureOptions::LINEAR))
        });
        icon.as_ref()
    }
}

pub(super) fn show(state: &State, cache: &mut Cache, ui: &mut Ui, actions: &mut Vec<Action>) {
    CentralPanel::default().frame(look::area()).show(ui, |ui| {
        system::sections(state, ui, actions);
        let list = &state.processes;
        let nothing = Snapshot::default();
        let snapshot = state.snapshot.as_ref().unwrap_or(&nothing);
        if list.selected.is_some() && list.details_shown {
            /// Below this width the list would be too narrow beside the details.
            const WIDE: f32 = 900.0;
            let size = ui.available_size();
            let panel = match size.x >= WIDE {
                true => Panel::right("program")
                    .default_size(380.0)
                    .size_range(300.0..=560.0),
                false => {
                    let most = (size.y * 0.7).max(120.0);
                    Panel::bottom("program below")
                        .default_size(size.y * 0.45)
                        .size_range(100.0..=most)
                }
            };
            let chosen = state.chosen();
            panel.resizable(true).show(ui, |ui| {
                program::show(state, snapshot, &chosen, ui, actions);
            });
        }
        page(list, snapshot, &mut cache.app_icons, ui, actions);
    });
}

fn page(
    list: &ProcessList,
    snapshot: &Snapshot,
    icons: &mut AppIcons,
    ui: &mut Ui,
    actions: &mut Vec<Action>,
) {
    let processes = &snapshot.processes;
    toolbar(list, processes, ui, actions);
    program::dump_progress(list, ui, actions);
    message(list, ui, actions);
    ui.add_space(4.0);
    if processes.is_empty() {
        ui.weak("Looking for programs …");
        return;
    }
    let columns = Columns::new(snapshot, list.sorting, ui.available_width());
    columns.head(snapshot, ui, actions);
    let branches = match list.tree {
        true => tree(processes, &list.closed, &list.search, list.sorting),
        false => Vec::new(),
    };
    let mut programs = match list.tree {
        true => Vec::new(),
        false => programs(processes, &list.apps, &list.search, list.sorting),
    };
    programs.retain(|program| match list.shown {
        Kinds::All => true,
        Kinds::Apps => program.is_app(),
        Kinds::Background => !program.is_app(),
    });
    if programs.is_empty() && branches.is_empty() {
        ui.weak(match list.search.trim().is_empty() {
            true => "No such program is running.",
            false => "No running program has this name.",
        });
    }
    let (apps, others): (Vec<_>, Vec<_>) = programs.iter().partition(|program| program.is_app());
    let mut lines: Vec<_> = branches.iter().map(Line::Branch).collect();
    for (title, programs) in [("Apps", &apps), ("Other programs", &others)] {
        // Without apps there is nothing to tell apart.
        if !programs.is_empty() && !apps.is_empty() {
            lines.push(Line::Title(format!("{title} ({})", programs.len())));
        }
        for program in programs {
            let open = program.processes.len() > 1 && list.open.contains(&program.key);
            lines.push(Line::Program(program, open));
            if open {
                let processes = program.processes.iter();
                lines.extend(processes.map(|process| Line::One(program, process)));
            }
        }
    }
    ui.spacing_mut().item_spacing.y = 0.0;
    ScrollArea::vertical()
        .id_salt("processes")
        .auto_shrink(false)
        .show_rows(ui, ROW, lines.len(), |ui, range| {
            for number in range {
                if let Some(line) = lines.get(number) {
                    line.show(list, &columns, number, icons, ui, actions);
                }
            }
        });
}

/// What was done last, until the user has read it.
pub(super) fn message(list: &ProcessList, ui: &mut Ui, actions: &mut Vec<Action>) {
    let Some(message) = &list.message else {
        return;
    };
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

fn toolbar(list: &ProcessList, processes: &[Process], ui: &mut Ui, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        let mut search = list.search.clone();
        let field = TextEdit::singleline(&mut search)
            .id(keys::search_field())
            .hint_text("Search")
            .desired_width(200.0);
        if ui.add(field).changed() {
            actions.push(Action::SearchProcesses(search));
        }
        let chosen = list
            .selected
            .as_ref()
            .map(|choice| choice.of(processes, &list.apps));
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
        let mut tree = list.tree;
        let help = "Shows which program has started which.";
        if ui.checkbox(&mut tree, "Tree").on_hover_text(help).changed() {
            actions.push(Action::ShowTree(tree));
        }
        // The tree shows who started whom, and that goes across both kinds.
        if !list.tree {
            for (shown, text, help) in [
                (Kinds::All, "All", "Every running program."),
                (Kinds::Apps, "Apps", "Only the apps from your menu."),
                (
                    Kinds::Background,
                    "Background",
                    "Only what works without being in your menu.",
                ),
            ] {
                let button = ui.selectable_label(list.shown == shown, text);
                if button.on_hover_text(help).clicked() {
                    actions.push(Action::ShowPrograms(shown));
                }
            }
        }
        if list.ending.as_ref().is_some_and(|ending| ending.running) {
            ui.spinner();
            ui.label("Ending …");
        } else if let (Some(process), Some(reason)) = (chosen.first(), reason) {
            ui.weak(format!("{}: {reason}", process.name));
        }
    });
}

/// The columns with numbers that fit into the window and have something to show.
struct Columns {
    width: f32,
    sorting: Sorting,
    numbers: Vec<Sorting>,
    /// What gets the strongest colour.
    memory: f64,
    swap: f64,
}

impl Columns {
    fn new(snapshot: &Snapshot, sorting: Sorting, width: f32) -> Self {
        let memory = snapshot.memory.unwrap_or_default();
        let has = |value: fn(&Process) -> bool| snapshot.processes.iter().any(value);
        // The most important ones first. In a narrow window the last ones are left out.
        let mut numbers = vec![Sorting::Load, Sorting::Memory];
        if has(|process| process.disk.is_some()) {
            numbers.push(Sorting::Disk);
        }
        if has(|process| !process.gpu.is_empty()) {
            numbers.push(Sorting::Gpu);
        }
        if memory.swap_total > 0 && has(|process| process.swap.is_some()) {
            numbers.push(Sorting::Swap);
        }
        if has(|process| process.gpu_memory.is_some()) {
            numbers.push(Sorting::GpuMemory);
        }
        let room = ((width - NAME) / NUMBER).max(2.0) as usize;
        numbers.truncate(room);
        Self {
            width,
            sorting,
            numbers,
            memory: memory.total as f64,
            swap: memory.swap_total as f64,
        }
    }

    /// The place for the name and those for the numbers.
    fn places(&self, rect: Rect) -> (Rect, impl Iterator<Item = (Sorting, Rect)>) {
        let count = self.numbers.len() as f32;
        // In a wide window the numbers take up to half of it, so that they are not far from the names.
        let number = (rect.width() / 2.0 / count).clamp(NUMBER, WIDE_NUMBER);
        let number = number.min(rect.width() / 4.0);
        let start = rect.right() - number * count;
        let places = self.numbers.iter().zip(0u8..).map(move |(own, place)| {
            let left = start + number * f32::from(place);
            (
                *own,
                Rect::from_x_y_ranges(left..=left + number, rect.y_range()),
            )
        });
        (rect.with_max_x(start), places)
    }

    /// Makes the column by which the list is sorted a little brighter in this line.
    fn mark(&self, rect: Rect, ui: &Ui) {
        let (name, mut numbers) = self.places(rect);
        let place = match self.sorting {
            Sorting::Name => Some(name),
            sorting => numbers
                .find(|(own, _)| *own == sorting)
                .map(|found| found.1),
        };
        if let Some(place) = place {
            ui.painter().rect_filled(place, 0.0, look::SORTED);
        }
    }

    /// The titles with the values of the whole computer above them.
    fn head(&self, snapshot: &Snapshot, ui: &mut Ui, actions: &mut Vec<Action>) {
        let (rect, _) = ui.allocate_exact_size(vec2(self.width, HEAD), Sense::hover());
        let (name, numbers) = self.places(rect);
        for (own, place) in std::iter::once((Sorting::Name, name)).chain(numbers) {
            let title = title(own);
            let response = ui.interact(place, ui.scope_id().with(title), Sense::click());
            let chosen = self.sorting == own;
            if chosen {
                let lower = place.with_min_y(place.bottom() - 2.0);
                ui.painter().rect_filled(place, 0.0, look::RAISED);
                ui.painter().rect_filled(lower, 0.0, look::ACCENT);
            }
            response.widget_info(|| {
                WidgetInfo::selected(Role::Button, true, chosen, format!("Sort by {title}"))
            });
            let strong = ui.visuals().strong_text_color();
            let color = match chosen || response.hovered() {
                true => strong,
                false => ui.visuals().weak_text_color(),
            };
            let (at, align) = match own {
                Sorting::Name => (place.left_bottom() + vec2(ARROW, -5.0), Align2::LEFT_BOTTOM),
                _ => (place.right_bottom() - vec2(8.0, 5.0), Align2::RIGHT_BOTTOM),
            };
            let font = FontId::proportional(look::BODY);
            let text = ui.painter().text(at, align, title, font, color);
            if let Some(total) = total(own, snapshot) {
                let at = place.right_top() + vec2(-8.0, 3.0);
                let font = look::title_font(look::TITLE);
                ui.painter()
                    .text(at, Align2::RIGHT_TOP, total, font, strong);
            }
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

    /// Writes the numbers of a line. The more something uses, the stronger is the colour behind it.
    fn numbers(&self, uses: &Uses, rect: Rect, ui: &Ui) {
        let bytes = |bytes: Option<u64>| bytes.map(|bytes| (bytes as f64, format::bytes(bytes)));
        let percent = |value: Option<f32>| {
            value.map(|value| (f64::from(value), format::optional(Some(value), 1, "%")))
        };
        for (own, place) in self.places(rect).1 {
            let (value, most) = match own {
                Sorting::Name => (None, 1.0),
                Sorting::Load => (percent(uses.load), 100.0),
                Sorting::Memory => (bytes(uses.memory), self.memory),
                Sorting::Swap => (bytes(uses.swap), self.swap),
                Sorting::Disk => {
                    let disk = uses.disk.map(|bytes| (bytes, speed(Some(bytes))));
                    (disk, FAST)
                }
                Sorting::Gpu => (percent(uses.gpu), 100.0),
                Sorting::GpuMemory => (bytes(uses.gpu_memory), self.memory),
            };
            let (value, text) = value.unwrap_or((0.0, format::MISSING.into()));
            let part = (value / most.max(1.0)).clamp(0.0, 1.0).sqrt() as f32;
            if part > 0.05 {
                let color = look::ACCENT.gamma_multiply(0.6 * part);
                ui.painter()
                    .rect_filled(place.shrink2(vec2(1.0, 0.0)), 0.0, color);
            }
            let at = place.right_center() - vec2(8.0, 0.0);
            let font = FontId::proportional(look::BODY);
            let color = match value > 0.0 {
                true => ui.visuals().text_color(),
                false => ui.visuals().weak_text_color(),
            };
            ui.painter()
                .text(at, Align2::RIGHT_CENTER, text, font, color);
        }
    }
}

fn title(column: Sorting) -> &'static str {
    match column {
        Sorting::Name => "Name",
        Sorting::Load => "CPU",
        Sorting::Memory => "Memory",
        Sorting::Swap => "Swap",
        Sorting::Disk => "Disk",
        Sorting::Gpu => "GPU",
        Sorting::GpuMemory => "GPU memory",
    }
}

/// How much of the whole computer is in use.
fn total(column: Sorting, snapshot: &Snapshot) -> Option<String> {
    let percent = |value| format::optional(Some(value), 0, "%");
    let part = |used: u64, all: u64| (all > 0).then(|| percent(100.0 * used as f64 / all as f64));
    let memory = snapshot.memory.as_ref();
    match column {
        Sorting::Name | Sorting::GpuMemory => None,
        Sorting::Load => snapshot.cpu.load.map(|load| percent(load.into())),
        Sorting::Memory => memory.and_then(|memory| part(memory.used(), memory.total)),
        Sorting::Swap => memory.and_then(|memory| part(memory.swap_used(), memory.swap_total)),
        Sorting::Disk => {
            let disks = snapshot.disks.iter();
            sum(disks.flat_map(|disk| [disk.read, disk.written])).map(|bytes| speed(Some(bytes)))
        }
        Sorting::Gpu => {
            let loads = snapshot.gpus.iter().filter_map(|gpu| gpu.load);
            loads.reduce(f32::max).map(|load| percent(load.into()))
        }
    }
}

enum Line<'a> {
    /// Stands above the apps and above the rest.
    Title(String),
    /// A program and whether its processes are shown.
    Program(&'a Program<'a>, bool),
    One(&'a Program<'a>, &'a Process),
    Branch(&'a Branch<'a>),
}

impl Line<'_> {
    fn show(
        &self,
        list: &ProcessList,
        columns: &Columns,
        number: usize,
        icons: &mut AppIcons,
        ui: &mut Ui,
        actions: &mut Vec<Action>,
    ) {
        let (rect, response) = ui.allocate_exact_size(vec2(columns.width, ROW), Sense::click());
        let (strong, weak) = (
            ui.visuals().strong_text_color(),
            ui.visuals().weak_text_color(),
        );
        let (choice, text, uses) = match self {
            Self::Title(title) => {
                columns.mark(rect, ui);
                let at = rect.left_center() + vec2(4.0, 0.0);
                let font = look::title_font(look::TITLE);
                ui.painter()
                    .text(at, Align2::LEFT_CENTER, title, font, strong);
                response.widget_info(|| WidgetInfo::labeled(Role::Label, true, title));
                return;
            }
            Self::Program(program, _) => {
                let mut text = program.name.to_owned();
                if program.processes.len() > 1 {
                    text = format!("{text} ({})", program.processes.len());
                }
                (Choice::Program(program.key.clone()), text, program.uses)
            }
            Self::One(program, process) => {
                let mut text = format!("Process {}", process.id.pid);
                if process.name != program.name {
                    text = format!("{text}: {}", process.name);
                }
                (Choice::One(process.id), text, Uses::of([*process]))
            }
            Self::Branch(branch) => {
                let process = branch.process;
                let mut text = format!("{}  {}", process.name, process.id.pid);
                if branch.closed && branch.below > 0 {
                    text = format!("{text}  (+{})", branch.below);
                }
                let choice = match branch.closed {
                    true => Choice::Branch(process.id),
                    false => Choice::One(process.id),
                };
                (choice, text, branch.uses)
            }
        };
        let paused = match self {
            Self::Title(_) => false,
            Self::Program(program, _) => program.processes.iter().all(|process| process.paused),
            Self::One(_, process) | Self::Branch(Branch { process, .. }) => process.paused,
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
        columns.mark(rect, ui);
        let (name, _) = columns.places(rect);
        let own = match self {
            Self::Title(_) => true,
            Self::Program(program, _) => program.own(),
            Self::One(_, process) | Self::Branch(Branch { process, .. }) => process.own,
        };
        let indent = match self {
            // Deep ones must not leave the column.
            Self::Branch(branch) => f32::from(branch.depth.min(10)) * STEP,
            _ => 0.0,
        };
        let mut left = name.left() + ARROW + indent;
        if let Self::Program(
            Program {
                key: ProgramKey::App(id),
                ..
            },
            _,
        ) = self
        {
            let middle = pos2(left + ICON / 2.0, name.center().y);
            let place = Rect::from_center_size(middle, vec2(ICON, ICON));
            if let Some(icon) = icons.get(&list.apps, id, ui) {
                let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                let painter = ui.painter();
                painter.image(icon.id(), place, whole, egui::Color32::WHITE);
            } else {
                ui.painter()
                    .rect_filled(place.shrink(3.0), 0.0, look::RAISED);
            }
            left += ICON + 7.0;
        } else if matches!(self, Self::One(..)) {
            left += ARROW;
        }
        let painter = ui.painter().with_clip_rect(name.intersect(ui.clip_rect()));
        let font = FontId::proportional(look::BODY);
        let at = pos2(left, name.center().y);
        let color = if own { strong } else { weak };
        let end = painter.text(at, Align2::LEFT_CENTER, &text, font, color);
        let mut notes = Vec::new();
        if paused {
            notes.push("paused");
        }
        if !own && matches!(self, Self::Program(..)) {
            notes.push("system");
        }
        let at = pos2(end.right() + 8.0, at.y);
        let small = FontId::proportional(look::SMALL);
        painter.text(at, Align2::LEFT_CENTER, notes.join(", "), small, weak);
        columns.numbers(&uses, rect, ui);
        let mut arrow_clicked = false;
        let opens = match self {
            Self::Program(program, open) if program.processes.len() > 1 => {
                let toggle = Action::ToggleProgram(program.key.clone());
                Some((program.name, *open, toggle))
            }
            Self::Branch(branch) if branch.below > 0 => {
                let toggle = Action::ToggleBranch(branch.process.id);
                Some((branch.process.name.as_str(), !branch.closed, toggle))
            }
            _ => None,
        };
        if let Some((name, open, toggle)) = opens {
            let place = Rect::from_min_size(rect.min + vec2(indent, 0.0), vec2(ARROW, ROW));
            let id = ui.scope_id().with(("arrow", &choice));
            let arrow = ui.interact(place, id, Sense::click());
            let action = if open { "Collapse" } else { "Expand" };
            arrow.widget_info(|| {
                let label = format!("{action}: {name}");
                WidgetInfo::labeled(Role::Button, true, label)
            });
            let color = if arrow.hovered() { strong } else { weak };
            ui.painter().add(triangle(place.center(), open, color));
            arrow_clicked = arrow.clicked();
            if arrow_clicked {
                actions.push(toggle);
            }
        }
        if menu::wanted(&response) {
            actions.push(Action::OpenMenu(choice));
        } else if response.clicked() && !arrow_clicked {
            actions.push(Action::SelectProcess(choice));
        }
    }
}

/// Asks before a program is ended.
pub(super) fn end_dialog(list: &ProcessList, ui: &mut Ui, actions: &mut Vec<Action>) {
    if let Some(ending) = list.ending.as_ref().filter(|ending| !ending.running) {
        dialog(ending, ui, actions);
    }
}

fn dialog(ending: &Ending, ui: &mut Ui, actions: &mut Vec<Action>) {
    let modal = egui::Modal::new(egui::Id::unique("end")).show(ui.ctx(), |ui| {
        ui.set_width(440.0);
        let name = format::name(ending.name.as_ref());
        let (heading, text, button) = match (ending.force, &ending.restart) {
            (false, Some(_)) => (
                format!("Restart “{name}”?"),
                "The app is asked to close and is then opened again. Work that is not saved can be \
                 lost.",
                "Restart app",
            ),
            (true, Some(_)) => (
                format!("“{name}” does not react. Force it to end and open it again?"),
                "It gets no chance to save anything. Work that is not saved is lost.",
                "Force to restart",
            ),
            (false, None) => (
                format!("End “{name}”?"),
                "The program is asked to close. Work that is not saved can be lost.",
                "End program",
            ),
            (true, None) => (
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
        if ending.mixed {
            ui.label("Everything that was started from it ends as well.");
        }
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
