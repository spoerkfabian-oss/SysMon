//! The tab for disk space: path field, list and treemap.

use std::sync::Arc;

use egui::epaint::Mesh;
use egui::{
    Align2, CentralPanel, Color32, FontId, Key, Panel, Pos2, Rect, RichText, ScrollArea, Sense,
    Shape, Stroke, StrokeKind, TextEdit, Ui, pos2, vec2,
};
use sysmon_scan::{
    Area, Category, Cell, Filter, Hint, Kind, NodeId, Reason, SMALLEST_DUPLICATE, Shown, Special,
    Tree, cells,
};
use trace_client::zone;

use super::keys;
use super::look::{self, ACCENT, WARM};
use super::processes::AppIcons;
use super::triangle;

use crate::drives::DriveInfo;
use crate::format;
use crate::state::{Action, Generation, Listing, Search, State, Trash, TrashStep, View};
use crate::trash::Checked;

/// Height of the line with the name of a folder in the treemap.
const HEADER: f32 = 16.0;
const BORDER: f32 = 1.0;
const ROW: f32 = 24.0;
/// Width of the arrow that opens a folder in the list, and of one level.
const ARROW: f32 = 16.0;
/// So many of the largest files are listed.
const LARGEST: usize = 500;
const UNREADABLE: &str = "Not everything here could be read. This folder may really be bigger.";

/// Pictures that are slow to make. They stay until something else is shown.
#[derive(Default)]
pub(crate) struct Cache {
    treemap: Option<Treemap>,
    rows: Option<Rows>,
    /// This file was clicked in the treemap; the list must scroll to it.
    scroll_to: Option<NodeId>,
    /// The place in the treemap whose menu is open. The pointer is somewhere else by then.
    menu: Option<(Generation, NodeId)>,
    pub(super) app_icons: AppIcons,
}

/// The visible lines of the list.
struct Rows {
    generation: Generation,
    folder: NodeId,
    changes: (u64, u64),
    listing: Listing,
    rows: Vec<Row>,
}

#[derive(Clone, Copy)]
struct Row {
    node: NodeId,
    kind: RowKind,
}

#[derive(Clone, Copy, PartialEq)]
enum RowKind {
    /// So deep in the shown folder; 0 for its own content.
    Inside(u32),
    /// A file from anywhere, with its place behind the name.
    Anywhere,
    /// The line above so many files with the same content; `node` is the first of them.
    Copies { count: usize, wasted: u64 },
}

struct Treemap {
    generation: Generation,
    folder: NodeId,
    changes: u64,
    rect: Rect,
    cells: Vec<Cell>,
    mesh: Arc<Mesh>,
}

pub(super) fn show(state: &State, cache: &mut Cache, ui: &mut Ui, actions: &mut Vec<Action>) {
    let scan = Panel::top("scan").show_separator_line(false);
    scan.frame(look::area()).show(ui, |ui| {
        toolbar(state, ui, actions);
    });
    let Some(view) = &state.view else {
        CentralPanel::default().frame(look::area()).show(ui, |ui| {
            if state.scanning.is_some() {
                let text = RichText::new("Scanning the folder …").size(look::HEADING);
                ui.centered_and_justified(|ui| ui.label(text));
            } else {
                welcome(state, ui, actions);
            }
        });
        return;
    };
    let colors = Panel::bottom("legend").show_separator_line(false);
    colors.frame(look::area()).show(ui, |ui| {
        legend(view, ui, actions);
    });
    Panel::left("list")
        .default_size(400.0)
        .size_range(240.0..=700.0)
        .show_separator_line(false)
        .frame(look::area())
        .show(ui, |ui| {
            location(view, ui, actions);
            listings(view, ui, actions);
            ui.separator();
            list(state, view, cache, ui, actions);
        });
    CentralPanel::no_frame()
        .frame(look::gap())
        .show(ui, |ui| treemap(state, view, cache, ui, actions));
    trash_dialog(state, view, ui, actions);
    let back = ui.input(|input| input.key_pressed(Key::Backspace));
    if back && state.trash.is_none() && !ui.ctx().egui_wants_keyboard_input() {
        actions.push(Action::ZoomUp);
    }
}

/// What the window shows before the first scan.
fn welcome(state: &State, ui: &mut Ui, actions: &mut Vec<Action>) {
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.vertical_centered(|ui| {
            ui.set_max_width(520.0);
            ui.add_space(24.0);
            ui.label(RichText::new("What takes up your disk space?").heading());
            ui.label("Click a drive or choose a folder above.");
            ui.add_space(12.0);
            drives(state, ui, actions);
        });
    });
}

/// One big button for each drive.
fn drives(state: &State, ui: &mut Ui, actions: &mut Vec<Action>) {
    const HEIGHT: f32 = 50.0;
    const FULL: f32 = 0.9;
    if state.drives.is_empty() {
        ui.weak("Looking for drives …");
    }
    for DriveInfo { drive, space } in &state.drives {
        let name = match drive.point.file_name() {
            Some(name) => format::name(name),
            None => "System".into(),
        };
        let size = vec2(ui.available_width(), HEIGHT);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Drive: {name}"))
        });
        let fill = match response.hovered() {
            true => look::HOVERED,
            false => look::RAISED,
        };
        let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        painter.rect_filled(rect, 0.0, fill);
        let inner = rect.shrink2(vec2(10.0, 7.0));
        let free = match space {
            Some(space) => format!(
                "{} free of {}",
                format::bytes(space.available),
                format::bytes(space.total)
            ),
            None => format!("free: {}", format::MISSING),
        };
        let font = FontId::proportional(look::BODY);
        let (strong, weak) = (
            ui.visuals().strong_text_color(),
            ui.visuals().weak_text_color(),
        );
        let free = painter.text(
            inner.right_top(),
            Align2::RIGHT_TOP,
            free,
            font.clone(),
            weak,
        );
        let mut clip = rect.intersect(ui.clip_rect());
        clip.max.x = clip.max.x.min(free.left() - 8.0);
        let name = painter.with_clip_rect(clip).text(
            inner.left_top(),
            Align2::LEFT_TOP,
            name,
            font,
            strong,
        );
        let place = format::name(drive.point.as_os_str());
        painter.with_clip_rect(clip).text(
            name.right_bottom() + vec2(8.0, -1.0),
            Align2::LEFT_BOTTOM,
            place,
            FontId::proportional(look::SMALL),
            weak,
        );
        let bar = Rect::from_min_max(pos2(inner.left(), inner.bottom() - 8.0), inner.max);
        painter.rect_filled(bar, 0.0, look::SUNKEN);
        if let Some(space) = space.filter(|space| space.total > 0) {
            let part = (space.used as f64 / space.total as f64) as f32;
            let color = if part >= FULL { WARM } else { ACCENT };
            let used = Rect::from_min_size(bar.min, vec2(bar.width() * part, bar.height()));
            painter.rect_filled(used, 0.0, color);
        }
        let kind = if drive.is_network() {
            "Network drive"
        } else {
            "Drive"
        };
        let hint = format!("{kind} {} ({})\nClick to scan", drive.source, drive.kind);
        if response.on_hover_text(hint).clicked() {
            actions.push(Action::ScanFolder(drive.point.clone()));
            ui.close();
        }
    }
}

fn toolbar(state: &State, ui: &mut Ui, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        ui.label("Folder:");
        let mut path = state.path.clone();
        let width = (ui.available_width() - 480.0).max(80.0);
        let field = ui.add(
            TextEdit::singleline(&mut path)
                .id(keys::search_field())
                .desired_width(width),
        );
        if field.changed() {
            actions.push(Action::SetPath(path));
        }
        let enter = field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
        if state.scanning.is_some() {
            if ui.button("Cancel").clicked() {
                actions.push(Action::CancelScan);
            }
        } else {
            if look::main_button(ui, "Scan").clicked() || enter {
                actions.push(Action::StartScan);
            }
            if ui.button("Choose folder …").clicked() {
                actions.push(Action::PickFolder);
            }
            let mut shortcut = |text: &str, path: &str| {
                if ui.button(text).clicked() {
                    actions.push(Action::SetPath(path.into()));
                    actions.push(Action::StartScan);
                }
            };
            if state.home().is_some() {
                shortcut("Home folder", "~");
            }
            ui.menu_button("Drives", |ui| {
                ui.set_min_width(300.0);
                drives(state, ui, actions);
            });
        }
    });
    if let Some(progress) = state.scanning {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(format!(
                "{}, {} folders, {}",
                format::files(progress.files),
                format::count(progress.folders),
                format::bytes(progress.bytes)
            ));
        });
    } else if let Some(view) = &state.view {
        summary(view, ui, actions);
    }
    let moving = |trash: &&Trash| trash.step == TrashStep::Moving;
    if state.trash.as_ref().filter(moving).is_some() {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label("Moving to trash …");
        });
    }
    if let Some(notice) = &state.notice {
        ui.horizontal_wrapped(|ui| {
            ui.label(notice);
            if ui.button("OK").clicked() {
                actions.push(Action::CloseMessage);
            }
        });
    }
    if let Some(message) = &state.message {
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(ui.visuals().error_fg_color, message);
            if ui.button("Close message").clicked() {
                actions.push(Action::CloseMessage);
            }
        });
    }
}

fn summary(view: &View, ui: &mut Ui, actions: &mut Vec<Action>) {
    let progress = view.scan.progress;
    ui.horizontal_wrapped(|ui| {
        ui.weak(format!(
            "{} in {} and {} folders",
            format::bytes(view.scan.tree.size(Tree::ROOT)),
            format::files(progress.files),
            format::count(progress.folders)
        ));
        if progress.unreadable > 0 {
            let count = format::count(progress.unreadable);
            ui.colored_label(WARM, format!("{count} not readable"))
                .on_hover_text("These folders belong to the system or to other users.");
        }
        let hints = &view.scan.hints;
        if !hints.is_empty() {
            ui.menu_button(format!("Large folders ({})", hints.len()), |ui| {
                ui.set_max_width(520.0);
                for hint in hints {
                    self::hint(view, hint, ui, actions);
                }
            });
        }
    });
}

/// One line of the menu with unusually large folders.
fn hint(view: &View, hint: &Hint, ui: &mut Ui, actions: &mut Vec<Action>) {
    let what = match hint.reason {
        Reason::Special(special) => special_name(special),
        Reason::Files => "Large files directly in this folder",
    };
    let path = format::name(view.scan.tree.path(hint.folder).as_os_str());
    let name = format::name(view.scan.tree.name(hint.folder));
    let text = format!("{}   {name}", format::bytes(hint.size));
    let button = egui::Button::new(text).wrap_mode(egui::TextWrapMode::Truncate);
    if ui.add(button).on_hover_text(&path).clicked() {
        // Otherwise the folder could look empty.
        if view.filter.is_some() {
            actions.push(Action::SetFilter(None));
        }
        actions.push(Action::ZoomTo(hint.folder));
        ui.close();
    }
    let below = RichText::new(format!("{what}: {path}")).small().weak();
    ui.add(egui::Label::new(below).truncate());
    ui.add_space(4.0);
}

fn special_name(special: Special) -> &'static str {
    match special {
        Special::Cache => "Cache",
        Special::RustTarget => "Rust build folder (target)",
        Special::NodeModules => "JavaScript packages (node_modules)",
        Special::Trash => "Trash",
    }
}

/// Where the shown folder is, and the way back up.
fn location(view: &View, ui: &mut Ui, actions: &mut Vec<Action>) {
    let tree = &view.scan.tree;
    ui.horizontal(|ui| {
        let up = egui::Button::new("Up");
        let up = ui.add_enabled(tree.parent(view.folder).is_some(), up);
        if up.on_hover_text("Backspace key").clicked() {
            actions.push(Action::ZoomUp);
        }
        ui.strong(format::bytes(view.shown().size(view.folder)));
    });
    let path = format::name(tree.path(view.folder).as_os_str());
    ui.add(egui::Label::new(&path).truncate());
    if tree.unreadable(view.folder) {
        ui.colored_label(WARM, UNREADABLE);
    }
}

impl Rows {
    fn new(view: &View) -> Self {
        Self {
            generation: view.generation,
            folder: view.folder,
            changes: (view.changes, view.open_changes),
            listing: view.listing,
            rows: match view.listing {
                Listing::Folders => Self::folders(view),
                Listing::Largest => Self::largest(view),
                Listing::Duplicates => Self::duplicates(view),
            },
        }
    }

    fn largest(view: &View) -> Vec<Row> {
        let files = view.shown().largest(view.folder, LARGEST).into_iter();
        let kind = RowKind::Anywhere;
        files.map(|node| Row { node, kind }).collect()
    }

    fn duplicates(view: &View) -> Vec<Row> {
        let mut rows = Vec::new();
        let Search::Done(found) = &view.duplicates else {
            return rows;
        };
        for group in &found.groups {
            let Some(first) = group.files.first() else {
                continue;
            };
            let kind = RowKind::Copies {
                count: group.files.len(),
                wasted: group.wasted(&view.scan.tree),
            };
            rows.push(Row {
                node: first.node,
                kind,
            });
            rows.extend(group.files.iter().map(|file| Row {
                node: file.node,
                kind: RowKind::Anywhere,
            }));
        }
        rows
    }

    fn folders(view: &View) -> Vec<Row> {
        let shown = view.shown();
        let mut rows = Vec::new();
        // The next line is always at the end.
        let mut next: Vec<Row> = Vec::new();
        let content = |next: &mut Vec<Row>, folder, depth| {
            let children = shown.children(folder);
            next.extend(children.iter().rev().map(|node| Row {
                node: *node,
                kind: RowKind::Inside(depth),
            }));
        };
        content(&mut next, view.folder, 0);
        while let Some(row) = next.pop() {
            rows.push(row);
            if let RowKind::Inside(depth) = row.kind
                && view.open.contains(&row.node)
            {
                content(&mut next, row.node, depth + 1);
            }
        }
        rows
    }
}

fn list(state: &State, view: &View, cache: &mut Cache, ui: &mut Ui, actions: &mut Vec<Action>) {
    zone!("List of files");
    let shown = view.shown();
    let fits = |old: &Rows| {
        (old.generation, old.folder, old.changes, old.listing)
            == (
                view.generation,
                view.folder,
                (view.changes, view.open_changes),
                view.listing,
            )
    };
    if view.listing == Listing::Duplicates && !duplicates(view, ui, actions) {
        return;
    }
    let rows = match &mut cache.rows {
        Some(old) if fits(old) => &old.rows,
        old => &old.insert(Rows::new(view)).rows,
    };
    if rows.is_empty() {
        ui.weak(match view.listing {
            Listing::Duplicates => "No two files here have the same content.",
            _ if view.filter.is_some() => "Nothing here matches the filter.",
            Listing::Folders => "This folder is empty or cannot be read.",
            Listing::Largest => "There are no files here, or they cannot be read.",
        });
        return;
    }
    let all = match view.listing {
        Listing::Folders => shown.size(view.folder),
        // The first one gets a full bar.
        Listing::Largest | Listing::Duplicates => {
            let sizes = rows.iter().map(|row| shown.tree().size(row.node));
            sizes.max().unwrap_or(0)
        }
    };
    let all = all.max(1) as f32;
    ui.spacing_mut().item_spacing.y = 0.0;
    // A new folder starts at its top.
    let mut area = ScrollArea::vertical()
        .id_salt((view.generation, view.folder, view.listing as u8))
        .auto_shrink(false);
    let wanted = cache.scroll_to.take();
    if let Some(index) = wanted.and_then(|node| {
        rows.iter()
            .position(|row| row.node == node && !matches!(row.kind, RowKind::Copies { .. }))
    }) {
        let middle = (ui.available_height() - ROW) / 2.0;
        area = area.vertical_scroll_offset((index as f32 * ROW - middle).max(0.0));
    }
    area.show_rows(ui, ROW, rows.len(), |ui, range| {
        for line in rows.get(range).unwrap_or_default() {
            match line.kind {
                RowKind::Copies { count, wasted } => copies(count, wasted, ui),
                RowKind::Inside(_) | RowKind::Anywhere => {
                    row(state, view, *line, all, ui, actions);
                }
            }
        }
    });
}

fn row(state: &State, view: &View, row: Row, all: f32, ui: &mut Ui, actions: &mut Vec<Action>) {
    let tree = &view.scan.tree;
    let node = row.node;
    let folder = tree.kind(node) == Kind::Folder;
    let foreign = tree.kind(node) == Kind::Foreign;
    let name = format::name(tree.name(node));
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), ROW));
    let response = ui.interact(rect, ui.scope_id().with(node), Sense::click());
    let label = if folder || foreign {
        format!("{name}/")
    } else {
        name
    };
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
    let size = match view.listing {
        // The filter does not hide any of them.
        Listing::Duplicates => tree.size(node),
        Listing::Folders | Listing::Largest => view.shown().size(node),
    };
    let part = size as f32 / all;
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    if view.selected == Some(node) {
        painter.rect_filled(rect, 0.0, look::SELECTED);
    } else if response.hovered() {
        painter.rect_filled(rect, 0.0, look::HOVERED);
    }
    let bar = Rect::from_min_size(rect.min, vec2(rect.width() * part, ROW)).shrink2(vec2(0.0, 2.0));
    painter.rect_filled(bar, 0.0, ACCENT.gamma_multiply(0.3));
    let font = FontId::proportional(look::BODY);
    let color = ui.visuals().text_color();
    let size = if foreign {
        "other drive".into()
    } else if row.kind == RowKind::Anywhere {
        format::bytes(size)
    } else {
        let note = if tree.unreadable(node) {
            "not readable   "
        } else {
            ""
        };
        format!(
            "{note}{}   {}%",
            format::bytes(size),
            format::decimal(f64::from(part) * 100.0, 1)
        )
    };
    let right = pos2(rect.right() - 12.0, rect.center().y);
    let size = painter.text(right, Align2::RIGHT_CENTER, size, font.clone(), color);
    // Very deep folders keep some room for the name.
    let indent = match row.kind {
        RowKind::Inside(depth) => (depth as f32 * ARROW).min(rect.width() * 0.4),
        // There is no arrow.
        RowKind::Anywhere | RowKind::Copies { .. } => -ARROW,
    };
    let start = rect.left_center() + vec2(indent, 0.0);
    let mark = Rect::from_center_size(start + vec2(ARROW + 8.0, 0.0), vec2(8.0, 8.0));
    painter.rect_filled(mark, 0.0, node_color(tree, node, 0));
    let mut clip = rect.intersect(ui.clip_rect());
    clip.max.x = clip.max.x.min(size.left() - 8.0);
    let color = if folder {
        ui.visuals().strong_text_color()
    } else {
        color
    };
    let left = start + vec2(ARROW + 18.0, 0.0);
    let painter = painter.with_clip_rect(clip);
    let text = painter.text(left, Align2::LEFT_CENTER, &label, font, color);
    if row.kind == RowKind::Anywhere {
        painter.text(
            text.right_center() + vec2(8.0, 0.0),
            Align2::LEFT_CENTER,
            place(tree, node),
            FontId::proportional(look::SMALL),
            ui.visuals().weak_text_color(),
        );
    }
    let hint = if foreign {
        format!("{label}\nNot counted here. Click “Drives” above to scan it.")
    } else if row.kind == RowKind::Anywhere {
        format::name(tree.path(node).as_os_str())
    } else if tree.unreadable(node) {
        format!("{label}\n{UNREADABLE}")
    } else {
        label
    };
    // Comes after the row, so that it gets the clicks on it.
    if view.shown().files(node) > 0 && folder && arrow(view, row, start, ui) {
        actions.push(Action::ToggleFolder(node));
    }
    if response.secondary_clicked() {
        actions.push(Action::Select(node));
    }
    response.context_menu(|ui| menu(state, view, node, ui, actions));
    if response.on_hover_text(hint).clicked() {
        actions.push(if folder {
            Action::ZoomTo(node)
        } else {
            Action::Select(node)
        });
    }
}

/// The folder around a file, seen from the scanned folder.
fn place(tree: &Tree, node: NodeId) -> String {
    let folder = tree.parent(node).unwrap_or(Tree::ROOT);
    let path = tree.path(folder);
    let inside = path.strip_prefix(tree.path(Tree::ROOT));
    match inside {
        Ok(inside) if !inside.as_os_str().is_empty() => format::name(inside.as_os_str()),
        _ => "directly in the scanned folder".into(),
    }
}

/// The line above files with the same content.
fn copies(count: usize, wasted: u64, ui: &mut Ui) {
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), ROW));
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    painter.rect_filled(rect, 0.0, look::RAISED);
    let font = FontId::proportional(look::BODY);
    let color = ui.visuals().strong_text_color();
    let text = format!(
        "{count} times the same, {} could be free",
        format::bytes(wasted)
    );
    let response = ui.interact(rect, ui.next_auto_id(), Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &text));
    let left = rect.left_center() + vec2(8.0, 0.0);
    painter.text(left, Align2::LEFT_CENTER, text, font, color);
}

/// Switches between the lists.
fn listings(view: &View, ui: &mut Ui, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        for (listing, text) in [
            (Listing::Folders, "Folders"),
            (Listing::Largest, "Largest files"),
            (Listing::Duplicates, "Duplicates"),
        ] {
            if ui.selectable_label(view.listing == listing, text).clicked() {
                actions.push(Action::ShowList(listing));
            }
        }
    });
}

/// What stands above the list of duplicates. Returns whether there is a list.
fn duplicates(view: &View, ui: &mut Ui, actions: &mut Vec<Action>) -> bool {
    match &view.duplicates {
        Search::NotStarted => {
            ui.label(format!(
                "Finds files with the same content in the whole scanned folder, from {} on. \
                 SysMon reads the files for this, which can take a while.",
                format::bytes(SMALLEST_DUPLICATE)
            ));
            ui.add_space(6.0);
            if look::main_button(ui, "Look for duplicates").clicked() {
                actions.push(Action::FindDuplicates);
            }
            false
        }
        Search::Running(progress) => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(match progress.total {
                    0 => "Looking at the files …".into(),
                    total => format!(
                        "Compared {} of {}",
                        format::bytes(progress.read),
                        format::bytes(total)
                    ),
                });
            });
            if ui.button("Stop").clicked() {
                actions.push(Action::CancelDuplicates);
            }
            false
        }
        Search::Done(found) => {
            let tree = &view.scan.tree;
            let wasted = found.groups.iter().map(|group| group.wasted(tree)).sum();
            if wasted > 0 {
                ui.label(format!("Up to {} could be free.", format::bytes(wasted)));
                ui.weak(
                    "Right-click a file to move it to the trash. Programs may need their own \
                     copy, so only do this with files that you know.",
                );
            }
            if found.skipped > 0 {
                let files = format::files(found.skipped);
                ui.colored_label(
                    WARM,
                    format!("{files} could not be read or changed meanwhile."),
                );
            }
            ui.add_space(4.0);
            true
        }
    }
}

/// The arrow that opens a folder inside the list. Returns whether it was clicked.
fn arrow(view: &View, row: Row, start: Pos2, ui: &Ui) -> bool {
    let open = view.open.contains(&row.node);
    let rect = Rect::from_center_size(start + vec2(ARROW / 2.0, 0.0), vec2(ARROW, ROW));
    let response = ui.interact(
        rect,
        ui.scope_id().with((row.node, "arrow")),
        Sense::click(),
    );
    response.widget_info(|| {
        let what = if open { "Collapse" } else { "Expand" };
        let name = format::name(view.scan.tree.name(row.node));
        egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{what}: {name}"))
    });
    let color = if response.hovered() {
        Color32::WHITE
    } else {
        ui.visuals().text_color()
    };
    ui.painter().add(triangle(rect.center(), open, color));
    response.clicked()
}

/// What can be done with a file or folder.
fn menu(state: &State, view: &View, node: NodeId, ui: &mut Ui, actions: &mut Vec<Action>) {
    let path = view.scan.tree.path(node);
    let mut item = |text: &str, enabled: bool, why_not: &str, action: Action| {
        let button = ui.add_enabled(enabled, egui::Button::new(text));
        if button.on_disabled_hover_text(why_not).clicked() {
            actions.push(action);
            ui.close();
        }
    };
    item(
        "Show in file manager",
        true,
        "",
        Action::ShowInFileManager(node),
    );
    item(
        "Copy path",
        path.to_str().is_some(),
        "The name contains characters that are not text.",
        Action::CopyPath(node),
    );
    item(
        "Move to trash …",
        state.may_trash(node),
        "Not possible during a scan, with the scanned folder itself or with other drives.",
        Action::AskTrash(node),
    );
}

/// Asks before something is moved to the trash.
fn trash_dialog(state: &State, view: &View, ui: &mut Ui, actions: &mut Vec<Action>) {
    let Some(trash) = &state.trash else {
        return;
    };
    let checked = match &trash.step {
        TrashStep::Checking => None,
        TrashStep::Asking(checked) => Some(checked),
        // The toolbar shows it, so that the window stays usable.
        TrashStep::Moving => return,
    };
    let (tree, node) = (&view.scan.tree, trash.target.node);
    let modal = egui::Modal::new(egui::Id::unique("trash")).show(ui.ctx(), |ui| {
        ui.set_width(480.0);
        ui.heading("Move to trash?");
        ui.add_space(6.0);
        let path = format::name(tree.path(node).as_os_str());
        ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
            let path = RichText::new(path).strong();
            ui.add(egui::Label::new(path).wrap_mode(egui::TextWrapMode::Wrap));
        });
        let size = checked.and_then(Checked::file_size);
        let mut size = format::bytes(size.unwrap_or_else(|| tree.size(node)));
        if tree.kind(node) == Kind::Folder {
            let files = format::files(tree.files(node).into());
            size = format!("Folder with {files}, {size} when scanned");
        }
        ui.label(size);
        ui.add_space(6.0);
        if tree.unreadable_inside(node) > 0 {
            ui.colored_label(
                WARM,
                "Not everything in it could be read. It may be much more than shown here.",
            );
        }
        if tree.kind(node) == Kind::Folder && view.filter.is_some() {
            ui.colored_label(
                WARM,
                "Everything that the filter hides right now goes with it.",
            );
        }
        ui.weak("You can restore it from the trash until you empty it.");
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let cancel = ui.button("Cancel");
            // So that the Enter key never moves anything by accident.
            if ui.memory(|memory| memory.focused().is_none()) {
                cancel.request_focus();
            }
            if cancel.clicked() {
                actions.push(Action::CancelTrash);
            }
            let button = ui.add_enabled_ui(checked.is_some(), |ui| {
                look::danger_button(ui, "Move to trash")
            });
            if button.inner.clicked() {
                actions.push(Action::ConfirmTrash);
            }
            if checked.is_none() {
                ui.spinner();
                ui.label("Checking …");
            }
        });
    });
    if modal.should_close() {
        actions.push(Action::CancelTrash);
    }
}

fn treemap(state: &State, view: &View, cache: &mut Cache, ui: &mut Ui, actions: &mut Vec<Action>) {
    zone!("Treemap");
    let tree = &view.scan.tree;
    let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click());
    let fits = |old: &Treemap| {
        (old.generation, old.folder, old.changes, old.rect)
            == (view.generation, view.folder, view.changes, rect)
    };
    let map = match &mut cache.treemap {
        Some(old) if fits(old) => old,
        old => old.insert(Treemap::new(view, rect)),
    };
    let painter = ui.painter_at(rect);
    painter.add(Shape::mesh(Arc::clone(&map.mesh)));
    for cell in &map.cells {
        cell_label(view.shown(), cell, &painter);
    }
    let selected = map
        .cells
        .iter()
        .find(|cell| Some(cell.node) == view.selected);
    if let Some(cell) = selected {
        let frame = Stroke::new(3.0, Color32::WHITE);
        painter.rect_stroke(to_rect(cell.area), 0.0, frame, StrokeKind::Inside);
    }
    if response.secondary_clicked() {
        let cell = response.interact_pointer_pos().and_then(|pos| map.at(pos));
        cache.menu = cell.map(|cell| (view.generation, cell.node));
        actions.extend(cell.map(|cell| Action::Select(cell.node)));
    }
    if let Some((generation, node)) = cache.menu
        && generation == view.generation
        && !tree.removed(node)
    {
        response.context_menu(|ui| menu(state, view, node, ui, actions));
    }
    let Some(cell) = response.hover_pos().and_then(|pos| map.at(pos)) else {
        return;
    };
    let frame = Stroke::new(2.0, Color32::WHITE);
    painter.rect_stroke(to_rect(cell.area), 0.0, frame, StrokeKind::Inside);
    if response.clicked() {
        // A click on a file opens the folder around it.
        let target = match tree.kind(cell.node) {
            Kind::Folder => Some(cell.node),
            Kind::File | Kind::Other | Kind::Foreign => tree.parent(cell.node),
        };
        actions.extend(target.map(Action::ZoomTo));
        if tree.kind(cell.node) != Kind::Folder {
            actions.push(Action::Select(cell.node));
            cache.scroll_to = Some(cell.node);
        }
    }
    response.on_hover_ui_at_pointer(|ui| {
        ui.label(format::name(tree.path(cell.node).as_os_str()));
        let shown = view.shown();
        let mut text = format::bytes(shown.size(cell.node));
        if tree.kind(cell.node) == Kind::Folder {
            let files = format::files(shown.files(cell.node).into());
            text = format!("{text} in {files}");
        }
        ui.strong(text);
        let share = |of: NodeId| {
            let whole = shown.size(of).max(1) as f64;
            format::optional(Some(shown.size(cell.node) as f64 / whole * 100.0), 1, "%")
        };
        let mut shares = format!("{} of this folder", share(view.folder));
        if view.folder != Tree::ROOT {
            shares = format!("{shares}, {} of everything scanned", share(Tree::ROOT));
        }
        ui.label(shares);
        if tree.unreadable(cell.node) {
            ui.colored_label(WARM, UNREADABLE);
        }
    });
}

impl Treemap {
    fn new(view: &View, rect: Rect) -> Self {
        let tree = &view.scan.tree;
        let area = Area {
            x: rect.left().into(),
            y: rect.top().into(),
            width: rect.width().into(),
            height: rect.height().into(),
        };
        let cells = cells(
            view.shown(),
            view.folder,
            area,
            HEADER.into(),
            BORDER.into(),
        );
        let mut mesh = Mesh::default();
        for cell in &cells {
            add_cell(
                &mut mesh,
                to_rect(cell.area),
                node_color(tree, cell.node, cell.depth),
            );
        }
        Self {
            generation: view.generation,
            folder: view.folder,
            changes: view.changes,
            rect,
            cells,
            mesh: Arc::new(mesh),
        }
    }

    /// The innermost cell at this place.
    fn at(&self, pos: Pos2) -> Option<&Cell> {
        let mut hits = self.cells.iter();
        // Folders come before their content.
        hits.rfind(|cell| to_rect(cell.area).contains(pos))
    }
}

/// A rectangle that gets darker to the lower right, with a dark line to its neighbours and a light
/// edge, so that neighbours of the same colour can be told apart.
fn add_cell(mesh: &mut Mesh, rect: Rect, color: Color32) {
    let size = rect.width().min(rect.height());
    let line = (size / 5.0).min(1.5);
    let dark = |part| color.lerp_to_gamma(Color32::BLACK, part);
    add_rect(mesh, rect, [dark(0.85); 4]);
    let inner = Rect::from_min_max(rect.min, rect.max - vec2(line, line));
    if size > 8.0 {
        add_rect(mesh, inner, [color.lerp_to_gamma(Color32::WHITE, 0.35); 4]);
        let face = Rect::from_min_max(inner.min + vec2(1.0, 1.0), inner.max);
        add_rect(mesh, face, [color, dark(0.2), dark(0.45), dark(0.2)]);
    } else {
        add_rect(mesh, inner, [color, dark(0.2), dark(0.45), dark(0.2)]);
    }
}

/// The colours belong to the corners, clockwise from the upper left.
fn add_rect(mesh: &mut Mesh, rect: Rect, colors: [Color32; 4]) {
    let Ok(first) = u32::try_from(mesh.vertices.len()) else {
        return;
    };
    let corners = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
    ];
    for (corner, color) in corners.into_iter().zip(colors) {
        mesh.colored_vertex(corner, color);
    }
    mesh.add_triangle(first, first + 1, first + 2);
    mesh.add_triangle(first, first + 2, first + 3);
}

fn cell_label(shown: Shown, cell: &Cell, painter: &egui::Painter) {
    let tree = shown.tree();
    let rect = to_rect(cell.area);
    if rect.width() < 40.0 || rect.height() < HEADER {
        return;
    }
    let mut text = format::name(tree.name(cell.node));
    let folder = tree.kind(cell.node) == Kind::Folder;
    if folder {
        text = format!("{text}  {}", format::bytes(shown.size(cell.node)));
    }
    let color = if folder {
        Color32::from_gray(240)
    } else {
        Color32::from_black_alpha(220)
    };
    let painter = painter.with_clip_rect(rect.shrink(2.0).intersect(painter.clip_rect()));
    let place = rect.min + vec2(4.0, 1.5);
    painter.text(
        place,
        Align2::LEFT_TOP,
        text,
        FontId::proportional(look::SMALL),
        color,
    );
}

fn to_rect(area: Area) -> Rect {
    let min = pos2(area.x as f32, area.y as f32);
    let max = pos2((area.x + area.width) as f32, (area.y + area.height) as f32);
    Rect::from_min_max(min, max)
}

fn node_color(tree: &Tree, node: NodeId, depth: u32) -> Color32 {
    match tree.kind(node) {
        // Every second level is a little lighter.
        Kind::Folder | Kind::Foreign => {
            Color32::from_gray(if depth.is_multiple_of(2) { 44 } else { 64 })
        }
        Kind::File | Kind::Other => category_color(tree.category(node)),
    }
}

fn category_color(category: Category) -> Color32 {
    let (r, g, b) = match category {
        Category::Video => (239, 108, 98),
        Category::Image => (246, 190, 79),
        Category::Audio => (190, 130, 240),
        Category::Archive => (222, 146, 84),
        Category::DiskImage => (240, 120, 180),
        Category::Document => (102, 178, 255),
        Category::Code => (96, 205, 140),
        Category::Program => (72, 196, 200),
        Category::Other => (160, 168, 180),
    };
    Color32::from_rgb(r, g, b)
}

/// The meaning of the colours. A click shows only this type.
fn legend(view: &View, ui: &mut Ui, actions: &mut Vec<Action>) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().button_padding = vec2(5.0, 2.0);
        ui.spacing_mut().item_spacing = vec2(3.0, 2.0);
        if ui
            .selectable_label(view.filter.is_none(), RichText::new("All").small())
            .clicked()
        {
            actions.push(Action::SetFilter(None));
        }
        let mut chip = |ui: &mut Ui, filter: Filter, text: &str| {
            let active = view.filter == Some(filter);
            let text = RichText::new(text).small();
            if ui.selectable_label(active, text).clicked() {
                // A second click shows everything again.
                actions.push(Action::SetFilter((!active).then_some(filter)));
            }
        };
        for category in Category::ALL {
            let text = match category {
                Category::Video => "Videos",
                Category::Image => "Images",
                Category::Audio => "Music",
                Category::Archive => "Archives",
                Category::DiskImage => "Disk images",
                Category::Document => "Documents",
                Category::Code => "Code",
                Category::Program => "Programs",
                Category::Other => "Other",
            };
            let (rect, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
            ui.painter()
                .rect_filled(rect, 0.0, category_color(category));
            chip(ui, Filter::Category(category), text);
        }
        ui.separator();
        for special in Special::ALL {
            let text = match special {
                Special::Cache => "Caches",
                Special::RustTarget => "Rust target",
                Special::NodeModules => "node_modules",
                Special::Trash => "Trash",
            };
            chip(ui, Filter::Special(special), text);
        }
    });
}
