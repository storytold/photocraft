//! #29288: OK in Make Selection adds one History step, Selection Change, for each of the four
//! operations. `path.toSelection` run directly keeps its own name, Make Selection.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::tests::{choose_open, dialog_open};
use crate::PhotocraftApp;
use crate::state::Tool;

const OPERATIONS: [(&str, &str); 4] =
    [("New Selection", "replace"), ("Add to Selection", "add"), ("Subtract from Selection", "subtract"), ("Intersect with Selection", "intersect")];

/// A document with a rectangular Work Path that overlaps the rectangular selection.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let knots = json!([[100, 100], [300, 100], [300, 200], [100, 200]]);
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": knots}]}})).unwrap();
    app.run("select.rect", json!({"x": 60, "y": 60, "width": 190, "height": 110})).unwrap();
    app.ui.tool = Tool::Pen;
    app
}

fn draw(ui: &mut egui::Ui, app: &mut Box<PhotocraftApp>) {
    crate::dialogs::run(app, ui);
}

/// The Pen canvas menu's Make Selection… dialog with `operation` picked.
fn dialog(operation: &str) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = app();
    choose_open(&mut app, "path.toSelection");
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_size(egui::vec2(900.0, 700.0)).with_context(ctx).build_ui_state(draw, app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    click(&mut h, operation);
    h
}

fn click(h: &mut Harness<'_, Box<PhotocraftApp>>, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(3);
}

fn steps(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries().iter().map(|e| e.to_string()).collect()
}

/// How much of each pixel is selected, over the whole canvas.
fn coverage(app: &PhotocraftApp) -> Vec<u8> {
    let st = app.session.active().unwrap();
    let selection = st.doc.selection.as_ref().expect("a selection");
    (0..300).flat_map(|y| (0..400).map(move |x| (x, y))).map(|(x, y)| (selection.sample_channel(x, y, 0) * 255.0).round() as u8).collect()
}

#[test]
fn each_operation_adds_one_selection_change_step_and_the_command_keeps_its_name() {
    for (label, mode) in OPERATIONS {
        let mut h = dialog(label);
        let before = steps(h.state());
        click(&mut h, "OK");
        let after = steps(h.state());
        assert_eq!(after.len(), before.len() + 1, "{label}: one step: {after:?}");
        assert_eq!(after[..before.len()], before[..], "{label}: the earlier steps keep their names");
        assert_eq!(after.last().map(String::as_str), Some("Selection Change"), "{label}");

        let mut direct = app();
        direct.run("path.toSelection", json!({"name": "work", "mode": mode})).unwrap();
        assert_eq!(steps(&direct).last().map(String::as_str), Some("Make Selection"), "{mode}: run directly");
        assert_eq!(coverage(h.state()), coverage(&direct), "{label}: selects what the command selects");
    }
}

/// OK on a path that went away while the dialog was open adds no step, so none is renamed.
#[test]
fn a_refused_combining_operation_renames_no_step() {
    for (label, _) in &OPERATIONS[1..] {
        let mut h = dialog(label);
        h.state_mut().run("path.delete", json!({"name": "work"})).unwrap();
        let before = steps(h.state());
        click(&mut h, "OK");
        assert_eq!(steps(h.state()), before, "{label}");
        assert!(dialog_open(h.state()), "{label}: the refused OK keeps the dialog open");
    }
}
