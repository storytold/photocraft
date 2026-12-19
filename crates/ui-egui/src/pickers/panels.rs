//! Incremental entry points into the shared asset browser.

use crate::PhotocraftApp;

/// Render the gradients panel with the shared asset-browser foundation.
pub(crate) fn gradients_panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    crate::pickers::adapters::gradients::gradients_panel(app, ui);
}

/// Paint a gradient preview using the gradient adapter's domain painter.
pub(crate) fn paint_gradient(ui: &egui::Ui, rect: egui::Rect, stops: &[(f32, [f32; 4])]) {
    crate::pickers::adapters::gradients::paint_gradient(ui, rect, stops);
}
