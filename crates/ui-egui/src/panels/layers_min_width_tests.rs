//! The Layers panel's minimum width keeps its filter bar, Blend/Opacity row and Lock/Fill row
//! on single lines inside the panel when the user narrows the dock column or floats the panel.

use craft::behavior::dock::Action;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::{PhotocraftApp, apply, dock_specs, probe, spec};

fn app_with_layer() -> Box<PhotocraftApp> {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 300, "height": 200})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Layer 1"})).unwrap();
    PhotocraftApp::new(s, crate::Services::default())
}

fn harness(app: Box<PhotocraftApp>, size: egui::Vec2) -> Harness<'static, Box<PhotocraftApp>> {
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_context(ctx).with_size(size).with_max_steps(64).build_eframe(move |_cc| app);
    h.run_steps(6);
    h
}

/// Asserts that every Layers header control stays inside `pane`, on its expected single horizontal row,
/// and without overlapping its neighbour.
fn assert_layers_header_intact(h: &Harness<'_, Box<PhotocraftApp>>, context: &str) {
    let pane = probe::group_rect(h, "layers").unwrap_or_else(|| panic!("{context}: Layers panel rect"));

    // The select is named after the type it shows; the filter is Kind here.
    let filter_type = h.get_by_role_and_label(Role::ComboBox, "Kind filter type").rect();
    assert!(pane.contains_rect(filter_type), "{context}: Filter type {filter_type:?} must stay inside {pane:?}");

    for name in ["Filter for pixel layers", "Filter for adjustment layers", "Filter for type layers", "Filter for shape layers", "Filter for smart objects"] {
        let btn = h.get_by_role_and_label(Role::Button, name).rect();
        assert!(pane.contains_rect(btn), "{context}: {name} {btn:?} clipped outside Layers pane {pane:?}");
        assert!(btn.left() >= filter_type.right() - 0.5, "{context}: {name} {btn:?} overlaps Filter type {filter_type:?}");
        assert!((btn.center().y - filter_type.center().y).abs() < 6.0, "{context}: {name} {btn:?} left Filter type row {filter_type:?}");
    }

    let blend = h.get_by_role_and_label(Role::ComboBox, "Blend Mode").rect();
    let opacity = h
        .query_all_by_label("Opacity")
        .find(|n| matches!(n.accesskit_node().role(), Role::TextInput | Role::SpinButton))
        .unwrap_or_else(|| panic!("{context}: Opacity field"))
        .rect();
    assert!(pane.contains_rect(blend), "{context}: Blend Mode {blend:?} outside {pane:?}");
    assert!(pane.contains_rect(opacity), "{context}: Opacity {opacity:?} clipped outside {pane:?}");
    assert!((opacity.center().y - blend.center().y).abs() < 6.0, "{context}: Opacity {opacity:?} stacked off Blend Mode row {blend:?}");
    assert!(opacity.left() > blend.right(), "{context}: Opacity {opacity:?} overlaps Blend Mode {blend:?}");

    let mut locks_right = pane.left();
    let mut locks_y = None;
    for name in ["Lock transparent pixels", "Lock image pixels", "Lock position", "Prevent auto-nesting in and out of Artboards and Frames", "Lock all"] {
        let btn = h.get_by_role_and_label(Role::Button, name).rect();
        assert!(pane.contains_rect(btn), "{context}: {name} {btn:?} clipped outside {pane:?}");
        locks_right = locks_right.max(btn.right());
        locks_y = Some(btn.center().y);
    }
    let locks_y = locks_y.expect("five lock buttons");

    let fill = h
        .query_all_by_label("Fill")
        .find(|n| matches!(n.accesskit_node().role(), Role::TextInput | Role::SpinButton))
        .unwrap_or_else(|| panic!("{context}: Fill field"))
        .rect();
    assert!(pane.contains_rect(fill), "{context}: Fill {fill:?} clipped outside {pane:?}");
    assert!((fill.center().y - locks_y).abs() < 6.0, "{context}: Fill {fill:?} stacked off Lock row (y={locks_y})");
    assert!(fill.left() > locks_right, "{context}: Fill {fill:?} overlaps Lock buttons (right={locks_right})");
}

#[test]
fn narrowing_layers_column_keeps_header_controls_inline_and_inside_panel() {
    let mut h = harness(app_with_layer(), egui::vec2(1440.0, 900.0));
    apply(h.state_mut(), vec![Action::resize_column("layers".to_owned(), 100.0)]).unwrap();
    h.run_steps(6);
    assert_layers_header_intact(&h, "docked at minimum width");
}

#[test]
fn narrowing_layers_column_still_fits_compact_viewport() {
    let mut h = harness(app_with_layer(), egui::vec2(800.0, 480.0));
    apply(h.state_mut(), vec![Action::resize_column("layers".to_owned(), 100.0)]).unwrap();
    h.run_steps(6);
    assert_layers_header_intact(&h, "800x480 compact viewport");
}

#[test]
fn floating_layers_panel_clamps_to_its_minimum_width() {
    let mut h = harness(app_with_layer(), egui::vec2(1440.0, 900.0));
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.float", json!({"panel": "layers", "x": 120.0, "y": 80.0, "width": 120.0, "height": 420.0}))
        .unwrap();
    h.run_steps(6);
    assert_layers_header_intact(&h, "floating at minimum width");
}

#[test]
fn layers_minimum_width_grows_with_larger_ui_font_size() {
    let mut h = harness(app_with_layer(), egui::vec2(1440.0, 900.0));
    let small = spec(&dock_specs(h.state_mut()), "layers").limits.min.x;
    let ctx = h.ctx.clone();
    h.state_mut().run("prefs.set", json!({"path": "interface.uiFontSize", "value": "large"})).unwrap();
    crate::theme::set_ui_font_size(&ctx, photocraft_engine::prefs::UiFontSize::Large);
    h.run_steps(6);
    let large = spec(&dock_specs(h.state_mut()), "layers").limits.min.x;
    assert!(large > small, "Large UI font size ({large}) must widen the Layers minimum past Small ({small})");
}
