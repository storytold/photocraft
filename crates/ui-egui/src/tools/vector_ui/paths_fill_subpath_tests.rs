//! #31589: with a part of a path selected by Path Selection, the Paths panel's Fill Path button and row-menu Fill Path
//! act on that part only, leaving unselected parts untouched and keeping the `"Fill Path"` history label.

use craft::draw::ui::paths::{PathsCommands, PathsEvent, PathsFooterButton};
use craft::keymap::Mods;
use craft::ui::patterns::form_dialogs::HostedParamDialog;

use super::paths_panel::apply;
use super::*;
use crate::canvas_tool_menu::tests::confirm_hosted;
use crate::direct_select::PathRef;

/// Sample points inside the rectangle (150, 150), inside the triangle (450, 120), and inside the second path (100, 345).
const RECTANGLE: [i32; 2] = [150, 150];
const TRIANGLE: [i32; 2] = [450, 120];
const OTHER: [i32; 2] = [100, 345];

/// Pick targets on the rectangle's left edge and on the triangle's upper edge.
const PICK_RECTANGLE: [i32; 2] = [100, 150];
const PICK_TRIANGLE: [i32; 2] = [450, 80];

/// The measured 600 × 400 document: Path 1 has a rectangle (100,100..300,250) and a triangle (350,80 / 550,80 / 450,300);
/// Path 2 has a rectangle (50,310..150,380). Foreground is black. Path Selection is active and Path 1 is selected.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 600, "height": 400})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let rectangle = json!({"closed": true, "knots": [[100, 100], [300, 100], [300, 250], [100, 250]]});
    let triangle = json!({"closed": true, "knots": [[350, 80], [550, 80], [450, 300]]});
    let second = json!({"closed": true, "knots": [[50, 310], [150, 310], [150, 380], [50, 380]]});
    app.run("path.set", json!({"name": "Path 1", "path": {"subpaths": [rectangle, triangle]}})).unwrap();
    app.run("path.set", json!({"name": "Path 2", "path": {"subpaths": [second]}})).unwrap();
    app.session.tools.foreground = [0.0, 0.0, 0.0, 1.0];
    app.ui.selected_path = Some("Path 1".into());
    app.ui.tool = Tool::PathSelection;
    app
}

fn pick(app: &mut PhotocraftApp, at: [i32; 2], add: bool) {
    crate::path_components::press(app, at.map(f64::from), add);
}

fn click_fill(app: &mut PhotocraftApp, row: usize) {
    apply(app, PathsEvent::footer(PathsFooterButton::Fill, vec![PathRef::Saved(row)], Mods::NONE));
}

fn row_menu_fill(app: &mut PhotocraftApp, row: usize) {
    apply(app, PathsEvent::command(PathsCommands::FillPath, Some(PathRef::Saved(row))));
    let ctx = app.ctx().clone();
    assert!(app.framework.dialogs.is_open::<HostedParamDialog>(), "the Fill Path dialog is open");
    confirm_hosted(app, &ctx);
}

fn filled(app: &PhotocraftApp) -> [bool; 3] {
    let st = app.session.active().unwrap();
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    [RECTANGLE, TRIANGLE, OTHER].map(|[x, y]| surface.rgba(x, y)[3] > 0.5)
}

fn steps(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries()
}

type Way = (&'static str, fn(&mut PhotocraftApp, usize));

fn assert_fills(case: &str, prepare: impl Fn(&mut PhotocraftApp), row: usize, want: [bool; 3]) {
    let ways: [Way; 2] = [("click", click_fill), ("row menu", row_menu_fill)];
    for (way, fill) in ways {
        let mut app = app();
        prepare(&mut app);
        let before = steps(&app).len();
        fill(&mut app, row);
        assert_eq!(filled(&app), want, "{case}, {way}");
        assert_eq!(steps(&app).len(), before + 1, "{case}, {way}: one history step");
        assert_eq!(steps(&app).last().map(String::as_str), Some("Fill Path"), "{case}, {way}");
    }
}

#[test]
fn only_the_selected_subpath_is_filled() {
    assert_fills("the rectangle selected", |app| pick(app, PICK_RECTANGLE, false), 0, [true, false, false]);
    assert_fills("the triangle selected", |app| pick(app, PICK_TRIANGLE, false), 0, [false, true, false]);
}

#[test]
fn whole_path_is_filled_with_none_or_all_selected() {
    assert_fills("nothing selected", |_| {}, 0, [true, true, false]);
    let both = |app: &mut PhotocraftApp| {
        pick(app, PICK_RECTANGLE, false);
        pick(app, PICK_TRIANGLE, true);
    };
    assert_fills("both selected", both, 0, [true, true, false]);

    let invert = |app: &mut PhotocraftApp| {
        app.session
            .edit("invert", |doc, _| {
                doc.paths[0].path.inverted = true;
                Ok(())
            })
            .unwrap();
    };
    assert_fills("inverted, nothing selected", invert, 0, [false, false, true]);
    assert_fills(
        "inverted, both selected",
        |app| {
            invert(app);
            both(app);
        },
        0,
        [false, false, true],
    );
}

#[test]
fn subpath_selected_on_one_path_does_not_limit_another() {
    assert_fills("rectangle of Path 1 selected, Path 2 filled", |app| pick(app, PICK_RECTANGLE, false), 1, [false, false, true]);
}

#[test]
fn selected_subpath_of_layers_vector_mask_is_filled() {
    let mut app = app();
    let path = app.session.active().unwrap().doc.paths[0].path.clone();
    app.session
        .edit("mask", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().vector_mask = Some(photocraft_doc::VectorMask::new(path));
            Ok(())
        })
        .unwrap();
    app.ui.selected_path = None;
    app.ui.vector_mask_target = true;
    pick(&mut app, PICK_RECTANGLE, false);
    let before = steps(&app).len();
    apply(&mut app, PathsEvent::footer(PathsFooterButton::Fill, Vec::new(), Mods::NONE));
    assert_eq!(filled(&app), [true, false, false], "{}", app.ui.status);
    assert_eq!(steps(&app).len(), before + 1, "vector mask: one history step");
    assert_eq!(steps(&app).last().map(String::as_str), Some("Fill Path"), "vector mask");
}

#[test]
fn direct_selection_and_other_tools_fill_whole_path() {
    for tool in [Tool::DirectSelection, Tool::Brush, Tool::Pen] {
        let prepare = |app: &mut PhotocraftApp| {
            pick(app, PICK_RECTANGLE, false);
            app.ui.tool = tool;
        };
        assert_fills(&format!("{tool:?}"), prepare, 0, [true, true, false]);
    }
}
