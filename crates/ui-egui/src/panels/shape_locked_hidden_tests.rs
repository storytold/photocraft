//! #31449: a locked or hidden live shape's Properties show what the reference application shows. Lock All and Lock
//! Position leave out Transform and the shape's Appearance and own fields; Lock All also greys the path's Density and
//! Feather; a hidden layer greys the Transform fields; unlocking or showing brings everything back.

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
    }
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
