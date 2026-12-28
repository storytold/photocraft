//! ⇧⌘B and ⇧⌘I while editing text switch to the family's real Bold and Italic, and to the faux style only where the
//! family has none (#28584). The expected styles were measured in the reference application.

use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use super::font_commit_tests::renamed_face;
use crate::PhotocraftApp;

const FULL: &str = "Real Style Test Full";
const TWO: &str = "Real Style Test Two";
const ONE: &str = "Real Style Test One";

fn register_fonts() {
    let faces = [
        (FULL, "Light", 300),
        (FULL, "Regular", 400),
        (FULL, "Italic", 400),
        (FULL, "Semibold", 600),
        (FULL, "Semibold Italic", 600),
        (FULL, "Bold", 700),
        (FULL, "Bold Italic", 700),
        (TWO, "Regular", 400),
        (TWO, "Bold", 700),
        (ONE, "Bold", 700),
    ];
    let mut text = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
    for (family, style, weight) in faces {
        let ps = format!("{family}-{style}").replace(' ', "");
        text.fonts.register_font_data(renamed_face(&photocraft_text::fonts::INTER_REGULAR, family, style, &ps, weight));
    }
}

/// Each run's font style, faux bold and faux italic.
fn runs(app: &PhotocraftApp, id: u64) -> Vec<(String, bool, bool)> {
    let LayerContent::Text(t) = &app.session.active().unwrap().doc.layer(LayerId(id)).unwrap().content else { panic!("not a type layer") };
    t.char_runs().into_iter().map(|r| (super::selected_style(&r.style), r.style.faux_bold, r.style.faux_italic)).collect()
}

#[test]
fn bold_and_italic_keys_pick_the_familys_real_styles_before_faux_ones() {
    register_fonts();
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    let id = app.run("type.create", json!({"text": "AB", "size": 24, "x": 20, "y": 60})).unwrap()["layer"].as_u64().unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_context(ctx.clone()).with_size(vec2(1000.0, 700.0)).with_max_steps(64).build_eframe(move |_cc| app);
    h.run_steps(4);
    super::edit_active(h.state_mut(), &ctx).unwrap();
    if let Some(ed) = h.state_mut().ui.text_edit.as_mut() {
        (ed.anchor, ed.caret) = (0, 2);
    }
    h.run_steps(3);
    let mut press = |start: serde_json::Value, keys: &str| {
        for mut part in start.as_array().unwrap().iter().cloned() {
            part["layer"] = json!(id);
            h.state_mut().run("type.setStyle", part).unwrap();
        }
        for key in keys.chars() {
            h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, if key == 'B' { Key::B } else { Key::I });
            h.run_steps(2);
        }
        runs(h.state(), id)
    };
    // Family, style and faux flags at the start, the keys, and the style and faux flags they give.
    let cases = [
        (FULL, "Regular", false, "B", "Bold", false, false),
        (FULL, "Regular", false, "BB", "Regular", false, false),
        (FULL, "Regular", false, "BIB", "Italic", false, false),
        (FULL, "Bold Italic", false, "I", "Bold", false, false),
        (FULL, "Light", false, "BB", "Regular", false, false),
        (FULL, "Semibold", false, "B", "Semibold", true, false),
        (FULL, "Semibold", false, "I", "Semibold Italic", false, false),
        (FULL, "Regular", true, "B", "Bold", true, true),
        (TWO, "Regular", false, "BI", "Bold", false, true),
        (ONE, "Bold", false, "B", "Bold", true, false),
        (ONE, "Bold", false, "BB", "Bold", false, false),
    ];
    for (family, style, faux, keys, want, bold, italic) in cases {
        let got = press(json!([{"font": family, "fontStyle": style, "fauxBold": faux, "fauxItalic": faux}]), keys);
        assert_eq!(got, [(want.to_owned(), bold, italic)], "{family} {style}, faux {faux}, keys {keys}");
    }

    let mixed = json!([{"font": FULL, "fontStyle": "Regular", "fauxBold": false, "fauxItalic": false}, {"range": [0, 1], "fontStyle": "Bold"}]);
    let both = |faux| [("Bold".to_owned(), faux, false), ("Regular".to_owned(), faux, false)];
    assert_eq!(press(mixed.clone(), "B"), both(true), "a mixed selection keeps its fonts");
    assert_eq!(press(mixed, "BB"), both(false), "and the second press takes the faux bold off");
}
