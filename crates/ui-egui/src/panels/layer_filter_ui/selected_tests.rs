//! #10882: the Layers panel filter's Selected type and Select › Isolate Layers, which is that type, against the
//! measured cases: Selected lists the layers selected when it was picked without the groups that hold them, keeps that
//! set while the selection changes, and Isolate Layers switches the filter to it and back.

use craft::layers::ui::filter::FilterBy;
use egui::Modifiers;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{Layer, LayerId, PixelFormat};
use photocraft_engine::Session;
use serde_json::{Value, json};

use crate::layers_panel_nodes::{H, click, layer_id, name_point, panel_harness, row_drawn};

/// Background, "Outer" (a group holding "Deep"), "Loose" and "Other" on top; "Deep" and "Loose" selected, "Loose"
/// active, in the Layers panel.
fn fixture() -> H {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s.edit("nest", |doc, _| {
        doc.layers.push(Layer::group("Outer", vec![Layer::raster("Deep", PixelFormat::RGBA8)]));
        doc.layers.push(Layer::raster("Loose", PixelFormat::RGBA8));
        doc.layers.push(Layer::raster("Other", PixelFormat::RGBA8));
        Ok(())
    })
    .unwrap();
    let mut h = panel_harness(s);
    select(&mut h, &["Deep", "Loose"]);
    h
}

/// Select the layers named `names`, the last one active, as a script does.
fn select(h: &mut H, names: &[&str]) {
    for (i, name) in names.iter().enumerate() {
        let layer = layer_id(h.state(), name).0;
        h.state_mut().run("layer.select", json!({"layer": layer, "mode": if i == 0 { "replace" } else { "add" }})).unwrap();
    }
    h.run_steps(4);
}

/// The layers the panel draws a row for, of every layer in the fixture.
fn rows(h: &H) -> Vec<&'static str> {
    ["Other", "Loose", "Outer", "Deep", "Background"].into_iter().filter(|name| row_drawn(h, name)).collect()
}

fn selected(h: &H) -> Vec<String> {
    let st = h.state().session.active().unwrap();
    st.selected_layers().iter().map(|id| st.doc.layer(*id).unwrap().name.clone()).collect()
}

fn control(h: &mut H, method: &str, params: Value) -> Value {
    let ctx = h.ctx.clone();
    let (request, _reply) = crate::control::ControlRequest::new(method, params);
    let crate::control::Reply::Done(reply) = crate::control::handle(h.state_mut(), &ctx, &request) else { panic!("{method} replies at once") };
    h.run_steps(4);
    reply
}

/// Pick `label` in the panel's filter type select with the pointer.
fn pick_type(h: &mut H, label: &str) {
    let select = h.get_by_role_and_label(Role::ComboBox, "Kind filter type").rect().center();
    click(h, select, Modifiers::NONE);
    let entry = h
        .query_all_by_label(label)
        .find(|n| !matches!(n.accesskit_node().role(), Role::TreeItem | Role::ComboBox))
        .unwrap_or_else(|| panic!("the type select offers {label}"))
        .rect()
        .center();
    click(h, entry, Modifiers::NONE);
    h.run_steps(4);
}

/// The check mark the menu shows on Select › Isolate Layers.
fn checked(h: &H) -> Option<bool> {
    let rows = crate::menus::menu_rows(h.state());
    crate::menus::row(&rows, "select.isolateLayers").expect("the Select menu's Isolate Layers row").kind.checked()
}

fn isolated(h: &H) -> Vec<LayerId> {
    let mut set = h.state().session.active().unwrap().isolated_layers.clone();
    set.sort();
    set
}

fn ids(h: &H, names: &[&str]) -> Vec<LayerId> {
    let mut set: Vec<LayerId> = names.iter().map(|name| layer_id(h.state(), name)).collect();
    set.sort();
    set
}

/// Picked in the type select, Selected lists "Deep" and "Loose" alone ("Outer", which holds "Deep", is not listed),
/// and keeps listing both after a click on "Loose" deselects "Deep" and after "Other" joins the selection.
#[test]
fn selected_lists_the_snapshot_without_its_groups_and_keeps_it_after_a_click() {
    let mut h = fixture();
    assert_eq!(rows(&h), ["Other", "Loose", "Outer", "Deep", "Background"], "unfiltered, every row");
    pick_type(&mut h, "Selected");
    assert_eq!(h.state().ui.layer_filter.by, FilterBy::Selected);
    assert_eq!(rows(&h), ["Loose", "Deep"], "the selected layers without the group that holds Deep");
    assert_eq!(selected(&h), ["Deep", "Loose"], "picking Selected deselects nothing");
    assert_eq!(isolated(&h), ids(&h, &["Deep", "Loose"]), "the set is the document's, as Isolate Layers keeps it");

    let at = name_point(&h, "Loose");
    click(&mut h, at, Modifiers::NONE);
    assert_eq!(selected(&h), ["Loose"], "the click selects Loose alone");
    assert_eq!(rows(&h), ["Loose", "Deep"], "a snapshot: Deep stays listed");
    select(&mut h, &["Loose", "Other"]);
    assert_eq!(rows(&h), ["Loose", "Deep"], "a layer added to the selection is not added to the list");

    // `ui.set` picks a type as the select does: another type and Selected again take a new snapshot.
    assert_eq!(control(&mut h, "ui.set", json!({"layerFilter": {"by": "name", "name": ""}}))["ok"], true);
    assert_eq!(rows(&h).len(), 5, "Name with no text lists every row");
    let picked = control(&mut h, "ui.set", json!({"layerFilter": {"by": "selected"}}));
    assert_eq!(picked["ok"], true, "{picked}");
    assert_eq!(rows(&h), ["Other", "Loose"], "the selection now");
    let inspected = control(&mut h, "ui.inspect", json!({}));
    assert_eq!(inspected["result"]["layerFilter"]["by"], "selected");
}

/// #27799: under Selected, the copy Layer Via Copy makes is listed above the layer it was made from and selected, and Undo takes
/// the row away.
#[test]
fn a_layer_made_under_selected_is_listed_and_selected() {
    let mut h = fixture();
    pick_type(&mut h, "Selected");
    let at = name_point(&h, "Loose");
    click(&mut h, at, Modifiers::NONE);
    h.state_mut().run("layer.new.layerViaCopy", json!({})).unwrap();
    let ctx = h.ctx.clone();
    super::settle::settle(h.state_mut(), &ctx);
    h.run_steps(4);
    let made = "Loose copy";
    assert!(row_drawn(&h, made), "the copy has a row");
    assert_eq!(rows(&h), ["Loose", "Deep"], "the rest of the list stays");
    assert!(name_point(&h, made).y < name_point(&h, "Loose").y, "the copy is above its source");
    assert_eq!(selected(&h), [made]);
    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.run_steps(4);
    assert!(!row_drawn(&h, made), "Undo takes the copy's row away");
    assert_eq!(rows(&h), ["Loose", "Deep"]);

    // #27800: undoing a delete brings the row and the selection back.
    select(&mut h, &["Loose"]);
    h.state_mut().run("layer.delete", json!({})).unwrap();
    h.run_steps(4);
    assert_eq!(rows(&h), ["Deep"]);
    h.state_mut().run("edit.undo", json!({})).unwrap();
    super::settle::settle(h.state_mut(), &ctx);
    h.run_steps(4);
    assert_eq!(rows(&h), ["Loose", "Deep"], "the restored layer has its row again");
    assert_eq!(selected(&h), ["Loose"]);
}

/// Select › Isolate Layers switches the filter type to Selected with the current selection and checks its menu item;
/// run again, it switches the filter off (#18186): every row is listed and the set is dropped. Its reply keeps `isolated` and
/// `layers`.
#[test]
fn isolate_layers_sets_the_type_to_selected_and_turns_it_off_again() {
    let mut h = fixture();
    let on = control(&mut h, "ui.menu.invoke", json!({"id": "select.isolateLayers"}));
    assert_eq!(on["ok"], true, "{on}");
    assert_eq!(h.state().ui.layer_filter.by, FilterBy::Selected);
    assert_eq!(rows(&h), ["Loose", "Deep"]);
    assert_eq!(checked(&h), Some(true));

    let off = h.state_mut().run("select.isolateLayers", json!({})).unwrap();
    h.run_steps(4);
    assert_eq!((off["isolated"].clone(), off["layers"].clone()), (json!(false), json!([])));
    assert!(h.state().ui.layer_filter_off, "the switch is off");
    assert_eq!(h.state().ui.layer_filter.by, FilterBy::Selected, "the type stays Selected");
    assert_eq!(rows(&h).len(), 5, "every row again: {:?}", rows(&h));
    assert!(isolated(&h).is_empty());
    assert_eq!(checked(&h), Some(false));

    // `{"on": true}` while Selected is listed takes the selection now, as picking the type again does.
    let on = h.state_mut().run("select.isolateLayers", json!({"on": true})).unwrap();
    assert_eq!(on["isolated"], json!(true));
    assert_eq!(h.state().ui.layer_filter.by, FilterBy::Selected);
    select(&mut h, &["Other"]);
    h.state_mut().run("select.isolateLayers", json!({"on": true})).unwrap();
    h.run_steps(4);
    assert_eq!(rows(&h), ["Other"]);
}
