//! Incremental entry points into the shared asset browser.

use crate::PhotocraftApp;

pub(crate) fn gradients_panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    crate::pickers::adapters::gradients::gradients_panel(app, ui);
}

pub(crate) fn styles_panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    crate::pickers::adapters::styles::styles_panel(app, ui);
}

pub(crate) fn swatches_panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    crate::pickers::adapters::swatches::panel(app, ui);
}

pub(crate) fn patterns_panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    crate::pickers::adapters::patterns::patterns_panel(app, ui);
}

pub(crate) fn shapes_panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    crate::pickers::adapters::shapes::shapes_panel(app, ui);
}

pub(crate) fn paint_gradient(ui: &egui::Ui, rect: egui::Rect, stops: &[(f32, [f32; 4])]) {
    crate::pickers::adapters::gradients::paint_gradient(ui, rect, stops);
}
