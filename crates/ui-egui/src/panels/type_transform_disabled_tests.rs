//! Properties on a type layer: the Transform controls follow locks, visibility and an edit of that layer in the active document (#31506).

use crate::PhotocraftApp;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

type H = Harness<'static, Box<PhotocraftApp>>;

fn properties() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width":800,"height":600})).unwrap();
    app.run("type.create", json!({"text":"Hello World","size":48,"x":100,"y":150})).unwrap();
    app.sync_views();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(800.0, 1600.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::properties::panel(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

fn check(h: &mut H, disabled: bool) {
    h.run_steps(4);
    for label in ["Width", "Height", "X position", "Y position"] {
        let node =
            h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().as_deref() == Some(label)).unwrap_or_else(|| panic!("missing {label}"));
        assert_eq!(node.accesskit_node().is_disabled(), disabled, "{label}");
    }
    assert_eq!(h.get_by_label("Maintain aspect ratio").accesskit_node().is_disabled(), disabled);
}

fn check_neighbours(h: &H) {
    let font = h
        .query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().as_deref().is_some_and(|l| l.trim_end_matches(':') == "Font size"))
        .expect("Character size");
    assert!(!font.accesskit_node().is_disabled());
    assert!(!h.get_by_label("Center text").accesskit_node().is_disabled());
}

fn toggle_transform(h: &mut H) {
    let toggle = h.query_all_by_role(Role::Button).find(|n| n.accesskit_node().label().as_deref() == Some("Transform")).expect("Transform header button");
    assert!(!toggle.accesskit_node().is_disabled());
    toggle.click();
}

#[test]
fn a_lock_or_a_hidden_layer_disables_the_fields_but_keeps_the_section_openable() {
    let mut h = properties();
    check(&mut h, false);
    h.state_mut().run("layer.lockLayers", json!({"position":true})).unwrap();
    check(&mut h, true);
    check_neighbours(&h);
    toggle_transform(&mut h);
    h.run_steps(4);
    assert!(h.query_by_label("X position").is_none());
    toggle_transform(&mut h);
    check(&mut h, true);
    h.state_mut().run("layer.lockLayers", json!({"position":false})).unwrap();
    check(&mut h, false);
    h.state_mut().run("layer.hideLayers", json!({})).unwrap();
    check(&mut h, true);
    check_neighbours(&h);
    h.state_mut().run("layer.showLayers", json!({})).unwrap();
    check(&mut h, false);
    h.state_mut().run("layer.lockLayers", json!({"all":true})).unwrap();
    check(&mut h, true);
}

#[test]
fn the_same_fields_return_after_cancelling_or_committing_a_text_edit() {
    let mut h = properties();
    let ctx = h.ctx.clone();
    for commit in [false, true] {
        crate::type_tool::edit_active(h.state_mut(), &ctx).unwrap();
        check(&mut h, true);
        if commit {
            crate::type_tool::commit(h.state_mut());
        } else {
            crate::type_tool::cancel(h.state_mut());
        }
        check(&mut h, false);
    }
}

#[test]
fn a_type_edit_only_disables_the_fields_in_its_own_document() {
    let mut h = properties();
    let ctx = h.ctx.clone();
    crate::type_tool::edit_active(h.state_mut(), &ctx).unwrap();
    check(&mut h, true);

    let session = &mut h.state_mut().session;
    let original = session.active_index().unwrap();
    let st = session.active().unwrap();
    let layer = st.active_layer.unwrap();
    let doc_id = st.doc.id;
    let twin = st.doc.as_ref().clone();
    session.add_document(twin, None);
    assert_ne!(session.active().unwrap().doc.id, doc_id);
    session.select_layer(layer).unwrap();
    check(&mut h, false);

    assert!(h.state_mut().session.set_active(original));
    check(&mut h, true);
}
