//! #30303: Alternates for Selection lists the selected character with its alternates, and a double-click on one sets its
//! OpenType feature on that character without changing the text.

use super::*;
use crate::app::framework::BuildApp;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

type PanelHarness = Harness<'static, Box<PhotocraftApp>>;

/// The text layer's text, and whether an alternate is set on each character.
fn text_and_alternates(h: &PanelHarness) -> (String, Vec<bool>) {
    let layer = type_tool::target_text(h.state()).expect("a type layer");
    let set = |st: &photocraft_doc::text::CharStyle| st.features.iter().any(|f| f.value > 0 && photocraft_text::glyphs::is_alternate_feature(&f.tag));
    let alternates = layer.char_runs().iter().flat_map(|run| std::iter::repeat_n(set(&run.style), run.len)).collect();
    (layer.text.clone(), alternates)
}

fn select(h: &mut PanelHarness, anchor: usize, caret: usize) {
    let edit = h.state_mut().ui.text_edit.as_mut().expect("the edit runs");
    (edit.anchor, edit.caret) = (anchor, caret);
    h.run_steps(4);
}

fn double_click(h: &mut PanelHarness, label: &str) {
    let at = h.get_by_label(label).rect().center();
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false, true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(4);
}

#[test]
fn a_double_click_on_an_alternate_sets_its_feature_on_the_selected_character_only() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 300, "height": 120, "background": "white"})).unwrap();
    // Bundled Inter: "1" has alternates, "$" has none.
    app.run("type.create", json!({"x": 10, "y": 60, "text": "11$", "font": "Inter"})).unwrap();
    app.sync_views();
    let layer = app.session.active().unwrap().active_layer.unwrap().0;
    app.ui.text_edit = Some(crate::state::TextEdit {
        layer,
        document: None,
        caret: 1,
        anchor: 1,
        session: "alternates".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
    });
    app.ui.type_panels.glyph_settings.category = ALTERNATES.into();
    let mut h: PanelHarness = Harness::builder()
        .allow_missing_glyphs()
        .with_size(egui::vec2(400.0, 500.0))
        .with_max_steps(64)
        .build_app(|ui, app: &mut PhotocraftApp| body(app, ui), app);

    // Only a caret, and a character without alternates: no cells.
    h.run_steps(4);
    assert!(h.query_by_label("1, U+0031").is_none());
    select(&mut h, 2, 3);
    assert!(h.query_by_label("$, U+0024").is_none());

    select(&mut h, 0, 1);
    assert!(h.query_by_label("1, U+0031").is_some(), "the character comes with its alternates");
    let alternate = alternates_of("Inter", "Regular", '1').iter().find(|a| a.encoded.is_none()).expect("an alternate without a code point").clone();
    let states = h.state().session.active().unwrap().history.entries().len();
    double_click(&mut h, &format!("1, glyph {}", alternate.glyph));
    assert_eq!(text_and_alternates(&h), ("11$".into(), vec![true, false, false]));
    assert_eq!(h.state().session.active().unwrap().history.entries().len(), states + 1, "one undo step");
    assert_eq!(h.state().ui.text_edit.as_ref().map(|e| (e.anchor, e.caret)), Some((0, 1)), "the character stays selected");

    // The character's own cell takes the alternate off again.
    double_click(&mut h, "1, U+0031");
    assert_eq!(text_and_alternates(&h), ("11$".into(), vec![false; 3]));
}
