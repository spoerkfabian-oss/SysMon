//! The handbook: chapters at the left, the open one at the right.

use egui::text::{LayoutJob, TextFormat};
use egui::{
    CentralPanel, Color32, FontId, Panel, Pos2, Rect, RichText, ScrollArea, Sense, Shape, Stroke,
    TextEdit, Ui, pos2, vec2,
};

use super::keys;
use super::look::{self, ACCENT, HOT, WARM};
use crate::handbook::{Block, Chapter, Picture, chapters};
use crate::state::{Action, State};

/// Longer lines are hard to read.
const WIDTH: f32 = 620.0;
const TEXT: f32 = 14.0;

pub(super) fn show(state: &State, ui: &mut Ui, actions: &mut Vec<Action>) {
    let search = &state.handbook.search;
    let found: Vec<_> = chapters()
        .iter()
        .filter(|chapter| chapter.contains(search))
        .collect();
    // While searching, the first chapter that fits, if the open one does not.
    let open = found.iter().position(|c| c.key == state.handbook.chapter);
    let open = open.unwrap_or(0);
    let list = Panel::left("chapters").exact_size(190.0).resizable(false);
    let list = list.show_separator_line(false).frame(look::area());
    list.show(ui, |ui| {
        let mut text = search.clone();
        let field = TextEdit::singleline(&mut text)
            .id(keys::search_field())
            .hint_text("Search the handbook");
        if ui.add(field.desired_width(f32::INFINITY)).changed() {
            actions.push(Action::SearchHandbook(text));
        }
        ui.add_space(6.0);
        let area = ScrollArea::vertical().auto_shrink(false);
        area.show(ui, |ui| {
            for (place, chapter) in found.iter().enumerate() {
                ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                    if ui.selectable_label(place == open, chapter.title).clicked() {
                        actions.push(Action::ReadChapter(chapter.key));
                    }
                });
            }
        });
    });
    CentralPanel::default().frame(look::area()).show(ui, |ui| {
        let Some(chapter) = found.get(open) else {
            ui.weak("No chapter has these words.");
            return;
        };
        let area = ScrollArea::vertical()
            .id_salt(chapter.key)
            .auto_shrink(false);
        area.show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add_space(16.0);
                ui.vertical(|ui| {
                    ui.set_max_width((ui.available_width() - 16.0).clamp(0.0, WIDTH));
                    page(ui, chapter, search);
                    turn(ui, chapter, actions);
                });
            });
        });
    });
}

fn page(ui: &mut Ui, chapter: &Chapter, search: &str) {
    ui.add_space(12.0);
    ui.label(
        RichText::new(chapter.title)
            .font(look::title_font(24.0))
            .strong(),
    );
    ui.add_space(8.0);
    ui.spacing_mut().item_spacing.y = 8.0;
    for block in &chapter.blocks {
        match block {
            Block::Heading(text) => {
                ui.add_space(10.0);
                ui.label(RichText::new(*text).heading().color(ACCENT));
            }
            Block::Text(text) => {
                ui.label(words(ui, text, search));
            }
            Block::Point(text) => item(ui, text, search, None),
            Block::Step(number, text) => item(ui, text, search, Some(number)),
            Block::Picture(which) => picture(ui, *which),
        }
    }
}

/// A line of a list with a square or a number in front of it.
fn item(ui: &mut Ui, text: &str, search: &str, number: Option<&str>) {
    ui.horizontal_top(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
        match number {
            Some(number) => {
                let font = look::title_font(TEXT);
                let place = rect.left_center();
                ui.painter()
                    .text(place, egui::Align2::LEFT_CENTER, number, font, ACCENT);
            }
            None => {
                let square =
                    Rect::from_center_size(rect.left_center() + vec2(5.0, 0.0), vec2(5.0, 5.0));
                ui.painter().rect_filled(square, 0.0, ACCENT);
            }
        }
        ui.vertical(|ui| ui.label(words(ui, text, search)));
    });
}

/// Text with the names of buttons in white, and with what was searched for marked.
fn words(ui: &Ui, text: &str, search: &str) -> LayoutJob {
    let mut job = LayoutJob::default();
    let usual = ui.visuals().text_color();
    for (number, part) in text.split("**").enumerate() {
        let (font, color) = match number % 2 {
            1 => (look::title_font(TEXT), Color32::WHITE),
            _ => (FontId::proportional(TEXT), usual),
        };
        for (piece, marked) in marked(part, search) {
            let mut format = TextFormat::simple(font.clone(), color);
            format.line_height = Some(20.0);
            if marked {
                format.background = Color32::from_rgb(120, 95, 0);
            }
            job.append(piece, 0.0, format);
        }
    }
    job
}

/// Cuts a text before and after the words of the search.
fn marked<'a>(text: &'a str, search: &str) -> Vec<(&'a str, bool)> {
    // Keeps the length of the text, unlike `to_lowercase`.
    let small = text.to_ascii_lowercase();
    let search = search.to_ascii_lowercase();
    let mut pieces = Vec::new();
    let mut done = 0;
    loop {
        let next = search.split_whitespace().filter_map(|word| {
            let start = done + small.get(done..)?.find(word)?;
            Some((start, start + word.len()))
        });
        let Some((start, end)) = next.min_by_key(|(start, end)| (*start, usize::MAX - end)) else {
            break;
        };
        pieces.push((&text[done..start], false));
        pieces.push((&text[start..end], true));
        done = end;
    }
    pieces.push((&text[done..], false));
    pieces.retain(|(piece, _)| !piece.is_empty());
    pieces
}

/// The buttons at the end of a page.
fn turn(ui: &mut Ui, chapter: &Chapter, actions: &mut Vec<Action>) {
    let all = chapters();
    let Some(place) = all.iter().position(|other| other.key == chapter.key) else {
        return;
    };
    ui.add_space(20.0);
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        let before = place.checked_sub(1).and_then(|before| all.get(before));
        for (name, other) in [("Back", before), ("Next", all.get(place + 1))] {
            if let Some(other) = other
                && ui.button(format!("{name}: {}", other.title)).clicked()
            {
                actions.push(Action::SearchHandbook(String::new()));
                actions.push(Action::ReadChapter(other.key));
            }
        }
        ui.weak(format!("Chapter {} of {}", place + 1, all.len()));
    });
    ui.add_space(12.0);
}

/// Draws a picture. The numbers in it are examples.
fn picture(ui: &mut Ui, which: Picture) {
    let height = match which {
        Picture::Window => 60.0,
        Picture::Treemap => 150.0,
        Picture::Graph => 130.0,
        Picture::Memory | Picture::Temperature => 62.0,
    };
    let size = vec2(ui.available_width(), height);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter().with_clip_rect(rect);
    let at = |x: f32, y: f32| rect.min + vec2(rect.width() * x, rect.height() * y);
    let write = |place: Pos2, align: egui::Align2, text: &str, color: Color32| {
        painter.text(
            place,
            align,
            text,
            FontId::proportional(look::SMALL + 1.0),
            color,
        );
    };
    let (left, middle) = (egui::Align2::LEFT_CENTER, egui::Align2::CENTER_CENTER);
    let gray = Color32::from_gray(190);
    let dark = Color32::from_gray(20);
    painter.rect_filled(rect, 0.0, look::SUNKEN);
    match which {
        Picture::Window => {
            let row = Rect::from_min_size(rect.min, vec2(rect.width(), super::window_bar::HEIGHT));
            painter.rect_filled(row, 0.0, look::RAISED);
            write(row.center(), middle, "drag here", gray);
            super::window_bar::picture(&painter, row);
            let below = pos2(row.right() - 6.0, row.bottom() + 14.0);
            let text = "minimize, full size, close";
            write(below, egui::Align2::RIGHT_CENTER, text, gray);
        }
        Picture::Treemap => {
            let color = Color32::from_rgb;
            for ((x0, y0, x1, y1), color, name) in [
                ((0.0, 0.0, 0.46, 1.0), color(239, 108, 98), "a film"),
                ((0.46, 0.0, 0.78, 0.6), color(222, 146, 84), "an archive"),
                ((0.46, 0.6, 0.64, 1.0), color(246, 190, 79), "a picture"),
                ((0.64, 0.6, 0.78, 1.0), color(246, 190, 79), "a picture"),
                ((0.78, 0.0, 1.0, 0.4), color(190, 130, 240), "music"),
                ((0.78, 0.4, 0.9, 1.0), color(102, 178, 255), "a text"),
                ((0.9, 0.4, 1.0, 1.0), color(160, 168, 180), "other"),
            ] {
                let place = Rect::from_min_max(at(x0, y0), at(x1, y1)).shrink(1.0);
                painter.rect_filled(place, 0.0, color.gamma_multiply(0.85));
                write(place.center(), middle, name, dark);
            }
        }
        Picture::Graph => {
            let inner = rect.with_max_y(rect.bottom() - 20.0);
            let values = [0.7, 0.62, 0.66, 0.4, 0.45, 0.3, 0.75, 0.8, 0.55, 0.35, 0.42];
            let points: Vec<_> = (0u8..)
                .zip(values)
                .map(|(number, value)| {
                    let x = f32::from(number) / (values.len() - 1) as f32;
                    inner.min + vec2(inner.width() * x, inner.height() * value)
                })
                .collect();
            painter.rect_stroke(
                inner,
                0.0,
                Stroke::new(1.0, ACCENT.gamma_multiply(0.6)),
                egui::StrokeKind::Inside,
            );
            painter.add(Shape::line(points.clone(), Stroke::new(1.5, ACCENT)));
            for point in points {
                painter.rect_filled(Rect::from_center_size(point, vec2(4.0, 4.0)), 0.0, ACCENT);
            }
            let y = rect.bottom() - 9.0;
            write(pos2(rect.left() + 4.0, y), left, "one minute ago", gray);
            write(
                pos2(rect.right() - 4.0, y),
                egui::Align2::RIGHT_CENTER,
                "now",
                gray,
            );
        }
        Picture::Memory => {
            let purple = Color32::from_rgb(180, 120, 240);
            let parts = [
                (0.0, 0.5, purple.gamma_multiply(0.75), "Programs"),
                (
                    0.5,
                    0.88,
                    purple.gamma_multiply(0.35),
                    "Files, given back when needed",
                ),
                (0.88, 1.0, look::HOVERED, "Free"),
            ];
            for (start, end, color, name) in parts {
                let place = Rect::from_min_max(at(start, 0.0), at(end, 0.55));
                painter.rect_filled(place.with_max_x(place.right() - 1.0), 0.0, color);
                write(place.center(), middle, name, Color32::WHITE);
            }
            let line = at(0.5, 0.68).y;
            let stroke = Stroke::new(1.0, gray);
            painter.hline(at(0.5, 0.0).x + 2.0..=rect.right() - 2.0, line, stroke);
            write(at(0.75, 0.85), middle, "Available", gray);
        }
        Picture::Temperature => {
            let parts = [
                (0.0, 0.7, Color32::from_rgb(70, 150, 110), "normal"),
                (0.7, 0.88, WARM, "warm"),
                (0.88, 1.0, HOT, "too hot"),
            ];
            for (start, end, color, name) in parts {
                let place = Rect::from_min_max(at(start, 0.0), at(end, 0.55));
                painter.rect_filled(place.with_max_x(place.right() - 1.0), 0.0, color);
                write(place.center(), middle, name, dark);
            }
            let text = "The limits are different for each part.";
            write(at(0.5, 0.78), middle, text, gray);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn found_words_are_marked() {
        let found = marked("Swap is a swap file", "swap FILE");
        let expected = [
            ("Swap", true),
            (" is a ", false),
            ("swap", true),
            (" ", false),
            ("file", true),
        ];
        assert_eq!(found, expected);
        assert_eq!(
            marked("“ä” text", "ä"),
            [("“", false), ("ä", true), ("” text", false)]
        );
        assert_eq!(marked("text", " "), [("text", false)]);
    }
}
