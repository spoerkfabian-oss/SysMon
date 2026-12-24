//! Graphs of the last minute.

use std::time::Duration;

use egui::epaint::Mesh;
use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, pos2, vec2};

use super::look;
use crate::history::{History, LENGTH, Series};

/// How high the graph goes.
pub(super) enum Scale {
    /// Always from 0 to this value.
    Fixed(f64),
    /// From 0 to the highest value, but at least to this one.
    Highest(f64),
}

/// The unbroken pieces of one line.
type Pieces = Vec<Vec<(Duration, f64)>>;

/// Lines that are ready to be drawn.
pub(super) struct Graph {
    lines: Vec<(Pieces, Color32)>,
    now: Duration,
    /// The value of the upper edge.
    pub(super) top: f64,
    /// Of the frame, like the first line.
    color: Color32,
}

impl Graph {
    /// `now` is the right edge.
    pub(super) fn new(
        history: &History,
        now: Duration,
        lines: &[(Series, Color32)],
        scale: &Scale,
    ) -> Self {
        let color = lines.first().map_or(Color32::GRAY, |(_, color)| *color);
        let lines: Vec<_> = lines
            .iter()
            .map(|(series, color)| (history.pieces(series), *color))
            .collect();
        let top = match scale {
            Scale::Fixed(top) => *top,
            Scale::Highest(least) => {
                let points = lines.iter().flat_map(|(pieces, _)| pieces.iter().flatten());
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
        for (pieces, color) in &self.lines {
            for piece in pieces {
                let points: Vec<_> = piece
                    .iter()
                    .map(|(time, value)| {
                        place(rect, self.now.saturating_sub(*time), *value / self.top)
                    })
                    .collect();
                if let [point] = points[..] {
                    painter.circle_filled(point, 1.5, *color);
                } else {
                    painter.add(Shape::mesh(below(&points, rect.bottom(), *color)));
                    painter.add(Shape::line(points, Stroke::new(1.5, *color)));
                }
            }
        }
        let frame = Stroke::new(1.0, self.color.gamma_multiply(0.55));
        painter.rect_stroke(rect, 0.0, frame, StrokeKind::Inside);
    }
}

/// The area under a line.
fn below(points: &[Pos2], bottom: f32, color: Color32) -> Mesh {
    let mut mesh = Mesh::default();
    let color = color.gamma_multiply(0.18);
    for (point, first) in points.iter().zip((0u32..).step_by(2)) {
        mesh.colored_vertex(*point, color);
        mesh.colored_vertex(pos2(point.x, bottom), color);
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
    fn the_area_under_a_line_has_no_holes() {
        let points = [pos2(0.0, 5.0), pos2(1.0, 6.0), pos2(2.0, 7.0)];
        let mesh = below(&points, 10.0, Color32::WHITE);
        assert!(mesh.is_valid());
        assert_eq!((mesh.vertices.len(), mesh.indices.len()), (6, 12));
    }
}
