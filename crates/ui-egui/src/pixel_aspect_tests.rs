//! View › Pixel Aspect Ratio (#2594): with correction on, the canvas shows each document pixel
//! that many times wider, and the pointer still lands on the pixel drawn under it.

use egui::{Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::active_view;
use crate::state::Tool;

/// View › Pixel Aspect Ratio › Delete Pixel Aspect Ratio…, compiled with these tests.
#[path = "view_delete_pixel_aspect_ratio_tests.rs"]
mod view_delete_pixel_aspect_ratio_tests;

fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100, "background": "transparent"})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#000000"})).unwrap();
    app.ui.tool = Tool::Pencil;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.run("tools.setBrush", json!({"brush": {"size": 1, "smoothing": {"amount": 0.0}}})).unwrap();
    app.sync_views();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1200.0, 800.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            let ctx = ui.ctx().clone();
            if !ctx.fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

fn menu(h: &mut Harness<'static, Box<PhotocraftApp>>, id: &str, params: serde_json::Value) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, id, params).unwrap();
    h.run_steps(3);
}

fn click(h: &mut Harness<'static, Box<PhotocraftApp>>, pos: Pos2) {
    h.event(egui::Event::PointerMoved(pos));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
}

fn alpha(h: &Harness<'static, Box<PhotocraftApp>>, x: i32, y: i32) -> f32 {
    let st = h.state().session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)[3]
}

#[test]
fn a_click_paints_the_pixel_drawn_under_the_pointer() {
    let mut h = harness();
    menu(&mut h, "view.pixelAspectRatio.anamorphic2To1", json!({}));
    let view = active_view(h.state()).expect("the canvas showed a view");
    let at = view.to_screen(craft::behavior::kurbo::Point::new(120.5, 30.5));
    click(&mut h, at);
    assert_eq!(alpha(&h, 120, 30), 1.0, "painted under the pointer");
    // A square mapping of the same screen point is a different pixel, left blank.
    let square = view.aspect(1.0).to_doc(at);
    let (sx, sy) = (square.x.floor() as i32, square.y.floor() as i32);
    assert_ne!((sx, sy), (120, 30));
    assert_eq!(alpha(&h, sx, sy), 0.0);
}

/// #32407: every view keeps the top-left corner of the image's bounds on the screen, and Square brings the first view back.
#[test]
fn a_ratio_keeps_the_top_left_corner_on_the_screen() {
    let corner = |h: &Harness<'static, Box<PhotocraftApp>>| {
        let view = active_view(h.state()).expect("the canvas showed a view");
        let corners = [(0.0, 0.0), (200.0, 0.0), (0.0, 100.0), (200.0, 100.0)].map(|corner| view.to_screen(corner.into()));
        corners.into_iter().reduce(|a, b| a.min(b)).unwrap()
    };
    // The view's zoom, turn and mirroring; at 10 the image is wider than the canvas.
    for (zoom, rotation, flip) in [(1.0, 0.0, false), (10.0, 0.0, false), (1.0, 0.0, true), (1.0, 90.0, false)] {
        let mut h = harness();
        let app = h.state_mut();
        (app.ui.views[0].zoom, app.ui.views[0].rotation, app.ui.views[0].flip_horizontal) = (zoom, rotation, flip);
        h.run_steps(3);
        let (first, center) = (corner(&h), active_view(h.state()).unwrap().center);
        for (id, params) in [
            ("view.pixelAspectRatio.anamorphic2To1", json!({})),
            ("view.pixelAspectRatio.custom", json!({"name": "Half", "ratio": 0.5})),
            ("view.pixelAspectRatio.square", json!({})),
        ] {
            menu(&mut h, id, params);
            let moved = (corner(&h) - first).length();
            assert!(moved < 1.0, "zoom {zoom}, turn {rotation}, mirrored {flip}: {id} moved the corner by {moved}");
        }
        assert!((active_view(h.state()).unwrap().center - center).length() < 1.0, "Square shows the first place again");
    }
}

/// The ratio is app-wide, so a document's other view keeps its corner too (#32407).
#[test]
fn a_ratio_keeps_the_corner_in_a_documents_other_view() {
    let mut h = harness();
    let app = h.state_mut();
    let front = crate::canvas::document_windows::active_key(app).unwrap();
    let other = crate::state::ViewKey { view: front.view + 1, ..front };
    let view = app.ui.views[0].clone();
    let left = view.center[0];
    app.ui.extra_views.insert(other, view);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "view.pixelAspectRatio.anamorphic2To1", json!({})).unwrap();
    let after = h.state().ui.extra_views.get(other).unwrap().center[0];
    assert!((after * 2.0 - left).abs() < 0.5, "the left edge is as far from the middle as before: {left}, then {after} at twice the width");
}

/// A new document's ratio is app-wide too: the documents open behind it keep their corner (#32407).
#[test]
fn a_new_documents_ratio_keeps_the_corner_of_the_others() {
    let mut h = harness();
    let left = h.state().ui.views[0].center[0];
    let mut options = craft::ui::patterns::form_dialogs::DocumentOptions::default();
    options.pixel_aspect = "anamorphic2To1".into();
    crate::dialogs::new_doc_ui::create(h.state_mut(), &options);
    assert_eq!(h.state().session.active_index(), Some(1), "the new document is in front");
    let after = h.state().ui.views[0].center[0];
    assert!((after * 2.0 - left).abs() < 0.5, "the left edge is as far from the middle as before: {left}, then {after} at twice the width");
}
