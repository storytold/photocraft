//! #30286: a recently used glyph goes into the text in the font it was picked from, not in the font the panel shows.

use craft::font_manager::glyphs::GlyphFont;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::{LayerContent, LayerId};

use super::*;
use crate::app::framework::BuildApp;

fn double_click_recent(h: &mut Harness<'static, Box<PhotocraftApp>>, name: &str) {
    // By its role: the tooltip of a cell the pointer rests on has the same label.
    let at = h.get_by_role_and_label(egui::accesskit::Role::ListItem, name).rect().center();
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false, true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(4);
}

#[test]
fn a_recent_glyph_is_a_run_in_its_own_font() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 300, "height": 120, "background": "white"})).unwrap();
    let layer = app.run("type.create", json!({"x": 10, "y": 60, "text": "ab", "font": "Inter"})).unwrap()["layer"].as_u64().unwrap();
    app.ui.type_panels.glyph_settings.category = "Currency".into();
    app.ui.type_panels.glyph_settings.recent = vec![RecentGlyph::new('Q', GlyphFont::new("Glyph Probe", "Bold"))];
    app.sync_views();
    let ctx = crate::canvas::testing::ctx(&app);
    type_tool::edit_active(&mut app, &ctx).unwrap();
    let ed = app.ui.text_edit.as_mut().expect("the edit starts");
    (ed.anchor, ed.caret) = (1, 1);
    let mut h = Harness::builder()
        .with_size(egui::vec2(420.0, 600.0))
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(64)
        .build_app(|ui, app: &mut PhotocraftApp| super::body(app, ui), app);
    h.run_steps(4);

    let run = |text: &str, family: &str, weight: u16| (text.to_string(), family.to_string(), weight);
    let runs = |h: &Harness<'static, Box<PhotocraftApp>>| -> Vec<_> {
        let doc = &h.state().session.active().unwrap().doc;
        let LayerContent::Text(text) = &doc.layer(LayerId(layer)).unwrap().content else { panic!("not type") };
        let mut rest = text.text.as_str();
        let run_of = |run: photocraft_doc::text::TextRun| {
            let (chars, after) = rest.split_at(run.len);
            rest = after;
            (chars.to_string(), run.style.font_family, run.style.weight)
        };
        text.char_runs().into_iter().map(run_of).collect()
    };
    double_click_recent(&mut h, "Q, U+0051, Glyph Probe Bold");
    assert_eq!(runs(&h), [run("a", "Inter", 400), run("Q", "Glyph Probe", 700), run("b", "Inter", 400)]);

    // Over a selection with both fonts the glyph keeps its own as well.
    let ed = h.state_mut().ui.text_edit.as_mut().expect("the edit goes on");
    (ed.anchor, ed.caret) = (0, 3);
    // Longer than the double-click delay, so that the clicks don't add up with the ones before.
    h.run_steps(40);
    double_click_recent(&mut h, "Q, U+0051, Glyph Probe Bold");
    assert_eq!(runs(&h), [run("Q", "Glyph Probe", 700)]);

    // Also where its font is the one picked in the panel.
    let app = h.state_mut();
    app.run("type.insertText", json!({"layer": layer, "text": "a", "at": 0, "font": "Inter", "fontStyle": "Regular"})).unwrap();
    let session = app.ui.text_edit.as_ref().expect("the edit goes on").session.clone();
    app.ui.type_panels.glyph_edit_face = Some((session, ("Glyph Probe".into(), "Bold".into())));
    let ed = app.ui.text_edit.as_mut().expect("the edit goes on");
    (ed.anchor, ed.caret) = (0, 2);
    h.run_steps(40);
    assert_eq!(runs(&h).len(), 2, "a selection with two fonts");
    double_click_recent(&mut h, "Q, U+0051");
    assert_eq!(runs(&h), [run("Q", "Glyph Probe", 700)]);

    // In the font the selection starts with it takes the other settings there too: a weight slider value.
    let app = h.state_mut();
    app.run("type.insertText", json!({"layer": layer, "text": "a", "at": 0, "font": "Inter", "fontStyle": "Regular"})).unwrap();
    app.run("type.setStyle", json!({"layer": layer, "range": [0, 1], "variations": {"wght": 650}})).unwrap();
    app.ui.type_panels.glyph_settings.recent = vec![RecentGlyph::new('Z', GlyphFont::new("Inter", "Regular"))];
    let ed = app.ui.text_edit.as_mut().expect("the edit goes on");
    (ed.anchor, ed.caret) = (0, 2);
    h.run_steps(40);
    let first_style = |h: &Harness<'static, Box<PhotocraftApp>>| type_tool::target_text(h.state()).unwrap().char_runs()[0].style.clone();
    let start = first_style(&h);
    assert!(!start.variations.is_empty(), "the slider value is set");
    double_click_recent(&mut h, "Z, U+005A, Inter Regular");
    assert_eq!(runs(&h).len(), 1);
    assert_eq!(runs(&h)[0].0, "Z");
    assert_eq!(first_style(&h), start, "the glyph has the slider value");
}
