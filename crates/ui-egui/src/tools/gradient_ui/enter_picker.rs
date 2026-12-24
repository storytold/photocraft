//! #17545: Enter with the Gradient tool opens the gradient preset picker at the pointer; Enter again closes it.

use egui::{Key, Modifiers};

use crate::PhotocraftApp;
use crate::state::Tool;

/// Where the Enter-opened picker is, in screen points; `None` while it is closed.
#[cfg(test)]
pub(crate) fn opened_at(app: &PhotocraftApp) -> Option<egui::Pos2> {
    app.gradient.enter_picker.map(|at| egui::pos2(at[0], at[1]))
}

/// Opens the Enter picker at the pointer (or the canvas centre). Closing is `gradient_enter::handle`'s job.
pub(crate) fn toggle(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let at = ctx.pointer_hover_pos().or_else(|| ctx.input(|i| i.pointer.latest_pos())).unwrap_or_else(|| app.last_canvas_rect.center());
    app.gradient.enter_picker = Some([at.x, at.y]);
}

/// Draws the Enter-opened picker while it is open; another tool, or a close from the picker, clears it.
pub(crate) fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let Some(at) = app.gradient.enter_picker else { return };
    if app.ui.tool != Tool::Gradient {
        app.gradient.enter_picker = None;
        return;
    }
    // Enter closes without selecting a preset (same-frame open already consumed Enter in `handle`).
    if ui.input(|i| i.modifiers.is_none() && i.key_pressed(Key::Enter)) {
        let _ = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        app.gradient.enter_picker = None;
        return;
    }
    let mut open = true;
    crate::panels::preset_browser::gradient_picker_at(app, ui, egui::pos2(at[0], at[1]), &mut open, &crate::panels::preset_browser::GradientPickerFor::Tool);
    if !open {
        app.gradient.enter_picker = None;
    }
}
