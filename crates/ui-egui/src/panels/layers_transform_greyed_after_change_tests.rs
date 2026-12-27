//! #20038: once a layer Free Transform box has been changed, the real Layers panel greys its Kind filter and the lock
//! row on pixel, type and linked smart object layers (and Fill on a linked smart object), while an
//! unchanged box keeps the header enabled. All images and layers are synthetic; no external fixture is used.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{Layer, LayerContent, SmartSource};
use photocraft_engine::Session;
use serde_json::json;

use crate::layers_panel_nodes::{H, click, harness};

/// The Kind filter and its kind buttons. The panel has no filter on/off switch in PhotoCraft yet.
const FILTER: &[(Role, &str)] = &[
    (Role::ComboBox, "Kind filter type"),
    (Role::Button, "Filter for pixel layers"),
    (Role::Button, "Filter for adjustment layers"),
    (Role::Button, "Filter for type layers"),
    (Role::Button, "Filter for shape layers"),
    (Role::Button, "Filter for smart objects"),
];
const LOCKS: &[(Role, &str)] = &[
    (Role::Button, "Lock transparent pixels"),
    (Role::Button, "Lock image pixels"),
    (Role::Button, "Lock position"),
    (Role::Button, "Prevent auto-nesting in and out of Artboards and Frames"),
    (Role::Button, "Lock all"),
];
const BLEND: &[(Role, &str)] = &[(Role::ComboBox, "Blend Mode"), (Role::SpinButton, "Opacity")];
const FILL: (Role, &str) = (Role::SpinButton, "Fill");

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Pixel,
    Type,
    Linked,
    Embedded,
}

fn fixture(kind: Kind) -> H {
    let mut s = Session::new();
    s.edit_prefs(|p| p.general.auto_show_home_screen = false);
    s.execute("file.new", json!({"width": 160, "height": 120})).unwrap();
    if kind == Kind::Type {
        s.execute("type.create", json!({"text": "Synthetic", "size": 18, "x": 20, "y": 40})).unwrap();
    } else {
        s.execute("layer.new.layer", json!({"name": "Test"})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": "#4477aa"})).unwrap();
    }
    if matches!(kind, Kind::Linked | Kind::Embedded) {
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    }
    if kind == Kind::Linked {
        // The object's own source, written out as the file it links to.
        let path = std::env::temp_dir().join(format!("pcraft-20038-{}-{}", std::process::id(), s.active().unwrap().doc.id.0));
        s.edit("test setup", |doc, active| match &mut doc.layer_mut(active.unwrap()).unwrap().content {
            LayerContent::Smart(smart) => {
                if let SmartSource::Embedded { file_name, bytes } = &smart.source {
                    let file = path.with_extension(std::path::Path::new(file_name).extension().unwrap_or_default());
                    std::fs::write(&file, bytes.as_slice()).unwrap();
                    smart.source = SmartSource::Linked { path: file.to_string_lossy().into_owned() };
                }
                Ok(())
            }
            _ => panic!("a smart object"),
        })
        .unwrap();
    }
    s.execute("layer.renameLayer", json!({"name": "Test"})).unwrap();
    s.execute("layer.setProps", json!({"opacity": 0.63, "fill": 0.47})).unwrap();
    let mut h = harness(s);
    h.state_mut().ui.layers_settings.show_filters = true;
    h.state_mut().ui.tool = crate::state::Tool::Move;
    h.run_steps(6);
    h
}

fn layer(h: &H) -> Layer {
    let st = h.state().session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().clone()
}

fn open(h: &mut H) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(6);
    assert!(h.state().ui.transform.as_ref().is_some_and(|t| t.untouched()), "the box opens unchanged");
}

/// The first change of the box: a 155 % scale, or a turn.
fn change(h: &mut H, turn: bool) {
    h.state_mut().ui.transform.as_mut().unwrap().edit_box(|b| *b = if turn { b.turned_about_pivot(0.38) } else { b.scaled_about_pivot(1.55, 1.55) });
    h.run_steps(6);
    assert!(h.state().ui.transform.as_ref().is_some_and(|t| !t.untouched()), "the box has been changed");
}

fn disabled(h: &H, role: Role, name: &str) -> bool {
    h.get_by_role_and_label(Role::TabPanel, "Layers").get_by_role_and_label(role, name).accesskit_node().is_disabled()
}

/// Checks the header: the filter bar and the lock row held or not, Fill held or not; blend mode and Opacity always
/// enabled; every value shown as stored; the layer row live. A layer without pixels of its own never takes the pixel
/// locks (#32061).
fn header(h: &H, held: bool, fill_held: bool) {
    let no_pixel_locks = !matches!(layer(h).content, LayerContent::Raster(_));
    for &(role, name) in FILTER.iter().chain(LOCKS) {
        let expected = held || (no_pixel_locks && matches!(name, "Lock transparent pixels" | "Lock image pixels"));
        assert_eq!(disabled(h, role, name), expected, "{name}");
    }
    for &(role, name) in BLEND {
        assert!(!disabled(h, role, name), "{name} stays enabled");
    }
    assert_eq!(disabled(h, FILL.0, FILL.1), fill_held, "Fill");
    let panel = h.get_by_role_and_label(Role::TabPanel, "Layers");
    for (name, expected) in [("Opacity", 63.0), ("Fill", 47.0)] {
        let value = panel.get_by_role_and_label(Role::SpinButton, name).accesskit_node().numeric_value().unwrap();
        assert!((value - expected).abs() < 0.001, "{name} shows its stored value: {value}");
    }
    assert!(!panel.get_by_role_and_label(Role::TreeItem, "Test").accesskit_node().is_disabled(), "the layer row stays live");
}

fn type_into(h: &mut H, name: &str, text: &str) {
    let at = h.get_by_role_and_label(Role::TabPanel, "Layers").get_by_role_and_label(Role::SpinButton, name).rect().center();
    click(h, at, Modifiers::NONE);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text(text.into()));
    h.key_press(Key::Tab);
    h.run_steps(6);
}

#[test]
fn an_unchanged_box_keeps_the_header_enabled() {
    for kind in [Kind::Pixel, Kind::Type, Kind::Linked] {
        let mut h = fixture(kind);
        open(&mut h);
        header(&h, false, false);
    }
}

#[test]
fn a_changed_pixel_or_type_box_greys_the_filter_and_locks_but_keeps_blend_opacity_and_fill() {
    for (kind, turn) in [(Kind::Pixel, true), (Kind::Type, false)] {
        let mut h = fixture(kind);
        open(&mut h);
        change(&mut h, turn);
        header(&h, true, false);
        type_into(&mut h, "Opacity", "35");
        type_into(&mut h, "Fill", "25");
        let after = layer(&h);
        assert!((after.opacity - 0.35).abs() < 0.001, "Opacity still edits the layer: {}", after.opacity);
        assert!((after.fill_opacity - 0.25).abs() < 0.001, "Fill still edits the layer: {}", after.fill_opacity);
        assert!(h.state().ui.transform.is_some(), "the edits leave the box open");
    }
}

#[test]
fn greyed_filter_and_lock_clicks_change_nothing() {
    let mut h = fixture(Kind::Pixel);
    open(&mut h);
    change(&mut h, true);
    let (before, filter) = (layer(&h), h.state().ui.layer_filter.clone());
    let points: Vec<_> = FILTER
        .iter()
        .chain(LOCKS)
        .map(|&(role, name)| (name, h.get_by_role_and_label(Role::TabPanel, "Layers").get_by_role_and_label(role, name).rect().center()))
        .collect();
    for (name, at) in points {
        click(&mut h, at, Modifiers::NONE);
        assert!(h.query_by_role(Role::ListBox).is_none(), "{name} opens no picker");
        assert_eq!(layer(&h).locks, before.locks, "{name} changes no lock");
        assert_eq!(h.state().ui.layer_filter, filter, "{name} changes no filter");
        assert!(h.state().ui.transform.is_some());
    }
}

#[test]
fn a_changed_linked_smart_object_box_greys_fill_too() {
    let mut h = fixture(Kind::Linked);
    open(&mut h);
    change(&mut h, false);
    header(&h, true, true);
    type_into(&mut h, "Opacity", "35");
    assert!((layer(&h).opacity - 0.35).abs() < 0.001, "Opacity still edits the linked object");
    type_into(&mut h, "Fill", "25");
    assert!((layer(&h).fill_opacity - 0.47).abs() < 0.001, "the greyed Fill keeps its value");
}

#[test]
fn an_embedded_smart_object_keeps_todays_header() {
    let mut h = fixture(Kind::Embedded);
    open(&mut h);
    change(&mut h, false);
    header(&h, false, false);
}

#[test]
fn done_and_cancel_reenable_the_header_with_unchanged_values() {
    for done in [true, false] {
        let mut h = fixture(Kind::Linked);
        let filter = h.state().ui.layer_filter.clone();
        open(&mut h);
        change(&mut h, true);
        header(&h, true, true);
        if done {
            crate::transform_tool::commit(h.state_mut());
        } else {
            h.key_press(Key::Escape);
        }
        h.run_steps(6);
        assert!(h.state().ui.transform.is_none(), "the box closed");
        header(&h, false, false);
        assert_eq!(h.state().ui.layer_filter, filter);
    }
}
