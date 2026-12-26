//! What an open layer Free Transform holds in the Layers panel's header: a live shape's box the whole header (#17889),
//! a changed box the filter bar and the lock row of a pixel, type or linked smart object layer, and a linked smart
//! object's its Fill too (#20038). All images and layers are synthetic; no external fixture is used.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{Layer, LayerContent, LayerId, SmartSource};
use photocraft_engine::Session;
use serde_json::json;

use super::TransformHold;
use crate::PhotocraftApp;
use crate::layers_panel_nodes::{H, click, harness, layer_id};

const NOTHING: TransformHold = TransformHold { blend: false, fill: false, filter: false, locks: false };
const FILTER_AND_LOCKS: TransformHold = TransformHold { filter: true, locks: true, ..NOTHING };
const LINKED: TransformHold = TransformHold { fill: true, ..FILTER_AND_LOCKS };
const EVERYTHING: TransformHold = TransformHold { blend: true, ..LINKED };

/// A document with the layers "Pixel", "Linked" (a smart object linked to a file) and "Shape" (a live shape, active),
/// each at 63 % opacity and 47 % fill.
fn session() -> Session {
    let mut s = Session::new();
    s.edit_prefs(|p| p.general.auto_show_home_screen = false);
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    let values = |s: &mut Session, name: &str| {
        s.execute("layer.renameLayer", json!({"name": name})).unwrap();
        s.execute("layer.setProps", json!({"opacity": 0.63, "fill": 0.47})).unwrap();
    };
    pixels(&mut s);
    values(&mut s, "Pixel");
    pixels(&mut s);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    // The object's own source, written out as the file it links to.
    let path = std::env::temp_dir().join(format!("pcraft-20038-{}-{}", std::process::id(), s.active().unwrap().doc.id.0));
    s.edit("test setup", |doc, active| {
        let LayerContent::Smart(smart) = &mut doc.layer_mut(active.unwrap()).unwrap().content else { panic!("a smart object") };
        let SmartSource::Embedded { file_name, bytes } = &smart.source else { panic!("an embedded source") };
        let file = path.with_extension(std::path::Path::new(file_name).extension().unwrap_or_default());
        std::fs::write(&file, bytes.as_slice()).unwrap();
        smart.source = SmartSource::Linked { path: file.to_string_lossy().into_owned() };
        Ok(())
    })
    .unwrap();
    values(&mut s, "Linked");
    shape(&mut s);
    values(&mut s, "Shape");
    s
}

fn pixels(s: &mut Session) {
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#4477aa"})).unwrap();
}

fn shape(s: &mut Session) {
    s.execute("shape.create", json!({"kind": "rect", "rect": [10, 10, 40, 30], "fill": "#4477aa"})).unwrap();
}

/// Selects the layers `names`, the first one active, and opens Free Transform on them.
fn open(app: &mut PhotocraftApp, names: &[&str]) {
    let ids: Vec<LayerId> = names.iter().map(|name| layer_id(app, name)).collect();
    app.session.restore_layer_selection(Some(ids[0]), &ids, Some(ids[0])).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "edit.freeTransform", json!({})).unwrap();
    let transform = app.ui.transform.as_ref().unwrap();
    assert!(transform.untouched(), "{names:?}: the box opens unchanged");
    assert_eq!(transform.layer, ids[0].0, "{names:?}: the active layer is the box's first one");
    assert!(
        ids.len() == 1 || (transform.layers.len() == ids.len() && ids.iter().all(|id| transform.layers.contains(&id.0))),
        "{names:?}: the box holds exactly the selected layers"
    );
}

/// The first change of the box: a turn.
fn change(app: &mut PhotocraftApp) {
    let transform = app.ui.transform.as_mut().unwrap();
    transform.edit_box(|b| *b = b.turned_about_pivot(0.38));
    assert!(!transform.untouched(), "the box has been changed");
}

#[test]
fn the_box_holds_the_header_by_the_layers_it_transforms_and_whether_it_changed() {
    let mut s = session();
    s.execute("type.create", json!({"text": "Synthetic", "size": 18, "x": 4, "y": 30})).unwrap();
    s.execute("layer.renameLayer", json!({"name": "Type"})).unwrap();
    pixels(&mut s);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute("layer.renameLayer", json!({"name": "Embedded"})).unwrap();
    shape(&mut s);
    s.execute("layer.renameLayer", json!({"name": "Path"})).unwrap();
    s.edit("test setup", |doc, active| {
        let LayerContent::Shape(shape) = &mut doc.layer_mut(active.unwrap()).unwrap().content else { panic!("a shape") };
        shape.live = None;
        Ok(())
    })
    .unwrap();
    let mut app = PhotocraftApp::new(s, crate::Services::default());
    app.ui.tool = crate::state::Tool::Move;

    for (names, opened, changed) in [
        (&["Pixel"][..], NOTHING, FILTER_AND_LOCKS),
        (&["Type"], NOTHING, FILTER_AND_LOCKS),
        (&["Linked"], NOTHING, LINKED),
        (&["Embedded"], NOTHING, NOTHING),
        (&["Shape"], EVERYTHING, EVERYTHING),
        // A shape that is only a path is not live.
        (&["Path"], NOTHING, NOTHING),
        // One live shape among the layers is enough, whichever is active.
        (&["Pixel", "Shape"], EVERYTHING, EVERYTHING),
        (&["Shape", "Pixel"], EVERYTHING, EVERYTHING),
        (&["Pixel", "Path"], NOTHING, FILTER_AND_LOCKS),
    ] {
        open(&mut app, names);
        assert_eq!(super::transform_hold(&app), opened, "{names:?}: the unchanged box");
        change(&mut app);
        assert_eq!(super::transform_hold(&app), changed, "{names:?}: the changed box");
        crate::transform_tool::cancel(&mut app);
        assert_eq!(super::transform_hold(&app), NOTHING, "{names:?}: no box");
    }
}

fn layer(h: &H, name: &str) -> Layer {
    h.state().session.active().unwrap().doc.layer(layer_id(h.state(), name)).unwrap().clone()
}

fn history(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn disabled(h: &H, role: Role, name: &str) -> bool {
    h.get_by_role_and_label(Role::TabPanel, "Layers").get_by_role_and_label(role, name).accesskit_node().is_disabled()
}

fn center(h: &H, role: Role, name: &str) -> egui::Pos2 {
    h.get_by_role_and_label(Role::TabPanel, "Layers").get_by_role_and_label(role, name).rect().center()
}

/// The header greys what `hold` names and shows the layer's stored values; the rows and the footer stay live. A layer
/// without pixels of its own never takes the pixel locks (#32061).
fn header(h: &H, hold: TransformHold, pixel_locks: bool) {
    header_with_values(h, hold, pixel_locks, (63.0, 47.0));
}

/// [`header`] for a layer whose stored opacity and fill (in percent) are `values`.
fn header_with_values(h: &H, hold: TransformHold, pixel_locks: bool, values: (f64, f64)) {
    for (role, name, expected) in [
        (Role::ComboBox, "Kind filter type", hold.filter),
        (Role::Button, "Filter for pixel layers", hold.filter),
        (Role::Button, "Filter for adjustment layers", hold.filter),
        (Role::Button, "Filter for type layers", hold.filter),
        (Role::Button, "Filter for shape layers", hold.filter),
        (Role::Button, "Filter for smart objects", hold.filter),
        (Role::ComboBox, "Blend Mode", hold.blend),
        (Role::SpinButton, "Opacity", hold.blend),
        (Role::SpinButton, "Fill", hold.fill),
        (Role::Button, "Lock transparent pixels", hold.locks || !pixel_locks),
        (Role::Button, "Lock image pixels", hold.locks || !pixel_locks),
        (Role::Button, "Lock position", hold.locks),
        (Role::Button, "Prevent auto-nesting in and out of Artboards and Frames", hold.locks),
        (Role::Button, "Lock all", hold.locks),
        (Role::TreeItem, "Pixel", false),
        (Role::TreeItem, "Linked", false),
        (Role::TreeItem, "Shape", false),
        (Role::Button, "Create a new layer", false),
    ] {
        assert_eq!(disabled(h, role, name), expected, "{name} with {hold:?}");
    }
    for name in ["Pixel", "Linked", "Shape"] {
        assert!(!h.get_by_label(&format!("Visibility {name}")).accesskit_node().is_disabled(), "the eye of {name} stays enabled with {hold:?}");
    }
    let panel = h.get_by_role_and_label(Role::TabPanel, "Layers");
    for (name, expected) in [("Opacity", values.0), ("Fill", values.1)] {
        let value = panel.get_by_role_and_label(Role::SpinButton, name).accesskit_node().numeric_value().unwrap();
        assert!((value - expected).abs() < 0.001, "{name} shows its stored value, also when greyed: {value}");
    }
}

fn type_into(h: &mut H, name: &str, text: &str) {
    let at = center(h, Role::SpinButton, name);
    click(h, at, Modifiers::NONE);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text(text.into()));
    h.key_press(Key::Tab);
    h.run_steps(4);
}

/// The panel draws [`super::transform_hold`] each time the box opens, changes and closes, and a held control does
/// nothing.
#[test]
fn the_header_greys_what_the_box_holds_and_the_rest_still_edits_the_layer() {
    let mut h = harness(session());
    h.state_mut().ui.layers_settings.show_filters = true;
    h.state_mut().ui.tool = crate::state::Tool::Move;
    h.run_steps(4);
    let (before, count, filter) = (layer(&h, "Shape"), history(&h), h.state().ui.layer_filter.clone());
    header(&h, NOTHING, false);
    open(h.state_mut(), &["Shape", "Pixel"]);
    h.run_steps(4);
    header(&h, EVERYTHING, true);
    for (role, name) in [
        (Role::ComboBox, "Kind filter type"),
        (Role::Button, "Filter for pixel layers"),
        (Role::ComboBox, "Blend Mode"),
        (Role::SpinButton, "Opacity"),
        (Role::SpinButton, "Fill"),
        (Role::Button, "Lock all"),
    ] {
        let at = center(&h, role, name);
        click(&mut h, at, Modifiers::NONE);
        assert!(h.query_by_role(Role::ListBox).is_none() && h.query_by_role(Role::Menu).is_none(), "{name} opens nothing");
        assert!(!h.ctx.text_edit_focused(), "{name} takes no typing");
        assert_eq!(h.state().ui.layer_filter, filter, "{name} changes no filter");
        assert_eq!((layer(&h, "Shape"), history(&h)), (before.clone(), count), "{name} changes no layer");
    }
    assert!(h.state().ui.transform.is_some(), "the clicks leave the box open");
    crate::transform_tool::commit(h.state_mut());
    h.run_steps(4);
    assert!(h.state().ui.transform.is_none(), "Done closes the box");
    header(&h, NOTHING, true);
    assert_eq!((layer(&h, "Shape"), history(&h)), (before, count), "the box left the layer alone");

    open(h.state_mut(), &["Linked"]);
    h.run_steps(4);
    header(&h, NOTHING, false);
    change(h.state_mut());
    h.run_steps(4);
    header(&h, LINKED, false);
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(h.state().ui.transform.is_none(), "Escape closes the box");
    header(&h, NOTHING, false);
    assert_eq!(h.state().ui.layer_filter, filter, "the boxes left the filter alone");

    open(h.state_mut(), &["Pixel"]);
    h.run_steps(4);
    change(h.state_mut());
    h.run_steps(4);
    header(&h, FILTER_AND_LOCKS, true);
    type_into(&mut h, "Opacity", "35");
    type_into(&mut h, "Fill", "25");
    let after = layer(&h, "Pixel");
    assert!((after.opacity - 0.35).abs() < 0.001, "Opacity still edits the layer: {}", after.opacity);
    assert!((after.fill_opacity - 0.25).abs() < 0.001, "Fill still edits the layer: {}", after.fill_opacity);
    assert!(h.state().ui.transform.is_some(), "the edits leave the box open");
    header_with_values(&h, FILTER_AND_LOCKS, true, (35.0, 25.0));

    // Done on the changed box applies it as a history step and gives the header back.
    let count = history(&h);
    crate::transform_tool::commit(h.state_mut());
    h.run_steps(4);
    assert!(h.state().ui.transform.is_none(), "Done closes the changed box");
    assert!(history(&h) > count, "Done adds a history step for the changed box");
    header_with_values(&h, NOTHING, true, (35.0, 25.0));
}
