//! #19621: in Free Transform, a flip after a 90° rotation mirrors the box as it lies on screen, not
//! along the layer's own axes. Measured on a 300 × 200 layer at 100,100: Rotate 90° Clockwise, then
//! Flip Vertical puts the layer's top-left corner at the bottom right of the turned box and reads
//! angle −90, W 100 %, H −100 %; one more Rotate 90° Clockwise reads angle 0, H −100 %.

use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;

/// A 500 × 400 document with a red 300 × 200 block at 100,100 on its own layer, Free Transform open.
fn app() -> Box<PhotocraftApp> {
    let mut app = document();
    menu(&mut app, "edit.freeTransform");
    app
}

/// [`app`]'s document, before Free Transform opens.
fn document() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 500, "height": 400, "background": "white"})).unwrap();
    app.sync_views();
    let paint = LayerId(app.run("layer.new.layer", json!({"name": "Paint"})).unwrap()["layer"].as_u64().unwrap());
    app.run("layer.select", json!({"layer": paint.0})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 300, "height": 200})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app
}

fn menu(app: &mut PhotocraftApp, id: &str) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, json!({})).unwrap_or_else(|e| panic!("{id}: {e}"));
}

/// Where the layer's top-left corner (the box's first corner) lies now.
fn top_left(app: &PhotocraftApp) -> [f64; 2] {
    let p = app.ui.transform.as_ref().expect("a box is open").session.quad()[0];
    [p.x, p.y]
}

/// The options bar's W, H and angle.
fn readout(app: &PhotocraftApp) -> (f64, f64, f64) {
    let s = &app.ui.transform.as_ref().expect("a box is open").session;
    let p = s.state().parts(s.rect(), s.skew_v());
    (p.w, p.h, p.angle)
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

/// After a quarter turn either way, Flip Vertical swaps the corner's top and bottom on screen and
/// keeps its left and right; Flip Horizontal does the opposite.
#[test]
fn a_flip_after_a_quarter_turn_mirrors_the_box_on_screen() {
    for turn in ["edit.transform.rotate90Cw", "edit.transform.rotate90Ccw"] {
        for (flip, vertical) in [("edit.transform.flipVertical", true), ("edit.transform.flipHorizontal", false)] {
            let mut app = app();
            menu(&mut app, turn);
            let before = top_left(&app);
            menu(&mut app, flip);
            let after = top_left(&app);
            let (same_x, same_y) = (near(after[0], before[0]), near(after[1], before[1]));
            assert_eq!((same_x, same_y), (vertical, !vertical), "{turn} then {flip}: the corner went from {before:?} to {after:?}");
        }
    }
}

/// Rotate 90° Clockwise, then Flip Vertical reads as the opposite turn with H mirrored, and one
/// more Rotate 90° Clockwise brings the angle back to 0 with H still mirrored.
#[test]
fn flip_vertical_after_a_clockwise_turn_reads_as_the_opposite_turn() {
    let mut app = app();
    menu(&mut app, "edit.transform.rotate90Cw");
    let (_, _, turned) = readout(&app);
    menu(&mut app, "edit.transform.flipVertical");
    let (w, h, angle) = readout(&app);
    assert!(w > 0.0 && h < 0.0, "H mirrored, not W: W {w}, H {h}");
    assert!(near(angle, -turned), "the angle reads the other way: {turned} before, {angle} after");
    menu(&mut app, "edit.transform.rotate90Cw");
    let (w, h, angle) = readout(&app);
    assert!(w > 0.0 && h < 0.0 && near(angle, 0.0), "W {w}, H {h}, angle {angle}");
}

/// On an unrotated box the flips keep mirroring along the box's own axes.
#[test]
fn a_flip_on_an_unrotated_box_is_unchanged() {
    for (flip, vertical) in [("edit.transform.flipVertical", true), ("edit.transform.flipHorizontal", false)] {
        let mut app = app();
        let before = top_left(&app);
        menu(&mut app, flip);
        let after = top_left(&app);
        assert_eq!((near(after[0], before[0]), near(after[1], before[1])), (vertical, !vertical), "{flip}: {before:?} to {after:?}");
    }
}

/// The box's own right-click menu, drawn on the canvas and picked by its label, mirrors a turned box
/// on screen too: its flips reach the session through the canvas pass, not the menu commands.
#[test]
fn the_right_click_menus_flips_mirror_the_box_on_screen() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable as _;
    for (label, vertical) in [("Flip Vertical", true), ("Flip Horizontal", false)] {
        let mut h = canvas(document());
        let ctx = h.ctx.clone();
        for id in ["edit.freeTransform", "edit.transform.rotate90Cw"] {
            crate::menus::invoke(h.state_mut(), &ctx, id, json!({})).unwrap_or_else(|e| panic!("{id}: {e}"));
            h.run_steps(4);
        }
        let before = top_left(h.state());
        // The block's centre, which the quarter turn keeps.
        let (request, _reply) = crate::control::ControlRequest::new(
            "ui.pointer",
            json!({"button": "secondary", "events": [{"kind": "down", "x": 250, "y": 200}, {"kind": "up", "x": 250, "y": 200}]}),
        );
        assert!(matches!(crate::control::handle(h.state_mut(), &ctx, &request), crate::control::Reply::Done(v) if v["ok"] == true));
        h.run_steps(4);
        h.get_by_role_and_label(Role::MenuItem, label).click();
        h.run_steps(4);
        let after = top_left(h.state());
        assert_eq!((near(after[0], before[0]), near(after[1], before[1])), (vertical, !vertical), "{label}: {before:?} to {after:?}");
    }
}

/// `app` in a window that runs the canvas pass each frame, the document at 100 % around its centre.
fn canvas(app: Box<PhotocraftApp>) -> egui_kittest::Harness<'static, Box<PhotocraftApp>> {
    use crate::app::framework::BuildApp as _;
    let mut h = egui_kittest::Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1000.0, 700.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    let v = &mut h.state_mut().ui.views[0];
    v.zoom = 1.0;
    v.center = [250.0, 200.0];
    v.clear_pending();
    h.run_steps(2);
    h
}
