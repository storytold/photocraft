//! #31464: a click on the alignment or direction button that is already pressed records no history state.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp;
use crate::state::Tool;

/// The history length and the revision the document's modified mark compares.
fn recorded(h: &Harness<'static, Box<PhotocraftApp>>) -> (usize, u64) {
    let st = h.state().session.active().unwrap();
    (st.history.past_len(), st.revision)
}

#[test]
fn only_a_click_that_changes_a_paragraph_records_a_state() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 200})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Move;
    app.run("type.create", json!({"text": "One\nTwo", "box": [20, 20, 300, 150], "direction": "ltr"})).unwrap();
    let mut h = Harness::builder().with_size(egui::vec2(440.0, 520.0)).build_app(|ui, app| super::super::character_panel(app, ui, true), app);
    h.run_steps(4);

    // (button, whether the click changes a paragraph)
    for (label, changes) in [
        ("Left align text", false),
        ("Center text", true),
        ("Center text", false),
        ("Left-to-right paragraph direction", false),
        ("Right-to-left paragraph direction", true),
        ("Right-to-left paragraph direction", false),
    ] {
        let before = recorded(&h);
        h.get_by_label(label).click();
        h.run_steps(3);
        if changes {
            assert_eq!(recorded(&h).0, before.0 + 1, "{label}: one state");
        } else {
            assert_eq!(recorded(&h), before, "{label} is pressed already");
        }
    }

    // One of the two paragraphs differs: the click still sets it.
    h.state_mut().run("type.setStyle", json!({"range": [4, 7], "align": "right"})).unwrap();
    h.run_steps(2);
    let before = recorded(&h);
    h.get_by_label("Center text").click();
    h.run_steps(3);
    assert_eq!(recorded(&h).0, before.0 + 1, "mixed paragraphs: one state");
}
