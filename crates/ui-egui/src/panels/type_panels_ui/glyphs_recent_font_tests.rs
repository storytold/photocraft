//! #30286: a recently used glyph goes into the text in the font it was picked from, not in the font the panel shows.

use craft::font_manager::glyphs::GlyphFont;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::{LayerContent, LayerId};

use super::*;
use crate::app::framework::BuildApp;

#[test]
fn a_recent_glyph_is_a_run_in_its_own_font() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 300, "height": 120, "background": "white"})).unwrap();
    let layer = app.run("type.create", json!({"x": 10, "y": 60, "text": "ab", "font": "Inter"})).unwrap()["layer"].as_u64().unwrap();
    app.ui.type_panels.glyph_settings.category = "Currency".into();
    // Not a currency sign, so its label names the recent cell only.
    app.ui.type_panels.glyph_settings.recent = vec![RecentGlyph::new('Q', GlyphFont::new("Glyph Probe", "Bold"))];
    app.sync_views();
    let ctx = crate::canvas::testing::ctx(&mut app);
    type_tool::edit_active(&mut app, &ctx).unwrap();
    let ed = app.ui.text_edit.as_mut().expect("the edit starts");
    (ed.anchor, ed.caret) = (1, 1);
    let mut h = Harness::builder()
        .with_size(egui::vec2(420.0, 600.0))
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(64)
        .build_app(|ui, app: &mut PhotocraftApp| super::body(app, ui), app);
    h.run_steps(4);

    let at = h.get_by_label("Q, U+0051").rect().center();
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false, true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(4);

    let doc = &h.state().session.active().unwrap().doc;
    let LayerContent::Text(text) = &doc.layer(LayerId(layer)).unwrap().content else { panic!("not type") };
    let runs: Vec<_> = text.char_runs().iter().map(|run| (run.len, run.style.font_family.clone(), run.style.weight)).collect();
    assert_eq!(text.text, "aQb");
    assert_eq!(runs, [(1, "Inter".into(), 400), (1, "Glyph Probe".into(), 700), (1, "Inter".into(), 400)]);
}
