//! Small graphs of the last minute.

use std::time::Duration;

use egui::{Align2, Color32, FontId, Rect, Sense, Shape, Stroke, Ui, pos2, vec2};

use crate::history::{History, LENGTH, Series};

const HEIGHT: f32 = 48.0;

/// How high the graph goes.
pub(super) enum Scale {
    /// Always from 0 to this value.
    Fixed(f64),
    /// From 0 to the highest value, but at least to this one.
    Highest(f64),
}

/// Draws lines into one graph. `now` is the right edge. `label` writes the value of the upper edge.
pub(super) fn show(
    ui: &mut Ui,
    history: &History,
    now: Duration,
    lines: &[(Series, Color32)],
    scale: &Scale,
    label: impl Fn(f64) -> String,
) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let lines: Vec<_> = lines
        .iter()
        .map(|(series, color)| (history.pieces(*series), *color))
        .collect();
    let top = match scale {
        Scale::Fixed(top) => *top,
        Scale::Highest(least) => {
            let points = lines.iter().flat_map(|(pieces, _)| pieces.iter().flatten());
            points.map(|(_, value)| *value).fold(*least, f64::max)
        }
    };
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 3.0, ui.visuals().extreme_bg_color);
    for (pieces, color) in &lines {
        for piece in pieces {
            let points: Vec<_> = piece
                .iter()
                .map(|(time, value)| place(rect, now.saturating_sub(*time), *value / top))
                .collect();
            if let [point] = points[..] {
                painter.circle_filled(point, 1.5, *color);
            } else {
                painter.add(Shape::line(points, Stroke::new(1.5, *color)));
            }
        }
    }
    let font = FontId::proportional(10.0);
    let color = ui.visuals().weak_text_color();
    let corner = rect.left_top() + vec2(4.0, 2.0);
    painter.text(corner, Align2::LEFT_TOP, label(top), font, color);
}

fn place(rect: Rect, age: Duration, part: f64) -> egui::Pos2 {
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
}
