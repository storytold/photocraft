//! #18180: the Smart Object filter's out-of-date button lists the linked smart objects whose file changed while their
//! document was closed, and only those: not linked locally, not missing. Update All Modified Content moves them back
//! to linked locally at once.

use std::path::Path;

use craft::layers::ui::filter::{FilterBy, SmartKind};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_engine::Session;
use serde_json::json;

use super::tests::{filter, listed_app};
use crate::PhotocraftApp;

const OUT_OF_DATE: &str = "Filter for linked smart objects that are out of date";

fn png(path: &Path, color: &str) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": color})).unwrap();
    s.execute("file.saveACopy", json!({"path": path.to_string_lossy(), "layers": false})).unwrap();
}

/// Embedded, Local, Stale and Missing smart objects over a pixel layer, saved and opened again after Stale's file
/// changed and Missing's file went away.
fn app() -> (tempfile::TempDir, Box<PhotocraftApp>) {
    let directory = tempfile::tempdir().unwrap();
    let file = |name: &str| directory.path().join(name);
    for name in ["local.png", "stale.png", "missing.png"] {
        png(&file(name), "#ff0000");
    }
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Pixel"})).unwrap();
    for (command, path, name) in [
        ("file.placeEmbedded", "local.png", "Embedded"),
        ("file.placeLinked", "local.png", "Local"),
        ("file.placeLinked", "stale.png", "Stale"),
        ("file.placeLinked", "missing.png", "Missing"),
    ] {
        s.execute(command, json!({"path": file(path).to_string_lossy()})).unwrap();
        let layer = s.active().unwrap().active_layer.unwrap();
        s.execute("layer.setProps", json!({"layer": layer.0, "name": name})).unwrap();
    }
    let saved = file("doc.pcraft");
    s.execute("file.saveACopy", json!({"path": saved.to_string_lossy()})).unwrap();
    s.close(0);
    std::thread::sleep(std::time::Duration::from_millis(30));
    png(&file("stale.png"), "#0000ff");
    std::fs::remove_file(file("missing.png")).unwrap();
    let bytes = std::fs::read(&saved).unwrap();
    photocraft_engine::file_cmds::open_bytes_as(&mut s, "doc.pcraft", &bytes, None, Some(saved.to_string_lossy().into_owned())).unwrap();
    s.execute("layer.smartObjects.updateChanged", json!({})).unwrap();
    (directory, PhotocraftApp::new(s, crate::Services::default()))
}

fn smart(app: &mut PhotocraftApp, kinds: &[SmartKind]) -> Vec<String> {
    app.ui.layer_filter = filter(FilterBy::SmartObject, |f| f.smart = kinds.to_vec());
    listed_app(app)
}

#[test]
fn out_of_date_linked_locally_and_missing_list_apart_and_combine_as_a_union() {
    let (_directory, mut app) = app();
    assert_eq!(smart(&mut app, &[SmartKind::OutOfDate]), ["Stale"]);
    assert_eq!(smart(&mut app, &[SmartKind::Linked]), ["Local"], "an out-of-date layer is not linked locally");
    assert_eq!(smart(&mut app, &[SmartKind::Missing]), ["Missing"], "an out-of-date layer is not missing");
    assert_eq!(smart(&mut app, &[SmartKind::Linked, SmartKind::OutOfDate]), ["Stale", "Local"]);
}

#[test]
fn update_all_modified_content_moves_the_layer_to_linked_locally_at_once() {
    let (_directory, mut app) = app();
    assert_eq!(smart(&mut app, &[SmartKind::OutOfDate]), ["Stale"]);
    app.run("layer.smartObjects.updateAllModifiedContent", json!({})).unwrap();
    assert!(listed_app(&app).is_empty(), "the out-of-date list drops it");
    assert_eq!(smart(&mut app, &[SmartKind::Linked]), ["Stale", "Local"]);
}

#[test]
fn the_out_of_date_button_sits_between_linked_and_missing_and_is_reachable_through_ui_set() {
    let (_directory, app) = app();
    PhotocraftApp::setup_context(app.ctx(), Default::default());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(600.0, 800.0))
        .with_max_steps(64)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::layers::layers(app, ui), app);
    h.state_mut().ui.layer_filter = filter(FilterBy::SmartObject, |_| {});
    h.run_steps(8);
    let at = |h: &Harness<'_, Box<PhotocraftApp>>, label: &str| h.get_by_label(label).rect();
    let (linked, button, missing) =
        (at(&h, "Filter for smart objects linked locally"), at(&h, OUT_OF_DATE), at(&h, "Filter for linked smart objects that are missing"));
    assert!(linked.right() <= button.left() && button.right() <= missing.left(), "{linked:?} {button:?} {missing:?}");
    h.get_by_label(OUT_OF_DATE).click();
    h.run_steps(4);
    assert_eq!(h.state().ui.layer_filter.smart, [SmartKind::OutOfDate], "off by default, on after a click");
    assert_eq!(listed_app(h.state()), ["Stale"]);

    h.state_mut().ui.layer_filter = filter(FilterBy::SmartObject, |_| {});
    let ctx = h.ctx.clone();
    let (request, _reply) = crate::control::ControlRequest::new("ui.set", json!({"layerFilter": {"by": "smartObject", "smart": ["outOfDate"]}}));
    let crate::control::Reply::Done(reply) = crate::control::handle(h.state_mut(), &ctx, &request) else {
        panic!("ui.set must reply synchronously");
    };
    assert!(reply.get("error").is_none(), "{reply}");
    assert_eq!(h.state().ui.layer_filter.smart, [SmartKind::OutOfDate]);
    assert_eq!(listed_app(h.state()), ["Stale"]);
}
