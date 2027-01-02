//! A preset panel alone, for tests that look at nothing else: drawing the whole window around it is most of what such a
//! test costs.

use egui::{Vec2, vec2};
use egui_kittest::Harness;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;

/// A preset panel's body.
type Panel = fn(&mut PhotocraftApp, &mut egui::Ui);

/// Wide enough for one column of Tool Presets, with room below a short list.
pub(super) const SIZE: Vec2 = vec2(360.0, 560.0);

/// `panel` filling a `size` window, with the hosted dialogs over it and the app's own key handling.
pub(super) fn panel_only(app: Box<PhotocraftApp>, size: Vec2, panel: Panel) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(size).with_step_dt(1.0 / 60.0).with_max_steps(64).build_app(
        move |ui, app| {
            egui::CentralPanel::default().show(ui, |ui| panel(app, ui));
            crate::dialogs::run(app, ui);
        },
        app,
    );
    h.run_steps(6);
    h
}

/// The hosted dialogs alone.
pub(super) fn dialogs_only(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    panel_only(app, vec2(900.0, 700.0), |_, _| {})
}
