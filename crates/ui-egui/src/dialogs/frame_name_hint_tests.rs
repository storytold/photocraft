//! An empty Frame from Layers name asks for a name and still accepts the default (#30566).

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::{PhotocraftApp, Services};

const HINT: &str = "Enter a frame name";

fn shows_hint(shape: &egui::Shape) -> bool {
    match shape {
        egui::Shape::Text(text) => text.galley.text() == HINT,
        egui::Shape::Vec(shapes) => shapes.iter().any(shows_hint),
        egui::Shape::PaintChunk(shapes) => shapes.iter().any(|inner| shows_hint(&inner.shape)),
        _ => false,
    }
}

#[test]
fn an_empty_name_shows_a_hint_and_ok_keeps_the_default() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 120, "height": 80})).unwrap();
    app.run("shape.create", json!({"kind": "rect", "rect": [10, 10, 60, 40], "fill": "#e07020"})).unwrap();
    app.run("layer.rasterize.shape", json!({})).unwrap();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "layer.new.frameFromLayers", json!({})).unwrap();
    let mut h = Harness::builder()
        .with_context(ctx)
        .with_size(egui::vec2(1200.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h.get_by_role_and_label(Role::TextInput, "Name").click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.key_press(Key::Backspace);
    h.run_steps(3);
    // The editor carries the placeholder, while the field wrapper carries the Name label.
    let placeholders: Vec<_> = h.query_all_by_role(Role::TextInput).filter_map(|n| n.accesskit_node().placeholder().map(str::to_owned)).collect();
    assert_eq!(placeholders, [HINT]);
    assert!(h.output().shapes.iter().any(|s| shows_hint(&s.shape)));
    h.event(egui::Event::Text("A".into()));
    h.run_steps(3);
    assert!(!h.output().shapes.iter().any(|s| shows_hint(&s.shape)));
    h.key_press(Key::Backspace);
    h.run_steps(3);
    assert!(h.output().shapes.iter().any(|s| shows_hint(&s.shape)));
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);
    assert!(h.state().framework.dialogs.is_empty());
    let state = h.state().session.active().unwrap();
    assert_eq!(state.doc.layer(state.active_layer.unwrap()).unwrap().name, "Frame 1");
}
