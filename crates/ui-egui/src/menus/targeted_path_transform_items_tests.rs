//! #29673: a work or saved path selected in the Paths panel takes Edit › Free Transform Path and Transform Path whatever
//! the tool, and greys the two commands that work on the layer's pixels. Boxes that belong to a layer stay on it.

use photocraft_doc::vector::Path;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply};
use crate::state::Tool;

/// Opens a box that belongs to a layer.
type Begin = fn(&mut PhotocraftApp, &egui::Context) -> Result<(), String>;

const PIXEL_ITEMS: [&str; 2] = ["edit.contentAwareScale", "edit.puppetWarp"];

/// The measured document: a red square 50,50-150,150 on the active layer and the path `name`, 200,100-300,200, selected
/// in the Paths panel, with the Move tool.
fn app(name: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 50, "y": 50, "width": 100, "height": 100})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    let square = json!({"subpaths": [{"closed": true, "knots": [[200, 100], [300, 100], [300, 200], [200, 200]]}]});
    app.run("path.set", json!({"name": name, "path": square})).unwrap();
    app.sync_views();
    app.ui.selected_path = Some(name.into());
    app.ui.tool = Tool::Move;
    app
}

fn control(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    let (request, _reply) = ControlRequest::new(method, params);
    match crate::control::handle(app, &ctx, &request) {
        Reply::Done(reply) => reply,
        _ => panic!("expected an immediate reply to {method}"),
    }
}

/// `ui.menu.list`'s label of Free Transform and title of the submenu, and whether `ids` are enabled there.
fn listed<const N: usize>(app: &mut PhotocraftApp, ids: [&str; N]) -> ([String; 2], [bool; N]) {
    let list = control(app, "ui.menu.list", json!({}))["result"].as_array().unwrap().clone();
    let row = |id: &str| list.iter().find(|row| row["id"] == id).unwrap_or_else(|| panic!("{id} is listed"));
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    ([text(&row("edit.freeTransform")["label"]), text(&row("edit.transform.scale")["path"][1])], ids.map(|id| row(id)["enabled"] == true))
}

fn names(free: &str, submenu: &str) -> [String; 2] {
    [free.into(), submenu.into()]
}

fn invoke(app: &mut PhotocraftApp, id: &str) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, json!({})).unwrap_or_else(|e| panic!("{id}: {e}"));
}

/// The path, the layers' pixels and the number of History steps.
fn state(app: &PhotocraftApp) -> (Path, Vec<Option<photocraft_raster::Surface>>, usize) {
    let st = app.session.active().unwrap();
    let path = st.doc.work_path.as_ref().unwrap_or_else(|| &st.doc.paths[0].path).clone();
    (path, st.doc.layers.iter().map(|l| l.surface().cloned()).collect(), st.history.past_len())
}

fn box_path(app: &PhotocraftApp) -> Option<Value> {
    app.ui.transform.as_ref().expect("a box is open").path.clone()
}

#[test]
fn a_path_selected_in_the_panel_is_what_the_edit_menu_transforms_with_the_move_tool() {
    for name in ["work", "Path 1"] {
        let mut app = app(name);
        for tool in [Tool::RectMarquee, Tool::Pen, Tool::PathSelection, Tool::Move] {
            app.ui.tool = tool;
            let (labels, enabled) = listed(&mut app, ["edit.freeTransform", "edit.transform.scale", PIXEL_ITEMS[0], PIXEL_ITEMS[1]]);
            assert_eq!(labels, names("Free Transform Path", "Transform Path"), "{name}, {tool:?}");
            assert_eq!(enabled, [true, true, false, false], "{name}, {tool:?}: the box items are live, the layer's own are greyed");
        }
        for id in PIXEL_ITEMS {
            assert_ne!(control(&mut app, "ui.menu.invoke", json!({"id": id}))["ok"], true, "{id} is refused");
            assert!(app.ui.transform.is_none() && app.distort.puppet.is_none(), "{id} opened a session");
        }

        let before = state(&app);
        invoke(&mut app, "edit.freeTransform");
        assert_eq!(box_path(&app), Some(json!({"name": name})), "the box frames the path");
        app.ui.transform.as_mut().unwrap().edit_box(|b| *b = b.moved((1.0, 0.0).into()));
        crate::transform_tool::cancel(&mut app);
        assert!(state(&app) == before, "{name}: Escape changes nothing");

        invoke(&mut app, "edit.freeTransform");
        app.ui.transform.as_mut().unwrap().edit_box(|b| *b = b.moved((1.0, 0.0).into()));
        crate::transform_tool::commit(&mut app);
        let after = state(&app);
        assert_eq!(after.0.control_bounds(), Some((201.0, 100.0, 301.0, 200.0)), "{name}: the path moved");
        assert!(after.1 == before.1, "{name}: the layers' pixels stay");
        assert_eq!(after.2, before.2 + 1, "{name}: one step");
        assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Transform Path"));

        // A call that says how to scale opens nothing and works on the layer.
        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, PIXEL_ITEMS[0], json!({"scaleX": 50})).unwrap();
        assert!(app.ui.transform.is_none() && state(&app).1 != before.1, "{name}: the layer is scaled");
    }
}

/// Not measured with a pixel selection as well, so that case keeps the layer; and a box that belongs to a layer (Show
/// Transform Controls, a copy, a placed file, a smart object's Warp) is never the path's.
#[test]
fn the_layer_keeps_its_own_boxes_while_a_path_is_selected() {
    let open: [(&str, Begin); 5] = [
        ("controls", crate::transform_tool::begin_from_controls),
        ("frame", crate::transform_tool::begin_from_frame),
        ("copy", crate::transform_tool::begin_copy),
        ("placed", crate::transform_tool::begin_placed),
        ("smart object warp", |app, ctx| {
            app.run("layer.smartObjects.convertToSmartObject", json!({}))?;
            crate::menus::invoke(app, ctx, "layer.smartObjects.warp", json!({})).map(|_| ()).map_err(|e| e.to_string())
        }),
    ];
    // A copy, a placed file and a smart object's Warp stay the layer's with a path tool too.
    let cases = open.iter().map(|case| (case, Tool::Move)).chain(open[2..].iter().map(|case| (case, Tool::PathSelection)));
    for ((case, begin), tool) in cases {
        let mut app = app("work");
        app.ui.tool = tool;
        let ctx = app.ctx().clone();
        begin(&mut app, &ctx).unwrap_or_else(|e| panic!("{case}: {e}"));
        assert_eq!(box_path(&app), None, "{case}, {tool:?}: the box is on the layer");
        assert_eq!(listed(&mut app, []).0, names("Free Transform", "Transform"), "{case}, {tool:?}: the rows name the open box");
    }

    let mut app = app("work");
    app.run("select.rect", json!({"x": 60, "y": 60, "width": 20, "height": 20})).unwrap();
    assert_eq!(listed(&mut app, PIXEL_ITEMS), (names("Free Transform", "Transform"), [true, true]), "with a pixel selection");
    invoke(&mut app, "edit.freeTransform");
    assert_eq!(box_path(&app), None, "with a pixel selection the box is on the layer");
}

/// On the Background alone Rotate is greyed with a saved path selected, which it doesn't turn, but over that path's open
/// box it turns the box. A selected work path it turns itself (#29734), so there it is live.
#[test]
fn rotate_is_live_on_the_background_when_it_turns_the_path() {
    let mut app = app("Path 1");
    let background = app.session.active().unwrap().doc.layers[0].id;
    app.run("layer.select", json!({"layer": background.0})).unwrap();
    app.ui.selected_path = Some("Path 1".into());
    assert_eq!(listed(&mut app, ["edit.freeTransform", "edit.transform.rotate180"]).1, [true, false], "no box open");
    let square = json!({"subpaths": [{"closed": true, "knots": [[200, 100], [300, 100], [300, 200], [200, 200]]}]});
    app.run("path.set", json!({"name": "work", "path": square})).unwrap();
    app.ui.selected_path = Some("Path 1".into());
    assert_eq!(listed(&mut app, ["edit.transform.rotate180"]).1, [false], "the saved path");
    app.ui.selected_path = Some("work".into());
    assert_eq!(listed(&mut app, ["edit.transform.rotate180"]).1, [true], "the work path");
    let before = state(&app);
    invoke(&mut app, "edit.transform.rotate90Cw");
    assert!(state(&app).0 != before.0 && state(&app).1 == before.1, "the path turns, the Background stays");
    app.ui.selected_path = Some("Path 1".into());
    invoke(&mut app, "edit.freeTransform");
    assert_eq!(listed(&mut app, ["edit.transform.rotate180"]), (names("Free Transform Path", "Transform Path"), [true]), "the path's box");
}

#[test]
fn with_no_document_open_the_rows_name_the_path_and_are_greyed() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let shown = listed(&mut app, ["edit.freeTransform", "edit.transform.scale"]);
    assert_eq!(shown, (names("Free Transform Path", "Transform Path"), [false, false]));
}
