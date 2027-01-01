//! Menus of the right mouse button, for lists that sort themselves anew while a menu is open.

use egui::{Align, Button, Id, Layout, Popup, PopupKind, Response, SetOpenCommand, Ui};

/// Whether this line was clicked with the right button, also on a text inside it.
pub(super) fn wanted(response: &Response) -> bool {
    response.contains_pointer()
        && response
            .ctx
            .input(|input| input.pointer.secondary_clicked())
}

/// Shows the menu while it is open. It stays with the item for which it was opened, wherever that is
/// in the list now.
pub(super) fn show<T: Clone + Send + Sync + 'static>(
    ui: &Ui,
    name: &str,
    opened: Option<T>,
    content: impl FnOnce(&T, &mut Ui),
) {
    let id = Id::unique(("menu", name));
    let ctx = ui.ctx();
    let open = opened.is_some().then_some(SetOpenCommand::Bool(true));
    if let Some(item) = opened {
        ctx.data_mut(|data| data.insert_temp(id, item));
    }
    let Some(item) = ctx.data(|data| data.get_temp::<T>(id)) else {
        return;
    };
    let position = ctx.pointer_hover_pos().unwrap_or_default();
    Popup::new(id, ctx.clone(), position, ui.layer_id())
        .kind(PopupKind::Menu)
        .layout(Layout::top_down_justified(Align::Min))
        .style(egui::containers::menu::menu_style)
        .open_memory(open)
        .at_pointer_fixed()
        .show(|ui| {
            ui.set_min_width(190.0);
            content(&item, ui);
        });
}

/// One line of a menu. Without an `Err` it can be clicked, else it says why not.
pub(super) fn item(ui: &mut Ui, text: &str, possible: Result<(), &str>) -> bool {
    let button = ui.add_enabled(possible.is_ok(), Button::new(text));
    let clicked = match possible {
        Ok(()) => button.clicked(),
        Err(reason) => button.on_disabled_hover_text(reason).clicked(),
    };
    if clicked {
        ui.close();
    }
    clicked
}
