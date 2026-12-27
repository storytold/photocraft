//! #30303: Alternates for Selection lists the selected character with its alternates, and a double-click on one sets its
//! OpenType feature on that character without changing the text.

use super::*;
use crate::app::framework::BuildApp;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

type PanelHarness = Harness<'static, Box<PhotocraftApp>>;

/// The text layer's text, and of each character the features that are on and whether it takes standard ligatures.
fn text_and_styles(h: &PanelHarness) -> (String, Vec<(Vec<FontFeature>, bool)>) {
    let layer = type_tool::target_text(h.state()).expect("a type layer");
    let on = |st: &CharStyle| (st.features.iter().filter(|f| f.value > 0).cloned().collect(), st.ligatures);
    (layer.text.clone(), layer.char_runs().iter().flat_map(|run| std::iter::repeat_n(on(&run.style), run.len)).collect())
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
    app.ui.tool = crate::state::Tool::Type;
    app.ui.type_panels.glyph_settings.category = ALTERNATES.into();
    let mut h: PanelHarness = Harness::builder()
        .allow_missing_glyphs()
        .with_size(egui::vec2(400.0, 500.0))
        .with_max_steps(64)
        // The default quarter second a step sets the clicks of a double-click too far apart.
        .with_step_dt(1.0 / 60.0)
        .build_app(|ui, app: &mut PhotocraftApp| body(app, ui), app);

    // Only a caret, and a character without alternates: no cells.
    h.run_steps(4);
    assert!(h.query_by_label("1, U+0031").is_none());
    select(&mut h, 2, 3);
    assert!(h.query_by_label("$, U+0024").is_none());

    select(&mut h, 0, 1);
    assert!(h.query_by_label("1, U+0031").is_some(), "the character comes with its alternates");
    let source = PhotoGlyphs::default();
    let one = GlyphCell::Char('1');
    assert!(source.describe("Inter", "Regular", one).has_alternates && source.alternates("Inter", "Regular", one).len() > 1, "marked, with a popup");
    let alternate = source.alternates_of("Inter", "Regular", '1').iter().find(|a| a.encoded.is_none()).expect("an alternate without a code point").clone();
    let states = h.state().session.active().unwrap().history.entries().len();
    double_click(&mut h, &format!("1, glyph {}", alternate.glyph));
    let plain = (Vec::new(), true);
    assert_eq!(text_and_styles(&h), ("11$".into(), vec![(vec![alternate.feature], false), plain.clone(), plain.clone()]));
    assert_eq!(h.state().session.active().unwrap().history.entries().len(), states + 1, "one undo step");
    assert_eq!(h.state().ui.text_edit.as_ref().map(|e| (e.anchor, e.caret)), Some((0, 1)), "the character stays selected");

    // The character's own cell takes the alternate off again.
    double_click(&mut h, "1, U+0031");
    assert_eq!(text_and_styles(&h), ("11$".into(), vec![(Vec::new(), false), plain.clone(), plain]));
}

#[test]
fn while_a_character_is_listed_a_recent_glyph_keeps_its_own_face() {
    let listed = CharStyle { font_family: "Inter".into(), size_pt: 77.0, ..Default::default() };
    let source = PhotoGlyphs { selected: Some(('1', listed.clone())), ..Default::default() };
    let (family, style) = face_of(&listed);
    assert_eq!(source.face_style(&family, &style).size_pt, listed.size_pt, "the listed character's face is its own style");
    assert_eq!(source.face_style("Another Family", "Regular").font_family, "Another Family");
}
