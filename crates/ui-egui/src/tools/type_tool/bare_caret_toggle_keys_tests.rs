//! ⇧⌘B/I/U/K// at a bare caret style only the characters typed next, as measured in the reference application (#28585).

use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use photocraft_doc::text::{Caps, CharStyle};
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use crate::PhotocraftApp;

type Styled = fn(&CharStyle) -> bool;
/// Keys to press, and the style the characters typed after them have.
type Case<'a> = (&'a [(Modifiers, Key)], Option<Styled>);

fn runs(app: &PhotocraftApp, id: u64) -> Vec<(String, CharStyle)> {
    let LayerContent::Text(t) = &app.session.active().unwrap().doc.layer(LayerId(id)).unwrap().content else { panic!("not a type layer") };
    let mut at = 0;
    t.char_runs()
        .into_iter()
        .map(|r| {
            at += r.len;
            (t.text[at - r.len..at].to_owned(), r.style)
        })
        .collect()
}

#[test]
fn format_keys_at_a_bare_caret_style_only_the_characters_typed_next() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    let id = app.run("type.create", json!({"text": "AB", "size": 24, "x": 20, "y": 60})).unwrap()["layer"].as_u64().unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_context(ctx.clone()).with_size(vec2(1000.0, 700.0)).with_max_steps(64).build_eframe(move |_cc| app);
    h.run_steps(4);
    crate::type_tool::edit_active(h.state_mut(), &ctx).unwrap();
    let toggle = Modifiers::COMMAND | Modifiers::SHIFT;
    // The keys before typing "xy", and the style only "xy" then has; `None`: "xy" is as plain as its neighbours.
    let cases: [Case<'_>; 8] = [
        (&[(toggle, Key::B)], Some(|s| s.faux_bold)),
        (&[(toggle, Key::I)], Some(|s| s.faux_italic)),
        (&[(toggle, Key::U)], Some(|s| s.underline)),
        (&[(toggle, Key::K)], Some(|s| s.caps == Caps::AllCaps)),
        (&[(toggle, Key::Slash)], Some(|s| s.strikethrough)),
        (&[(toggle, Key::B), (toggle, Key::U)], Some(|s| s.faux_bold && s.underline)),
        (&[(toggle, Key::B), (toggle, Key::B)], None),
        (&[(toggle, Key::B), (Modifiers::NONE, Key::ArrowRight), (Modifiers::NONE, Key::ArrowLeft)], None),
    ];
    for (keys, styled) in cases {
        h.state_mut().run("type.edit", json!({"layer": id, "text": "AB"})).unwrap();
        if let Some(ed) = h.state_mut().ui.text_edit.as_mut() {
            (ed.anchor, ed.caret) = (1, 1);
        }
        h.run_steps(3);
        let plain = runs(h.state(), id);
        for (modifiers, key) in keys {
            h.key_press_modifiers(*modifiers, *key);
            h.run_steps(2);
        }
        assert_eq!(runs(h.state(), id), plain, "{keys:?}: the text that is there stays as it was");
        for typed in ["x", "y"] {
            crate::type_tool::host::type_text(h.state_mut(), typed);
        }
        let after = runs(h.state(), id);
        let Some(styled) = styled else {
            assert_eq!(after, [("AxyB".to_owned(), plain[0].1.clone())], "{keys:?}: nothing pending is left");
            continue;
        };
        let texts: Vec<_> = after.iter().map(|(text, _)| text.as_str()).collect();
        assert_eq!(texts, ["A", "xy", "B"], "{keys:?}");
        assert!(styled(&after[1].1), "{keys:?}: the typed characters have the style");
        assert!(after[0].1 == plain[0].1 && after[2].1 == plain[0].1, "{keys:?}: their neighbours do not");
    }
}
