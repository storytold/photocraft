//! #16902: Free Transform Points (⌘T with Direct Selection's anchors selected) frames and transforms
//! only the selected anchors whatever path they belong to: anchors across several subpaths, a shape
//! layer's path (a live shape asks the live-shape question first) and a vector mask. While anchors
//! are selected the Edit menu reads Free Transform Points and its Transform submenu Transform Points.

use craft::behavior::geometry::quad::BoxState;
use craft::behavior::kurbo::Point;
use craft::ui::dialog::DialogId;
use egui::Modifiers;
use photocraft_doc::LayerContent;
use photocraft_doc::vector::Path;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::dialogs::alerts;
use crate::dialogs::live_shape_prompt::LiveShapeAsk;
use crate::state::Tool;

/// 800 x 600 on white, a layer "Red", and saved path Path 1 holding the closed square (100,300)
/// (300,300) (300,500) (100,500) and the open line (400,300)-(700,300), targeted in the Paths
/// panel, Direct Selection on (the #13209 document).
fn saved_path_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.sync_views();
    app.run("layer.new.layer", json!({"name": "Red"})).unwrap();
    let path = json!({"subpaths": [
        {"closed": true, "knots": [[100, 300], [300, 300], [300, 500], [100, 500]]},
        {"closed": false, "knots": [[400, 300], [700, 300]]},
    ]});
    app.run("path.set", json!({"name": "Path 1", "path": path})).unwrap();
    app.ui.selected_path = Some("Path 1".into());
    app.ui.tool = Tool::DirectSelection;
    app
}

/// The same document with Path 1 made the vector mask of "Red", the mask targeted.
fn vector_mask_app() -> (Box<PhotocraftApp>, u64) {
    let mut app = saved_path_app();
    app.run("layer.vectorMask.fromPath", json!({"name": "Path 1"})).unwrap();
    app.ui.selected_path = None;
    app.ui.vector_mask_target = true;
    let red = app.session.active().unwrap().active_layer.unwrap().0;
    (app, red)
}

/// 800 x 600 with the live rectangle shape layer 550,50 to 750,200, Direct Selection on.
fn shape_app() -> (Box<PhotocraftApp>, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.sync_views();
    let shape = app.run("shape.create", json!({"kind": "rect", "rect": [550, 50, 200, 150], "fill": "#000000"})).unwrap()["layer"].as_u64().unwrap();
    app.ui.tool = Tool::DirectSelection;
    (app, shape)
}

fn click(app: &mut PhotocraftApp, at: [f64; 2], mods: Modifiers) {
    testing::click(app, at, mods);
}

/// One anchor in each subpath that together span an area: the square's (300,500) and the line's
/// start (400,300). Their box is 300,300 to 400,500.
fn select_across_subpaths(app: &mut PhotocraftApp) {
    click(app, [300.0, 500.0], Modifiers::NONE);
    click(app, [400.0, 300.0], Modifiers::SHIFT);
    assert_eq!(app.ui.direct_selection.anchors, vec![[0, 2], [1, 0]], "one anchor in each subpath");
}

/// ⌘T / Edit ▸ Free Transform.
fn open_box(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "edit.freeTransform", json!({})).expect("the path is transformable");
    assert!(app.ui.transform.is_some(), "the box opened");
}

fn box_rect(app: &PhotocraftApp) -> [f64; 4] {
    app.ui.transform.as_ref().expect("a Free Transform is open").rect_array()
}

fn box_params(app: &PhotocraftApp) -> serde_json::Value {
    app.ui.transform.as_ref().expect("a Free Transform is open").path.clone().unwrap_or(serde_json::Value::Null)
}

fn set_box(app: &mut PhotocraftApp, quad: [[f64; 2]; 4]) {
    app.ui.transform.as_mut().unwrap().edit_box(|b| *b = BoxState::new(quad.map(|[x, y]| Point::new(x, y)), b.pivot));
}

/// Half the width and height about the centre (350,400) of the cross-subpath selection.
fn halve_across_subpaths(app: &mut PhotocraftApp) {
    set_box(app, [[325.0, 350.0], [375.0, 350.0], [375.0, 450.0], [325.0, 450.0]]);
}

fn commit_box(app: &mut PhotocraftApp) {
    crate::transform_tool::commit(app);
    assert!(app.ui.transform.is_none(), "the box closed: {}", app.ui.status);
}

fn anchors(path: &Path, sub: usize) -> Vec<[f64; 2]> {
    path.subpaths[sub].knots.iter().map(|k| [k.anchor.x, k.anchor.y]).collect()
}

fn path1(app: &PhotocraftApp) -> Path {
    app.session.active().unwrap().doc.paths.iter().find(|p| p.name == "Path 1").map(|p| p.path.clone()).expect("Path 1 is there")
}

fn mask(app: &PhotocraftApp, layer: u64) -> Path {
    app.session
        .active()
        .unwrap()
        .doc
        .layer(photocraft_doc::LayerId(layer))
        .and_then(|l| l.vector_mask.as_ref())
        .map(|m| m.path.clone())
        .expect("the vector mask")
}

/// The shape layer's path and whether it is still a live shape.
fn shape(app: &PhotocraftApp, layer: u64) -> (Path, bool) {
    match &app.session.active().unwrap().doc.layer(photocraft_doc::LayerId(layer)).expect("the shape layer").content {
        LayerContent::Shape(sh) => (sh.path.clone(), sh.live.is_some()),
        _ => panic!("the layer is no longer a shape"),
    }
}

fn sorted(mut points: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    points.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    points
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn last_step(app: &PhotocraftApp) -> Option<String> {
    app.session.active().unwrap().history.undo_label().map(str::to_string)
}

fn question(app: &PhotocraftApp) -> Option<DialogId> {
    alerts::prompt_tagged::<LiveShapeAsk>(app)
}

fn answer(app: &mut PhotocraftApp, id: DialogId, yes: bool) {
    let ctx = app.ctx().clone();
    if !yes {
        app.framework.dialogs.set_json_field(&ctx, id, "choice", json!("cancel")).unwrap();
    }
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

/// Edit › Free Transform's label and the title of the submenu holding Edit › Transform › Scale.
fn edit_labels(app: &PhotocraftApp) -> (String, String) {
    let rows = crate::menus::menu_rows(app);
    let free = rows.iter().find(|r| r.command.id == "edit.freeTransform").expect("Edit › Free Transform").label.clone();
    let scale = rows.iter().find(|r| r.command.id == "edit.transform.scale").expect("Edit › Transform › Scale");
    (free, scale.path.get(1).cloned().unwrap_or_default())
}

/// Done when: anchors selected in several subpaths, ⌘T frames only those anchors.
#[test]
fn anchors_across_subpaths_frame_the_box() {
    let mut app = saved_path_app();
    select_across_subpaths(&mut app);
    open_box(&mut app);
    assert_eq!(box_rect(&app), [300.0, 300.0, 400.0, 500.0], "the box spans the two selected anchors");
    assert_eq!(box_params(&app), json!({"name": "Path 1", "anchors": [[0, 2], [1, 0]]}));
}

/// Done when: ... and transforms only those anchors, in one "Transform Points" step.
#[test]
fn anchors_across_subpaths_transform_alone_in_one_step() {
    let mut app = saved_path_app();
    let before = steps(&app);
    select_across_subpaths(&mut app);
    open_box(&mut app);
    halve_across_subpaths(&mut app);
    commit_box(&mut app);
    assert_eq!((steps(&app), last_step(&app).as_deref()), (before + 1, Some("Transform Points")), "{}", app.ui.status);
    let p = path1(&app);
    assert_eq!(anchors(&p, 0), vec![[100.0, 300.0], [300.0, 300.0], [325.0, 450.0], [100.0, 500.0]], "only (300,500) of the square moved");
    assert_eq!(anchors(&p, 1), vec![[375.0, 350.0], [700.0, 300.0]], "only the line's start moved");
    assert!(app.session.undo(), "one Undo takes it back");
    assert_eq!(anchors(&path1(&app), 1), vec![[400.0, 300.0], [700.0, 300.0]]);
}

/// Done when: anchors selected on a vector mask, ⌘T transforms only those anchors.
#[test]
fn anchors_on_a_vector_mask_transform_alone() {
    let (mut app, red) = vector_mask_app();
    select_across_subpaths(&mut app);
    assert_eq!(app.ui.direct_selection.target, Some(crate::direct_select::PathRef::Layer(red)), "the mask's path is the one selected");
    let before = steps(&app);
    open_box(&mut app);
    assert_eq!(box_rect(&app), [300.0, 300.0, 400.0, 500.0]);
    assert_eq!(box_params(&app), json!({"name": "layer", "layer": red, "anchors": [[0, 2], [1, 0]]}));
    halve_across_subpaths(&mut app);
    commit_box(&mut app);
    assert!(question(&app).is_none(), "a vector mask is no live shape: no question");
    assert_eq!((steps(&app), last_step(&app).as_deref()), (before + 1, Some("Transform Points")), "{}", app.ui.status);
    let m = mask(&app, red);
    assert_eq!(anchors(&m, 0), vec![[100.0, 300.0], [300.0, 300.0], [325.0, 450.0], [100.0, 500.0]]);
    assert_eq!(anchors(&m, 1), vec![[375.0, 350.0], [700.0, 300.0]]);
    assert_eq!(anchors(&path1(&app), 1), vec![[400.0, 300.0], [700.0, 300.0]], "the saved path the mask came from is untouched");
}

/// Two opposite corners of the live rectangle: (750,50) and (550,200).
fn select_two_shape_corners(app: &mut PhotocraftApp, layer: u64) {
    click(app, [750.0, 50.0], Modifiers::NONE);
    click(app, [550.0, 200.0], Modifiers::SHIFT);
    assert_eq!(app.ui.direct_selection.target, Some(crate::direct_select::PathRef::Layer(layer)), "the shape path is targeted");
    assert_eq!(app.ui.direct_selection.anchors.len(), 2, "both corners are selected");
}

/// Moves the box 20 right and 20 down.
fn nudge_box(app: &mut PhotocraftApp) {
    set_box(app, [[570.0, 70.0], [770.0, 70.0], [770.0, 220.0], [570.0, 220.0]]);
}

/// Done when: anchors on a shape layer's path, ⌘T frames only them, and the commit asks the
/// live-shape question; Yes transforms only those anchors in one "Transform Points" step and the
/// shape is no longer live.
#[test]
fn anchors_on_a_live_shape_ask_then_transform_alone() {
    let (mut app, layer) = shape_app();
    let (held, _) = shape(&app, layer);
    select_two_shape_corners(&mut app, layer);
    let before = steps(&app);
    open_box(&mut app);
    assert_eq!(box_rect(&app), [550.0, 50.0, 750.0, 200.0]);
    assert!(box_params(&app).get("anchors").is_some(), "the box names the selected anchors: {}", box_params(&app));
    nudge_box(&mut app);
    commit_box(&mut app);
    let id = question(&app).expect("the live-shape question");
    assert_eq!((shape(&app, layer), steps(&app)), ((held.clone(), true), before), "nothing changes before the answer");
    answer(&mut app, id, true);
    assert!(question(&app).is_none());
    assert_eq!((steps(&app), last_step(&app).as_deref()), (before + 1, Some("Transform Points")), "{}", app.ui.status);
    let (p, live) = shape(&app, layer);
    assert!(!live, "the shape became a regular path");
    let moved = sorted(anchors(&p, 0));
    assert_eq!(moved, vec![[550.0, 50.0], [570.0, 220.0], [750.0, 200.0], [770.0, 70.0]], "only the two selected corners moved");
}

/// The live-shape question's No changes nothing: no step, the shape stays live.
#[test]
fn no_to_the_live_shape_question_changes_nothing() {
    let (mut app, layer) = shape_app();
    let held = shape(&app, layer);
    select_two_shape_corners(&mut app, layer);
    let before = steps(&app);
    open_box(&mut app);
    nudge_box(&mut app);
    commit_box(&mut app);
    let id = question(&app).expect("the live-shape question");
    answer(&mut app, id, false);
    assert_eq!((shape(&app, layer), steps(&app)), (held, before));
}

/// With the question's "Don't show again" ticked, the live shape is transformed at once.
#[test]
fn dont_show_again_transforms_a_live_shape_at_once() {
    let (mut app, layer) = shape_app();
    alerts::remember_skip(&mut app, crate::dialogs::live_shape_prompt::PREF);
    select_two_shape_corners(&mut app, layer);
    open_box(&mut app);
    nudge_box(&mut app);
    commit_box(&mut app);
    assert!(question(&app).is_none(), "Don't show again was ticked: no question");
    assert_eq!(last_step(&app).as_deref(), Some("Transform Points"));
    let (p, live) = shape(&app, layer);
    assert!(!live);
    assert_eq!(sorted(anchors(&p, 0)), vec![[550.0, 50.0], [570.0, 220.0], [750.0, 200.0], [770.0, 70.0]]);
}

/// Done when: the Edit menu reads Free Transform Points and Transform Points while anchors are
/// selected. Otherwise the targeted saved path reads Free Transform Path (#19685) and the submenu
/// Transform Path (#29673).
#[test]
fn the_edit_menu_names_the_point_transform() {
    let mut app = saved_path_app();
    assert_eq!(edit_labels(&app), ("Free Transform Path".into(), "Transform Path".into()), "nothing selected");
    select_across_subpaths(&mut app);
    assert_eq!(edit_labels(&app), ("Free Transform Points".into(), "Transform Points".into()), "anchors selected");
    app.ui.tool = Tool::PathSelection;
    assert_eq!(edit_labels(&app), ("Free Transform Path".into(), "Transform Path".into()), "Path Selection transforms the whole path");
}

/// The labels follow the selection on a shape layer too, and the menu model is rebuilt when the
/// selection changes, not only when the document does.
#[test]
fn the_edit_menu_labels_follow_the_anchor_selection() {
    let (mut app, layer) = shape_app();
    let key = crate::menus::facts::key(&app);
    select_two_shape_corners(&mut app, layer);
    assert_eq!(edit_labels(&app).0, "Free Transform Points");
    assert_ne!(crate::menus::facts::key(&app), key, "the menu model is keyed on the point transform");
}

/// Edit › Transform Points › `id` with no box open, as the menu runs it.
fn transform_points_preset(app: &mut PhotocraftApp, id: &str) -> serde_json::Value {
    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(app, &ctx, id, json!({})).unwrap_or_else(|e| panic!("{id}: {e}"));
    assert!(app.ui.transform.is_none(), "a preset opens no box");
    reply
}

/// Edit › Transform Points › Rotate 180° turns only the selected anchors, about the centre of the
/// frame ⌘T would open over them, in one "Transform Points" step.
#[test]
fn transform_points_rotate_turns_only_the_selected_anchors() {
    let mut app = saved_path_app();
    select_across_subpaths(&mut app);
    let before = steps(&app);
    transform_points_preset(&mut app, "edit.transform.rotate180");
    assert_eq!((steps(&app), last_step(&app).as_deref()), (before + 1, Some("Transform Points")), "{}", app.ui.status);
    let p = path1(&app);
    assert_eq!(anchors(&p, 0), vec![[100.0, 300.0], [300.0, 300.0], [400.0, 300.0], [100.0, 500.0]], "only (300,500) of the square turned");
    assert_eq!(anchors(&p, 1), vec![[300.0, 500.0], [700.0, 300.0]], "only the line's start turned");
}

/// Edit › Transform Points › Flip Horizontal on a live shape's corners asks the live-shape question
/// first, and its Yes flips only those corners; the shape's other corners stay.
#[test]
fn transform_points_flip_on_a_live_shape_asks_then_flips_only_the_selected_anchors() {
    let (mut app, layer) = shape_app();
    let (held, _) = shape(&app, layer);
    select_two_shape_corners(&mut app, layer);
    let before = steps(&app);
    let reply = transform_points_preset(&mut app, "edit.transform.flipHorizontal");
    let id = question(&app).expect("the live-shape question");
    assert_eq!(reply, json!({"dialog": id.value().to_string()}), "the reply names the question for a control caller");
    assert_eq!((shape(&app, layer), steps(&app)), ((held, true), before), "nothing changes before the answer");
    answer(&mut app, id, true);
    assert_eq!((steps(&app), last_step(&app).as_deref()), (before + 1, Some("Transform Points")), "{}", app.ui.status);
    let (p, live) = shape(&app, layer);
    assert!(!live, "the shape became a regular path");
    assert_eq!(
        sorted(anchors(&p, 0)),
        vec![[550.0, 50.0], [550.0, 50.0], [750.0, 200.0], [750.0, 200.0]],
        "(750,50) and (550,200) flipped about x = 650; (550,50) and (750,200) stayed"
    );
}

/// Another question is open: the preset can't ask its own, so it reports an error (not success) and
/// moves nothing.
#[test]
fn transform_points_preset_errors_while_another_question_is_open() {
    let (mut app, layer) = shape_app();
    let (held, _) = shape(&app, layer);
    select_two_shape_corners(&mut app, layer);
    let other = alerts::open_prompt(&mut app, craft::ui::dialog::StandardPrompt::custom("Another question?".to_owned())).expect("no question was open");
    let before = steps(&app);
    let ctx = app.ctx().clone();
    let err = crate::menus::invoke(&mut app, &ctx, "edit.transform.flipHorizontal", json!({})).expect_err("the preset did not run");
    assert_eq!(err, "Answer the open question first.");
    assert_eq!((shape(&app, layer), steps(&app)), ((held, true), before), "nothing moved");
    assert!(question(&app).is_none(), "the live-shape question was not asked");
    assert_eq!(app.framework.dialogs.get::<craft::ui::dialog::StandardPrompt>().map(craft::ui::dialog::StackDialog::id), Some(other));
}

/// Another question is open when the box on a live shape commits: its own question can't be asked,
/// so the box stays open with the reason instead of closing with the transform dropped. Once the
/// other question is answered, the commit asks and Yes applies the box's transform.
#[test]
fn box_commit_on_a_live_shape_keeps_the_box_while_another_question_is_open() {
    let (mut app, layer) = shape_app();
    let (held, _) = shape(&app, layer);
    select_two_shape_corners(&mut app, layer);
    let before = steps(&app);
    open_box(&mut app);
    nudge_box(&mut app);
    let other = alerts::open_prompt(&mut app, craft::ui::dialog::StandardPrompt::custom("Another question?".to_owned())).expect("no question was open");
    crate::transform_tool::commit(&mut app);
    assert!(app.ui.transform.is_some(), "the box stays open");
    assert_eq!(app.ui.status, "Answer the open question first.");
    assert!(question(&app).is_none(), "the live-shape question was not asked");
    assert_eq!((shape(&app, layer), steps(&app)), ((held, true), before), "nothing moved");
    let ctx = app.ctx().clone();
    app.framework.dialogs.cancel_by_id(&ctx, other);
    commit_box(&mut app);
    let id = question(&app).expect("the live-shape question");
    answer(&mut app, id, true);
    assert_eq!((steps(&app), last_step(&app).as_deref()), (before + 1, Some("Transform Points")), "{}", app.ui.status);
    assert_eq!(sorted(anchors(&shape(&app, layer).0, 0)), vec![[550.0, 50.0], [570.0, 220.0], [750.0, 200.0], [770.0, 70.0]], "the box's transform");
}

/// New Layer while the box is open on a live shape commits it first (#5667); the commit's
/// live-shape question waits for an answer, so New Layer doesn't run, and Yes still applies the
/// box's transform (a new layer meanwhile would have made the question's transform stale).
#[test]
fn new_layer_waits_for_the_live_shape_question_of_the_box_commit() {
    let (mut app, layer) = shape_app();
    select_two_shape_corners(&mut app, layer);
    let before = steps(&app);
    let layers = app.session.active().unwrap().doc.layers.len();
    open_box(&mut app);
    nudge_box(&mut app);
    let err = app.run("layer.new.layer", json!({})).expect_err("New Layer waits for the answer");
    assert_eq!(err, "Answer the open question first.");
    assert!(app.ui.transform.is_none(), "the box closed into the question");
    assert_eq!((app.session.active().unwrap().doc.layers.len(), steps(&app)), (layers, before), "no new layer, no step");
    let id = question(&app).expect("the live-shape question");
    answer(&mut app, id, true);
    assert_eq!((steps(&app), last_step(&app).as_deref()), (before + 1, Some("Transform Points")), "{}", app.ui.status);
    assert_eq!(sorted(anchors(&shape(&app, layer).0, 0)), vec![[550.0, 50.0], [570.0, 220.0], [750.0, 200.0], [770.0, 70.0]], "the box's transform");
}

/// While the box commit's live-shape question is open, a command run directly (a script, the
/// control channel, MCP) that would change the document is refused with the question's reason,
/// so Yes still finds the document it asked about and applies the box's transform. A view command
/// still runs.
#[test]
fn a_command_waits_while_the_live_shape_question_is_open() {
    let (mut app, layer) = shape_app();
    select_two_shape_corners(&mut app, layer);
    let before = steps(&app);
    let layers = app.session.active().unwrap().doc.layers.len();
    open_box(&mut app);
    nudge_box(&mut app);
    commit_box(&mut app);
    let id = question(&app).expect("the live-shape question");
    let err = app.run("layer.new.layer", json!({})).expect_err("New Layer waits for the answer");
    assert_eq!(err, "Answer the open question first.");
    assert_eq!((app.ui.status.as_str(), app.ui.status_error), ("Answer the open question first.", true), "the status bar says why");
    assert_eq!((app.session.active().unwrap().doc.layers.len(), steps(&app)), (layers, before), "no new layer, no step");
    app.run("view.zoomIn", json!({})).expect("a view command still runs");
    assert_eq!(question(&app), Some(id), "the question stays open");
    answer(&mut app, id, true);
    assert_eq!((steps(&app), last_step(&app).as_deref()), (before + 1, Some("Transform Points")), "{}", app.ui.status);
    assert_eq!(sorted(anchors(&shape(&app, layer).0, 0)), vec![[550.0, 50.0], [570.0, 220.0], [750.0, 200.0], [770.0, 70.0]], "the box's transform");
    app.run("layer.new.layer", json!({})).expect("New Layer runs once the question is answered");
}

/// Save with the box open on a live shape: the commit asks the question, so Save stops instead of
/// writing the file without the transform, and an automation save waits too. Yes then applies it.
#[test]
fn save_waits_for_the_live_shape_question_of_the_box_commit() {
    let (mut app, layer) = shape_app();
    select_two_shape_corners(&mut app, layer);
    let before = steps(&app);
    open_box(&mut app);
    nudge_box(&mut app);
    let refused = Some(Err("Answer the open question first.".to_owned()));
    assert_eq!(crate::transform_tool::before_save(&mut app, "file.save", &json!({})), refused, "Save stops");
    let id = question(&app).expect("the live-shape question");
    assert_eq!(crate::transform_tool::commit_for_save(&mut app, true), Err("Answer the open question first.".to_owned()), "so does an automation save");
    answer(&mut app, id, true);
    assert_eq!((steps(&app), last_step(&app).as_deref()), (before + 1, Some("Transform Points")), "{}", app.ui.status);
    assert!(crate::transform_tool::before_save(&mut app, "file.save", &json!({})).is_none(), "Save goes ahead after the answer");
}

/// Layer Style applies the open box first: when that asks the question, the dialog doesn't open over it.
#[test]
fn layer_style_waits_for_the_live_shape_question_of_the_box_commit() {
    let (mut app, layer) = shape_app();
    select_two_shape_corners(&mut app, layer);
    open_box(&mut app);
    nudge_box(&mut app);
    let ctx = app.ctx().clone();
    let err = crate::menus::invoke(&mut app, &ctx, "layer.layerStyle.dropShadow", json!({})).expect_err("Layer Style waits");
    assert!(err.contains("Answer the open question first."), "the reply says why: {err}");
    assert!(question(&app).is_some(), "the live-shape question is open");
    assert!(crate::dialogs::layer_style::open(&mut app, None).is_none(), "and waits still, with the box already closed");
}

/// Another document becomes active with the box open: the question is about the box's own document, and
/// Yes transforms the anchors there while the new document stays active and unchanged.
#[test]
fn yes_after_a_document_switch_transforms_in_the_boxs_document() {
    let (mut app, layer) = shape_app();
    select_two_shape_corners(&mut app, layer);
    let (home, before) = (app.session.active_index().unwrap(), steps(&app));
    open_box(&mut app);
    nudge_box(&mut app);
    app.session.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
    app.sync_views();
    let (other, untouched) = (app.session.active_index(), steps(&app));
    assert_ne!(other, Some(home), "the new document is active");
    crate::transform_tool::end_if_left(&mut app);
    let id = question(&app).expect("the live-shape question");
    answer(&mut app, id, true);
    assert_eq!((app.session.active_index(), steps(&app)), (other, untouched), "the new document stays active, unchanged");
    assert!(app.session.set_active(home));
    app.sync_views();
    assert_eq!((steps(&app), last_step(&app).as_deref()), (before + 1, Some("Transform Points")), "{}", app.ui.status);
    assert_eq!(sorted(anchors(&shape(&app, layer).0, 0)), vec![[550.0, 50.0], [570.0, 220.0], [750.0, 200.0], [770.0, 70.0]], "the box's transform");
}

/// The document switched to asks a question of its own: the box left behind waits for that answer instead of
/// being dropped, then asks and applies in its own document.
#[test]
fn a_box_left_by_a_document_switch_waits_for_another_open_question() {
    let (mut app, layer) = shape_app();
    select_two_shape_corners(&mut app, layer);
    let home = app.session.active_index().unwrap();
    open_box(&mut app);
    nudge_box(&mut app);
    app.session.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
    app.sync_views();
    let other = alerts::open_prompt(&mut app, craft::ui::dialog::StandardPrompt::custom("Another question?".to_owned())).expect("no question was open");
    crate::transform_tool::end_if_left(&mut app);
    assert!(app.ui.transform.is_some(), "the box waits");
    assert!(crate::dialogs::layer_style::open(&mut app, None).is_none(), "Layer Style in the other document waits too");
    assert_eq!(crate::dialogs::layer_style::refusal(&app), "Answer the open question first.");
    assert!(app.ui.transform.is_some(), "and doesn't drop the box");
    let ctx = app.ctx().clone();
    app.framework.dialogs.cancel_by_id(&ctx, other);
    crate::transform_tool::end_if_left(&mut app);
    let id = question(&app).expect("the live-shape question");
    answer(&mut app, id, true);
    assert!(app.session.set_active(home));
    app.sync_views();
    assert_eq!(sorted(anchors(&shape(&app, layer).0, 0)), vec![[550.0, 50.0], [570.0, 220.0], [750.0, 200.0], [770.0, 70.0]], "the box's transform");
}

/// Edit › Menus names the submenu Edit > Transform: hidden or coloured there, it stays so while it
/// reads Transform Points.
#[test]
fn transform_points_keeps_the_transform_submenus_customization() {
    let mut app = saved_path_app();
    select_across_subpaths(&mut app);
    app.session.edit_prefs(|p| {
        p.interface.show_menu_colors = true;
        p.menus.colors.insert("Edit > Transform".into(), "red".into());
    });
    let bar = crate::menus::fresh_bar(&app);
    let edit = bar.menus.iter().find(|m| m.english.as_deref().unwrap_or(&m.title) == "Edit").expect("the Edit menu");
    let tint = edit.children.iter().find_map(|node| match node {
        craft::menu::Node::Submenu { label, english, tint, .. } if english.as_deref().unwrap_or(label) == "Transform Points" => Some(*tint),
        _ => None,
    });
    assert!(tint.expect("the Transform Points submenu").is_some(), "the submenu keeps its colour");

    app.session.edit_prefs(|p| p.menus.hidden = vec!["Edit > Transform".into()]);
    assert!(!crate::menus::menu_rows(&app).iter().any(|row| row.command.id == "edit.transform.rotate180"), "the hidden submenu stays hidden");

    app.session.edit_prefs(|p| p.menus.hidden = vec!["edit.transform.skew".into()]);
    let ctx = app.ctx().clone();
    let show_all = format!("{}Edit > Transform", crate::menus::SHOW_ALL_ITEM);
    let reply = crate::menus::invoke(&mut app, &ctx, &show_all, json!({})).expect("Show All Menu Items runs");
    let items = reply["items"].as_array().expect("an item list");
    assert!(items.iter().any(|item| item["id"] == "edit.transform.skew"), "Show All Menu Items lists the hidden row: {reply}");
}
