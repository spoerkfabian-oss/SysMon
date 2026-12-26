//! Graphs of the last minute.

use std::time::Duration;

use egui::epaint::Mesh;
use egui::{
    Color32, Painter, Pos2, Rect, Response, RichText, Shape, Stroke, StrokeKind, Tooltip, Ui, pos2,
    vec2,
};

use super::look;
use crate::history::{GAP, History, LENGTH, Series};

/// One line of a graph.
pub(super) struct Line {
    pub(super) series: Series,
    pub(super) color: Color32,
    pub(super) name: String,
}

/// How high the graph goes.
pub(super) enum Scale {
    /// Always from 0 to this value.
    Fixed(f64),
    /// From 0 to the highest value, but at least to this one.
    Highest(f64),
}

/// The unbroken pieces of one line.
type Pieces = Vec<Vec<(Duration, f64)>>;

/// A value with the colour and name of its line.
type Named<'a> = (f64, Color32, &'a str);

/// Lines that are ready to be drawn.
pub(super) struct Graph {
    lines: Vec<(Pieces, Color32, String)>,
    now: Duration,
    /// The value of the upper edge.
    pub(super) top: f64,
    /// Of the frame, like the first line.
    color: Color32,
}

impl Graph {
    /// `now` is the right edge.
    pub(super) fn new(history: &History, now: Duration, lines: &[Line], scale: &Scale) -> Self {
        let color = lines.first().map_or(Color32::GRAY, |line| line.color);
        let lines: Vec<_> = lines
            .iter()
            .map(|line| {
                let mut pieces = history.pieces(&line.series);
                for piece in &mut pieces {
                    // Each value was measured since the one before. When the first one began is not
                    // known, so a line starts with the second.
                    if let [(_, first), (_, second), ..] = piece.as_mut_slice() {
                        *first = *second;
                    }
                }
                (pieces, line.color, line.name.clone())
            })
            .collect();
        let top = match scale {
            Scale::Fixed(top) => *top,
            Scale::Highest(least) => {
                let points = lines
                    .iter()
                    .flat_map(|(pieces, ..)| pieces.iter().flatten());
                points.map(|(_, value)| *value).fold(*least, f64::max)
            }
        };
        Self {
            lines,
            now,
            top,
            color,
        }
    }

    /// `grid` gives the number of columns and rows.
    pub(super) fn paint(&self, painter: &Painter, rect: Rect, grid: (u32, u32)) {
        let painter = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
        painter.rect_filled(rect, 0.0, look::SUNKEN);
        let thin = Stroke::new(1.0, self.color.gamma_multiply(0.13));
        for column in 1..grid.0 {
            let x = rect.left() + rect.width() * column as f32 / grid.0 as f32;
            painter.vline(x, rect.y_range(), thin);
        }
        for row in 1..grid.1 {
            let y = rect.top() + rect.height() * row as f32 / grid.1 as f32;
            painter.hline(rect.x_range(), y, thin);
        }
        // Many areas over each other would only be mud.
        let filled = self.lines.len() <= 2;
        for (pieces, color, _) in &self.lines {
            for piece in pieces {
                let points: Vec<_> = piece
                    .iter()
                    .map(|(time, value)| {
                        place(rect, self.now.saturating_sub(*time), *value / self.top)
                    })
                    .collect();
                if let [point] = points[..] {
                    painter.rect_filled(square(point, 3.0), 0.0, *color);
                } else {
                    let points = steps(&points);
                    if filled {
                        painter.add(Shape::mesh(below(&points, rect, *color)));
                    }
                    painter.add(Shape::line(points, Stroke::new(1.5, *color)));
                }
            }
        }
        let frame = Stroke::new(1.0, self.color.gamma_multiply(0.55));
        painter.rect_stroke(rect, 0.0, frame, StrokeKind::Inside);
    }

    /// Shows the values under the mouse.
    pub(super) fn explain(&self, ui: &Ui, response: &Response, label: impl Fn(f64) -> String) {
        /// More lines would not fit on small screens.
        const MOST: usize = 16;
        let Some(mouse) = response.hover_pos() else {
            return;
        };
        let rect = response.rect;
        let part = (rect.right() - mouse.x) / rect.width().max(1.0);
        let time = LENGTH.mul_f32(part.clamp(0.0, 1.0));
        let Some((age, mut values)) = self.values(self.now.saturating_sub(time)) else {
            return;
        };
        let painter = ui.painter().with_clip_rect(rect);
        let x = place(rect, age, 0.0).x;
        painter.vline(x, rect.y_range(), Stroke::new(1.0, Color32::from_gray(150)));
        for (value, color, _) in &values {
            let point = place(rect, age, value / self.top);
            painter.rect_filled(square(point, 6.0), 0.0, *color);
        }
        if values.len() > MOST {
            values.sort_by(|a, b| b.0.total_cmp(&a.0));
            values.truncate(MOST);
        }
        let mut tooltip = Tooltip::for_enabled(response);
        // At once, because the mouse moves along the line.
        tooltip.popup = tooltip.popup.open(true).at_pointer();
        tooltip.show(|ui| {
            ui.weak(match age.as_secs_f32().round() as u32 {
                0 => "now".to_owned(),
                1 => "1 second ago".to_owned(),
                seconds => format!("{seconds} seconds ago"),
            });
            for (value, color, name) in values {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(label(value)).color(color).strong());
                    ui.label(name);
                });
            }
        });
    }

    /// How long ago the measurement next to this time was, and the values of all lines then.
    fn values(&self, time: Duration) -> Option<(Duration, Vec<Named<'_>>)> {
        let points = |pieces: &Pieces| -> Vec<_> { pieces.iter().flatten().copied().collect() };
        let all = self.lines.iter().flat_map(|(pieces, ..)| points(pieces));
        let (nearest, _) = all.min_by_key(|(at, _)| at.abs_diff(time))?;
        // Where nothing was measured, there is nothing to tell.
        if nearest.abs_diff(time) > GAP {
            return None;
        }
        let mut values = Vec::new();
        for (pieces, color, name) in &self.lines {
            let mut points = points(pieces).into_iter();
            if let Some((_, value)) = points.find(|(at, _)| *at == nearest) {
                values.push((value, *color, name.as_str()));
            }
        }
        Some((self.now.saturating_sub(nearest), values))
    }
}

fn square(middle: Pos2, size: f32) -> Rect {
    Rect::from_center_size(middle, egui::Vec2::splat(size))
}

/// Turns a line into stairs. Each value was measured since the one before, so it counts for all of
/// that time.
fn steps(points: &[Pos2]) -> Vec<Pos2> {
    let mut stairs: Vec<_> = points.first().copied().into_iter().collect();
    for (before, point) in points.iter().zip(points.iter().skip(1)) {
        stairs.extend([pos2(before.x, point.y), *point]);
    }
    stairs
}

/// The area under a line. It fades towards the bottom of the graph.
fn below(points: &[Pos2], rect: Rect, color: Color32) -> Mesh {
    let mut mesh = Mesh::default();
    let bottom = rect.bottom();
    let light = |y: f32| {
        let part = (bottom - y) / rect.height().max(1.0);
        color.gamma_multiply(0.10 + 0.32 * part.clamp(0.0, 1.0))
    };
    for (point, first) in points.iter().zip((0u32..).step_by(2)) {
        mesh.colored_vertex(*point, light(point.y));
        mesh.colored_vertex(pos2(point.x, bottom), light(bottom));
        if first > 0 {
            mesh.add_triangle(first - 2, first - 1, first);
            mesh.add_triangle(first - 1, first, first + 1);
        }
    }
    mesh
}

fn place(rect: Rect, age: Duration, part: f64) -> Pos2 {
    // Keeps the line inside at the upper and lower edge.
    let rect = rect.shrink2(vec2(0.0, 1.5));
    let age = age.as_secs_f32() / LENGTH.as_secs_f32();
    let part = part.clamp(0.0, 1.0) as f32;
    pos2(
        rect.right() - age * rect.width(),
        rect.bottom() - part * rect.height(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_and_high_is_at_the_upper_right() {
        let rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(60.0, 103.0));
        assert_eq!(place(rect, Duration::ZERO, 1.0), pos2(60.0, 1.5));
        assert_eq!(place(rect, LENGTH, 0.0), pos2(0.0, 101.5));
        assert_eq!(place(rect, LENGTH / 2, 7.0), pos2(30.0, 1.5));
    }

    #[test]
    fn lines_have_corners() {
        let points = [pos2(0.0, 5.0), pos2(1.0, 6.0), pos2(2.0, 7.0)];
        let corners = [pos2(0.0, 6.0), pos2(1.0, 7.0)];
        let stairs = [points[0], corners[0], points[1], corners[1], points[2]];
        assert_eq!(steps(&points), stairs);
        assert!(steps(&[]).is_empty());
    }

    #[test]
    fn the_area_under_a_line_has_no_holes() {
        let rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(2.0, 10.0));
        let points = [pos2(0.0, 5.0), pos2(1.0, 6.0), pos2(2.0, 7.0)];
        let mesh = below(&points, rect, Color32::WHITE);
        assert!(mesh.is_valid());
        assert_eq!((mesh.vertices.len(), mesh.indices.len()), (6, 12));
    }
}
