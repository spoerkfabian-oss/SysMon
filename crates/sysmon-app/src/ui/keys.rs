//! What the keyboard does in the whole window.

use egui::{Id, Key, Modifiers, Ui};

use crate::state::{Action, State, Tab};
use crate::system::Section;

const TABS: [Tab; 4] = [Tab::Disk, Tab::Hardware, Tab::Processes, Tab::Handbook];

/// The field that Ctrl+F jumps to. Each tab has at most one.
pub(super) fn search_field() -> Id {
    Id::unique("search field")
}

pub(super) fn read(state: &State, ui: &mut Ui, actions: &mut Vec<Action>) {
    let ctx = ui.ctx();
    // A question must be answered first.
    if ctx.memory(|memory| memory.top_modal_layer().is_some()) {
        return;
    }
    let pressed = |held, key| ctx.input_mut(|input| input.consume_key(held, key));
    let back = pressed(Modifiers::CTRL | Modifiers::SHIFT, Key::Tab);
    if back || pressed(Modifiers::CTRL, Key::Tab) {
        let place = TABS.iter().position(|tab| *tab == state.tab).unwrap_or(0);
        let step = if back { TABS.len() - 1 } else { 1 };
        actions.push(Action::SelectTab(TABS[(place + step) % TABS.len()]));
    }
    if pressed(Modifiers::CTRL, Key::F) {
        ctx.memory_mut(|memory| memory.request_focus(search_field()));
    }
    // While typing, this key deletes letters.
    if !ctx.egui_wants_keyboard_input() && pressed(Modifiers::NONE, Key::Delete) {
        let chosen = state.view.as_ref().and_then(|view| view.selected);
        match state.tab {
            // Both ask first.
            Tab::Disk => actions.extend(chosen.map(Action::AskTrash)),
            Tab::Processes if state.system.section == Section::Programs => {
                actions.push(Action::AskEnd);
            }
            _ => {}
        }
    }
}
