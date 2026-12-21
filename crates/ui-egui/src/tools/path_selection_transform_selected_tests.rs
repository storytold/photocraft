//! #13288: Path Selection with one subpath of a saved path selected: Free Transform Path frames and transforms only
//! that subpath. Measured on the epic's document: the square A (100,300 to 300,500) selected beside the triangle B,
//! the box spans A, W 50 % (linked) and Enter scale A about its centre to 150,350 to 250,450, B stays, and History
//! holds one step "Transform Path". With no component selected the whole path transforms as before; Escape cancels
//! without a History step.

use craft::behavior::kurbo::Point;
use egui::{Key, Modifiers};
use photocraft_doc::vector::Path;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

/// 800 x 600 with the saved path "Path 1" (the square A and the triangle B) targeted, Path Selection on.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    let path = json!({"subpaths": [
        {"closed": true, "knots": [[100, 300], [300, 300], [300, 500], [100, 500]]},
        {"closed": true, "knots": [[400, 300], [600, 300], [500, 500]]}
    ]});
    app.run("path.set", json!({"name": "Path 1", "path": path})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::PathSelection;
    app.ui.selected_path = Some("Path 1".into());
    app
}

/// [`app`] with the square A selected as a component.
fn square_selected() -> Box<PhotocraftApp> {
    let mut app = app();
    crate::path_components::press(&mut app, [300.0, 300.0], false);
    assert!(crate::path_components::selected(&app).is_some(), "the square is selected");
    app
}

fn open_box(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "edit.freeTransform", json!({})).expect("the path is transformable");
    assert!(app.ui.transform.is_some(), "the box opened");
}

fn box_rect(app: &PhotocraftApp) -> [f64; 4] {
    app.ui.transform.as_ref().expect("a Free Transform is open").rect_array()
}

fn scale_box(app: &mut PhotocraftApp, k: f64) {
    app.ui.transform.as_mut().unwrap().edit_box(|b| *b = b.scaled_about_pivot(k, k));
}

fn path_1(app: &PhotocraftApp) -> Path {
    app.session.active().unwrap().doc.paths.iter().find(|p| p.name == "Path 1").unwrap().path.clone()
}

/// The anchors of subpath `sub`.
fn anchors(path: &Path, sub: usize) -> Vec<Point> {
    path.subpaths[sub].knots.iter().map(|k| Point::new(k.anchor.x, k.anchor.y)).collect()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn close(a: &[Point], b: &[[f64; 2]]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(p, q)| (p.x - q[0]).abs() < 1e-6 && (p.y - q[1]).abs() < 1e-6)
}

#[test]
fn the_box_frames_only_the_selected_subpath() {
    let mut app = square_selected();
    open_box(&mut app);
    assert_eq!(box_rect(&app), [100.0, 300.0, 300.0, 500.0], "the box spans A, not A and B");
}

#[test]
fn committing_scales_the_selected_subpath_and_leaves_the_others() {
    let mut app = square_selected();
    let (before, n) = (path_1(&app), steps(&app));
    open_box(&mut app);
    scale_box(&mut app, 0.5);
    crate::transform_tool::commit(&mut app);
    assert!(app.ui.transform.is_none(), "the box closed: {}", app.ui.status);
    let after = path_1(&app);
    assert!(close(&anchors(&after, 0), &[[150.0, 350.0], [250.0, 350.0], [250.0, 450.0], [150.0, 450.0]]), "A: {:?}", anchors(&after, 0));
    assert_eq!(anchors(&after, 1), anchors(&before, 1), "B did not move");
    assert_eq!(steps(&app), n + 1, "one History step");
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Transform Path"));
}

/// The transformed component stays selected after Enter, so a second Free Transform frames it alone, not the whole path.
#[test]
fn a_second_free_transform_frames_only_the_transformed_subpath() {
    let mut app = square_selected();
    open_box(&mut app);
    scale_box(&mut app, 0.5);
    crate::transform_tool::commit(&mut app);
    assert!(app.ui.transform.is_none(), "the box closed: {}", app.ui.status);
    assert!(crate::path_components::selected(&app).is_some(), "the square is still selected");
    open_box(&mut app);
    assert_eq!(box_rect(&app), [150.0, 350.0, 250.0, 450.0], "the second box frames the square alone");
}

#[test]
fn with_no_component_selected_the_whole_path_transforms() {
    let mut app = app();
    assert!(crate::path_components::selected(&app).is_none());
    let before = path_1(&app);
    open_box(&mut app);
    assert_eq!(box_rect(&app), [100.0, 300.0, 600.0, 500.0], "the box spans both subpaths");
    scale_box(&mut app, 0.5);
    crate::transform_tool::commit(&mut app);
    let after = path_1(&app);
    assert_ne!(anchors(&after, 0), anchors(&before, 0), "A moved");
    assert_ne!(anchors(&after, 1), anchors(&before, 1), "B moved too");
}

#[test]
fn escape_cancels_without_a_history_step() {
    let mut app = square_selected();
    let (before, n) = (path_1(&app), steps(&app));
    open_box(&mut app);
    scale_box(&mut app, 0.5);
    crate::canvas::testing::key(&mut app, Key::Escape, Modifiers::NONE);
    assert!(app.ui.transform.is_none(), "Esc cancels the transform");
    assert_eq!(path_1(&app), before);
    assert_eq!(steps(&app), n);
}

/// Two or more selected components were not measured: they keep the whole-path transform.
#[test]
fn two_selected_subpaths_keep_the_whole_path_transform() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    let path = json!({"subpaths": [
        {"closed": true, "knots": [[100, 300], [300, 300], [300, 500], [100, 500]]},
        {"closed": true, "knots": [[400, 300], [600, 300], [500, 500]]},
        {"closed": true, "knots": [[650, 300], [750, 300], [750, 400], [650, 400]]}
    ]});
    app.run("path.set", json!({"name": "Path 1", "path": path})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::PathSelection;
    app.ui.selected_path = Some("Path 1".into());
    crate::path_components::press(&mut app, [300.0, 300.0], false);
    crate::path_components::press(&mut app, [600.0, 300.0], true);
    let (_, _, heads) = crate::path_components::selected(&app).expect("two components are selected");
    assert_eq!(heads.len(), 2);
    open_box(&mut app);
    assert_eq!(box_rect(&app), [100.0, 300.0, 750.0, 500.0], "the box frames the whole path");
}

/// The box transforms the component it showed: a `path.set` while it is open that joins the triangle into the
/// square's component would otherwise make the commit transform it as well, which the preview never drew. The commit
/// is refused, the box stays open, and nothing is written.
#[test]
fn a_commit_refuses_when_the_path_changed_under_the_selected_component() {
    let mut app = square_selected();
    open_box(&mut app);
    let (before, n) = (path_1(&app), steps(&app));
    let joined = json!({"subpaths": [
        {"closed": true, "knots": [[100, 300], [300, 300], [300, 500], [100, 500]]},
        {"closed": true, "op": "join", "knots": [[400, 300], [600, 300], [500, 500]]}
    ]});
    app.run("path.set", json!({"name": "Path 1", "path": joined})).unwrap();
    let after_set = (path_1(&app), steps(&app));
    scale_box(&mut app, 0.5);
    crate::tools::transform_tool::commit(&mut app);
    assert!(app.ui.transform.is_some(), "the box stays open");
    assert_eq!((path_1(&app), steps(&app)), after_set, "nothing was transformed");
    assert_ne!(after_set.0, before, "the edit itself changed the path");
    assert!(after_set.1 > n);
}

/// The transformed component stays selected on its own path by name: a saved path before it deleted while the box is open
/// moves its index, and the re-signed selection must follow it, not address the path that now has the old index.
#[test]
fn the_selection_follows_the_transformed_path_when_an_earlier_path_is_deleted() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    let other = json!({"subpaths": [{"closed": true, "knots": [[10, 10], [20, 10], [20, 20]]}, {"closed": true, "knots": [[30, 30], [40, 30], [40, 40]]}]});
    let path = json!({"subpaths": [
        {"closed": true, "knots": [[100, 300], [300, 300], [300, 500], [100, 500]]},
        {"closed": true, "knots": [[400, 300], [600, 300], [500, 500]]}
    ]});
    app.run("path.set", json!({"name": "Other", "path": other})).unwrap();
    app.run("path.set", json!({"name": "Path 1", "path": path})).unwrap();
    // An unchanged copy takes Path 1's old index, so the selection's signature still matches it.
    app.run("path.set", json!({"name": "Copy", "path": path})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::PathSelection;
    app.ui.selected_path = Some("Path 1".into());
    crate::path_components::press(&mut app, [300.0, 300.0], false);
    assert_eq!(crate::path_components::selected(&app).map(|s| s.0), Some(crate::direct_select::PathRef::Saved(1)));
    open_box(&mut app);
    app.run("path.delete", json!({"name": "Other"})).unwrap();
    assert_eq!(app.ui.direct_selection.target, Some(crate::direct_select::PathRef::Saved(1)), "the selection survived, addressing the copy");
    scale_box(&mut app, 0.5);
    crate::transform_tool::commit(&mut app);
    assert!(app.ui.transform.is_none(), "the box closed: {}", app.ui.status);
    assert_eq!(app.ui.direct_selection.target, Some(crate::direct_select::PathRef::Saved(0)), "the selection addresses Path 1 at its new index");
    open_box(&mut app);
    assert_eq!(box_rect(&app), [150.0, 350.0, 250.0, 450.0], "the second box frames the square alone");
}

/// Free Transform commits to the path it opened on. Pointing Path Selection at another, unchanged path while the box is
/// open must not let the commit through when the captured path's component changed.
#[test]
fn a_commit_checks_the_captured_path_not_the_one_targeted_now() {
    let mut app = square_selected();
    open_box(&mut app);
    let other = json!({"subpaths": [{"closed": true, "knots": [[100, 300], [300, 300], [300, 500], [100, 500]]}]});
    app.run("path.set", json!({"name": "Other", "path": other})).unwrap();
    let joined = json!({"subpaths": [
        {"closed": true, "knots": [[100, 300], [300, 300], [300, 500], [100, 500]]},
        {"closed": true, "op": "join", "knots": [[400, 300], [600, 300], [500, 500]]}
    ]});
    app.run("path.set", json!({"name": "Path 1", "path": joined})).unwrap();
    app.ui.selected_path = Some("Other".into());
    let after_set = (path_1(&app), steps(&app));
    scale_box(&mut app, 0.5);
    crate::tools::transform_tool::commit(&mut app);
    assert!(app.ui.transform.is_some(), "the box stays open");
    assert_eq!((path_1(&app), steps(&app)), after_set, "nothing was transformed");
}
