//! The look of the window: fonts, colours, spacing and areas. Flat and square, with the values of
//! the owner's app Musiton, so that both look like one family. Only dark.

use std::sync::Arc;

use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Frame, Margin, Response,
    RichText, Shadow, Stroke, Style, TextStyle, Theme, Ui, vec2,
};

/// Values and the filled part of bars.
pub(super) const ACCENT: Color32 = Color32::from_rgb(47, 156, 196);
/// Behind what is selected, and on the main button of an area.
pub(super) const SELECTED: Color32 = Color32::from_rgb(0, 92, 128);
/// Text on [`SELECTED`].
pub(super) const ON_SELECTED: Color32 = Color32::from_rgb(213, 241, 255);
pub(super) const WARM: Color32 = Color32::from_rgb(255, 210, 80);
pub(super) const HOT: Color32 = Color32::from_rgb(245, 85, 75);
/// Behind the areas.
pub(super) const BACK: Color32 = Color32::from_gray(12);
/// A box on an area.
pub(super) const RAISED: Color32 = Color32::from_gray(35);
/// A box on an area under the mouse.
pub(super) const HOVERED: Color32 = Color32::from_gray(44);
/// A hole in an area: graphs and the empty part of bars.
pub(super) const SUNKEN: Color32 = Color32::from_gray(14);
/// Every second line of a table.
pub(super) const STRIPE: Color32 = Color32::from_gray(31);
/// Lies over the column by which a list is sorted.
pub(super) const SORTED: Color32 = Color32::from_rgba_premultiplied(10, 10, 10, 10);

/// Sizes of text.
pub(super) const SMALL: f32 = 10.5;
pub(super) const BODY: f32 = 12.5;
pub(super) const TITLE: f32 = 13.0;
pub(super) const HEADING: f32 = 17.0;

/// Name of the font for titles.
const SEMIBOLD: &str = "semibold";

/// The font for titles and names.
pub(super) fn title_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

/// A button for what is most likely wanted.
pub(super) fn main_button(ui: &mut Ui, text: &str) -> Response {
    colored_button(ui, text, SELECTED, ON_SELECTED)
}

/// A button for something that cannot be taken back easily.
pub(super) fn danger_button(ui: &mut Ui, text: &str) -> Response {
    colored_button(ui, text, Color32::from_rgb(160, 50, 45), Color32::WHITE)
}

/// Gets lighter under the mouse. `Button::fill` would give all states the same colour.
fn colored_button(ui: &mut Ui, text: &str, fill: Color32, color: Color32) -> Response {
    ui.scope(|ui| {
        let widgets = &mut ui.visuals_mut().widgets;
        for (state, light) in [
            (&mut widgets.inactive, 0.0),
            (&mut widgets.hovered, 0.15),
            (&mut widgets.active, 0.25),
        ] {
            state.weak_bg_fill = fill.lerp_to_gamma(Color32::WHITE, light);
        }
        ui.button(RichText::new(text).color(color))
    })
    .inner
}

/// The frame of an area: a flat box with a thin gap to its neighbours.
pub(super) fn area() -> Frame {
    gap()
        .fill(Color32::from_gray(27))
        .inner_margin(Margin::symmetric(8, 6))
}

/// The frame of an area that is filled to its edge.
pub(super) fn gap() -> Frame {
    Frame::new().outer_margin(Margin::same(1))
}

/// The frame of a row that lies directly on the background.
pub(super) fn bare() -> Frame {
    Frame::new().inner_margin(Margin::symmetric(9, 4))
}

/// Gives the window its fonts and styles.
pub(crate) fn apply(ctx: &egui::Context) {
    ctx.set_theme(Theme::Dark);
    ctx.set_fonts(fonts());
    ctx.all_styles_mut(set_style);
}

fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let medium = &include_bytes!("../../assets/fonts/Inter-Medium.otf")[..];
    let semibold = &include_bytes!("../../assets/fonts/Inter-SemiBold.otf")[..];
    // egui's own fonts stay behind Inter for signs that it lacks.
    let others = fonts.families.get(&FontFamily::Proportional);
    let others = others.cloned().unwrap_or_default();
    for (name, bytes, family) in [
        ("inter", medium, FontFamily::Proportional),
        (SEMIBOLD, semibold, FontFamily::Name(SEMIBOLD.into())),
    ] {
        let data = Arc::new(FontData::from_static(bytes));
        fonts.font_data.insert(name.to_owned(), data);
        let mut names = vec![name.to_owned()];
        names.extend(others.iter().cloned());
        fonts.families.insert(family, names);
    }
    fonts
}

fn set_style(style: &mut Style) {
    let gray = Color32::from_gray;
    let visuals = &mut style.visuals;
    visuals.panel_fill = gray(27);
    visuals.window_fill = gray(33);
    visuals.window_stroke = Stroke::new(1.0, gray(62));
    visuals.window_corner_radius = CornerRadius::ZERO;
    visuals.menu_corner_radius = CornerRadius::ZERO;
    visuals.extreme_bg_color = gray(16);
    visuals.faint_bg_color = STRIPE;
    visuals.warn_fg_color = WARM;
    visuals.popup_shadow = Shadow {
        offset: [0, 6],
        blur: 18,
        spread: 0,
        color: Color32::from_black_alpha(130),
    };
    visuals.window_shadow = visuals.popup_shadow;
    visuals.selection.bg_fill = SELECTED;
    visuals.selection.stroke = Stroke::new(1.0, ON_SELECTED);
    let widgets = &mut visuals.widgets;
    for (state, fill, text) in [
        (&mut widgets.noninteractive, 27, 200),
        (&mut widgets.inactive, 43, 222),
        (&mut widgets.hovered, 58, 255),
        (&mut widgets.active, 70, 255),
        (&mut widgets.open, 52, 255),
    ] {
        // Buttons use the weak one, the handles of scroll bars and so on the other.
        state.weak_bg_fill = gray(fill);
        state.bg_fill = gray(fill).lerp_to_gamma(gray(text), 0.12);
        state.bg_stroke = Stroke::NONE;
        state.fg_stroke = Stroke::new(1.0, gray(text));
        state.corner_radius = CornerRadius::ZERO;
        state.expansion = 0.0;
    }
    // Shows what the Enter key would press. Without it, nobody sees the way of the Tab key.
    widgets.active.bg_stroke = Stroke::new(1.0, Color32::WHITE);
    // Lines between things.
    widgets.noninteractive.bg_stroke = Stroke::new(1.0, gray(44));
    let spacing = &mut style.spacing;
    spacing.item_spacing = vec2(6.0, 5.0);
    spacing.button_padding = vec2(8.0, 3.0);
    spacing.interact_size.y = 22.0;
    spacing.menu_margin = Margin::same(5);
    for (text, font) in [
        (TextStyle::Small, FontId::proportional(SMALL)),
        (TextStyle::Body, FontId::proportional(BODY)),
        (TextStyle::Button, FontId::proportional(BODY)),
        (TextStyle::Heading, title_font(HEADING)),
    ] {
        style.text_styles.insert(text, font);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_fonts_have_all_signs_of_the_texts() {
        let ctx = egui::Context::default();
        apply(&ctx);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            for font in [FontId::proportional(BODY), title_font(TITLE)] {
                let missing = |sign: &char| !ui.fonts_mut(|fonts| fonts.has_glyph(&font, *sign));
                let missing: String = "Aäß “”…–°%".chars().filter(missing).collect();
                assert_eq!(missing, "", "{font:?}");
            }
        });
        output.textures_delta.clear();
        assert_eq!(ctx.global_style().visuals.selection.bg_fill, SELECTED);
    }
}
