//! Graphs of the last minutes.

use std::time::Duration;

use egui::epaint::Mesh;
use egui::{
    Align2, Color32, FontId, Painter, Pos2, Rect, Response, RichText, Shape, Stroke, StrokeKind,
    Tooltip, Ui, pos2, vec2,
};

use super::look;
use crate::history::{GAP, History, Series};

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

/// This many corners fit on a line.
const CORNERS: u32 = 20;

/// The unbroken pieces of one line.
type Pieces = Vec<Vec<(Duration, f64)>>;

/// A value with the colour and name of its line.
type Named<'a> = (f64, Color32, &'a str);

/// Lines that are ready to be drawn.
pub(super) struct Graph {
    lines: Vec<(Pieces, Color32, String)>,
    now: Duration,
    /// How far it goes back.
    length: Duration,
    /// The value of the upper edge.
    pub(super) top: f64,
    /// Of the frame, like the first line.
    color: Color32,
}

impl Graph {
    /// `now` is the right edge.
    pub(super) fn new(history: &History, now: Duration, lines: &[Line], scale: &Scale) -> Self {
        let color = lines.first().map_or(Color32::GRAY, |line| line.color);
        let length = history.length();
        let lines: Vec<_> = lines
            .iter()
            .map(|line| {
                let pieces = history.pieces(&line.series);
                let pieces: Vec<_> = pieces
                    .iter()
                    .map(|piece| corners(piece, length / CORNERS))
                    .collect();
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
            length,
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
        // In small graphs they would hide the line.
        let marked = filled && rect.width() > 180.0 && rect.height() > 60.0;
        for (pieces, color, _) in &self.lines {
            for piece in pieces {
                let points: Vec<_> = piece
                    .iter()
                    .map(|(time, value)| {
                        self.place(rect, self.now.saturating_sub(*time), self.part(*value))
                    })
                    .collect();
                if let [point] = points[..] {
                    painter.rect_filled(square(point, 3.0), 0.0, *color);
                } else {
                    if filled {
                        painter.add(Shape::mesh(below(&points, rect, *color)));
                    }
                    painter.add(Shape::line(points.clone(), Stroke::new(1.5, *color)));
                    if marked {
                        for point in points {
                            painter.rect_filled(square(point, 4.0), 0.0, *color);
                        }
                    }
                }
            }
        }
        let frame = Stroke::new(1.0, self.color.gamma_multiply(0.55));
        painter.rect_stroke(rect, 0.0, frame, StrokeKind::Inside);
    }

    /// Writes beside the lines of the grid what they stand for. Only if there is enough room.
    pub(super) fn axes(&self, painter: &Painter, rect: Rect, label: impl Fn(f64) -> String) {
        if rect.width() < 260.0 || rect.height() < 100.0 {
            return;
        }
        let write = |at: Pos2, align: Align2, text: String| {
            let font = FontId::proportional(look::SMALL);
            let galley = painter.layout_no_wrap(text, font, Color32::from_gray(165));
            let place = align.anchor_size(at, galley.size());
            // Else a line behind it would make it hard to read.
            let back = look::SUNKEN.gamma_multiply(0.75);
            painter.rect_filled(place.expand2(vec2(2.0, 0.0)), 0.0, back);
            painter.galley(place.min, galley, Color32::WHITE);
        };
        let left = rect.left() + 4.0;
        write(
            pos2(left, rect.top() + 2.0),
            Align2::LEFT_TOP,
            label(self.top),
        );
        let middle = pos2(left, rect.center().y);
        write(middle, Align2::LEFT_CENTER, label(self.top / 2.0));
        let bottom = rect.bottom() - 2.0;
        for quarter in [3, 2, 1] {
            let x = rect.right() - rect.width() * quarter as f32 / 4.0;
            let ago = time(self.length * quarter / 4);
            write(pos2(x, bottom), Align2::CENTER_BOTTOM, format!("−{ago}"));
        }
        write(
            pos2(rect.right() - 4.0, bottom),
            Align2::RIGHT_BOTTOM,
            "now".into(),
        );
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
        let time = self.length.mul_f32(part.clamp(0.0, 1.0));
        let Some((age, mut values)) = self.values(self.now.saturating_sub(time)) else {
            return;
        };
        let painter = ui.painter().with_clip_rect(rect);
        let x = self.place(rect, age, 0.0).x;
        painter.vline(x, rect.y_range(), Stroke::new(1.0, Color32::from_gray(150)));
        for (value, color, _) in &values {
            let point = self.place(rect, age, self.part(*value));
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
                1 => "1 second ago, on average".to_owned(),
                seconds @ ..120 => format!("{seconds} seconds ago, on average"),
                seconds => {
                    let (minutes, seconds) = (seconds / 60, seconds % 60);
                    format!("{minutes} min {seconds} s ago, on average")
                }
            });
            for (value, color, name) in values {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(label(value)).color(color).strong());
                    ui.label(name);
                });
            }
        });
    }

    /// How high a value is, from 0 to 1. Some graphics cards say that they have no memory at all.
    fn part(&self, value: f64) -> f64 {
        if self.top > 0.0 {
            value / self.top
        } else {
            0.0
        }
    }

    fn place(&self, rect: Rect, age: Duration, part: f64) -> Pos2 {
        place(rect, age.as_secs_f32() / self.length.as_secs_f32(), part)
    }

    /// How long ago the measurement next to this time was, and the values of all lines then.
    fn values(&self, time: Duration) -> Option<(Duration, Vec<Named<'_>>)> {
        let points = |pieces: &Pieces| -> Vec<_> { pieces.iter().flatten().copied().collect() };
        let all = self.lines.iter().flat_map(|(pieces, ..)| points(pieces));
        let (nearest, _) = all.min_by_key(|(at, _)| at.abs_diff(time))?;
        // Where nothing was measured, there is nothing to tell.
        if nearest.abs_diff(time) > GAP.max(self.length / CORNERS) {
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

/// A time on the lower axis, as short as possible.
fn time(time: Duration) -> String {
    match (time.as_secs() / 60, time.as_secs() % 60) {
        (0 | 1, _) => format!("{} s", time.as_secs()),
        (minutes, 0) => format!("{minutes} min"),
        (minutes, seconds) => format!("{minutes}:{seconds:02} min"),
    }
}

fn square(middle: Pos2, size: f32) -> Rect {
    Rect::from_center_size(middle, egui::Vec2::splat(size))
}

/// Takes the average of some values for each corner of a line, so that the corners are far enough apart
/// to be seen. Each stands where its last value was measured. The newest corner is the last value itself,
/// so that the line ends at the number beside the graph.
fn corners(piece: &[(Duration, f64)], apart: Duration) -> Vec<(Duration, f64)> {
    // By the clock and not by the count, so that corners do not change while they move to the left.
    let turn = |(time, _): &(Duration, f64)| time.as_millis() / apart.as_millis().max(1);
    let groups = piece.chunk_by(|a, b| turn(a) == turn(b));
    let corner = |group: &[(Duration, f64)]| {
        let (last, _) = group.last()?;
        let sum: f64 = group.iter().map(|(_, value)| value).sum();
        Some((*last, sum / group.len() as f64))
    };
    let mut corners: Vec<_> = groups.filter_map(corner).collect();
    if let (Some(corner), Some(newest)) = (corners.last_mut(), piece.last()) {
        *corner = *newest;
    }
    corners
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

/// `age` and `part` go from 0 to 1.
fn place(rect: Rect, age: f32, part: f64) -> Pos2 {
    // Keeps the line inside at the upper and lower edge.
    let rect = rect.shrink2(vec2(0.0, 1.5));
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
        assert_eq!(place(rect, 0.0, 1.0), pos2(60.0, 1.5));
        assert_eq!(place(rect, 1.0, 0.0), pos2(0.0, 101.5));
        assert_eq!(place(rect, 0.5, 7.0), pos2(30.0, 1.5));
    }

    #[test]
    fn corners_are_averages_and_far_apart() {
        let at = |second, value| (Duration::from_secs(second), value);
        let piece = [2, 3, 4, 5, 6, 7]
            .map(|second| at(second, f64::from(second as u32 * second as u32 % 7)));
        // 4 | 2 2 4 | 1 0, and the newest is not an average.
        let average = 8.0 / 3.0;
        let apart = Duration::from_secs(3);
        assert_eq!(
            corners(&piece, apart),
            [at(2, 4.0), at(5, average), at(7, 0.0)]
        );
        assert!(corners(&[], apart).is_empty());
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
