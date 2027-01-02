//! #19621: in Free Transform, a flip after a 90° rotation mirrors the box as it lies on screen, not
//! along the layer's own axes. Measured on a 300 × 200 layer at 100,100: Rotate 90° Clockwise, then
//! Flip Vertical puts the layer's top-left corner at the bottom right of the turned box and reads
//! angle −90, W 100 %, H −100 %; one more Rotate 90° Clockwise reads angle 0, H −100 %.

use craft::behavior::geometry::quad::BoxState;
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

/// A flip in the turned box of a smart object placed at an angle does to the layer what the same command does without a
/// box: it mirrors it across the document's axis, so its lean changes side. One Undo takes the flip back.
#[test]
fn a_flip_in_a_freely_turned_box_matches_the_flip_without_a_box() {
    let turned = || {
        let mut app = document();
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        app.run("edit.transform", json!({"rotate": 30})).unwrap();
        app
    };
    let placed = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        match &st.doc.layer(st.active_layer.unwrap()).unwrap().content {
            photocraft_doc::LayerContent::Smart(smart) => smart.transform.m,
            _ => panic!("not a smart object"),
        }
    };
    let close = |a: [f64; 6], b: [f64; 6]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6);
    for flip in ["edit.transform.flipHorizontal", "edit.transform.flipVertical"] {
        let (mut boxed, mut plain) = (turned(), turned());
        menu(&mut boxed, "edit.freeTransform");
        let opened = top_left(&boxed);
        menu(&mut boxed, flip);
        let flipped = top_left(&boxed);
        menu(&mut boxed, "edit.undo");
        assert_eq!(top_left(&boxed), opened, "{flip}: one Undo takes it back");
        menu(&mut boxed, "edit.redo");
        assert_eq!(top_left(&boxed), flipped, "{flip}: and Redo repeats it");
        crate::transform_tool::commit(&mut boxed);
        menu(&mut plain, flip);
        let (boxed, plain) = (placed(&boxed), placed(&plain));
        assert!(close(boxed, plain), "{flip}: {boxed:?} with a box, {plain:?} without");
    }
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

/// The box's corners after Flip Vertical from the menu, and after the same flip along the box's
/// own axes, both on a box turned a quarter clockwise and then put through `shape`.
fn menu_and_box_axis_flip(shape: impl Fn(&mut BoxState)) -> ([[f64; 2]; 4], [[f64; 2]; 4]) {
    use craft::draw::ui::transform::{TransformEdit, TransformPreset};
    let corners = |app: &PhotocraftApp| app.ui.transform.as_ref().expect("a box is open").session.quad().map(|p| [p.x, p.y]);
    let shaped = || {
        let mut app = app();
        menu(&mut app, "edit.transform.rotate90Cw");
        app.ui.transform.as_mut().expect("a box is open").edit_box(&shape);
        app
    };
    let (mut by_menu, mut by_axis) = (shaped(), shaped());
    menu(&mut by_menu, "edit.transform.flipVertical");
    let now = by_axis.nudge_bundle.now;
    let _ = by_axis.ui.transform.as_mut().expect("a box is open").session.apply(TransformEdit::Preset(TransformPreset::FlipVertical), now);
    (corners(&by_menu), corners(&by_axis))
}

/// #20787: a skewed box whose top edge is upright but whose side edge is not level keeps the
/// box-axis flip, while a plain quarter turn still mirrors on screen.
#[test]
fn a_skewed_box_with_an_upright_top_edge_keeps_the_box_axis_flip() {
    let (menu, axis) = menu_and_box_axis_flip(|_| {});
    assert_ne!(menu, axis, "a plain quarter turn swaps the flip");
    // Slide the far side down: the top and bottom edges stay upright, the side edges slant.
    let (menu, axis) = menu_and_box_axis_flip(|b| {
        b.quad[2].y += 40.0;
        b.quad[3].y += 40.0;
    });
    assert_eq!(menu, axis, "a skewed box flips along its own axes");
    // Distort only the corner opposite the first: edges 0→1 and 0→3 keep the quarter turn, the
    // edges into corner 2 slant.
    let (menu, axis) = menu_and_box_axis_flip(|b| b.quad[2].y += 40.0);
    assert_eq!(menu, axis, "a box distorted at the opposite corner flips along its own axes");
}
