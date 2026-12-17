//! #18181: the Smart Object filter's first button lists smart objects linked in a library. PhotoCraft has no library
//! links, so alone it lists nothing among local links, embedded smart objects and other layers, and beside other buttons
//! it adds nothing to their union.

use craft::layers::ui::filter::{FilterBy, SmartKind};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_engine::Session;
use serde_json::json;

use super::tests::{filter, listed_app};
use crate::PhotocraftApp;

const LIBRARY: &str = "Filter for smart objects linked in library";
const LINKED: &str = "Filter for smart objects linked locally";

/// A document with a pixel layer, an embedded and a locally linked smart object over its Background.
fn app() -> (tempfile::TempDir, Box<PhotocraftApp>) {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("local.png");
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "#ff0000"})).unwrap();
    s.execute("file.saveACopy", json!({"path": file.to_string_lossy(), "layers": false})).unwrap();
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Pixel"})).unwrap();
    for (command, name) in [("file.placeEmbedded", "Embedded"), ("file.placeLinked", "Local")] {
        s.execute(command, json!({"path": file.to_string_lossy()})).unwrap();
        let layer = s.active().unwrap().active_layer.unwrap();
        s.execute("layer.setProps", json!({"layer": layer.0, "name": name})).unwrap();
    }
    s.execute("layer.smartObjects.updateChanged", json!({})).unwrap();
    (directory, PhotocraftApp::new(s, crate::Services::default()))
}

fn smart(app: &mut PhotocraftApp, kinds: &[SmartKind]) -> Vec<String> {
    app.ui.layer_filter = filter(FilterBy::SmartObject, |f| f.smart = kinds.to_vec());
    listed_app(app)
}

#[test]
fn the_library_button_alone_lists_nothing_and_adds_nothing_to_the_others() {
    let (_directory, mut app) = app();
    assert!(smart(&mut app, &[SmartKind::Library]).is_empty(), "no layer is linked in a library");
    assert!(app.ui.layer_filter.active(), "the library button alone still filters");
    for other in [SmartKind::Linked, SmartKind::Embedded, SmartKind::Missing] {
        let alone = smart(&mut app, &[other]);
        assert_eq!(smart(&mut app, &[SmartKind::Library, other]), alone, "the library button adds nothing to {other:?}");
    }
    assert_eq!(smart(&mut app, &[SmartKind::Library, SmartKind::Linked, SmartKind::Embedded]), ["Local", "Embedded"]);
}

#[test]
fn the_library_button_comes_first_toggles_and_is_reachable_through_ui_set() {
    let (_directory, app) = app();
    PhotocraftApp::setup_context(app.ctx(), Default::default());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(600.0, 800.0))
        .with_max_steps(64)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::layers::layers(app, ui), app);
    h.state_mut().ui.layer_filter = filter(FilterBy::SmartObject, |_| {});
    h.run_steps(8);
    let (library, linked) = (h.get_by_label(LIBRARY).rect(), h.get_by_label(LINKED).rect());
    assert!(library.right() <= linked.left(), "the library button comes before linked locally: {library:?} {linked:?}");
    h.get_by_label(LIBRARY).click();
    h.run_steps(4);
    assert_eq!(h.state().ui.layer_filter.smart, [SmartKind::Library], "off by default, on after a click");
    assert!(listed_app(h.state()).is_empty());
    h.get_by_label(LIBRARY).click();
    h.run_steps(4);
    assert!(h.state().ui.layer_filter.smart.is_empty(), "a second click turns it off again");

    let ctx = h.ctx.clone();
    let (request, _reply) = crate::control::ControlRequest::new("ui.set", json!({"layerFilter": {"by": "smartObject", "smart": ["library"]}}));
    let crate::control::Reply::Done(reply) = crate::control::handle(h.state_mut(), &ctx, &request) else {
        panic!("ui.set must reply synchronously");
    };
    assert!(reply.get("error").is_none(), "{reply}");
    assert_eq!(h.state().ui.layer_filter.smart, [SmartKind::Library]);
}
