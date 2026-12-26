//! The Character panel's Tsume row (#32330): shown with East Asian Features only, and what is typed there reaches the text.

use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp;

#[test]
fn the_tsume_row_follows_the_language_options_and_sets_the_text() {
    // Wait for the font scan: while it runs the panels repaint every 100 ms and `Harness::run` gives up.
    let _ = photocraft_text::shared();
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.sync_views();
    let made = app.run("type.create", json!({"text": "Hello", "size": 24, "x": 40, "y": 80})).unwrap();
    let id = LayerId(made["layer"].as_u64().unwrap());
    app.run("layer.select", json!({"layer": id.0, "mode": "replace"})).unwrap();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(760.0, 1400.0)).with_max_steps(16).build_app(
        move |ui, app: &mut PhotocraftApp| {
            ui.set_width(340.0);
            super::character_panel(app, ui, false);
        },
        app,
    );
    for (set, shown) in [("defaultFeatures", false), ("middleEasternFeatures", false), ("eastAsianFeatures", true)] {
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, &format!("type.languageOptions.{set}"), json!({})).unwrap();
        h.run_steps(4);
        assert_eq!(h.query_by_label("Tsume").is_some(), shown, "{set}");
        assert!(h.query_by_label("Insert Aki Left").is_none(), "{set}");
    }
    h.get_by_label("Tsume").click();
    h.run_steps(4);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("60".into()));
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    let text = super::super::text_layer(&h.state().session.active().unwrap().doc, id).unwrap();
    assert!(text.char_runs().iter().all(|r| r.style.tsume == 0.6), "{:?}", text.char_runs());
}
