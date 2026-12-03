//! #17545: bare Enter with the Gradient tool toggles the gradient preset picker at the pointer.

use egui::{Context, Key, Modifiers};

use crate::PhotocraftApp;
use crate::state::Tool;

/// Takes a bare Enter when the Gradient tool is active and toggles its preset picker at the pointer. Leaves Enter
/// alone while a text field has focus (so the field still commits), during a gradient drag, while a gradient fill
/// layer's handles are shown, and while another dialog or popup owns the key.
pub(crate) fn handle(app: &mut PhotocraftApp, ctx: &Context) {
    if app.ui.tool != Tool::Gradient {
        return;
    }
    if ctx.text_edit_focused() || app.ui.text_edit.is_some() {
        return;
    }
    let open = app.gradient.enter_picker.is_some();
    // *Not measured*: Enter during a drag and while a fill layer's handles are shown keep today's behaviour
    // (an already-open picker still takes Enter so a second Enter can close it).
    if !open && (app.canvas_tools.gradient.from.is_some() || crate::gradient_ui::fill_layer_active(app)) {
        return;
    }
    if app.dialog_open() || app.ui.transform.is_some() {
        return;
    }
    if !open && (ctx.any_popup_open() || app.ui.canvas_tool_menu.is_some() || app.ui.brush_picker.is_some()) {
        return;
    }
    if !ctx.input(|i| i.modifiers.is_none()) {
        return;
    }
    if !ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
        return;
    }
    crate::gradient_ui::enter_picker::toggle(app, ctx);
}
