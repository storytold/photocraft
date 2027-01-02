//! #31449: a locked or hidden live shape's Properties show what the reference application shows. Lock All and Lock
//! Position leave out Transform and the shape's Appearance and own fields; Lock All also greys the path's Density and
//! Feather and shows them empty; a hidden layer greys the Transform fields; unlocking or showing brings everything back.

use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::*;

/// The full app with Properties open over one live rectangle.
fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 160, "height": 120})).unwrap();
    session.execute("shape.create", json!({"kind": "rect", "rect": [20, 20, 80, 60], "fill": "#4477aa"})).unwrap();
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    app.ui.tool = crate::state::Tool::Move;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(800.0, 900.0)).with_max_steps(64).build_eframe(move |_cc| app);
    crate::panel_docking::show_panel(h.state_mut(), "properties", Some(true)).unwrap();
    h.run_steps(8);
    h
}

fn run(h: &mut Harness<'_, Box<PhotocraftApp>>, command: &str, params: serde_json::Value) {
    h.state_mut().run(command, params).unwrap();
    h.run_steps(4);
}

/// The spin button named `label` below the options bar, if the panel shows one.
fn field<'a>(h: &'a Harness<'_, Box<PhotocraftApp>>, label: &'a str) -> Option<egui_kittest::Node<'a>> {
    h.query_all_by_role_and_label(egui::accesskit::Role::SpinButton, label).find(|node| node.rect().min.y > 100.0)
}

fn greyed(h: &Harness<'_, Box<PhotocraftApp>>, label: &str) -> bool {
    field(h, label).unwrap_or_else(|| panic!("{label} is not shown")).accesskit_node().is_disabled()
}

/// The value the field named `label` shows, `None` when it is empty.
fn shown(h: &Harness<'_, Box<PhotocraftApp>>, label: &str) -> Option<f64> {
    field(h, label).unwrap_or_else(|| panic!("{label} is not shown")).accesskit_node().numeric_value()
}

const TRANSFORM: [&str; 4] = ["Width", "Height", "X position", "Y position"];
const MASK: [&str; 2] = ["Density", "Feather"];

#[test]
fn unlocked_visible_shape_shows_everything_usable() {
    let h = harness();
    for label in TRANSFORM.into_iter().chain(MASK) {
        assert!(!greyed(&h, label), "{label}");
    }
    assert!(h.query_by_label("Shape properties").is_some());
}

#[test]
fn lock_all_leaves_out_transform_and_shape_sections_and_greys_density_and_feather() {
    let mut h = harness();
    run(&mut h, "layer.lockLayers", json!({"all": true}));
    for label in TRANSFORM {
        assert!(field(&h, label).is_none(), "{label} is left out");
    }
    assert!(h.query_by_label("Shape properties").is_none(), "Appearance and the shape's fields are left out");
    for label in MASK {
        assert!(greyed(&h, label), "{label}");
        assert_eq!(shown(&h, label), None, "{label} shows no value");
    }
    // The stored values come back with the unlock.
    run(&mut h, "layer.lockLayers", json!({"all": false}));
    assert_eq!(shown(&h, "Density"), Some(100.0));
    assert_eq!(shown(&h, "Feather"), Some(0.0));
}

#[test]
fn lock_position_leaves_out_transform_and_shape_sections_and_keeps_density_and_feather_usable() {
    let mut h = harness();
    run(&mut h, "layer.lockLayers", json!({"position": true}));
    for label in TRANSFORM {
        assert!(field(&h, label).is_none(), "{label} is left out");
    }
    assert!(h.query_by_label("Shape properties").is_none(), "Appearance and the shape's fields are left out");
    for label in MASK {
        assert!(!greyed(&h, label), "{label}");
    }
}

#[test]
fn hidden_layer_greys_the_transform_fields_and_keeps_the_rest() {
    let mut h = harness();
    run(&mut h, "layer.hideLayers", json!({}));
    for label in TRANSFORM {
        assert!(greyed(&h, label), "{label}");
    }
    for label in MASK {
        assert!(!greyed(&h, label), "{label}");
    }
    assert!(h.query_by_label("Shape properties").is_some());
}

#[test]
fn unlocking_and_showing_bring_everything_back() {
    let mut h = harness();
    run(&mut h, "layer.lockLayers", json!({"all": true}));
    run(&mut h, "layer.lockLayers", json!({"all": false}));
    run(&mut h, "layer.hideLayers", json!({}));
    run(&mut h, "layer.showLayers", json!({}));
    for label in TRANSFORM.into_iter().chain(MASK) {
        assert!(!greyed(&h, label), "{label}");
    }
    assert!(h.query_by_label("Shape properties").is_some());
}

#[test]
fn lock_image_pixels_alone_keeps_todays_page() {
    let mut h = harness();
    run(&mut h, "layer.lockLayers", json!({"pixels": true}));
    for label in TRANSFORM {
        assert!(!greyed(&h, label), "{label}");
    }
    assert!(h.query_by_label("Shape properties").is_some());
}

/// Makes the rectangle a path shape (no live parameters), which the issue did not measure.
fn make_path_shape(h: &mut Harness<'_, Box<PhotocraftApp>>) {
    let st = h.state_mut().session.active_mut().unwrap();
    let id = st.active_layer.unwrap();
    let doc = std::sync::Arc::make_mut(st.doc_mut());
    let photocraft_doc::LayerContent::Shape(shape) = &mut doc.layer_mut(id).unwrap().content else { panic!("shape fixture") };
    shape.live = None;
    h.state_mut().sync_views();
    h.run_steps(4);
}

#[test]
fn a_locked_or_hidden_path_shape_keeps_todays_page() {
    for lock in ["position", "all"] {
        let mut h = harness();
        make_path_shape(&mut h);
        run(&mut h, "layer.lockLayers", json!({lock: true}));
        for label in TRANSFORM {
            assert!(!greyed(&h, label), "{lock}: {label} stays usable");
        }
        for label in MASK {
            assert!(!greyed(&h, label), "{lock}: {label} stays usable");
        }
        assert!(h.query_by_label("Shape properties").is_some(), "{lock}: Appearance stays");
    }
    let mut h = harness();
    make_path_shape(&mut h);
    run(&mut h, "layer.hideLayers", json!({}));
    for label in TRANSFORM {
        assert!(!greyed(&h, label), "hidden: {label} stays usable");
    }
}

/// Adds a filled pixel layer and returns its id.
fn add_pixels(h: &mut Harness<'_, Box<PhotocraftApp>>, rect: [i32; 4]) -> photocraft_doc::LayerId {
    let app = h.state_mut();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": rect[0], "y": rect[1], "width": rect[2], "height": rect[3]})).unwrap();
    app.run("edit.fill", json!({"color": "#cc6644"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.session.active().unwrap().active_layer.unwrap()
}

/// Selects `ids` with `active` the active layer.
fn select(h: &mut Harness<'_, Box<PhotocraftApp>>, active: photocraft_doc::LayerId, ids: &[photocraft_doc::LayerId]) {
    h.state_mut().session.restore_layer_selection(Some(active), ids, Some(active)).unwrap();
    h.state_mut().sync_views();
    h.run_steps(6);
}

/// Types `text` into the Transform field named `label`, then commits it with Enter.
fn type_into(h: &mut Harness<'_, Box<PhotocraftApp>>, label: &str, text: &str) {
    field(h, label).unwrap_or_else(|| panic!("{label} is not shown")).focus();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(6);
}

/// The Transform frames of `ids`.
fn frames(h: &mut Harness<'_, Box<PhotocraftApp>>, ids: &[photocraft_doc::LayerId]) -> Vec<Option<[f64; 4]>> {
    ids.iter().map(|&id| crate::layer_props_ui::current_frame(h.state_mut(), id)).collect()
}

#[test]
fn several_selected_layers_keep_the_joined_box_when_the_active_shape_is_locked() {
    // Two pixel layers beside it: the panel shows the active layer's page with the joined box.
    let mut h = harness();
    let shape = h.state().session.active().unwrap().active_layer.unwrap();
    run(&mut h, "layer.lockLayers", json!({"position": true}));
    let a = add_pixels(&mut h, [100, 10, 20, 20]);
    let b = add_pixels(&mut h, [120, 80, 20, 20]);
    select(&mut h, shape, &[shape, a, b]);
    for label in TRANSFORM {
        assert!(!greyed(&h, label), "locked: the joined box's {label} is shown and usable");
    }
    // A typed width reaches the edit and the position lock refuses it, as it refuses any transform of the shape: the
    // panel says so on the status line and no frame moves.
    let before = frames(&mut h, &[shape, a, b]);
    assert!(!h.state().ui.status_error, "no refusal is showing yet");
    let width = shown(&h, "Width").unwrap();
    type_into(&mut h, "Width", &format!("{}", width + 30.0));
    assert!(h.state().ui.status_error && h.state().ui.status.contains("locked"), "the lock refuses the edit: {:?}", h.state().ui.status);
    assert_eq!(frames(&mut h, &[shape, a, b]), before, "a refused edit moves no frame");
}

#[test]
fn several_selected_layers_keep_the_joined_box_usable_when_the_active_shape_is_hidden() {
    let mut h = harness();
    let shape = h.state().session.active().unwrap().active_layer.unwrap();
    run(&mut h, "layer.hideLayers", json!({}));
    let a = add_pixels(&mut h, [100, 10, 20, 20]);
    select(&mut h, shape, &[shape, a]);
    for label in TRANSFORM {
        assert!(!greyed(&h, label), "hidden: the joined box's {label} is usable");
    }
    // A typed width lands: it resizes the hidden shape, as it does for a visible one, and nothing refuses it.
    let before = frames(&mut h, &[shape, a]);
    assert!(!h.state().ui.status_error, "no refusal is showing yet");
    let width = shown(&h, "Width").unwrap();
    type_into(&mut h, "Width", &format!("{}", width + 30.0));
    assert!(!h.state().ui.status_error, "the edit is not refused: {:?}", h.state().ui.status);
    let after = frames(&mut h, &[shape, a]);
    assert_ne!(after[0], before[0], "the hidden shape's frame changed");
    assert_eq!(shown(&h, "Width"), Some(width + 30.0), "the field shows the typed width");
}

#[test]
fn lock_all_keeps_the_vector_mask_section_header_usable() {
    let mut h = harness();
    run(&mut h, "layer.lockLayers", json!({"all": true}));
    let header = h.query_all_by_label("Vector Mask").find(|n| n.accesskit_node().data().is_expanded().is_some()).expect("the Vector Mask section has a header");
    assert!(!header.accesskit_node().is_disabled(), "the header opens and closes the section");
    for label in MASK {
        assert!(greyed(&h, label), "{label}");
    }
}

#[test]
fn lock_all_keeps_density_and_feather_usable_with_saved_path_components_selected() {
    let mut h = harness();
    run(&mut h, "layer.lockLayers", json!({"all": true}));
    let square = json!({"closed": true, "knots": [[100, 70], [150, 70], [150, 110], [100, 110]]});
    run(&mut h, "path.set", json!({"name": "Path 1", "path": {"subpaths": [square]}}));
    let app = h.state_mut();
    app.ui.selected_path = Some("Path 1".into());
    app.ui.tool = crate::state::Tool::PathSelection;
    crate::canvas::tool_event(app, crate::canvas::ToolEvent::Down { x: 125.0, y: 90.0, pressure: 1.0 }, egui::Modifiers::NONE);
    crate::canvas::tool_event(app, crate::canvas::ToolEvent::Up { x: 125.0, y: 90.0 }, egui::Modifiers::NONE);
    h.run_steps(8);
    assert!(crate::layer_props_ui::component_box(h.state()).is_some(), "the saved path's square is selected");
    for label in MASK {
        assert!(!greyed(&h, label), "{label} stays usable on the path-component page");
        assert!(shown(&h, label).is_some(), "{label} keeps its value on the path-component page");
    }
}
