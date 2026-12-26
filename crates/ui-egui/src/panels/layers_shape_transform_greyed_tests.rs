//! #17889: only the header of the real Layers panel is held while a live shape's Free Transform box is open.
//! All images and layers are synthetic; no external fixture or application is used.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{Layer, LayerContent};
use photocraft_engine::Session;
use serde_json::json;

use crate::layers_panel_nodes::{H, click, harness};

const HEADER: &[(Role, &str)] = &[
    (Role::ComboBox, "Kind filter type"),
    (Role::Button, "Filter for pixel layers"),
    (Role::Button, "Filter for adjustment layers"),
    (Role::Button, "Filter for type layers"),
    (Role::Button, "Filter for shape layers"),
    (Role::Button, "Filter for smart objects"),
    (Role::ComboBox, "Blend Mode"),
    (Role::SpinButton, "Opacity"),
    (Role::SpinButton, "Fill"),
    (Role::Button, "Lock transparent pixels"),
    (Role::Button, "Lock image pixels"),
    (Role::Button, "Lock position"),
    (Role::Button, "Prevent auto-nesting in and out of Artboards and Frames"),
    (Role::Button, "Lock all"),
];

fn fixture(kind: &str) -> H {
    let mut s = Session::new();
    s.edit_prefs(|p| p.general.auto_show_home_screen = false);
    s.execute("file.new", json!({"width": 160, "height": 120})).unwrap();
    match kind {
        "shape" => {
            s.execute("shape.create", json!({"kind": "rect", "rect": [20, 20, 80, 60], "fill": "#4477aa"})).unwrap();
        }
        "type" => {
            s.execute("type.create", json!({"text": "Synthetic", "size": 18, "x": 20, "y": 40})).unwrap();
        }
        _ => {
            s.execute("layer.new.layer", json!({"name": "Test"})).unwrap();
            s.execute("edit.fill", json!({"contents": "color", "color": "#4477aa"})).unwrap();
        }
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

fn history(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn open(h: &mut H) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(6);
    assert!(h.state().ui.transform.as_ref().is_some_and(|t| t.untouched()), "the initial box is already sufficient");
}

/// The pixel locks stay greyed where no selected layer holds pixels of its own (#32061).
fn no_pixel_locks(h: &H) -> bool {
    let st = h.state().session.active().unwrap();
    !st.selected_layers.iter().chain(&st.active_layer).any(|&id| matches!(st.doc.layer(id).unwrap().content, LayerContent::Raster(_)))
}

fn header(h: &H, disabled: bool) {
    let no_pixel_locks = no_pixel_locks(h);
    let panel = h.get_by_role_and_label(Role::TabPanel, "Layers");
    for &(role, name) in HEADER {
        let expected = disabled || (no_pixel_locks && matches!(name, "Lock transparent pixels" | "Lock image pixels"));
        assert_eq!(panel.get_by_role_and_label(role, name).accesskit_node().is_disabled(), expected, "{name}");
    }
    for (name, expected) in [("Opacity", 63.0), ("Fill", 47.0)] {
        let value = panel.get_by_role_and_label(Role::SpinButton, name).accesskit_node().numeric_value().unwrap();
        assert!((value - expected).abs() < 0.001, "{name} retains its actual value, even when disabled: {value}");
    }
    assert!(!panel.get_by_role_and_label(Role::TreeItem, "Test").accesskit_node().is_disabled(), "the layer row stays interactive");
    assert!(!panel.get_by_role_and_label(Role::Button, "Create a new layer").accesskit_node().is_disabled(), "the footer stays interactive");
}

#[test]
fn an_untouched_live_shape_box_disables_only_the_header_and_preserves_values() {
    let mut h = fixture("shape");
    let (before, count, filter) = (layer(&h), history(&h), h.state().ui.layer_filter.clone());
    header(&h, false);
    open(&mut h);
    header(&h, true);
    assert_eq!(layer(&h), before);
    assert_eq!(history(&h), count);
    assert_eq!(h.state().ui.layer_filter, filter);
}

#[test]
fn disabled_header_clicks_open_nothing_and_change_nothing() {
    let mut h = fixture("shape");
    open(&mut h);
    let (before, count, filter) = (layer(&h), history(&h), h.state().ui.layer_filter.clone());
    header(&h, true);
    let mode = h.get_by_role_and_label(Role::ComboBox, "Blend Mode").accesskit_node().value().map(|value| value.to_string());
    assert!(mode.is_some(), "the selected blend mode is exposed by the actual control");
    for &(role, name) in HEADER {
        let panel = h.get_by_role_and_label(Role::TabPanel, "Layers");
        let at = panel.get_by_role_and_label(role, name).rect().center();
        click(&mut h, at, Modifiers::NONE);
        let panel = h.get_by_role_and_label(Role::TabPanel, "Layers");
        // Craft keeps disabled controls with an explanatory tooltip focusable. Focus is not
        // activation: the control must remain disabled, keep its value and open nothing.
        assert!(panel.get_by_role_and_label(role, name).accesskit_node().is_disabled(), "{name} stays disabled after the click");
        assert_eq!(
            panel.get_by_role_and_label(Role::ComboBox, "Blend Mode").accesskit_node().value().map(|value| value.to_string()),
            mode,
            "{name} changes no selected blend mode"
        );
        assert!(h.query_by_role(Role::ListBox).is_none(), "{name} opens no picker");
        assert!(h.query_by_role(Role::Menu).is_none(), "{name} opens no menu");
        assert_eq!(layer(&h), before, "{name} changes no layer properties");
        assert_eq!(history(&h), count);
        assert_eq!(h.state().ui.layer_filter, filter);
        assert!(h.state().ui.transform.is_some());
    }
}

#[test]
fn done_reenables_the_untouched_shapes_header_without_a_history_step() {
    let mut h = fixture("shape");
    let (before, count) = (layer(&h), history(&h));
    open(&mut h);
    header(&h, true);
    crate::transform_tool::commit(h.state_mut());
    h.run_steps(6);
    assert!(h.state().ui.transform.is_none());
    header(&h, false);
    assert_eq!(layer(&h), before);
    assert_eq!(history(&h), count);
}

#[test]
fn escape_reenables_the_shapes_header_without_a_history_step() {
    let mut h = fixture("shape");
    let (before, count) = (layer(&h), history(&h));
    open(&mut h);
    header(&h, true);
    h.key_press(Key::Escape);
    h.run_steps(6);
    assert!(h.state().ui.transform.is_none());
    header(&h, false);
    assert_eq!(layer(&h), before);
    assert_eq!(history(&h), count);
}

#[test]
fn pixel_and_type_boxes_keep_the_header_enabled_and_opacity_editable() {
    for kind in ["pixel", "type"] {
        let mut h = fixture(kind);
        open(&mut h);
        header(&h, false);
        let at = h.get_by_role_and_label(Role::TabPanel, "Layers").get_by_role_and_label(Role::SpinButton, "Opacity").rect().center();
        click(&mut h, at, Modifiers::NONE);
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.event(egui::Event::Text("35".into()));
        h.key_press(Key::Tab);
        h.run_steps(6);
        assert!((layer(&h).opacity - 0.35).abs() < 0.001, "{kind} retains the existing edit path during the box");
        assert!(h.state().ui.transform.is_some());
    }
}

#[test]
fn an_ordinary_shape_path_keeps_the_existing_header_behavior() {
    let mut h = fixture("shape");
    let app = h.state_mut();
    let st = app.session.active_mut().unwrap();
    let id = st.active_layer.unwrap();
    let doc = std::sync::Arc::make_mut(st.doc_mut());
    let LayerContent::Shape(shape) = &mut doc.layer_mut(id).unwrap().content else { panic!("shape fixture") };
    shape.live = None;
    open(&mut h);
    header(&h, false);
}

#[test]
fn a_header_hold_does_not_block_the_footer_command() {
    let mut h = fixture("shape");
    open(&mut h);
    header(&h, true);
    let before = h.state().session.active().unwrap().doc.layers.len();
    let at = h.get_by_role_and_label(Role::TabPanel, "Layers").get_by_role_and_label(Role::Button, "Create a new layer").rect().center();
    click(&mut h, at, Modifiers::NONE);
    assert_eq!(h.state().session.active().unwrap().doc.layers.len(), before + 1, "the footer still dispatches its normal command");
}

#[test]
fn a_header_hold_does_not_block_the_layer_rows_visibility_action() {
    let mut h = fixture("shape");
    open(&mut h);
    header(&h, true);
    let was = layer(&h).visible;
    let at = h.get_by_label("Visibility Test").rect().center();
    click(&mut h, at, Modifiers::NONE);
    assert_eq!(layer(&h).visible, !was, "the row still dispatches its ordinary visibility edit");
}

fn mixed_fixture(live: bool, pixel_primary: bool) -> (H, [photocraft_doc::LayerId; 2]) {
    let mut h = fixture("shape");
    let s = &mut h.state_mut().session;
    let shape_id = s.active().unwrap().active_layer.unwrap();
    if !live {
        let st = s.active_mut().unwrap();
        let doc = std::sync::Arc::make_mut(st.doc_mut());
        let LayerContent::Shape(shape) = &mut doc.layer_mut(shape_id).unwrap().content else { panic!("shape fixture") };
        shape.live = None;
    }
    s.execute("layer.new.layer", json!({"name": "Synthetic pixels"})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#77aa44"})).unwrap();
    s.execute("layer.setProps", json!({"opacity": 0.63, "fill": 0.47})).unwrap();
    let pixel = s.active().unwrap().active_layer.unwrap();
    let primary = if pixel_primary { pixel } else { shape_id };
    let ids = [shape_id, pixel];
    s.restore_layer_selection(Some(primary), &ids, Some(primary)).unwrap();
    h.state_mut().sync_views();
    h.run_steps(6);
    (h, ids)
}

#[test]
fn a_live_shape_in_the_captured_multi_transform_holds_the_header_in_either_active_order() {
    for pixel_primary in [false, true] {
        let (mut h, ids) = mixed_fixture(true, pixel_primary);
        let before = h.state().session.active().unwrap().doc.clone();
        let count = history(&h);
        open(&mut h);
        let transform = h.state().ui.transform.as_ref().unwrap();
        assert_eq!(transform.layer, ids[usize::from(pixel_primary)].0);
        assert_eq!(transform.layers.len(), 2);
        assert!(ids.iter().all(|id| transform.layers.contains(&id.0)));
        header(&h, true);

        let panel = h.get_by_role_and_label(Role::TabPanel, "Layers");
        let at = panel.get_by_role_and_label(Role::ComboBox, "Blend Mode").rect().center();
        click(&mut h, at, Modifiers::NONE);
        assert!(h.query_by_role(Role::ListBox).is_none());
        assert!(h.query_by_role(Role::Menu).is_none());
        header(&h, true);
        assert_eq!(history(&h), count);
        assert!(std::sync::Arc::ptr_eq(&h.state().session.active().unwrap().doc, &before));

        crate::transform_tool::cancel(h.state_mut());
        h.run_steps(6);
        assert!(h.state().ui.transform.is_none());
        header(&h, false);
        assert_eq!(history(&h), count);
    }
}

#[test]
fn a_nonlive_shape_and_pixel_multi_transform_leaves_the_header_enabled() {
    let (mut h, ids) = mixed_fixture(false, true);
    open(&mut h);
    let transform = h.state().ui.transform.as_ref().unwrap();
    assert_eq!(transform.layers.len(), 2);
    assert!(ids.iter().all(|id| transform.layers.contains(&id.0)));
    header(&h, false);
}
