//! The tab for disk space: path field, list and treemap.

use std::sync::Arc;

use egui::epaint::Mesh;
use egui::{
    Align2, CentralPanel, Color32, FontId, Key, Panel, Pos2, Rect, RichText, ScrollArea, Sense,
    Shape, Stroke, StrokeKind, TextEdit, Ui, pos2, vec2,
};
use sysmon_scan::{Area, Category, Cell, Kind, NodeId, Tree, cells};

use super::{ACCENT, WARM};
use crate::format;
use crate::state::{Action, Generation, State, View};

/// Height of the line with the name of a folder in the treemap.
const HEADER: f32 = 16.0;
const BORDER: f32 = 2.0;
const ROW: f32 = 24.0;
const UNREADABLE: &str =
    "Hier war nicht alles lesbar. In Wirklichkeit ist dieser Ordner vielleicht größer.";

/// Pictures that are slow to make. They stay until something else is shown.
#[derive(Default)]
pub(crate) struct Cache {
    treemap: Option<Treemap>,
}

struct Treemap {
    generation: Generation,
    folder: NodeId,
    rect: Rect,
    cells: Vec<Cell>,
    mesh: Arc<Mesh>,
}

pub(super) fn show(state: &State, cache: &mut Cache, ui: &mut Ui, actions: &mut Vec<Action>) {
    Panel::top("scan").show(ui, |ui| {
        ui.add_space(4.0);
        toolbar(state, ui, actions);
        ui.add_space(4.0);
    });
    let Some(view) = &state.view else {
        CentralPanel::default().show(ui, |ui| {
            let text = if state.scanning.is_some() {
                "Der Ordner wird gescannt …"
            } else {
                "Klicke auf „Scannen“, dann siehst du,\nwas den Speicherplatz belegt."
            };
            ui.centered_and_justified(|ui| ui.label(RichText::new(text).size(18.0)));
        });
        return;
    };
    Panel::bottom("legend").show(ui, |ui| {
        ui.add_space(2.0);
        legend(ui);
        ui.add_space(2.0);
    });
    Panel::left("list")
        .default_size(400.0)
        .size_range(240.0..=700.0)
        .show(ui, |ui| {
            ui.add_space(4.0);
            location(view, ui, actions);
            ui.separator();
            list(view, ui, actions);
        });
    CentralPanel::no_frame().show(ui, |ui| treemap(view, cache, ui, actions));
    let back = ui.input(|input| input.key_pressed(Key::Backspace));
    if back && !ui.ctx().egui_wants_keyboard_input() {
        actions.push(Action::ZoomUp);
    }
}

fn toolbar(state: &State, ui: &mut Ui, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        ui.label("Ordner:");
        let mut path = state.path.clone();
        let width = (ui.available_width() - 420.0).max(120.0);
        let field = ui.add(TextEdit::singleline(&mut path).desired_width(width));
        if field.changed() {
            actions.push(Action::SetPath(path));
        }
        let enter = field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
        if state.scanning.is_some() {
            if ui.button("Abbrechen").clicked() {
                actions.push(Action::CancelScan);
            }
        } else {
            let scan = egui::Button::new(RichText::new("Scannen").color(Color32::WHITE));
            if ui.add(scan.fill(ACCENT.gamma_multiply(0.7))).clicked() || enter {
                actions.push(Action::StartScan);
            }
            let mut shortcut = |text: &str, path: &str| {
                if ui.button(text).clicked() {
                    actions.push(Action::SetPath(path.into()));
                    actions.push(Action::StartScan);
                }
            };
            if state.home().is_some() {
                shortcut("Persönlicher Ordner", "~");
            }
            shortcut("Ganzes System", "/");
        }
    });
    if let Some(progress) = state.scanning {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(format!(
                "{} Dateien, {} Ordner, {}",
                format::count(progress.files),
                format::count(progress.folders),
                format::bytes(progress.bytes)
            ));
        });
    } else if let Some(view) = &state.view {
        summary(view, ui);
    }
    if let Some(message) = &state.message {
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(ui.visuals().error_fg_color, message);
            if ui.button("Meldung schließen").clicked() {
                actions.push(Action::CloseMessage);
            }
        });
    }
}

fn summary(view: &View, ui: &mut Ui) {
    let progress = view.scan.progress;
    ui.horizontal_wrapped(|ui| {
        ui.weak(format!(
            "{} in {} Dateien und {} Ordnern",
            format::bytes(view.scan.tree.size(Tree::ROOT)),
            format::count(progress.files),
            format::count(progress.folders)
        ));
        if progress.unreadable > 0 {
            let count = format::count(progress.unreadable);
            ui.colored_label(WARM, format!("{count} nicht lesbar"))
                .on_hover_text("Diese Ordner gehören dem System oder anderen Benutzern.");
        }
    });
}

/// Where the shown folder is, and the way back up.
fn location(view: &View, ui: &mut Ui, actions: &mut Vec<Action>) {
    let tree = &view.scan.tree;
    ui.horizontal(|ui| {
        let up = egui::Button::new("Nach oben");
        let up = ui.add_enabled(tree.parent(view.folder).is_some(), up);
        if up.on_hover_text("Rücktaste").clicked() {
            actions.push(Action::ZoomUp);
        }
        ui.strong(format::bytes(tree.size(view.folder)));
    });
    let path = format::name(tree.path(view.folder).as_os_str());
    ui.add(egui::Label::new(&path).truncate());
    if tree.unreadable(view.folder) {
        ui.colored_label(WARM, UNREADABLE);
    }
}

fn list(view: &View, ui: &mut Ui, actions: &mut Vec<Action>) {
    let tree = &view.scan.tree;
    let rows = tree.children(view.folder);
    if rows.is_empty() {
        ui.weak("Dieser Ordner ist leer oder nicht lesbar.");
        return;
    }
    let all = tree.size(view.folder).max(1) as f32;
    ui.spacing_mut().item_spacing.y = 0.0;
    // A new folder starts at its top.
    let area = ScrollArea::vertical()
        .id_salt(view.folder)
        .auto_shrink(false);
    area.show_rows(ui, ROW, rows.len(), |ui, range| {
        for node in rows.get(range).unwrap_or_default() {
            row(tree, *node, all, ui, actions);
        }
    });
}

fn row(tree: &Tree, node: NodeId, all: f32, ui: &mut Ui, actions: &mut Vec<Action>) {
    let folder = tree.kind(node) == Kind::Folder;
    let foreign = tree.kind(node) == Kind::Foreign;
    let name = format::name(tree.name(node));
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), ROW));
    let sense = if folder {
        Sense::click()
    } else {
        Sense::hover()
    };
    let response = ui.interact(rect, ui.scope_id().with(node), sense);
    let label = if folder || foreign {
        format!("{name}/")
    } else {
        name
    };
    response.widget_info(|| {
        let kind = if folder {
            egui::Role::Button
        } else {
            egui::Role::Label
        };
        egui::WidgetInfo::labeled(kind, true, &label)
    });
    let part = tree.size(node) as f32 / all;
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    if response.hovered() {
        painter.rect_filled(rect, 3.0, Color32::from_white_alpha(12));
    }
    let bar = Rect::from_min_size(rect.min, vec2(rect.width() * part, ROW)).shrink2(vec2(0.0, 2.0));
    painter.rect_filled(bar, 3.0, ACCENT.gamma_multiply(0.3));
    let font = FontId::proportional(13.0);
    let color = ui.visuals().text_color();
    let size = if foreign {
        "anderes Laufwerk".into()
    } else {
        let note = if tree.unreadable(node) {
            "nicht lesbar   "
        } else {
            ""
        };
        format!(
            "{note}{}   {} %",
            format::bytes(tree.size(node)),
            format::decimal(f64::from(part) * 100.0, 1)
        )
    };
    let right = pos2(rect.right() - 12.0, rect.center().y);
    let size = painter.text(right, Align2::RIGHT_CENTER, size, font.clone(), color);
    let mark = Rect::from_center_size(rect.left_center() + vec2(10.0, 0.0), vec2(8.0, 8.0));
    painter.rect_filled(mark, 2.0, node_color(tree, node, 0));
    let mut clip = rect.intersect(ui.clip_rect());
    clip.max.x = clip.max.x.min(size.left() - 8.0);
    let color = if folder {
        ui.visuals().strong_text_color()
    } else {
        color
    };
    let left = pos2(rect.left() + 22.0, rect.center().y);
    let painter = painter.with_clip_rect(clip);
    painter.text(left, Align2::LEFT_CENTER, &label, font, color);
    let hint = if foreign {
        format!("{label}\nIst nicht mitgezählt. Gib diesen Ordner oben ein, um ihn zu scannen.")
    } else if tree.unreadable(node) {
        format!("{label}\n{UNREADABLE}")
    } else {
        label
    };
    if response.on_hover_text(hint).clicked() {
        actions.push(Action::ZoomTo(node));
    }
}

fn treemap(view: &View, cache: &mut Cache, ui: &mut Ui, actions: &mut Vec<Action>) {
    let tree = &view.scan.tree;
    let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click());
    let fits = |old: &Treemap| {
        (old.generation, old.folder, old.rect) == (view.generation, view.folder, rect)
    };
    let map = match &mut cache.treemap {
        Some(old) if fits(old) => old,
        old => old.insert(Treemap::new(view, rect)),
    };
    let painter = ui.painter_at(rect);
    painter.add(Shape::mesh(Arc::clone(&map.mesh)));
    for cell in &map.cells {
        cell_label(tree, cell, &painter);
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
    }
    response.on_hover_ui_at_pointer(|ui| {
        ui.label(format::name(tree.path(cell.node).as_os_str()));
        let mut text = format::bytes(tree.size(cell.node));
        if tree.kind(cell.node) == Kind::Folder {
            let files = format::count(tree.files(cell.node).into());
            text = format!("{text} in {files} Dateien");
        }
        ui.strong(text);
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
        let cells = cells(tree, view.folder, area, HEADER.into(), BORDER.into());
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

/// A rectangle that gets darker to the lower right, with a thin gap to its neighbours.
fn add_cell(mesh: &mut Mesh, rect: Rect, color: Color32) {
    let Ok(first) = u32::try_from(mesh.vertices.len()) else {
        return;
    };
    let gap = (rect.width().min(rect.height()) / 8.0).min(0.5);
    let rect = rect.shrink(gap);
    let dark = color.lerp_to_gamma(Color32::BLACK, 0.35);
    let middle = color.lerp_to_gamma(Color32::BLACK, 0.15);
    mesh.colored_vertex(rect.left_top(), color);
    mesh.colored_vertex(rect.right_top(), middle);
    mesh.colored_vertex(rect.right_bottom(), dark);
    mesh.colored_vertex(rect.left_bottom(), middle);
    mesh.add_triangle(first, first + 1, first + 2);
    mesh.add_triangle(first, first + 2, first + 3);
}

fn cell_label(tree: &Tree, cell: &Cell, painter: &egui::Painter) {
    let rect = to_rect(cell.area);
    if rect.width() < 40.0 || rect.height() < HEADER {
        return;
    }
    let mut text = format::name(tree.name(cell.node));
    let folder = tree.kind(cell.node) == Kind::Folder;
    if folder {
        text = format!("{text}  {}", format::bytes(tree.size(cell.node)));
    }
    let color = if folder {
        Color32::from_gray(225)
    } else {
        Color32::from_black_alpha(220)
    };
    let painter = painter.with_clip_rect(rect.shrink(2.0).intersect(painter.clip_rect()));
    let place = rect.min + vec2(4.0, 1.5);
    painter.text(
        place,
        Align2::LEFT_TOP,
        text,
        FontId::proportional(11.0),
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
            Color32::from_gray(if depth.is_multiple_of(2) { 66 } else { 84 })
        }
        Kind::File | Kind::Other => category_color(Category::of(tree.name(node))),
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

fn legend(ui: &mut Ui) {
    ui.horizontal_wrapped(|ui| {
        for category in Category::ALL {
            let text = match category {
                Category::Video => "Videos",
                Category::Image => "Bilder",
                Category::Audio => "Musik",
                Category::Archive => "Archive",
                Category::DiskImage => "ISOs und Abbilder",
                Category::Document => "Dokumente",
                Category::Code => "Code",
                Category::Program => "Programme",
                Category::Other => "Sonstiges",
            };
            let (rect, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
            ui.painter()
                .rect_filled(rect, 2.0, category_color(category));
            ui.small(text);
        }
    });
}
