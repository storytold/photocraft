//! #31375: a locked smart object's Properties grey what the lock refuses instead of looking usable or dropping
//! buttons: Lock Position or Lock All greys W, H, X and Y; Lock All greys Edit Contents, Convert to Layers and the
//! Reset Transform button; no button disappears; unlocking makes everything usable again.

use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::*;

/// The full app with Properties open over a painted layer made a smart object.
fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    session.execute("paint.stroke", json!({"points": [[20, 20]], "size": 8})).unwrap();
    session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    app.ui.tool = crate::state::Tool::Brush;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(800.0, 900.0)).with_max_steps(64).build_eframe(move |_cc| app);
    crate::panel_docking::show_panel(h.state_mut(), "properties", Some(true)).unwrap();
    h.run_steps(8);
    h
}

fn lock(h: &mut Harness<'_, Box<PhotocraftApp>>, locks: serde_json::Value) {
    h.state_mut().run("layer.lockLayers", locks).unwrap();
    h.run_steps(4);
}

/// Whether the control named `label` is greyed (disabled for assistive technology).
fn greyed(h: &Harness<'_, Box<PhotocraftApp>>, label: &str) -> bool {
    // The fields are spin buttons below the options bar; the buttons are found by their name.
    match h.query_all_by_role_and_label(egui::accesskit::Role::SpinButton, label).find(|node| node.rect().min.y > 100.0) {
        Some(field) => field.accesskit_node().is_disabled(),
        None => h.get_by_label(label).accesskit_node().is_disabled(),
    }
}

const FIELDS: [&str; 4] = ["Width", "Height", "X position", "Y position"];
const BUTTONS: [&str; 4] = ["Edit Contents", "Convert to Layers", "Rasterize Smart Object", "Reset Transform"];

#[test]
fn unlocked_everything_is_usable() {
    let h = harness();
    for label in FIELDS.into_iter().chain(BUTTONS) {
        assert!(!greyed(&h, label), "{label}");
    }
}

#[test]
fn lock_position_greys_the_fields_and_keeps_the_buttons_usable() {
    let mut h = harness();
    lock(&mut h, json!({"position": true}));
    for label in FIELDS {
        assert!(greyed(&h, label), "{label}");
    }
    for label in BUTTONS {
        assert!(!greyed(&h, label), "{label}");
    }
}

#[test]
fn lock_all_greys_the_fields_and_the_refused_buttons_but_none_disappears() {
    let mut h = harness();
    lock(&mut h, json!({"all": true}));
    for label in FIELDS.into_iter().chain(["Edit Contents", "Convert to Layers", "Reset Transform"]) {
        assert!(greyed(&h, label), "{label}");
    }
    assert!(h.query_by_label("Rasterize Smart Object").is_some(), "no button disappears");
    let rasterize = h.get_by_role_and_label(egui::accesskit::Role::Button, "Rasterize Smart Object");
    assert_eq!(rasterize.accesskit_node().is_disabled(), !crate::menus::is_enabled(h.state(), "layer.rasterize.smartObject"), "it stays as its command reports it");
}

#[test]
fn unlocking_makes_the_controls_usable_at_once() {
    let mut h = harness();
    lock(&mut h, json!({"all": true}));
    lock(&mut h, json!({"all": false}));
    for label in FIELDS.into_iter().chain(BUTTONS) {
        assert!(!greyed(&h, label), "{label}");
    }
}

#[test]
fn a_group_lock_around_the_smart_object_greys_the_fields_too() {
    let mut h = harness();
    let smart = h.state().session.active().unwrap().active_layer.unwrap();
    h.state_mut().run("layer.groupLayers", json!({})).unwrap();
    assert_ne!(h.state().session.active().unwrap().active_layer, Some(smart), "the group is active");
    lock(&mut h, json!({"position": true}));
    h.state_mut().run("layer.select", json!({"layer": smart.0})).unwrap();
    h.run_steps(4);
    assert!(!h.state().session.active().unwrap().doc.layer(smart).unwrap().locks.position, "premise: the lock is the group's");
    for label in FIELDS {
        assert!(greyed(&h, label), "{label}");
    }
}
