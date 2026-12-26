//! #28587: ⇧⌘H (Small Caps), ⇧⌘+ (Superscript) and ⌥⇧⌘+ (Subscript) toggle the selected characters
//! while type is edited, before the application's commands on the same chords.

use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use photocraft_doc::text::{Caps, FontBaseline};
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The caps and position of each character.
fn styles(h: &H, id: u64) -> Vec<(Caps, FontBaseline)> {
    let LayerContent::Text(t) = &h.state().session.active().unwrap().doc.layer(LayerId(id)).unwrap().content else { panic!("not text") };
    t.char_runs().into_iter().flat_map(|r| std::iter::repeat_n((r.style.caps, r.style.baseline), r.len)).collect()
}

#[test]
fn small_caps_superscript_and_subscript_keys_toggle_the_selection() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.sync_views();
    let id = app.run("type.create", json!({"x": 20, "y": 80, "text": "One Two", "size": 20})).unwrap()["layer"].as_u64().unwrap();
    let ctx = app.ctx().clone();
    // The whole app: its frame hook hands the keys to the framework's runtime.
    let mut h: H = Harness::builder().with_size(vec2(1440.0, 900.0)).with_context(ctx).with_max_steps(64).build_eframe(move |_cc| app);
    h.run_steps(4);
    let app = h.state_mut();
    let ctx = crate::canvas::testing::ctx(app);
    crate::type_tool::edit_active(app, &ctx).unwrap();
    let ed = app.ui.text_edit.as_mut().expect("the session starts");
    (ed.anchor, ed.caret) = (0, 3);
    h.run_steps(2);

    let shift = Modifiers::COMMAND | Modifiers::SHIFT;
    let alt = shift | Modifiers::ALT;
    let zoom = h.state().ui.views[0].zoom;
    let (normal, plain) = (Caps::Normal, FontBaseline::Normal);
    // Each press and what "One" has after it. The + key arrives as + or as = with Shift held.
    let presses = [
        (shift, Key::H, Caps::SmallCaps, plain),
        (shift, Key::H, normal, plain),
        (shift, Key::K, Caps::AllCaps, plain),
        (shift, Key::H, Caps::SmallCaps, plain),
        (shift, Key::K, Caps::AllCaps, plain),
        (shift, Key::K, normal, plain),
        (shift, Key::Plus, normal, FontBaseline::Superscript),
        (shift, Key::Equals, normal, plain),
        (shift, Key::Plus, normal, FontBaseline::Superscript),
        (alt, Key::Plus, normal, FontBaseline::Subscript),
        (alt, Key::Equals, normal, plain),
    ];
    for (i, (modifiers, key, caps, baseline)) in presses.into_iter().enumerate() {
        h.key_press_modifiers(modifiers, key);
        h.run_steps(2);
        let mut expected = vec![(normal, plain); 7];
        expected[..3].fill((caps, baseline));
        assert_eq!(styles(&h, id), expected, "press {i}, {key:?}");
    }
    assert_eq!(h.state().ui.views[0].zoom, zoom, "the + keys do not reach Zoom In");

    // Partly superscript: the key sets all of the selection.
    h.state_mut().run("type.setStyle", json!({"layer": id, "range": [0, 2], "baseline": "superscript"})).unwrap();
    h.key_press_modifiers(shift, Key::Plus);
    h.run_steps(2);
    let all = styles(&h, id);
    assert_eq!(all[..3], [(normal, FontBaseline::Superscript); 3]);

    // At a bare caret the keys style the characters typed next, and a second press takes that back.
    let ed = h.state_mut().ui.text_edit.as_mut().unwrap();
    (ed.anchor, ed.caret) = (7, 7);
    h.run_steps(2);
    let next = |h: &H| h.state().ui.type_insertion_style.as_ref().map(|next| (next.style.caps, next.style.baseline));
    for (modifiers, key, typed) in [
        (shift, Key::H, (Caps::SmallCaps, plain)),
        (shift, Key::Plus, (Caps::SmallCaps, FontBaseline::Superscript)),
        (alt, Key::Plus, (Caps::SmallCaps, FontBaseline::Subscript)),
    ] {
        h.key_press_modifiers(modifiers, key);
        h.run_steps(2);
        assert_eq!(next(&h), Some(typed), "{key:?} at the caret");
    }
    for (modifiers, key) in [(alt, Key::Plus), (shift, Key::H)] {
        h.key_press_modifiers(modifiers, key);
        h.run_steps(2);
    }
    assert_eq!(next(&h), None);
    assert_eq!(styles(&h, id), all, "the text itself keeps its style");

    // Without Shift the key is the application's Zoom In.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Plus);
    h.run_steps(2);
    assert_eq!(styles(&h, id), all);
}
