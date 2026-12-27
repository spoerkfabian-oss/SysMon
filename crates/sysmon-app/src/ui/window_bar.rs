//! The window's own frame: minimize, full size and close buttons, moving the window at its
//! top row and changing its size at its edges. The system draws none of this for a window
//! without decorations.
//!
//! The buttons are three plain shapes (a bar, a frame, a square), each with a gradient from the
//! upper left to the lower right: soft at rest, full under the mouse. All apps of the owner have
//! the same ones; this file comes from Musiton (`musiton-ui/src/window_bar.rs`).

use egui::{
    Color32, CursorIcon, FontId, Id, LayerId, Mesh, Order, Painter, PointerButton, Pos2, Rect,
    ResizeDirection, Response, Sense, Ui, UiBuilder, ViewportCommand, pos2, vec2,
};

use super::look;

/// Width of a button.
const BUTTON: f32 = 42.0;
/// Height of the row with the buttons.
pub(super) const HEIGHT: f32 = 31.0;
/// Size of its picture (a multiple of 4, so that its parts lie on whole points).
const ICON: f32 = 16.0;
/// How close to the window's edge the mouse changes its size.
const EDGE: f32 = 5.0;
/// The same along an edge from a corner.
const CORNER: f32 = 14.0;

/// What a button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Button {
    Minimize,
    /// Full size, or back.
    Maximize,
    Close,
}

impl Button {
    /// The gradient's two colours, upper left and lower right.
    fn colors(self, hovered: bool) -> (Color32, Color32) {
        let rgb = Color32::from_rgb;
        match (self, hovered) {
            (Self::Minimize, true) => (rgb(255, 228, 92), rgb(255, 61, 139)),
            (Self::Minimize, false) => (rgb(255, 243, 168), rgb(255, 122, 176)),
            (Self::Maximize, true) => (rgb(47, 243, 224), rgb(122, 44, 255)),
            (Self::Maximize, false) => (rgb(157, 255, 245), rgb(168, 120, 255)),
            (Self::Close, true) => (rgb(255, 176, 46), rgb(224, 0, 45)),
            (Self::Close, false) => (rgb(255, 212, 138), rgb(255, 74, 102)),
        }
    }

    /// Its picture inside `r`: rectangles without overlaps.
    fn shape(self, r: Rect) -> Vec<Rect> {
        let q = r.width() / 4.0;
        let part = |x0: f32, y0: f32, x1: f32, y1: f32| {
            Rect::from_min_max(r.min + vec2(x0, y0) * q, r.min + vec2(x1, y1) * q)
        };
        match self {
            Self::Minimize => vec![part(0.0, 3.0, 4.0, 4.0)],
            Self::Maximize => vec![
                part(0.0, 0.0, 4.0, 1.0),
                part(0.0, 1.0, 1.0, 3.0),
                part(3.0, 1.0, 4.0, 3.0),
                part(0.0, 3.0, 4.0, 4.0),
            ],
            Self::Close => vec![r],
        }
    }
}

/// Fills `parts` of `whole` with one gradient that runs over all of `whole`.
fn gradient(painter: &Painter, whole: Rect, parts: &[Rect], (from, to): (Color32, Color32)) {
    let color = |p: Pos2| {
        let along = (p - whole.min) / whole.size();
        from.lerp_to_gamma(to, ((along.x + along.y) / 2.0).clamp(0.0, 1.0))
    };
    let mut mesh = Mesh::default();
    for r in parts {
        let first = mesh.vertices.len() as u32;
        for p in [
            r.left_top(),
            r.right_top(),
            r.right_bottom(),
            r.left_bottom(),
        ] {
            mesh.colored_vertex(p, color(p));
        }
        mesh.add_triangle(first, first + 1, first + 2);
        mesh.add_triangle(first, first + 2, first + 3);
    }
    painter.add(mesh);
}

fn button(ui: &mut Ui, rect: Rect, kind: Button, name: &str) -> Response {
    // Not for the keyboard, so that the Enter key never closes the window by accident.
    let resp = ui.interact(rect, ui.scope_id().with(("window", name)), Sense::CLICK);
    let label = format!("{name} the window");
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &label));
    if resp.hovered() {
        let shade = Color32::from_white_alpha(18);
        ui.painter().rect_filled(rect, 0.0, shade);
    }
    let corner = (rect.center() - vec2(ICON, ICON) / 2.0).round();
    let place = Rect::from_min_size(corner, vec2(ICON, ICON));
    icon(ui.painter(), place, kind, resp.hovered());
    resp.on_hover_text(name)
}

fn is_maximized(ui: &Ui) -> bool {
    ui.input(|i| i.viewport().maximized.unwrap_or(false))
}

/// Lets the system move or resize the window with the pressed mouse. It keeps the release of
/// the button for itself, so egui would think it still down and ignore the next press.
fn hand_over(ctx: &egui::Context, command: ViewportCommand) {
    ctx.send_viewport_cmd(command);
    ctx.stop_dragging();
    ctx.input_mut(|i| i.pointer = egui::PointerState::default());
}

/// Runs `add` on top of everything, so that the window can also be moved and closed while a question
/// is open. The system's own title bar always works, too.
fn on_top(ui: &mut Ui, rect: Rect, add: impl FnOnce(&mut Ui)) {
    let layer = LayerId::new(Order::Tooltip, Id::unique("window bar"));
    // Not a scope, because that would change where the row goes on.
    add(&mut ui.new_child(UiBuilder::new().layer_id(layer).max_rect(rect)));
}

/// The three buttons at the right end of `row`, only to look at.
pub(super) fn picture(painter: &Painter, row: Rect) {
    let kinds = [Button::Close, Button::Maximize, Button::Minimize];
    for (kind, place) in kinds.into_iter().zip(0u8..) {
        let x = row.right() - BUTTON * (f32::from(place) + 0.5);
        let corner = (pos2(x, row.center().y) - vec2(ICON, ICON) / 2.0).round();
        icon(
            painter,
            Rect::from_min_size(corner, vec2(ICON, ICON)),
            kind,
            true,
        );
    }
}

fn icon(painter: &Painter, icon: Rect, kind: Button, hovered: bool) {
    let parts = kind.shape(icon);
    let whole = parts.iter().copied().reduce(|a, b| a.union(b));
    let whole = whole.unwrap_or(icon);
    gradient(painter, whole, &parts, kind.colors(hovered));
}

/// The buttons at the right end of the row. The layout must go from right to left.
pub(super) fn buttons(ui: &mut Ui) {
    let maximized = is_maximized(ui);
    let full = if maximized { "Restore" } else { "Maximize" };
    let command = ViewportCommand::Maximized(!maximized);
    row(ui, &[MINIMIZE, (Button::Maximize, full, command), CLOSE]);
}

/// The same for a window that is never as big as the screen.
pub(super) fn small_buttons(ui: &mut Ui) {
    row(ui, &[MINIMIZE, CLOSE]);
}

type Row = (Button, &'static str, ViewportCommand);
const MINIMIZE: Row = (
    Button::Minimize,
    "Minimize",
    ViewportCommand::Minimized(true),
);
/// The same as the close button of the system, so a recording is not lost.
const CLOSE: Row = (Button::Close, "Close", ViewportCommand::Close);

fn row(ui: &mut Ui, buttons: &[Row]) {
    let size = vec2(buttons.len() as f32 * BUTTON, HEIGHT);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    on_top(ui, rect, |ui| {
        for ((kind, name, command), place) in buttons.iter().zip(0u8..) {
            let start = rect.min + vec2(BUTTON * f32::from(place), 0.0);
            let rect = Rect::from_min_size(start, vec2(BUTTON, HEIGHT));
            if button(ui, rect, *kind, name).clicked() {
                ui.ctx().send_viewport_cmd(command.clone());
            }
        }
    });
}

/// What is left of the row, with the name of the program. Dragging it moves the window, a
/// double-click makes it full size and back.
pub(super) fn handle(ui: &mut Ui) {
    let size = vec2(ui.available_width(), HEIGHT);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    on_top(ui, rect, |ui| {
        let id = ui.scope_id().with("handle");
        let drag = ui.interact(rect, id, Sense::CLICK | Sense::DRAG);
        if drag.double_clicked_by(PointerButton::Primary) {
            let maximized = is_maximized(ui);
            ui.ctx()
                .send_viewport_cmd(ViewportCommand::Maximized(!maximized));
        } else if drag.drag_started_by(PointerButton::Primary) {
            hand_over(ui.ctx(), ViewportCommand::StartDrag);
        }
    });
    let color = ui.visuals().weak_text_color();
    let font = FontId::proportional(look::BODY);
    let text = ui
        .painter()
        .layout_no_wrap("SysMon".to_owned(), font, color);
    // In the middle of the window if there is room, else nowhere: the tabs say enough.
    let middle = pos2(ui.ctx().content_rect().center().x, rect.center().y);
    let place = Rect::from_center_size(middle, text.size());
    if rect.shrink2(vec2(8.0, 0.0)).contains_rect(place) {
        ui.painter().galley(place.min, text, color);
    }
}

/// The parts of a window `r` where its size can be changed. Corners come last: they lie on
/// top of the edges.
fn edges(r: Rect) -> [(ResizeDirection, CursorIcon, Rect); 8] {
    use ResizeDirection as D;
    let (min, max) = (r.min, r.max);
    let zone = |x0, y0, x1, y1| Rect::from_min_max(pos2(x0, y0), pos2(x1, y1));
    let corner = |x: f32, y: f32| {
        Rect::from_center_size(pos2(x, y), vec2(CORNER, CORNER) * 2.0).intersect(r)
    };
    [
        (
            D::North,
            CursorIcon::ResizeNorth,
            zone(min.x, min.y, max.x, min.y + EDGE / 2.0),
        ),
        (
            D::South,
            CursorIcon::ResizeSouth,
            zone(min.x, max.y - EDGE, max.x, max.y),
        ),
        (
            D::West,
            CursorIcon::ResizeWest,
            zone(min.x, min.y, min.x + EDGE, max.y),
        ),
        (
            D::East,
            CursorIcon::ResizeEast,
            zone(max.x - EDGE, min.y, max.x, max.y),
        ),
        (
            D::NorthWest,
            CursorIcon::ResizeNorthWest,
            corner(min.x, min.y),
        ),
        (
            D::NorthEast,
            CursorIcon::ResizeNorthEast,
            corner(max.x, min.y),
        ),
        (
            D::SouthWest,
            CursorIcon::ResizeSouthWest,
            corner(min.x, max.y),
        ),
        (
            D::SouthEast,
            CursorIcon::ResizeSouthEast,
            corner(max.x, max.y),
        ),
    ]
}

/// Lets the mouse change the window's size at its edges and draws a thin line around it.
/// Call it after everything else: the edges lie on top.
pub(super) fn frame(ui: &mut Ui) {
    if is_maximized(ui) || ui.input(|i| i.viewport().fullscreen.unwrap_or(false)) {
        return;
    }
    let window = ui.ctx().content_rect();
    let near = |p: Pos2| !window.shrink(EDGE).contains(p);
    // Corners only reach as far inwards as the edges do: the rest belongs to the content.
    if ui.input(|i| i.pointer.latest_pos().is_some_and(near)) {
        on_top(ui, window, |ui| {
            for (i, (direction, cursor, zone)) in edges(window).into_iter().enumerate() {
                let id = ui.scope_id().with(("window edge", i));
                let resp = ui.interact(zone, id, Sense::drag()).on_hover_cursor(cursor);
                if resp.drag_started_by(PointerButton::Primary) {
                    hand_over(ui.ctx(), ViewportCommand::BeginResize(direction));
                }
            }
        });
    }
    let line = ui.visuals().window_stroke;
    ui.painter()
        .rect_stroke(window, 0.0, line, egui::StrokeKind::Inside);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_stay_inside_and_do_not_overlap() {
        let r = Rect::from_min_size(pos2(10.0, 20.0), vec2(ICON, ICON));
        for (kind, share) in [
            (Button::Minimize, 0.25),
            (Button::Maximize, 0.75),
            (Button::Close, 1.0),
        ] {
            let parts = kind.shape(r);
            assert!(parts.iter().all(|p| r.contains_rect(*p)));
            let area: f32 = parts.iter().map(|p| p.area()).sum();
            assert_eq!(area, share * r.area(), "{kind:?}");
        }
    }
}
