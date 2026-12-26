//! Ctrl+Delete, Alt+Backspace and Alt+Delete colour the text selected in the active Type editor (#28595).
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;

#[test]
fn the_fill_keys_color_the_selected_text_and_keep_it_selected() {
    const TEXT: &str = "ONE TWO THREE\nFOUR";
    const RED: [u8; 4] = [255, 0, 0, 255];
    const GREEN: [u8; 4] = [0, 255, 0, 255];
    let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 640, "height": 360})).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_context(ctx.clone()).with_max_steps(64).build_eframe(move |_cc| app);
    h.run_steps(4);
    let made = h.state_mut().run("type.create", json!({"text": TEXT, "x": 50, "y": 100, "size": 48, "color": "#000000"})).unwrap();
    let layer = LayerId(made["layer"].as_u64().unwrap());
    h.state_mut().run("tools.setColors", json!({"foreground": "#ff0000", "background": "#00ff00"})).unwrap();
    // The layer's text with the colour of each of its characters (ASCII).
    let shown = |app: &PhotocraftApp| {
        let t = super::text_layer(&app.session.active().unwrap().doc, layer).unwrap();
        let colors: Vec<[u8; 4]> = t.char_runs().into_iter().flat_map(|r| std::iter::repeat_n(r.style.color.to_rgba8(), r.len)).collect();
        (t.text.clone(), colors)
    };
    let entries = |app: &PhotocraftApp| app.session.active().unwrap().history.entries();
    let before = (shown(h.state()), entries(h.state()));

    // The first press opens the session's history state, so each key comes first once; the selection runs both ways.
    for (mods, key, (anchor, caret), color) in
        [(ctrl, Key::Delete, (5, 7), GREEN), (Modifiers::ALT, Key::Backspace, (7, 5), RED), (Modifiers::ALT, Key::Delete, (5, 7), RED)]
    {
        crate::type_tool::edit_active(h.state_mut(), &ctx).unwrap();
        h.run_steps(2);
        let edit = h.state_mut().ui.text_edit.as_mut().expect("the Type editor is active");
        (edit.anchor, edit.caret) = (anchor, caret);
        h.run_steps(1);
        h.key_press_modifiers(mods, key);
        h.run_steps(2);
        let mut expected = before.0.clone();
        expected.1[5..7].fill(color);
        assert_eq!(shown(h.state()), expected, "{key:?}");
        let edit = h.state().ui.text_edit.as_ref().expect("the key keeps the Type editor active");
        assert_eq!((edit.anchor, edit.caret), (anchor, caret), "{key:?}");
        super::super::cancel(h.state_mut());
        assert_eq!((shown(h.state()), entries(h.state())), before, "Cancel takes the colour of {key:?} back");
        h.run_steps(2);
    }

    // Typing replaces the live selection; committed, it and the colour are one "Edit Type Layer" state.
    crate::type_tool::edit_active(h.state_mut(), &ctx).unwrap();
    h.run_steps(2);
    let edit = h.state_mut().ui.text_edit.as_mut().unwrap();
    (edit.anchor, edit.caret) = (5, 7);
    h.key_press_modifiers(ctrl, Key::Delete);
    h.run_steps(2);
    h.event(egui::Event::Text("x".to_owned()));
    h.run_steps(2);
    super::super::commit(h.state_mut());
    let (text, colors) = shown(h.state());
    assert_eq!((text.as_str(), colors[5]), ("ONE Tx THREE\nFOUR", GREEN));
    let after = entries(h.state());
    assert_eq!((after.len(), after.last().map(String::as_str)), (before.1.len() + 1, Some("Edit Type Layer")));
}
