//! #11645: one key for converting a type layer between point and paragraph text. Keyboard Shortcuts
//! lists Toggle Point/Paragraph Text under Type, and a key the user gives it converts point text to
//! paragraph text and back, each press one history state.

use egui::{Event, Key, Modifiers, vec2};
use egui_kittest::Harness;
use photocraft_doc::LayerContent;
use photocraft_doc::text::TextShape;
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const TOGGLE: &str = "type.togglePointParagraph";

/// The whole app with a document whose active layer is point text.
fn harness() -> H {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 300, "height": 200})).unwrap();
        app.run("type.create", json!({"x": 20, "y": 80, "text": "Hello world", "size": 30})).unwrap();
        app
    });
    h.run_steps(8);
    h
}

fn shape(h: &H) -> TextShape {
    let st = h.state().session.active().unwrap();
    match &st.doc.layer(st.active_layer.unwrap()).unwrap().content {
        LayerContent::Text(t) => t.shape.clone(),
        c => panic!("not a type layer: {}", c.kind_name()),
    }
}

fn history_len(h: &H) -> usize {
    h.state().session.active().map_or(0, |st| st.history.past_len())
}

/// Alt+Shift+F8 down and up; the runtime takes the key in the first frame and the app runs its command in the next.
fn tap(h: &mut H) {
    let m = Modifiers { alt: true, shift: true, ..Modifiers::NONE };
    h.event(Event::ModifiersChanged(m));
    h.event(Event::Key { key: Key::F8, physical_key: None, pressed: true, repeat: false, modifiers: m });
    h.event(Event::Key { key: Key::F8, physical_key: None, pressed: false, repeat: false, modifiers: m });
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(3);
}

#[test]
fn keyboard_shortcuts_lists_the_toggle_under_type() {
    let h = harness();
    let rows = crate::shortcut_dispatch::command_rows(h.state());
    let row = rows.iter().find(|r| r.command.id == TOGGLE).expect("a Toggle Point/Paragraph Text row");
    assert_eq!(row.paths.first().and_then(|p| p.first()).map(String::as_str), Some("Type"), "in the Type set: {:?}", row.paths);
}

#[test]
fn one_assigned_key_converts_point_text_to_paragraph_text_and_back() {
    let mut h = harness();
    h.state_mut().session.edit_prefs(|prefs| {
        prefs.shortcuts.insert(TOGGLE.into(), "Alt+Shift+F8".into());
    });
    h.run_steps(2);
    assert_eq!(shape(&h), TextShape::Point);
    let before = history_len(&h);

    tap(&mut h);
    assert!(matches!(shape(&h), TextShape::Box { .. }), "the key makes point text paragraph text: {:?}", shape(&h));
    assert_eq!(history_len(&h), before + 1, "one history state");

    tap(&mut h);
    assert_eq!(shape(&h), TextShape::Point, "the same key makes it point text again");
    assert_eq!(history_len(&h), before + 2, "one history state");
}
