//! #17545: Enter with the Gradient tool opens the gradient preset picker at the pointer; Enter again closes it.

use crate::PhotocraftApp;
use crate::state::Tool;

/// Where the Enter-opened picker is, in screen points; `None` while it is closed.
pub(crate) fn opened_at(app: &PhotocraftApp) -> Option<egui::Pos2> {
    app.gradient.enter_picker.map(|at| egui::pos2(at[0], at[1]))
}

/// Toggles the Enter-opened picker: closes it when open, else opens it at the pointer (or the canvas centre).
pub(crate) fn toggle(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if app.gradient.enter_picker.take().is_some() {
        return;
    }
    let at = ctx
        .pointer_hover_pos()
        .or_else(|| ctx.input(|i| i.pointer.latest_pos()))
        .unwrap_or_else(|| app.last_canvas_rect.center());
    app.gradient.enter_picker = Some([at.x, at.y]);
}

/// Draws the Enter-opened picker while it is open; another tool, or a close from the picker, clears it.
pub(crate) fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let Some(at) = app.gradient.enter_picker else { return };
    if app.ui.tool != Tool::Gradient {
        app.gradient.enter_picker = None;
        return;
    }
    let mut open = true;
    crate::panels::preset_browser::gradient_picker_at(app, ui, egui::pos2(at[0], at[1]), &mut open);
    if !open {
        app.gradient.enter_picker = None;
    }
}
