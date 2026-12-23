//! #16344: the style preview under the Layer Style dialog's buttons is a framed square of about 50 points, as before
//! the port, not a tiny square in which the effect being edited cannot be judged.

use craft::imaging::layer_style::EffectKind;
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;

use super::tests::app_with_layer;
use super::{open, take};
use crate::PhotocraftApp;

/// The Layer Style dialog open on a Color Overlay over a new pixel layer, in a 1500 x 950 point window at `scale`
/// pixels per point.
fn color_overlay_at(scale: f32) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = app_with_layer(32);
    open(&mut app, Some(EffectKind::ColorOverlay.key())).expect("the Layer Style dialog opens");
    let mut h = Harness::builder().with_size(vec2(1500.0, 950.0)).with_pixels_per_point(scale).with_context(app.ctx().clone()).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            app.framework.dialogs.run(ui);
            take(app, ui.ctx());
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(10);
    h
}

/// Done when: the preview shows at its earlier size, a swatch of about 50 points in a framed area, under the Preview
/// checkbox; the dialog is laid out and the preview's rect is at least 48 points wide.
#[test]
fn the_preview_under_the_preview_checkbox_is_a_large_framed_square() {
    for scale in [1.0, 1.25, 2.0] {
        let h = color_overlay_at(scale);
        let dialog = h.get_by_role_and_label(Role::Dialog, "Layer Style");
        let window = dialog.rect();
        let ok = dialog.get_by_role_and_label(Role::Button, "OK").rect();
        let preview = dialog.get_by_role_and_label(Role::CheckBox, "Preview").rect();
        let swatch = dialog.get_by_role_and_label(Role::Image, "Layer Style").rect();

        assert!(swatch.width() >= 48.0, "the preview is only {:.1} points wide at {scale}x: {swatch:?}", swatch.width());
        assert!((swatch.height() - swatch.width()).abs() <= 1.0, "the preview stays square at {scale}x: {swatch:?}");
        assert!(swatch.width() > 2.0 * ok.height(), "the preview is larger than a colour swatch at {scale}x: {swatch:?}, OK {ok:?}");
        assert!(swatch.top() >= preview.bottom(), "the preview stands under its checkbox at {scale}x: {swatch:?}, Preview {preview:?}");
        assert!(window.contains_rect(swatch), "the whole preview is inside the dialog at {scale}x: {swatch:?}, dialog {window:?}");
    }
}
