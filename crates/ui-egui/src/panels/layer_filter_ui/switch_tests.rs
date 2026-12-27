//! #18186, #10882: the Layers panel filter's on/off switch. Switched off, the panel lists every layer and the filter
//! keeps its criteria; each open document keeps its own switch; Select › Isolate Layers is Selected with the switch on,
//! so turning it off switches the filter off and keeps the type, and switching on again takes a new snapshot.

use craft::layers::ui::filter::FilterBy;
use egui::Modifiers;
use egui_kittest::kittest::Queryable;
use photocraft_doc::{Layer, PixelFormat};
use photocraft_engine::Session;
use serde_json::{Value, json};

use crate::layers_panel_nodes::{H, click, harness, layer_id, row_drawn};

const SWITCH: &str = "Turn layer filtering on or off";

/// Background, "Loose" and "Other" on top; "Loose" selected and active, in the real window.
fn fixture() -> H {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s.edit("layers", |doc, _| {
        doc.layers.push(Layer::raster("Loose", PixelFormat::RGBA8));
        doc.layers.push(Layer::raster("Other", PixelFormat::RGBA8));
        Ok(())
    })
    .unwrap();
    let mut h = harness(s);
    select(&mut h, "Loose");
    h
}

fn select(h: &mut H, name: &str) {
    let layer = layer_id(h.state(), name).0;
    h.state_mut().run("layer.select", json!({"layer": layer, "mode": "replace"})).unwrap();
    h.run_steps(4);
}

fn rows(h: &H) -> Vec<&'static str> {
    ["Other", "Loose", "Background"].into_iter().filter(|name| row_drawn(h, name)).collect()
}

fn control(h: &mut H, method: &str, params: Value) -> Value {
    let ctx = h.ctx.clone();
    let (request, _reply) = crate::control::ControlRequest::new(method, params);
    let crate::control::Reply::Done(reply) = crate::control::handle(h.state_mut(), &ctx, &request) else { panic!("{method} replies at once") };
    h.run_steps(4);
    reply
}

/// A click on the panel's switch.
fn toggle(h: &mut H) {
    let at = h.get_by_label(SWITCH).rect().center();
    click(h, at, Modifiers::NONE);
    h.run_steps(4);
}

fn checked(h: &H) -> Option<bool> {
    let rows = crate::menus::menu_rows(h.state());
    crate::menus::row(&rows, "select.isolateLayers").expect("the Select menu's Isolate Layers row").kind.checked()
}

/// The switch in the panel turns the filter off (every row listed, the Name text kept, `ui.inspect` says `on: false`)
/// and on again; `ui.set {layerFilter: {on}}` does the same, and each open document keeps its own switch.
#[test]
fn the_switch_lists_every_layer_while_off_and_each_document_keeps_its_own() {
    let mut h = fixture();
    assert_eq!(control(&mut h, "ui.set", json!({"layerFilter": {"by": "name", "name": "loo"}}))["ok"], true);
    assert_eq!(rows(&h), ["Loose"]);

    toggle(&mut h);
    assert!(h.state().ui.layer_filter_off, "the click turns the switch off");
    assert_eq!(rows(&h), ["Other", "Loose", "Background"], "switched off, every row");
    assert_eq!((h.state().ui.layer_filter.by, h.state().ui.layer_filter.name.as_str()), (FilterBy::Name, "loo"), "the criteria stay");
    assert_eq!(control(&mut h, "ui.inspect", json!({}))["result"]["layerFilter"]["on"], false);

    toggle(&mut h);
    assert!(!h.state().ui.layer_filter_off);
    assert_eq!(rows(&h), ["Loose"], "switched on, the filter lists again");

    let off = control(&mut h, "ui.set", json!({"layerFilter": {"on": false}}));
    assert_eq!(off["ok"], true, "{off}");
    assert_eq!(rows(&h).len(), 3);
    let bad = control(&mut h, "ui.set", json!({"layerFilter": {"on": "yes"}}));
    assert_eq!(bad["ok"], false, "{bad}");
    assert!(h.state().ui.layer_filter_off, "a refused patch changes nothing");

    h.state_mut().run("file.new", json!({"width": 32, "height": 32})).unwrap();
    h.run_steps(4);
    assert!(!h.state().ui.layer_filter_off, "a new document starts switched on");
    h.state_mut().run("document.activate", json!({"document": 0})).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.layer_filter_off, "the first document's switch is back off");
    assert_eq!(rows(&h).len(), 3);
}

/// Isolate Layers turned off switches the filter off and keeps Selected (it no longer goes back to Kind); the switch
/// turned on again takes a new snapshot of the selection and checks Isolate Layers again.
#[test]
fn isolate_layers_off_switches_the_filter_off_and_the_switch_takes_a_new_snapshot() {
    let mut h = fixture();
    assert_eq!(control(&mut h, "ui.menu.invoke", json!({"id": "select.isolateLayers"}))["ok"], true);
    assert_eq!(rows(&h), ["Loose"]);
    assert_eq!(checked(&h), Some(true));

    let off = control(&mut h, "ui.menu.invoke", json!({"id": "select.isolateLayers"}));
    assert_eq!(off["ok"], true, "{off}");
    assert_eq!(h.state().ui.layer_filter.by, FilterBy::Selected, "the type stays Selected");
    assert!(h.state().ui.layer_filter_off, "the switch is off");
    assert_eq!(rows(&h).len(), 3, "every row: {:?}", rows(&h));
    assert_eq!(checked(&h), Some(false));
    assert!(h.state().session.active().unwrap().isolated_layers.is_empty(), "the set is dropped");

    select(&mut h, "Other");
    toggle(&mut h);
    assert!(!h.state().ui.layer_filter_off);
    assert_eq!(rows(&h), ["Other"], "a new snapshot of the selection now");
    assert_eq!(checked(&h), Some(true), "Isolate Layers is on again");
}

/// With no layer selected, switching a Selected filter off and on again takes the empty selection as its snapshot:
/// the old set is dropped, the filter stays Selected and on, and no row is listed; through `ui.set` and the switch.
#[test]
fn switching_selected_on_with_nothing_selected_takes_the_empty_selection() {
    let mut h = fixture();
    assert_eq!(control(&mut h, "ui.menu.invoke", json!({"id": "select.isolateLayers"}))["ok"], true);
    assert_eq!(rows(&h), ["Loose"]);
    h.state_mut().run("select.deselectLayers", json!({})).unwrap();
    h.run_steps(4);

    assert_eq!(control(&mut h, "ui.set", json!({"layerFilter": {"on": false}}))["ok"], true);
    assert!(h.state().session.active().unwrap().isolated_layers.is_empty(), "switching off drops the set without an active layer");
    let on = control(&mut h, "ui.set", json!({"layerFilter": {"on": true}}));
    assert_eq!(on["ok"], true, "{on}");
    assert!(!h.state().ui.layer_filter_off, "the filter stays on");
    assert_eq!(h.state().ui.layer_filter.by, FilterBy::Selected);
    assert!(rows(&h).is_empty(), "the empty selection lists nothing: {:?}", rows(&h));

    // The same through the panel's switch, after a set was taken again.
    select(&mut h, "Other");
    assert_eq!(control(&mut h, "ui.set", json!({"layerFilter": {"on": false}}))["ok"], true);
    assert_eq!(control(&mut h, "ui.set", json!({"layerFilter": {"on": true}}))["ok"], true);
    assert_eq!(rows(&h), ["Other"]);
    h.state_mut().run("select.deselectLayers", json!({})).unwrap();
    h.run_steps(4);
    toggle(&mut h);
    assert!(h.state().ui.layer_filter_off);
    assert!(h.state().session.active().unwrap().isolated_layers.is_empty());
    toggle(&mut h);
    assert!(!h.state().ui.layer_filter_off);
    assert!(rows(&h).is_empty(), "{:?}", rows(&h));
}

/// #28120: at one panel width the switch stands at the same place for each of the ten filter types.
#[test]
fn the_switch_keeps_its_place_for_every_filter_type() {
    let mut h = fixture();
    let place = h.get_by_label(SWITCH).rect();
    for by in ["name", "effect", "mode", "attribute", "color", "smartObject", "selected", "artboard", "group", "kind"] {
        let set = control(&mut h, "ui.set", json!({"layerFilter": {"by": by}}));
        assert_eq!(set["ok"], true, "{by}: {set}");
        let now = h.get_by_label(SWITCH).rect();
        assert!((now.left() - place.left()).abs() < 0.5, "{by}: the switch at {now:?}, for Kind at {place:?}");
    }
}
