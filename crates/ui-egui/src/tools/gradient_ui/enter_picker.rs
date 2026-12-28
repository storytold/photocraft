//! #17545: Enter with the Gradient tool opens the gradient preset picker at the pointer; Enter again closes it.

use craft::ui::runtime::{focus, keys};
use egui::{Key, Modifiers};

use crate::PhotocraftApp;
use crate::state::Tool;

/// Where the Enter-opened picker is, in screen points; `None` while it is closed.
#[cfg(test)]
pub(crate) fn opened_at(app: &PhotocraftApp) -> Option<egui::Pos2> {
    app.gradient.enter_picker.map(|at| egui::pos2(at[0], at[1]))
}

/// Opens the Enter picker at the pointer (or the canvas centre). Closing is `gradient_enter::handle`'s and [`show`]'s job.
pub(crate) fn toggle(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let at = ctx.pointer_hover_pos().or_else(|| ctx.input(|i| i.pointer.latest_pos())).unwrap_or_else(|| app.last_canvas_rect.center());
    app.gradient.enter_picker = Some([at.x, at.y]);
    ctx.data_mut(|data| data.remove::<egui::Id>(opening_focus_id()));
}

/// Whether a text field, such as the picker's name field, has the focus and with it the Enter key.
pub(crate) fn typing(ctx: &egui::Context) -> bool {
    focus::focused_rec(ctx).is_some_and(|rec| rec.stop.text)
}

/// Where the control that got the focus as the picker opened is kept.
fn opening_focus_id() -> egui::Id {
    egui::Id::unique("photocraft.gradient_enter_picker_opening_focus")
}

/// Whether a new Enter press arrived while the control the picker's opening focused still has that focus. A key, a
/// press or a menu that moved the focus leaves Enter to the control it is on.
fn enter_on_opening_focus(ctx: &egui::Context) -> bool {
    let Some(focused) = focus::focused_rec(ctx).filter(|rec| !rec.stop.text && focus::focus_came_with_open(ctx)) else { return false };
    let first = ctx.data_mut(|data| *data.get_temp_mut_or_insert_with(opening_focus_id(), || focused.stop.id));
    first == focused.stop.id
        && keys::pass_events(ctx)
            .iter()
            .any(|(_, event)| matches!(event, egui::Event::Key { key: Key::Enter, pressed: true, repeat: false, modifiers, .. } if modifiers.is_none()))
}

/// Takes from the focused control the activations the repeats of the press that opened the picker gave it, however many
/// arrived in the pass, so holding that press neither opens the options menu nor runs a row of it. This reaches a
/// control that takes its activation itself, such as the options button the opening focused. A member of a group (radio
/// buttons, tabs) is activated from a list the key runtime keeps for the pass, which the app cannot clear: a repeat
/// still activates such a member once the focus has been moved to it while the opening press is held.
fn drop_repeat_activation(ctx: &egui::Context) {
    let repeated = keys::pass_events(ctx).iter().any(|(_, event)| matches!(event, egui::Event::Key { key: Key::Enter, pressed: true, .. }));
    let Some(focused) = focus::focused_rec(ctx).filter(|_| repeated) else { return };
    let id = Some(focused.stop.id);
    let mut intents = keys::intents_of(ctx, id, false);
    // Every press event routes its own activation, so several repeats in one pass leave several to take.
    let mut taken = false;
    while intents.take(keys::Intent::Activate) {
        taken = true;
    }
    if taken {
        keys::settle(ctx, id, &intents);
    }
}

/// Draws the Enter-opened picker while it is open; another tool, or a close from the picker, clears it.
pub(crate) fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let Some(at) = app.gradient.enter_picker else { return };
    if app.ui.tool != Tool::Gradient {
        app.gradient.enter_picker = None;
        return;
    }
    // Enter closes without selecting a preset (same-frame open already consumed Enter in `handle`). The repeats of the
    // press that opened the picker close nothing.
    let held = crate::input::gradient_enter::press_used(ui.ctx());
    if !held && !typing(ui.ctx()) && ui.input(|i| i.modifiers.is_none() && i.key_pressed(Key::Enter)) {
        let _ = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        crate::input::gradient_enter::close(app, ui.ctx());
        return;
    }
    // The focused control takes Enter before the check above sees it: while the focus is still where the picker's
    // opening put it, a new Enter press closes the picker instead of pressing that control (#27162).
    if enter_on_opening_focus(ui.ctx()) && !held {
        crate::input::gradient_enter::close(app, ui.ctx());
        return;
    }
    if held {
        drop_repeat_activation(ui.ctx());
    }
    let mut open = true;
    crate::panels::preset_browser::gradient_picker_at(app, ui, egui::pos2(at[0], at[1]), &mut open, &crate::panels::preset_browser::GradientPickerFor::Tool);
    if !open {
        app.gradient.enter_picker = None;
    }
}
