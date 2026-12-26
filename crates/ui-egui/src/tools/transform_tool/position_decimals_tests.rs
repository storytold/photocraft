//! X and Y of Free Transform's options bar show fractions of a pixel (#28332).

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use serde_json::json;

use crate::PhotocraftApp;

/// A 101 px wide and 100 px high box: its middle is on half a pixel in X and on a whole one in Y.
#[test]
fn a_half_pixel_shows_and_a_typed_one_stays() {
    let mut h = Harness::builder().with_size(egui::vec2(2400.0, 1000.0)).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 500, "height": 400})).unwrap();
        app.run("layer.new.layer", json!({"name": "Paint"})).unwrap();
        app.run("select.rect", json!({"x": 200, "y": 100, "width": 101, "height": 100})).unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        app
    });
    crate::panel_docking::show_panel(h.state_mut(), "properties", Some(false)).unwrap();
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(4);
    // The decimal mark is the system's.
    let decimal = craft::ui::runtime::env::Env::of_root(&h.ctx).units().reader(None).decimal_separator().to_string();
    let number = |h: &Harness<'static, Box<PhotocraftApp>>, label: &str| {
        h.get_by_label(label).value().unwrap_or_default().replace("px", "").trim().replace(&decimal, ".")
    };
    assert_eq!((number(&h, "X position").as_str(), number(&h, "Y position").as_str()), ("250.5", "150"), "whole values keep no decimals");

    h.get_by_label("Y position").click();
    h.run_steps(3);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.event(egui::Event::Text("342.5".replace('.', &decimal)));
    h.run_steps(2);
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
    assert_eq!(number(&h, "Y position"), "342.5");
    let pivot = h.state().ui.transform.as_ref().unwrap().session.pivot();
    assert!((pivot.y - 342.5).abs() < 1e-9, "the box is there: {pivot:?}");
}
