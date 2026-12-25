//! #8942: the Paragraph panel offers Hyphenate, now that paragraph text hyphenates.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use super::vertical_align_buttons_tests::new_app;
use crate::PhotocraftApp;
use crate::app::framework::BuildApp;
use crate::state::Tool;

fn hyphenates(app: &PhotocraftApp, id: LayerId) -> bool {
    match &app.session.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Text(t) => t.paragraph_runs().iter().all(|p| p.style.hyphenate),
        other => panic!("{}", other.kind_name()),
    }
}

#[test]
fn the_paragraph_panel_checkbox_turns_hyphenation_on_and_off() {
    let mut app = new_app(Tool::Type);
    let made = app.run("type.create", json!({"text": "international communication", "x": 300, "y": 80})).unwrap();
    let id = LayerId(made["layer"].as_u64().unwrap());
    app.run("layer.select", json!({"layer": id.0, "mode": "replace"})).unwrap();
    let mut h = Harness::builder().with_size(egui::vec2(440.0, 520.0)).build_app(|ui, app| super::character_panel(app, ui, true), app);
    h.run_steps(4);
    let was = hyphenates(h.state(), id);
    for expected in [!was, was] {
        h.get_by_role_and_label(egui::accesskit::Role::CheckBox, "Hyphenate").click();
        h.run_steps(3);
        assert_eq!(hyphenates(h.state(), id), expected);
    }
}
