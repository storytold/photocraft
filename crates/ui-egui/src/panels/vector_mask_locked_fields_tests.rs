//! #31392: Properties greys and empties a vector mask's Density and Feather while its layer has Lock All.

use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;

/// Properties on a layer that has a vector mask at 40 % density and `locks`.
fn harness(locks: &Value) -> Harness<'static, Box<PhotocraftApp>> {
    harness_with("vectorMask", locks)
}

/// As [`harness`], with the mask `kind`: `vectorMask` or `layerMask`.
fn harness_with(kind: &str, locks: &Value) -> Harness<'static, Box<PhotocraftApp>> {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    session.execute("layer.new.layer", json!({})).unwrap();
    session.execute(&format!("layer.{kind}.revealAll"), json!({})).unwrap();
    session.execute(&format!("layer.{kind}.edit"), json!({"density": 40, "feather": 7})).unwrap();
    session.execute("layer.lockLayers", locks.clone()).unwrap();
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    app.ui.vector_mask_target = kind == "vectorMask";
    app.ui.mask_target = kind == "layerMask";
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(800.0, 1600.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::properties::panel(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

/// Whether every control labelled `label` is greyed, and the values they show.
fn field(h: &Harness<'_, Box<PhotocraftApp>>, label: &str) -> (bool, Vec<String>) {
    let nodes: Vec<_> = h.query_all_by_label(label).collect();
    let nodes: Vec<_> = nodes.iter().map(|n| n.accesskit_node()).filter(|n| n.value().is_some() || n.numeric_value().is_some()).collect();
    assert!(!nodes.is_empty(), "no {label} field");
    (nodes.iter().all(|n| n.is_disabled()), nodes.iter().filter_map(|n| n.value()).filter(|v| !v.is_empty()).collect())
}

#[test]
fn lock_all_greys_and_empties_both_fields() {
    let h = harness(&json!({"all": true}));
    for label in ["Density", "Feather"] {
        assert_eq!(field(&h, label), (true, Vec::new()), "{label}");
    }
}

#[test]
fn other_locks_leave_both_fields_live_with_their_values() {
    for locks in [json!({"all": false}), json!({"pixels": true}), json!({"position": true})] {
        let h = harness(&locks);
        for (label, value) in [("Density", "40"), ("Feather", "7")] {
            let (greyed, shown) = field(&h, label);
            assert!(!greyed && shown.iter().any(|v| v.contains(value)), "{label} with {locks}: {shown:?}");
        }
    }
}

#[test]
fn a_layer_masks_fields_stay_live_under_lock_all() {
    let h = harness_with("layerMask", &json!({"all": true}));
    for (label, value) in [("Density", "40"), ("Feather", "7")] {
        let (greyed, shown) = field(&h, label);
        assert!(!greyed && shown.iter().any(|v| v.contains(value)), "{label}: {shown:?}");
    }
}
