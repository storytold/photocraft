//! A glyph goes into the text in the font the Glyphs panel shows (#30288).

use super::*;

/// An open text edit on a new layer "ab", with characters `anchor..caret` selected.
fn editing(anchor: usize, caret: usize) -> PhotocraftApp {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 300, "height": 120, "background": "white"})).unwrap();
    app.run("type.create", json!({"x": 10, "y": 60, "text": "ab", "font": "Inter"})).unwrap();
    app.sync_views();
    let layer = app.session.active().unwrap().active_layer.unwrap().0;
    app.ui.text_edit =
        Some(crate::state::TextEdit { layer, document: None, caret, anchor, session: "glyph font".into(), created: false, mask: false, mask_start_mode: None });
    app
}

/// Each run's text, family and weight.
fn runs(app: &PhotocraftApp) -> Vec<(String, String, u16)> {
    let st = app.session.active().unwrap();
    let Some(photocraft_doc::LayerContent::Text(t)) = st.active_layer.and_then(|id| st.doc.layer(id)).map(|l| &l.content) else { panic!("not text") };
    let mut at = 0;
    t.char_runs()
        .into_iter()
        .map(|r| {
            let text = t.text[at..at + r.len].to_string();
            at += r.len;
            (text, r.style.font_family, r.style.weight)
        })
        .collect()
}

fn run_of(text: &str, family: &str, weight: u16) -> (String, String, u16) {
    (text.into(), family.into(), weight)
}

#[test]
fn a_glyph_is_a_run_in_the_panels_font_and_one_undo_step() {
    let mut app = editing(1, 1);
    let shown = Some(("Glyph Probe", "Bold"));
    assert!(insert(&mut app, "→", shown));
    assert_eq!(runs(&app), [run_of("a", "Inter", 400), run_of("→", "Glyph Probe", 700), run_of("b", "Inter", 400)]);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(runs(&app), [run_of("ab", "Inter", 400)]);

    // Over a selection with several fonts the glyph keeps the first one, as before.
    let ed = app.ui.text_edit.clone().unwrap();
    app.run("type.setStyle", json!({"layer": ed.layer, "range": [1, 2], "font": "Other Probe"})).unwrap();
    app.ui.text_edit = Some(crate::state::TextEdit { anchor: 0, caret: 2, ..ed });
    assert!(insert(&mut app, "→", shown));
    assert_eq!(runs(&app), [run_of("→", "Inter", 400)]);
}

#[test]
fn a_glyph_in_the_texts_own_font_keeps_its_weight_slider_value() {
    let mut app = editing(2, 2);
    let (family, style) = face(&app);
    let layer = app.ui.text_edit.as_ref().unwrap().layer;
    app.run("type.setStyle", json!({"layer": layer, "variations": {"wght": 650}})).unwrap();
    assert!(insert(&mut app, "→", Some((&family, &style))));
    assert_eq!(runs(&app).len(), 1, "the glyph joined the text's run: {:?}", runs(&app));
}
