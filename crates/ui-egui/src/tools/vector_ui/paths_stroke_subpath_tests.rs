//! #29329: with a part of a path selected by Path Selection, the Paths panel's Stroke Path button, its Alt+click and the
//! row menu's Stroke Path… stroke that part only, as the canvas menu's Stroke Subpath… does.

use craft::draw::ui::paths::{PathsCommands, PathsEvent, PathsFooterButton};
use craft::keymap::Mods;
use craft::ui::patterns::form_dialogs::HostedParamDialog;

use super::paths_panel::apply;
use super::*;
use crate::canvas_tool_menu::tests::confirm_hosted;
use crate::direct_select::PathRef;

/// On the rectangle's left edge, on the open line, and on the second path.
const RECTANGLE: [i32; 2] = [60, 90];
const LINE: [i32; 2] = [290, 60];
const OTHER: [i32; 2] = [290, 220];

/// The measured document: 400 × 300 with a saved path of a rectangle, 60,40 to 160,140, and an open line, 220,60 to 360,60.
/// A second saved path is a line at y = 220. Path Selection is the tool, and the first path is targeted.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let rectangle = json!({"closed": true, "knots": [[60, 40], [160, 40], [160, 140], [60, 140]]});
    let line = |y: i32| json!({"closed": false, "knots": [[220, y], [360, y]]});
    app.run("path.set", json!({"name": "Path 1", "path": {"subpaths": [rectangle, line(60)]}})).unwrap();
    app.run("path.set", json!({"name": "Path 2", "path": {"subpaths": [line(220)]}})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 5}})).unwrap();
    app.ui.selected_path = Some("Path 1".into());
    app.ui.tool = Tool::PathSelection;
    app
}

/// Selects the part under `at` with Path Selection, `add` to keep the others selected.
fn pick(app: &mut PhotocraftApp, at: [i32; 2], add: bool) {
    crate::path_components::press(app, at.map(f64::from), add);
}

fn click(app: &mut PhotocraftApp, row: usize, mods: Mods) {
    apply(app, PathsEvent::footer(PathsFooterButton::Stroke, vec![PathRef::Saved(row)], mods));
}

fn row_menu(app: &mut PhotocraftApp, row: usize) {
    apply(app, PathsEvent::command(PathsCommands::StrokePath, Some(PathRef::Saved(row))));
}

fn confirm(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    assert!(app.framework.dialogs.is_open::<HostedParamDialog>(), "the Stroke Path dialog is open");
    confirm_hosted(app, &ctx);
}

/// Whether the active layer is painted on the rectangle, on the line and on the second path.
fn painted(app: &PhotocraftApp) -> [bool; 3] {
    let st = app.session.active().unwrap();
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    [RECTANGLE, LINE, OTHER].map(|[x, y]| surface.rgba(x, y)[3] > 0.5)
}

fn steps(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries()
}

/// A way to ask for the stroke: its name, and what it does for the path in a row.
type Way = (&'static str, fn(&mut PhotocraftApp, usize));

/// Strokes row `row` in each of the three ways, on a fresh document that `prepare` sets up, and checks what was painted.
fn assert_strokes(case: &str, prepare: impl Fn(&mut PhotocraftApp), row: usize, want: [bool; 3]) {
    let ways: [Way; 3] = [
        ("click", |app, row| click(app, row, Mods::NONE)),
        ("Alt+click", |app, row| {
            click(app, row, Mods::ALT);
            confirm(app);
        }),
        ("row menu", |app, row| {
            row_menu(app, row);
            confirm(app);
        }),
    ];
    for (way, stroke) in ways {
        let mut app = app();
        prepare(&mut app);
        let before = steps(&app).len();
        stroke(&mut app, row);
        assert_eq!(painted(&app), want, "{case}, {way}");
        assert_eq!(steps(&app).len(), before + 1, "{case}, {way}: one history step");
        assert_eq!(steps(&app).last().map(String::as_str), Some("Stroke Path"), "{case}, {way}");
    }
}

#[test]
fn only_the_selected_part_is_stroked() {
    assert_strokes("the line selected", |app| pick(app, LINE, false), 0, [false, true, false]);
    assert_strokes("the rectangle selected", |app| pick(app, RECTANGLE, false), 0, [true, false, false]);
}

#[test]
fn every_part_is_stroked_with_none_or_all_of_them_selected() {
    assert_strokes("nothing selected", |_| {}, 0, [true, true, false]);
    let both = |app: &mut PhotocraftApp| {
        pick(app, LINE, false);
        pick(app, RECTANGLE, true);
    };
    assert_strokes("both selected", both, 0, [true, true, false]);
}

#[test]
fn a_part_selected_on_one_path_does_not_limit_another() {
    assert_strokes("the line of Path 1 selected, Path 2 stroked", |app| pick(app, LINE, false), 1, [false, false, true]);
}

/// With no row selected and no Work Path the button strokes the layer's vector mask, and its selected part too.
#[test]
fn a_part_of_the_layers_vector_mask_is_stroked() {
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
    pick(&mut app, LINE, false);
    apply(&mut app, PathsEvent::footer(PathsFooterButton::Stroke, Vec::new(), Mods::NONE));
    assert_eq!(painted(&app), [false, true, false], "{}", app.ui.status);
}

/// Direct Selection's anchors do not limit the panel, and neither does a selection made before another tool was picked.
#[test]
fn with_another_tool_the_whole_path_is_stroked() {
    for tool in [Tool::DirectSelection, Tool::Brush, Tool::Pen] {
        let prepare = |app: &mut PhotocraftApp| {
            pick(app, LINE, false);
            app.ui.tool = tool;
        };
        assert_strokes(&format!("{tool:?}"), prepare, 0, [true, true, false]);
    }
}

#[test]
fn escape_in_the_dialog_changes_nothing() {
    let mut app = app();
    pick(&mut app, LINE, false);
    let before = steps(&app);
    click(&mut app, 0, Mods::ALT);
    let id = app.framework.dialogs.stack().ids().next().expect("the dialog is open");
    let ctx = app.ctx().clone();
    app.framework.dialogs.cancel_by_id(&ctx, id);
    assert_eq!((painted(&app), steps(&app)), ([false; 3], before));
}
