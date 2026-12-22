//! #27227: dragging Box Blur's Radius slider sets whole pixels, so the value OK sends is the number the
//! field shows. The slider used to keep a fraction (6.687 shown as 7), and the filter then blurred
//! with the truncated radius.

use craft::ui::dialog::DialogId;
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use serde_json::json;

use crate::PhotocraftApp;
use crate::new_layer_ui::testing::{fields, top};

const BOX_BLUR: &str = "filter.blur.boxBlur";

fn dialog() -> (Harness<'static, Box<PhotocraftApp>>, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 64, "height": 64})).expect("a document");
    app.sync_views();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, BOX_BLUR, json!({})).expect("the command opens its dialog");
    let id = top(&app);
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(900.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    (h, id)
}

fn radius_field<'a>(h: &'a Harness<'static, Box<PhotocraftApp>>) -> egui_kittest::Node<'a> {
    h.get_by_role_and_label(Role::SpinButton, "Radius")
}

/// Drags the Radius slider to `along` of its track, as a person would.
fn drag_radius_slider(h: &mut Harness<'static, Box<PhotocraftApp>>, along: f32) {
    let row = radius_field(h).rect();
    let track = h
        .query_all_by_role(Role::Slider)
        .find(|n| (n.rect().center().y - row.center().y).abs() < 8.0)
        .expect("the Radius row draws its slider")
        .rect();
    let point = egui::pos2(track.left() + 1.0 + (track.width() - 2.0) * along, track.center().y);
    h.hover_at(point);
    h.run_steps(1);
    h.drag_at(point);
    h.run_steps(1);
    h.drop_at(point);
    h.run_steps(3);
}

#[test]
fn box_blur_radius_is_whole_pixels_after_slider_drag() {
    let (mut h, id) = dialog();
    for along in [0.25, 0.1, 0.5, 0.73] {
        drag_radius_slider(&mut h, along);
        let kept = fields(h.state(), id).number("radius").expect("the Radius row holds a number");
        let shown = radius_field(&h).accesskit_node().numeric_value().expect("the Radius field shows a number");
        assert_eq!(kept.fract(), 0.0, "a drag to {along} keeps a whole radius: {kept}");
        assert_eq!(kept, shown, "the value OK sends is the number the field shows");
        assert!((1.0..=2000.0).contains(&kept), "the radius stays in 1 to 2000: {kept}");
    }
}
