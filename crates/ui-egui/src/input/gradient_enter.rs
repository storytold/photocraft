//! #17545: bare Enter with the Gradient tool toggles the gradient preset picker at the pointer.

use egui::{Context, Id, Key, Modifiers};

use crate::PhotocraftApp;
use crate::state::Tool;

/// Temp flag: Enter opened or closed the picker and is still held, so a later frame of the same press must not do either.
const USED_WHILE_HELD: &str = "photocraft.gradient_enter_picker_used_while_held";

/// Where the flag is kept for the window of this pass: each window has its own key state.
fn used_while_held(ctx: &Context) -> Id {
    Id::unique((USED_WHILE_HELD, ctx.viewport_id()))
}

/// Whether Enter is down. The runtime also counts a press it gave to the focused control, which egui never saw (#27162).
fn enter_down(ctx: &Context) -> bool {
    ctx.input(|i| i.key_down(Key::Enter)) || craft::ui::runtime::keys::key_down(ctx, craft::keymap::Key::Enter)
}

/// Whether this pass let Enter go and then pressed it again, so the key that is down is a new press.
fn pressed_again(ctx: &Context) -> bool {
    craft::ui::runtime::keys::pass_events(ctx)
        .iter()
        .skip_while(|(_, event)| !matches!(event, egui::Event::Key { key: Key::Enter, pressed: false, .. }))
        .any(|(_, event)| matches!(event, egui::Event::Key { key: Key::Enter, pressed: true, .. }))
}

/// Notes that the Enter press of this pass opened or closed the picker. A press that was already let go leaves no note,
/// so it cannot hide the next one.
fn use_press(ctx: &Context) {
    if enter_down(ctx) {
        let used_id = used_while_held(ctx);
        ctx.data_mut(|data| data.insert_temp(used_id, true));
    }
}

/// Whether the Enter press that last opened or closed the picker is still held.
pub(crate) fn press_used(ctx: &Context) -> bool {
    let used_id = used_while_held(ctx);
    ctx.data(|data| data.get_temp::<bool>(used_id).unwrap_or(false))
}

/// Closes the picker for an Enter press: it must be let go before Enter opens the picker again.
pub(crate) fn close(app: &mut PhotocraftApp, ctx: &Context) {
    app.gradient.enter_picker = None;
    use_press(ctx);
}

/// Takes a bare Enter when the Gradient tool is active and toggles its preset picker at the pointer. Leaves Enter
/// alone while a text field has focus (so the field still commits), during a gradient drag, while a gradient fill
/// layer's handles are shown, and while another dialog or popup owns the key.
pub(crate) fn handle(app: &mut PhotocraftApp, ctx: &Context) {
    if app.ui.tool != Tool::Gradient {
        return;
    }
    // After an open or a close, ignore Enter until it is released so a multi-frame press cannot undo it.
    if press_used(ctx) {
        if enter_down(ctx) && !pressed_again(ctx) {
            return;
        }
        let used_id = used_while_held(ctx);
        ctx.data_mut(|d| {
            d.remove_temp::<bool>(used_id);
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
        close(app, ctx);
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
    use_press(ctx);
}
