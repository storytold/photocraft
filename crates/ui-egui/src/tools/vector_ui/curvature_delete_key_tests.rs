//! #12695: with the Curvature Pen and a finished path, ⌫/Delete on the selected anchor removes it,
//! and with no anchor selected deletes the Work Path, as the Pen does (#5702); never the layer.

use egui::Modifiers;
use photocraft_doc::vector::Path;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

/// 800 x 600 on white, pixel layer Red active, and a Work Path drawn with the Curvature Pen
/// through (100,300), (250,150), (400,300), ended with Esc.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.sync_views();
    app.run("layer.new.layer", json!({"name": "Red"})).unwrap();
    app.ui.tool = Tool::CurvaturePen;
    app.ui.tool_options.vector_mode = craft::draw::ui::VectorMode::Path;
    for p in [[100.0, 300.0], [250.0, 150.0], [400.0, 300.0]] {
        click(&mut app, p);
    }
    press(&mut app, egui::Key::Escape);
    assert!(app.ui.pen.is_none(), "Esc ended the path");
    assert_eq!(work(&app).map(|p| anchors(&p).len()), Some(3), "the Work Path has the three anchors");
    app
}

fn work(app: &PhotocraftApp) -> Option<Path> {
    app.session.active().unwrap().doc.work_path.clone()
}

fn layer_names(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().doc.layers.iter().map(|l| l.name.clone()).collect()
}

fn click(app: &mut PhotocraftApp, at: [f64; 2]) {
    testing::click(app, at, Modifiers::NONE);
}

/// A key through the app's frame, as the canvas gets it: the overlay's session keys first, then
/// the app's key route.
fn press(app: &mut PhotocraftApp, key: egui::Key) {
    testing::key(app, key, Modifiers::NONE);
}

fn anchors(path: &Path) -> Vec<[f64; 2]> {
    path.subpaths.iter().flat_map(|sp| sp.knots.iter().map(|k| [k.anchor.x, k.anchor.y])).collect()
}

#[test]
fn delete_on_the_selected_anchor_removes_it_not_the_layer() {
    for key in [egui::Key::Delete, egui::Key::Backspace] {
        let mut app = app();
        let names = layer_names(&app);
        click(&mut app, [400.0, 300.0]);
        assert_eq!(app.ui.direct_selection.anchors, vec![[0, 2]], "{key:?}: the click selects the anchor");
        let n = app.session.active().unwrap().history.past_len();
        press(&mut app, key);
        assert_eq!(layer_names(&app), names, "{key:?}: every layer is still there");
        assert_eq!(work(&app).map(|p| anchors(&p)), Some(vec![[100.0, 300.0], [250.0, 150.0]]), "{key:?}: two anchors are left");
        let st = app.session.active().unwrap();
        assert_eq!((st.history.past_len(), st.history.undo_label()), (n + 1, Some("Delete Anchor Point")), "{key:?}: one step");
    }
}

/// #33124: the anchor a click on a segment just added is selected, but the keyboard is not on it. Its curve comes
/// back: a closed path stays closed, an open one in one piece, with the handles it had.
#[test]
fn delete_right_after_adding_an_anchor_brings_the_old_curve_back() {
    for closed in [true, false] {
        let mut app = app();
        if closed {
            app.run("path.delete", json!({"name": "work"})).unwrap();
            for p in [[200.0, 200.0], [400.0, 200.0], [400.0, 400.0], [200.0, 400.0], [200.0, 200.0]] {
                click(&mut app, p);
            }
        }
        let before = work(&app).unwrap();
        assert_eq!(before.subpaths[0].closed, closed);
        // The middle of the segment leaving the second anchor, on the curve.
        let [a, b] = [before.subpaths[0].knots[1], before.subpaths[0].knots[2]];
        let mid = |a: f64, c: f64, d: f64, b: f64| (a + 3.0 * c + 3.0 * d + b) / 8.0;
        let at = [mid(a.anchor.x, a.out_ctrl.x, b.in_ctrl.x, b.anchor.x), mid(a.anchor.y, a.out_ctrl.y, b.in_ctrl.y, b.anchor.y)];
        click(&mut app, at);
        assert_eq!(anchors(&work(&app).unwrap()).len(), anchors(&before).len() + 1, "closed {closed}: the click adds an anchor");
        let n = app.session.active().unwrap().history.past_len();
        press(&mut app, egui::Key::Delete);
        assert_eq!(work(&app).as_ref(), Some(&before), "closed {closed}: the old curve is back");
        let st = app.session.active().unwrap();
        assert_eq!((st.history.past_len(), st.history.undo_label()), (n + 1, Some("Delete Anchor Point")), "closed {closed}: one step");
    }
}

/// With every anchor of the active shape layer's path selected, Delete deletes the layer in one step, as it did
/// before; one anchor after another would leave a shape of one anchor and an error.
#[test]
fn delete_with_every_anchor_of_the_active_shape_layer_selected_deletes_the_layer() {
    for key in [egui::Key::Delete, egui::Key::Backspace] {
        let mut app = app();
        crate::vector_ui::make_shape(&mut app).unwrap();
        let shape = app.session.active().unwrap().active_layer.unwrap();
        assert!(
            matches!(app.session.active().unwrap().doc.layer(shape).unwrap().content, photocraft_doc::LayerContent::Shape(_)),
            "{key:?}: a shape layer is active"
        );
        // A marquee around all three anchors.
        testing::press(&mut app, [50.0, 100.0], Modifiers::COMMAND);
        testing::move_to(&mut app, [450.0, 350.0], Modifiers::COMMAND);
        testing::release(&mut app, [450.0, 350.0], Modifiers::COMMAND);
        assert_eq!(app.ui.direct_selection.anchors.len(), 3, "{key:?}: the marquee selects every anchor");
        let n = app.session.active().unwrap().history.past_len();
        press(&mut app, key);
        let st = app.session.active().unwrap();
        assert!(st.doc.layer(shape).is_none(), "{key:?}: the shape layer is deleted");
        assert!(!app.ui.status_error, "{key:?}: no error: {}", app.ui.status);
        assert_eq!(st.history.past_len(), n + 1, "{key:?}: one step");
    }
}

/// The same with the keyboard on the path overlay (a click on an anchor gives it): ⌘A selects every anchor and the
/// overlay's own Delete deletes the layer or the Work Path whole, with no error and no one-anchor path left.
#[test]
fn overlay_delete_with_every_anchor_selected_deletes_the_path_whole() {
    for shape in [true, false] {
        let mut app = app();
        let layer = shape.then(|| {
            crate::vector_ui::make_shape(&mut app).unwrap();
            app.session.active().unwrap().active_layer.unwrap()
        });
        click(&mut app, [400.0, 300.0]);
        testing::key(&mut app, egui::Key::A, Modifiers::COMMAND);
        assert_eq!(app.ui.direct_selection.anchors.len(), 3, "shape {shape}: ⌘A selects every anchor");
        let n = app.session.active().unwrap().history.past_len();
        press(&mut app, egui::Key::Delete);
        let st = app.session.active().unwrap();
        assert!(!app.ui.status_error, "shape {shape}: no error: {}", app.ui.status);
        match layer {
            Some(layer) => assert!(st.doc.layer(layer).is_none(), "the shape layer is deleted"),
            None => assert!(st.doc.work_path.is_none(), "the Work Path is deleted"),
        }
        assert_eq!(st.history.past_len(), n + 1, "shape {shape}: one step");
    }
}

/// A pixel selection does not turn the overlay's whole-shape Delete into Clear, which a shape layer refuses: the
/// shape layer goes, by its own ID, and the other layers stay.
#[test]
fn overlay_delete_of_every_anchor_with_a_pixel_selection_deletes_only_the_shape_layer() {
    let mut app = app();
    crate::vector_ui::make_shape(&mut app).unwrap();
    let shape = app.session.active().unwrap().active_layer.unwrap();
    let others = layer_names(&app).len() - 1;
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 100, "height": 100})).unwrap();
    click(&mut app, [400.0, 300.0]);
    testing::key(&mut app, egui::Key::A, Modifiers::COMMAND);
    assert_eq!(app.ui.direct_selection.anchors.len(), 3, "⌘A selects every anchor");
    assert!(app.session.active().unwrap().doc.selection.is_some(), "a pixel selection exists");
    press(&mut app, egui::Key::Delete);
    let st = app.session.active().unwrap();
    assert!(!app.ui.status_error, "no error: {}", app.ui.status);
    assert!(st.doc.layer(shape).is_none(), "the shape layer is deleted");
    assert_eq!(layer_names(&app).len(), others, "no other layer goes");
}

/// The app's key route, with the keyboard off the overlay after a Ctrl marquee: a pixel selection does not turn the
/// whole-shape Delete into Clear, which a shape layer refuses. The shape layer goes by its own ID.
#[test]
fn key_delete_of_every_anchor_with_a_pixel_selection_deletes_only_the_shape_layer() {
    let mut app = app();
    crate::vector_ui::make_shape(&mut app).unwrap();
    let shape = app.session.active().unwrap().active_layer.unwrap();
    let others = layer_names(&app).len() - 1;
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 100, "height": 100})).unwrap();
    testing::press(&mut app, [50.0, 100.0], Modifiers::COMMAND);
    testing::move_to(&mut app, [450.0, 350.0], Modifiers::COMMAND);
    testing::release(&mut app, [450.0, 350.0], Modifiers::COMMAND);
    assert_eq!(app.ui.direct_selection.anchors.len(), 3, "the marquee selects every anchor");
    assert!(app.session.active().unwrap().doc.selection.is_some(), "a pixel selection exists");
    press(&mut app, egui::Key::Delete);
    let st = app.session.active().unwrap();
    assert!(!app.ui.status_error, "no error: {}", app.ui.status);
    assert!(st.doc.layer(shape).is_none(), "the shape layer is deleted");
    assert_eq!(layer_names(&app).len(), others, "no other layer goes");
}

#[test]
fn without_a_selected_anchor_delete_removes_the_work_path_not_the_layer() {
    for key in [egui::Key::Delete, egui::Key::Backspace] {
        let mut app = app();
        assert!(app.ui.direct_selection.anchors.is_empty(), "{key:?}: no anchor selected");
        let names = layer_names(&app);
        press(&mut app, key);
        assert_eq!(layer_names(&app), names, "{key:?}: every layer is still there");
        assert!(work(&app).is_none(), "{key:?}: the Work Path is deleted, as with the Pen");
    }
}
