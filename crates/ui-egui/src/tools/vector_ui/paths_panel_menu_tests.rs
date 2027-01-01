//! #31548: the Paths panel's own menu: the reference application's entries in its order and grouping, New Path… read as
//! Save Path… on the Work Path and a layer's own path, Fill/Stroke Path… read as Fill/Stroke Subpath… with subpaths
//! selected, the measured enabled states, and every entry running what the button or row menu entry of its name runs.

use craft::draw::ui::paths::PathsCommands;
use craft::ui::menu::PanelRow;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use craft::ui::runtime::commands::CommandRef;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};

use super::paths_panel::{PathsMenuCommand as C, paths_menu_rows, paths_menu_states, paths_run_fired, paths_shown_menu_rows};
use super::*;
use crate::canvas_tool_menu::tests::confirm_hosted;

/// A 200 × 200 document: the Background, a pixel layer "Layer 1", a shape layer "Shape" (a rectangle), the saved path
/// "Path 1" (a closed square, 20,20 to 120,120) and a Work Path. "Layer 1" is active and nothing is targeted.
struct Doc {
    app: Box<PhotocraftApp>,
    pixel: u64,
    shape: u64,
}

fn doc() -> Doc {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
    let shape = app.run("shape.create", json!({"kind": "rect", "rect": [140, 140, 40, 40]})).unwrap()["layer"].as_u64().unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let pixel = app.session.active().unwrap().active_layer.unwrap().0;
    let square = json!({"closed": true, "knots": [[20, 20], [120, 20], [120, 120], [20, 120]]});
    app.run("path.set", json!({"name": "Path 1", "path": {"subpaths": [square]}})).unwrap();
    app.run("path.set", json!({"path": {"subpaths": [{"closed": false, "knots": [[30, 160], [110, 160]]}]}})).unwrap();
    app.ui.selected_path = None;
    app.sync_views();
    Doc { app, pixel, shape }
}

fn target(app: &mut PhotocraftApp, name: Option<&str>) {
    app.ui.selected_path = name.map(str::to_owned);
    app.ui.selected_path_saved = false;
}

fn select_layer(app: &mut PhotocraftApp, layer: u64) {
    app.run("layer.select", json!({"layer": layer})).unwrap();
}

/// The open menu's labels top to bottom, a separator as "-".
fn labels(app: &PhotocraftApp) -> Vec<String> {
    row_labels(paths_shown_menu_rows(app))
}

fn row_labels(rows: Vec<PanelRow>) -> Vec<String> {
    rows.into_iter()
        .map(|row| match row {
            PanelRow::Separator => "-".to_owned(),
            PanelRow::Labelled(label, _) => label.as_str().to_owned(),
            other => panic!("a labelled row: {other:?}"),
        })
        .collect()
}

fn enabled(app: &PhotocraftApp, command: C) -> bool {
    paths_menu_states(app).into_iter().find(|(c, _)| *c == CommandRef::from(command)).map(|(_, s)| s.is_enabled()).expect("every entry has a state")
}

fn fire(app: &mut PhotocraftApp, command: C) {
    let ctx = app.ctx().clone();
    assert!(paths_run_fired(app, &ctx, &CommandRef::from(command)), "the entry is the Paths menu's");
}

fn saved_names(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().doc.paths.iter().map(|p| p.name.clone()).collect()
}

fn last_step(app: &PhotocraftApp) -> String {
    app.session.active().unwrap().history.entries().last().cloned().unwrap_or_default()
}

const MENU: [&str; 16] = [
    "New Path…",
    "Duplicate Path…",
    "Delete Path",
    "-",
    "Make Work Path…",
    "-",
    "Make Selection…",
    "Fill Path…",
    "Stroke Path…",
    "-",
    "Clipping Path…",
    "-",
    "Make Symmetry Path",
    "Disable Symmetry Path",
    "-",
    "Panel Options…",
];

#[test]
fn the_menu_lists_the_entries_in_the_reference_order() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let d = doc();
    assert_eq!(labels(&d.app), MENU);
}

/// Opens the Paths panel's menu as the dock shows it: the labels of its rows top to bottom.
fn open_docked_menu(h: &mut egui_kittest::Harness<'static, Box<PhotocraftApp>>) -> Vec<String> {
    let at = h.get_by_role_and_label(Role::TabPanel, "Paths").get_by_role_and_label(Role::Button, "Panel Menu").rect().center();
    click(h, at);
    let mut rows: Vec<(f32, String)> = [Role::MenuItem, Role::MenuItemCheckBox, Role::MenuItemRadio]
        .into_iter()
        .flat_map(|role| {
            h.query_all_by_role(role).map(|n| (n.rect().center().y, n.accesskit_node().label().unwrap_or_default().to_string())).collect::<Vec<_>>()
        })
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, label)| label).collect()
}

fn click(h: &mut egui_kittest::Harness<'static, Box<PhotocraftApp>>, at: egui::Pos2) {
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(8);
}

// The docked tab has the menu button; after the dock's Tab Group its menu lists the entries and ends with the dock's
// Close and Close Tab Group only, and a click on an entry runs it through the panel's entry, with the menu's state.
#[test]
fn the_docked_paths_tab_has_the_menu_and_a_click_runs_its_entry() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut d = doc();
    crate::panels::panel_docking::show_panel(&mut d.app, "paths", Some(true)).unwrap();
    d.app.run("window.panel.activate", json!({"panel": "paths"})).unwrap();
    target(&mut d.app, Some("Path 1"));
    let mut h = crate::input::shortcut_dispatch::tests::app_harness(d.app);
    h.run_steps(4);
    let shown: Vec<String> = open_docked_menu(&mut h);
    // Every panel menu starts with the dock's Tab Group ▸ (#19814).
    let mut want = vec!["Tab Group".to_owned()];
    want.extend(MENU.iter().filter(|l| **l != "-").map(|l| (*l).to_owned()));
    want.extend(["Close".to_owned(), "Close Tab Group".to_owned()]);
    assert_eq!(shown, want);
    assert!(h.get_by_label("Panel Options…").accesskit_node().is_disabled(), "Panel Options has no dialog yet");
    assert!(!h.get_by_label("Duplicate Path…").accesskit_node().is_disabled(), "a saved path can be duplicated");

    let at = h.get_by_label("Duplicate Path…").rect().center();
    click(&mut h, at);
    assert_eq!(saved_names(h.state()), ["Path 1", "Path 1 copy"], "the click duplicated the targeted path");
    assert_eq!(h.state().ui.selected_path.as_deref(), Some("Path 1 copy"), "the copy is the target, as the row menu's");
}

#[test]
fn new_path_reads_save_path_on_the_work_path_and_a_layer_path() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut d = doc();
    let first = |app: &PhotocraftApp| labels(app).remove(0);
    assert_eq!(first(&d.app), "New Path…", "nothing targeted");
    target(&mut d.app, Some("Path 1"));
    assert_eq!(first(&d.app), "New Path…", "a saved path");
    target(&mut d.app, Some("work"));
    assert_eq!(first(&d.app), "Save Path…", "the Work Path");
    select_layer(&mut d.app, d.shape);
    target(&mut d.app, Some("layer"));
    assert_eq!(first(&d.app), "Save Path…", "the shape path");
    // Keyboard Shortcuts and Edit › Menus list the fixed labels, whatever is targeted.
    assert_eq!(row_labels(paths_menu_rows(&d.app)).remove(0), "New Path…", "the listed label");
}

/// The measured table, one column at a time: New/Save, Duplicate, Delete, Make Selection, Fill, Stroke, Make Symmetry
/// Path.
#[test]
fn the_enabled_states_follow_the_table() {
    let rows = [C::NewPath, C::DuplicatePath, C::DeletePath, C::MakeSelection, C::FillPath, C::StrokePath, C::MakeSymmetryPath];
    let mut d = doc();
    let (pixel, shape) = (d.pixel, d.shape);
    let columns: [(&str, u64, Option<&str>, [bool; 7]); 5] = [
        ("nothing targeted", pixel, None, [true, false, false, false, false, false, false]),
        ("saved path", pixel, Some("Path 1"), [true, true, true, true, true, true, true]),
        ("Work Path", pixel, Some("work"), [true, false, true, true, true, true, true]),
        ("shape path, shape layer active", shape, Some("layer"), [true, false, true, true, false, false, false]),
        ("Work Path, shape layer active", shape, Some("work"), [true, false, true, true, false, false, true]),
    ];
    for (column, layer, name, want) in columns {
        select_layer(&mut d.app, layer);
        target(&mut d.app, name);
        let got = rows.map(|row| enabled(&d.app, row));
        assert_eq!(got, want, "{column}: {rows:?}");
        assert!(!enabled(&d.app, C::PanelOptions), "{column}: Panel Options has no dialog yet");
        assert!(!enabled(&d.app, C::DisableSymmetryPath), "{column}: no symmetry path exists");
        assert!(!enabled(&d.app, C::MakeWorkPath), "{column}: no selection");
    }
}

#[test]
fn make_work_path_needs_a_selection() {
    let mut d = doc();
    assert!(!enabled(&d.app, C::MakeWorkPath));
    d.app.run("select.rect", json!({"x": 10, "y": 10, "width": 50, "height": 50})).unwrap();
    for name in [None, Some("Path 1"), Some("work")] {
        target(&mut d.app, name);
        assert!(enabled(&d.app, C::MakeWorkPath), "{name:?}");
    }
}

#[test]
fn fill_and_stroke_grey_on_a_hidden_or_locked_layer() {
    for (case, command, params) in [
        ("hidden", "layer.hideLayers", json!({})),
        ("Lock All", "layer.lockLayers", json!({"all": true})),
        ("Lock Image Pixels", "layer.lockLayers", json!({"pixels": true})),
    ] {
        let mut d = doc();
        target(&mut d.app, Some("Path 1"));
        assert!(enabled(&d.app, C::FillPath) && enabled(&d.app, C::StrokePath), "{case}: on before");
        d.app.run(command, params).unwrap();
        assert!(!enabled(&d.app, C::FillPath), "{case}: Fill Path");
        assert!(!enabled(&d.app, C::StrokePath), "{case}: Stroke Path");
        assert!(enabled(&d.app, C::MakeSelection), "{case}: Make Selection stays on");
    }
}

#[test]
fn the_symmetry_entries_follow_the_symmetry_path() {
    let mut d = doc();
    target(&mut d.app, Some("Path 1"));
    fire(&mut d.app, C::MakeSymmetryPath);
    let source = |app: &PhotocraftApp| app.session.active().unwrap().symmetry.as_ref().and_then(|s| s.path_source()).map(str::to_owned);
    assert_eq!(source(&d.app).as_deref(), Some("Path 1"), "Make Symmetry Path made the targeted path the symmetry");
    assert!(!enabled(&d.app, C::MakeSymmetryPath), "the symmetry path's row greys Make");
    assert!(enabled(&d.app, C::DisableSymmetryPath), "a symmetry path exists");
    target(&mut d.app, Some("work"));
    assert!(enabled(&d.app, C::MakeSymmetryPath), "another path offers Make");
    fire(&mut d.app, C::DisableSymmetryPath);
    assert!(d.app.session.active().unwrap().symmetry.is_none(), "Disable Symmetry Path ended it");
    assert!(!enabled(&d.app, C::DisableSymmetryPath));
}

#[test]
fn clipping_path_opens_its_dialog_on_the_targeted_saved_path() {
    let mut d = doc();
    assert!(!enabled(&d.app, C::ClippingPath), "nothing targeted: the dialog has no path to set");
    target(&mut d.app, Some("work"));
    assert!(!enabled(&d.app, C::ClippingPath), "only a saved path can be the clipping path");
    target(&mut d.app, Some("Path 1"));
    assert!(enabled(&d.app, C::ClippingPath));
    fire(&mut d.app, C::ClippingPath);
    let ctx = d.app.ctx().clone();
    confirm_hosted(&mut d.app, &ctx);
    let clipping = d.app.session.active().unwrap().doc.clipping_path.as_ref().map(|c| c.name.clone());
    assert_eq!(clipping.as_deref(), Some("Path 1"));
}

#[test]
fn make_work_path_opens_its_dialog() {
    let mut d = doc();
    d.app.run("select.rect", json!({"x": 10, "y": 10, "width": 50, "height": 50})).unwrap();
    fire(&mut d.app, C::MakeWorkPath);
    assert!(d.app.framework.dialogs.is_open::<HostedParamDialog>(), "Make Work Path… asks for the tolerance");
    assert!(d.app.session.active().unwrap().doc.selection.is_some(), "nothing ran before OK");
    let ctx = d.app.ctx().clone();
    confirm_hosted(&mut d.app, &ctx);
    assert!(d.app.session.active().unwrap().doc.selection.is_none(), "OK made the selection the Work Path");
    assert_eq!(last_step(&d.app), "Make Path");
}

#[test]
fn the_path_entries_run_what_the_row_menu_runs() {
    let mut d = doc();
    target(&mut d.app, Some("Path 1"));
    fire(&mut d.app, C::MakeSelection);
    assert!(d.app.session.active().unwrap().doc.selection.is_some(), "Make Selection loaded the path");

    let mut d = doc();
    target(&mut d.app, Some("Path 1"));
    fire(&mut d.app, C::FillPath);
    let st = d.app.session.active().unwrap();
    let surface = st.doc.layer(photocraft_doc::LayerId(d.pixel)).unwrap().surface().unwrap();
    assert!(surface.rgba(60, 60)[3] > 0.5 && surface.rgba(160, 60)[3] < 0.5, "Fill Path filled the square on the active layer");

    let mut d = doc();
    target(&mut d.app, Some("Path 1"));
    fire(&mut d.app, C::StrokePath);
    assert!(d.app.framework.dialogs.is_open::<HostedParamDialog>(), "Stroke Path… asks for the tool, as the row menu's");

    let mut d = doc();
    target(&mut d.app, Some("Path 1"));
    fire(&mut d.app, C::DeletePath);
    assert!(saved_names(&d.app).is_empty(), "Delete Path deleted the targeted path");
}

#[test]
fn the_new_and_save_entry() {
    // Nothing targeted: the new button's new path.
    let mut d = doc();
    fire(&mut d.app, C::NewPath);
    assert_eq!(saved_names(&d.app), ["Path 1", "Path 2"]);
    assert_eq!(d.app.ui.selected_path.as_deref(), Some("Path 2"));
    assert_eq!(last_step(&d.app), "New Path");

    // The Work Path: the row menu's Save Path.
    let mut d = doc();
    target(&mut d.app, Some("work"));
    fire(&mut d.app, C::NewPath);
    let st = d.app.session.active().unwrap();
    assert!(st.doc.work_path.is_none(), "the Work Path was saved");
    assert_eq!(saved_names(&d.app), ["Path 1", "Path 2"]);
    assert_eq!(d.app.ui.selected_path.as_deref(), Some("Path 2"), "the saved Work Path is the target");
    assert!(enabled(&d.app, C::DeletePath), "and the path entries act on it");

    // A shape path: its outline saved as a new path; the shape layer keeps its path.
    let mut d = doc();
    select_layer(&mut d.app, d.shape);
    target(&mut d.app, Some("layer"));
    fire(&mut d.app, C::NewPath);
    let st = d.app.session.active().unwrap();
    let LayerContent::Shape(shape) = &st.doc.layer(photocraft_doc::LayerId(d.shape)).unwrap().content else { panic!("still a shape layer") };
    assert_eq!(saved_names(&d.app), ["Path 1", "Path 2"]);
    assert_eq!(st.doc.paths[1].path, shape.path, "the new path is the shape's outline");
    assert_eq!(last_step(&d.app), "Save Path");
    assert_eq!(d.app.ui.selected_path.as_deref(), Some("Path 2"), "the saved path is the target");
}

#[test]
fn fill_and_stroke_read_subpath_and_open_the_subpath_dialog_with_subpaths_selected() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut d = doc();
    target(&mut d.app, Some("Path 1"));
    d.app.ui.tool = Tool::PathSelection;
    crate::path_components::press(&mut d.app, [20.0, 70.0], false);
    let all = labels(&d.app);
    assert_eq!((all[7].as_str(), all[8].as_str()), ("Fill Subpath…", "Stroke Subpath…"));
    fire(&mut d.app, C::FillPath);
    let dialogs = &d.app.framework.dialogs;
    let dialog = dialogs.stack().ids().find_map(|id| dialogs.get_by_id::<HostedParamDialog>(id)).expect("Fill Subpath… opens the Fill Path dialog");
    assert_eq!(dialog.fields().text("subpaths"), Some("0"), "for the selected subpath only");
}

// A greyed entry fired anyway (a stale menu, automation) changes nothing.
#[test]
fn a_greyed_entry_does_nothing() {
    let mut d = doc();
    let before = d.app.session.active().unwrap().history.entries().len();
    for command in [C::DuplicatePath, C::DeletePath, C::MakeSelection, C::FillPath, C::StrokePath, C::ClippingPath, C::MakeSymmetryPath, C::PanelOptions] {
        fire(&mut d.app, command);
    }
    assert_eq!(d.app.session.active().unwrap().history.entries().len(), before);
    assert!(!d.app.framework.dialogs.is_open::<HostedParamDialog>());
    let options = d.app.ui.status.clone();
    assert!(!options.is_empty(), "Panel Options, fired last, says why");
    fire(&mut d.app, C::DeletePath);
    assert!(d.app.ui.status_error, "a greyed entry is reported as an error");
    assert!(!d.app.ui.status.is_empty() && d.app.ui.status != options, "the other greyed entries say they did not run, in words of their own");
    // An entry that would act if the guard were gone: Fill Path on the targeted path of a hidden layer.
    let mut d = doc();
    target(&mut d.app, Some("Path 1"));
    d.app.run("layer.hideLayers", json!({})).unwrap();
    let before = d.app.session.active().unwrap().history.entries().len();
    fire(&mut d.app, C::FillPath);
    assert_eq!(d.app.session.active().unwrap().history.entries().len(), before, "a hidden layer is not filled");
    assert!(d.app.ui.status_error, "and the status says why");
    // A command of another set is not the Paths menu's.
    let ctx = d.app.ctx().clone();
    assert!(!paths_run_fired(&mut d.app, &ctx, &CommandRef::from(PathsCommands::DuplicatePath)));
}

/// A pixel layer in a hidden or locked group is hidden or locked too: Fill and Stroke grey, as on a hidden or locked
/// layer of its own.
#[test]
fn fill_and_stroke_grey_in_a_hidden_or_locked_group() {
    for (case, command, params) in
        [("hidden group", "layer.hideLayers", json!({})), ("group with Lock All", "layer.lockLayers", json!({"all": true}))]
    {
        let mut d = doc();
        d.app.run("layer.groupLayers", json!({})).unwrap();
        let group = d.app.session.active().unwrap().active_layer.unwrap().0;
        assert_ne!(group, d.pixel, "{case}: the group is active");
        d.app.run(command, params).unwrap();
        select_layer(&mut d.app, d.pixel);
        target(&mut d.app, Some("Path 1"));
        assert!(!enabled(&d.app, C::FillPath), "{case}: Fill Path");
        assert!(!enabled(&d.app, C::StrokePath), "{case}: Stroke Path");
    }
}

/// With a layer mask targeted Stroke Path paints the mask of a pixel or an adjustment layer and Fill Path the layer's
/// pixels, so the entries ask for what those runs ask for: Stroke greys on Lock All and on a hidden layer only, Fill also
/// on Lock Image Pixels and on a layer that is not a pixel layer.
#[test]
fn with_a_mask_targeted_fill_and_stroke_grey_as_their_runs_refuse() {
    let mask_on = |d: &mut Doc, layer: u64| {
        select_layer(&mut d.app, layer);
        // An adjustment layer has its mask already.
        let _ = d.app.run("layer.layerMask.revealAll", json!({}));
        d.app.run("channel.target.layerMask", json!({})).unwrap();
        target(&mut d.app, Some("Path 1"));
    };
    for (case, change, fill, stroke) in [
        ("unlocked", None, true, true),
        ("hidden", Some(("layer.hideLayers", json!({}))), false, false),
        ("Lock All", Some(("layer.lockLayers", json!({"all": true}))), false, false),
        ("Lock Image Pixels", Some(("layer.lockLayers", json!({"pixels": true}))), false, true),
    ] {
        let mut d = doc();
        let pixel = d.pixel;
        mask_on(&mut d, pixel);
        if let Some((command, params)) = change {
            d.app.run(command, params).unwrap();
        }
        assert_eq!(enabled(&d.app, C::FillPath), fill, "{case}: Fill Path");
        assert_eq!(enabled(&d.app, C::StrokePath), stroke, "{case}: Stroke Path");
    }
    // An adjustment layer has no pixels: its mask takes the stroke, and Fill Path has nothing to fill.
    let mut d = doc();
    let adjustment = d.app.run("layer.newAdjustmentLayer.invert", json!({})).unwrap()["layer"].as_u64().unwrap();
    mask_on(&mut d, adjustment);
    assert!(!enabled(&d.app, C::FillPath), "Fill Path on an adjustment layer's mask");
    assert!(enabled(&d.app, C::StrokePath), "Stroke Path on an adjustment layer's mask");
}

/// With several layers selected the engine refuses to fill or stroke: the entries grey.
#[test]
fn fill_and_stroke_grey_with_several_layers_selected() {
    let mut d = doc();
    target(&mut d.app, Some("Path 1"));
    let background = d.app.session.active().unwrap().doc.layers.first().map(|l| l.id.0).unwrap();
    d.app.run("layer.select", json!({"layers": [d.pixel, background]})).unwrap();
    assert!(!enabled(&d.app, C::FillPath) && !enabled(&d.app, C::StrokePath));
}

/// A saved path called "layer" can't be made the symmetry from this menu: `paint.symmetryFromPath` takes the name and
/// would read the active layer's own path.
#[test]
fn make_symmetry_greys_on_a_saved_path_called_layer() {
    let mut d = doc();
    d.app.run("path.rename", json!({"name": "Path 1", "to": "layer"})).unwrap();
    select_layer(&mut d.app, d.shape);
    d.app.ui.selected_path = Some("layer".into());
    d.app.ui.selected_path_saved = true;
    assert!(enabled(&d.app, C::DeletePath), "the saved path is targeted");
    assert!(!enabled(&d.app, C::MakeSymmetryPath));
    // The row's own menu greys it too.
    let key = crate::direct_select::PathRef::Saved(0);
    let rows = super::paths_panel::symmetry_entries(&d.app, &key);
    let make = rows.iter().find_map(|row| match row {
        craft::ui::menu::MenuRow::Entry(entry) if entry.value().is_some_and(|v| v == super::paths_panel::MAKE_SYMMETRY_PATH) => {
            Some(entry.is_enabled())
        }
        _ => None,
    });
    assert_eq!(make, Some(false), "the row menu's Make Symmetry Path");
}

/// Make Selection… with subpaths selected by Path Selection opens the dialog for those subpaths, as Fill Subpath… does.
#[test]
fn make_selection_takes_the_selected_subpaths() {
    let mut d = doc();
    target(&mut d.app, Some("Path 1"));
    d.app.ui.tool = Tool::PathSelection;
    crate::path_components::press(&mut d.app, [20.0, 70.0], false);
    fire(&mut d.app, C::MakeSelection);
    let dialogs = &d.app.framework.dialogs;
    let dialog = dialogs.stack().ids().find_map(|id| dialogs.get_by_id::<HostedParamDialog>(id)).expect("Make Selection… opens its dialog");
    assert_eq!(dialog.fields().text("subpaths"), Some("0"), "for the selected subpath only");
}
