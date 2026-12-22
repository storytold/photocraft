//! #17545: bare Enter with the Gradient tool toggles the gradient preset picker at the pointer.

use egui::{Context, Id, Key, Modifiers};

use crate::PhotocraftApp;
use crate::state::Tool;

/// Temp flag: Enter closed the picker and is still held, so a later frame of the same press must not reopen it.
const CLOSED_WHILE_HELD: &str = "photocraft.gradient_enter_picker_closed_while_held";

/// Where the flag is kept for the window of this pass: each window has its own key state.
fn closed_while_held(ctx: &Context) -> Id {
    Id::unique((CLOSED_WHILE_HELD, ctx.viewport_id()))
}

/// Closes the picker for an Enter press that is still held: it must be let go before Enter opens the picker again.
pub(crate) fn close(app: &mut PhotocraftApp, ctx: &Context) {
    app.gradient.enter_picker = None;
    let closed_id = closed_while_held(ctx);
    ctx.data_mut(|data| data.insert_temp(closed_id, true));
}

/// Takes a bare Enter when the Gradient tool is active and toggles its preset picker at the pointer. Leaves Enter
/// alone while a text field has focus (so the field still commits), during a gradient drag, while a gradient fill
/// layer's handles are shown, and while another dialog or popup owns the key.
pub(crate) fn handle(app: &mut PhotocraftApp, ctx: &Context) {
    if app.ui.tool != Tool::Gradient {
        return;
    }
    let closed_id = closed_while_held(ctx);
    // After a close, ignore Enter until it is released so a multi-frame press cannot reopen the picker.
    if ctx.data(|d| d.get_temp::<bool>(closed_id).unwrap_or(false)) {
        // The runtime also counts a press it gave to the focused control, which egui never saw (#27162).
        if ctx.input(|i| i.key_down(Key::Enter)) || craft::ui::runtime::keys::key_down(ctx, craft::keymap::Key::Enter) {
            return;
        }
        ctx.data_mut(|d| {
            d.remove_temp::<bool>(closed_id);
        });
    }
    // Close before the text-field gate: the open preset popup can report text_edit_focused.
    if app.gradient.enter_picker.is_some() {
        // Enter in the picker's name field commits the name (#27162).
        if crate::gradient_ui::enter_picker::typing(ctx) {
            return;
        }
        let pressed = ctx.input(|i| i.key_pressed(Key::Enter) || i.events.iter().any(|e| matches!(e, egui::Event::Key { key: Key::Enter, pressed: true, .. })));
        if !pressed {
            return;
        }
        let _ = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        app.gradient.enter_picker = None;
        ctx.data_mut(|d| d.insert_temp(closed_id, true));
        return;
    }
    if ctx.text_edit_focused() || app.ui.text_edit.is_some() {
        return;
    }
    // *Not measured*: Enter during a drag and while a fill layer's handles are shown keep today's behaviour.
    if app.canvas_tools.gradient.from.is_some() || crate::gradient_ui::fill_layer_active(app) {
        return;
    }
    if app.dialog_open() || app.ui.transform.is_some() {
        return;
    }
    if ctx.any_popup_open() || app.ui.canvas_tool_menu.is_some() || app.ui.brush_picker.is_some() {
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
