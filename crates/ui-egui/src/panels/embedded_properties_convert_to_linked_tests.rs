//! Properties › Quick Actions for an embedded smart object offers Convert to Linked… between
//! Edit Contents and Convert to Layers, hides it for a linked smart object, and treats a
//! PSD-embedded smart object as embedded (#26977).

use std::sync::Arc;

use craft::host::{PickKind, Picked, ScriptedFiles};
use egui::{Key, accesskit::Role, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{LayerContent, SmartSource};
use serde_json::json;

use crate::{PhotocraftApp, Services};

const EMBEDDED_ACTIONS: [(&str, &str); 4] = [
    ("Edit Contents", "layer.smartObjects.editContents"),
    ("Convert to Linked…", "layer.smartObjects.convertToLinked"),
    ("Convert to Layers", "layer.smartObjects.convertToLayers"),
    ("Rasterize Smart Object", "layer.rasterize.smartObject"),
];

const LINKED_ACTIONS: [(&str, &str); 3] = [
    ("Edit Contents", "layer.smartObjects.editContents"),
    ("Convert to Layers", "layer.smartObjects.convertToLayers"),
    ("Rasterize Smart Object", "layer.rasterize.smartObject"),
];

fn add_embedded_smart_object(app: &mut PhotocraftApp, name: &str) {
    app.run("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": name})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#336699"})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
}

fn harness_with_embedded_smart_object() -> (Harness<'static, Box<PhotocraftApp>>, Arc<ScriptedFiles>) {
    let files = Arc::new(ScriptedFiles::held());
    let files_for_app = files.clone();
    let mut h = Harness::builder().with_size(vec2(1400.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let services = Services { files: Some(files_for_app), ..Default::default() };
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), services);
        app.background_jobs = false;
        add_embedded_smart_object(&mut app, "Badge");
        app
    });
    h.run_steps(5);
    (h, files)
}

#[test]
fn embedded_smart_object_shows_convert_to_linked_and_opens_the_save_dialog_by_keyboard() {
    let (mut h, files) = harness_with_embedded_smart_object();

    let st = h.state().session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert_eq!(super::visible_quick_actions(h.state(), &layer.content), EMBEDDED_ACTIONS);

    // Accessible button in Properties › Quick Actions, activatable by keyboard.
    let button = h.get_by_role_and_label(Role::Button, "Convert to Linked…");
    assert_eq!(button.accesskit_node().label().as_deref(), Some("Convert to Linked…"));
    button.focus();
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(4);

    let from_button = files.requests().pop().expect("Convert to Linked… button opens the save dialog");
    assert_eq!(from_button.kind, PickKind::Save);
    files.answer(Picked::Cancelled).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(2);

    // Same save dialog request as Layer › Smart Objects › Convert to Linked….
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "layer.smartObjects.convertToLinked", json!({})).unwrap();
    let from_menu = files.requests().pop().expect("menu command opens the save dialog");
    files.answer(Picked::Cancelled).unwrap();
    h.state_mut().poll_file_dialog();

    assert_eq!(from_button.kind, from_menu.kind);
    assert_eq!(from_button.file_name, from_menu.file_name);
    assert_eq!(from_button.filters, from_menu.filters);
}

#[test]
fn linked_smart_object_hides_convert_to_linked() {
    let (mut h, _files) = harness_with_embedded_smart_object();
    let dir = tempfile::tempdir().unwrap();
    let linked = dir.path().join("Badge.pcraft");
    h.state_mut().run("layer.smartObjects.convertToLinked", json!({"path": linked.to_str().unwrap()})).unwrap();
    h.run_steps(5);

    let st = h.state().session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert_eq!(super::visible_quick_actions(h.state(), &layer.content), LINKED_ACTIONS);
    assert!(h.query_by_role_and_label(Role::Button, "Convert to Linked…").is_none());
}

#[test]
fn psd_embedded_smart_object_counts_as_embedded_and_shows_convert_to_linked() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    add_embedded_smart_object(&mut app, "Placed");

    let dir = tempfile::tempdir().unwrap();
    let psd_path = dir.path().join("embedded.psd");
    let exported = photocraft_io::export(&app.session.active().unwrap().doc, "psd", &Default::default()).unwrap();
    std::fs::write(&psd_path, &exported.bytes).unwrap();

    app.run("file.openAs", json!({"path": psd_path.to_str().unwrap()})).unwrap();
    let st = app.session.active().unwrap();
    let smart_id = st
        .doc
        .walk()
        .into_iter()
        .find_map(|(_, _, l)| matches!(l.content, LayerContent::Smart(_)).then_some(l.id))
        .expect("reopened PSD has a smart object");
    app.run("layer.select", json!({"layer": smart_id.0})).unwrap();

    let st = app.session.active().unwrap();
    let layer = st.doc.layer(smart_id).unwrap();
    let LayerContent::Smart(smart) = &layer.content else {
        panic!("expected smart object");
    };
    assert!(matches!(smart.source, SmartSource::Linked { .. }), "PSD import stores the uuid in SmartSource::Linked");
    assert!(photocraft_io::linked::is_embedded(&st.doc.metadata, &smart.source), "PSD-embedded file counts as embedded");
    assert_eq!(super::visible_quick_actions(&app, &layer.content), EMBEDDED_ACTIONS);
}
