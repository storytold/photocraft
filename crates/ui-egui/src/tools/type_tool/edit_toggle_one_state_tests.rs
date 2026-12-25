//! #28582: the ⇧⌘ character toggles and ⌥⇧⌘H (Hyphenate) join the type edit's one "Edit Type Layer"
//! history state, also when a toggle opens it.

use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use photocraft_doc::TextLayer;
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

fn text(h: &H, id: u64) -> TextLayer {
    match &h.state().session.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().content {
        photocraft_doc::LayerContent::Text(t) => t.clone(),
        _ => panic!("not text"),
    }
}

/// Text, character runs and paragraph runs as one value, compared whole.
fn whole(h: &H, id: u64) -> String {
    let t = text(h, id);
    format!("{:?}", (t.text, t.runs, t.paragraphs))
}

#[test]
fn toggles_and_typing_end_in_one_named_state_and_undo_steps_inside_the_session() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.sync_views();
    let id = app.run("type.create", json!({"x": 20, "y": 80, "text": "Hello world", "size": 20})).unwrap()["layer"].as_u64().unwrap();
    let ctx = app.ctx().clone();
    // The whole app: its frame hook hands the keys to the framework's runtime.
    let mut h: H = Harness::builder().with_size(vec2(1440.0, 900.0)).with_context(ctx).with_max_steps(64).build_eframe(move |_cc| app);
    h.run_steps(4);
    let entries = |h: &H| h.state().session.active().unwrap().history.entries();
    let press = |h: &mut H, modifiers: Modifiers, key: Key| {
        h.key_press_modifiers(modifiers, key);
        h.run_steps(2);
    };
    let (before, base) = (whole(&h, id), entries(&h).len());
    let app = h.state_mut();
    let ctx = crate::canvas::testing::ctx(app);
    crate::type_tool::edit_active(app, &ctx).unwrap();
    let ed = app.ui.text_edit.as_mut().expect("the session starts");
    (ed.anchor, ed.caret) = (0, 5);
    h.run_steps(2);

    let shift = Modifiers::COMMAND | Modifiers::SHIFT;
    for key in [Key::B, Key::I, Key::K, Key::U, Key::Slash] {
        press(&mut h, shift, key);
    }
    let toggled = whole(&h, id);
    press(&mut h, shift | Modifiers::ALT, Key::H);
    assert_ne!(whole(&h, id), toggled, "Hyphenate changed the paragraph");
    assert_eq!(entries(&h)[base..], ["Edit Type Layer"], "toggles alone share one state");

    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(whole(&h, id), toggled, "Undo in the open edit takes back the last press only");
    assert!(h.state().ui.text_edit.is_some(), "the edit stays open");

    crate::tools::type_tool::host::type_text(h.state_mut(), "X");
    h.run_steps(2);
    super::commit(h.state_mut());
    assert_eq!(text(&h, id).text, "X world");
    assert_eq!(entries(&h)[base..], ["Edit Type Layer"], "the whole session is one state");
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(whole(&h, id), before, "one Undo takes the whole session back");
}
