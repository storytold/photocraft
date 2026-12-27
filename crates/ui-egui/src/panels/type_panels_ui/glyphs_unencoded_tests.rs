//! The glyphs no character maps are in the Glyphs panel (#30302).

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::*;
use crate::app::framework::BuildApp;

#[test]
fn an_unencoded_glyph_is_listed_drawn_and_refused_aloud() {
    let (family, style) = (photocraft_text::fonts::DEFAULT_FAMILY, "Regular");
    // By code point, where the glyphs without a character are the last cells (#30300).
    let source = PhotoGlyphs(GlyphSort::Unicode);
    let cells = source.cells(family, style, CATEGORIES[0]);
    let ids: Vec<u32> = cells.iter().filter_map(|c| if let GlyphCell::Glyph(id) = c { Some(*id) } else { None }).collect();
    assert!(!ids.is_empty() && !ids.contains(&0));
    // The spaces with a glyph of their own can be inserted, and only the entire font has them.
    assert!(cells.contains(&GlyphCell::Char('\u{2003}')));
    assert!(!source.cells(family, style, "Punctuation").contains(&GlyphCell::Char('\u{2003}')));
    assert!(source.cells(family, style, "Latin").iter().all(|c| matches!(c, GlyphCell::Char(_))));
    let inked = |id: u32| source.glyph(family, style, GlyphCell::Glyph(id), 32).is_some_and(|image| image.pixels.iter().any(|p| p.a() > 0));
    assert!(ids.iter().take(20).any(|id| inked(*id)));

    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 300, "height": 120, "background": "white"})).unwrap();
    let layer = app.run("type.create", json!({"x": 10, "y": 60, "text": "ab"})).unwrap()["layer"].as_u64().unwrap();
    app.sync_views();
    app.ui.type_panels.glyph_sort = GlyphSort::Unicode;
    let ctx = crate::canvas::testing::ctx(&app);
    type_tool::edit_active(&mut app, &ctx).unwrap();
    let mut h = Harness::builder()
        .with_size(egui::vec2(420.0, 600.0))
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(64)
        .build_app(|ui, app: &mut PhotocraftApp| crate::panels::region_versions::show_panel(app, ui, "glyphs"), app);
    h.run_steps(4);
    // Into the grid, then to its last cell, which is an unencoded glyph.
    let at = h.get_by_label("!, U+0021").rect().center();
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    h.key_press(egui::Key::End);
    h.run_steps(4);
    let last = ids.last().unwrap();
    h.get_by_label(&format!("{last}, glyph {last}"));
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    let app = h.state();
    assert_eq!(app.ui.status, tl!("This glyph has no character that can be inserted into text"));
    let photocraft_doc::LayerContent::Text(text) = &app.session.active().unwrap().doc.layer(photocraft_doc::LayerId(layer)).unwrap().content else {
        panic!("not text")
    };
    assert_eq!(text.text, "ab");
}
