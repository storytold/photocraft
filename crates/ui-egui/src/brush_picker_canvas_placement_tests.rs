//! #25075: the picker a right-click on the canvas opens sits 8 points right of the pointer with its top at the pointer,
//! and moves up only as far as it needs to stay on screen.

use crate::app::framework::BuildApp as _;
use egui::accesskit::Role;
use egui::{Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = Tool::Brush;
    app.sync_views();
    let mut h = Harness::builder().with_size(vec2(1200.0, 900.0)).with_step_dt(1.0 / 60.0).with_context(app.ctx().clone()).build_app(
        |ui, app: &mut PhotocraftApp| {
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(12);
    h
}

fn open_at(h: &mut Harness<'static, Box<PhotocraftApp>>, at: egui::Pos2) -> Rect {
    crate::brush_picker::close(h.state_mut());
    h.run_steps(2);
    crate::brush_picker::open(h.state_mut(), [at.x, at.y]);
    h.run_steps(12);
    h.get_all_by_role(Role::Dialog).next().expect("the picker popover").rect()
}

#[test]
fn the_canvas_picker_sits_right_of_the_pointer_at_its_height() {
    let mut h = harness();
    let at = h.state().last_canvas_rect.min + vec2(40.0, 30.0);
    let pop = open_at(&mut h, at);
    assert!((pop.min.x - (at.x + 8.0)).abs() < 1.0, "8 points right of the pointer: {pop:?} for {at:?}");
    // Where the whole window's height is taken the top is clamped; the fitting case is the library's test.
    assert!((pop.min.y - at.y).abs() < 1.0 || pop.height() >= 890.0, "its top is at the pointer: {pop:?} for {at:?}");
}

#[test]
fn the_canvas_picker_near_the_bottom_moves_up_only_as_needed_beside_the_pointer() {
    let mut h = harness();
    let bottom = h.state().last_canvas_rect.max.y;
    let top = h.state().last_canvas_rect.min + vec2(40.0, 30.0);
    let first = open_at(&mut h, top);
    let at = egui::pos2(first.min.x, bottom - first.height() / 2.0);
    let pop = open_at(&mut h, at);
    assert!(pop.max.y <= 900.0 + 1.0, "its bottom is on screen: {pop:?}");
    assert!(pop.max.y >= 900.0 - 24.0 && pop.min.y >= 0.0, "it moved up only as far as needed: {pop:?}");
    assert!(pop.min.y < at.y && pop.max.y > at.y, "it moved up and the pointer stays beside it: {pop:?} for {at:?}");
    assert!(!pop.contains(at), "the pointer is not under it: {pop:?} for {at:?}");
}
