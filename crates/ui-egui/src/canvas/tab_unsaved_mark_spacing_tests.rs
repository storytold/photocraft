//! #20868: a document with unsaved changes shows its tab title, a space, then the `*` mark ("(RGB/8) *", not
//! "(RGB/8)*"); a document without unsaved changes shows no mark.

use egui::epaint::{Shape, TextShape};
use egui::vec2;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::theme::AppTheme;

use super::tab_title_at;

/// A real app window with one new document.
fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(vec2(1000.0, 700.0)).with_max_steps(64).build_eframe(|cc| {
        let theme = AppTheme::pro();
        PhotocraftApp::setup_context(&cc.egui_ctx, theme.clone());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.save_theme(&theme).unwrap();
        app.run("file.new", json!({"width": 400, "height": 300, "name": "spacing"})).unwrap();
        app
    });
    h.run_steps(4);
    h
}

/// Every text the last frame painted.
fn painted_texts(h: &Harness<'_, Box<PhotocraftApp>>) -> Vec<TextShape> {
    fn collect(shape: &Shape, out: &mut Vec<TextShape>) {
        match shape {
            Shape::Text(text) => out.push(text.clone()),
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, out)),
            Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| collect(&clipped.shape, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    h.output().shapes.iter().for_each(|clipped| collect(&clipped.shape, &mut out));
    out
}

/// The screen x where `text`'s last visible glyph ends.
fn ink_end(text: &TextShape) -> f32 {
    let ends = text.galley.rows.iter().flat_map(|row| row.glyphs.iter().filter(|g| !g.chr.is_whitespace()).map(move |g| row.pos.x + g.max_x()));
    text.pos.x + ends.fold(f32::NEG_INFINITY, f32::max)
}

/// The screen x where the `*` glyph of `text` starts, if it has one.
fn star_start(text: &TextShape) -> Option<f32> {
    text.galley.rows.iter().find_map(|row| row.glyphs.iter().find(|g| g.chr == '*').map(|g| text.pos.x + row.pos.x + g.pos.x))
}

/// The tab title's painted text, and the `*` painted on the same line after it, if any.
fn title_and_star(h: &Harness<'_, Box<PhotocraftApp>>) -> (TextShape, Option<f32>) {
    let title = tab_title_at(h.state(), 0, 100.0);
    let texts = painted_texts(h);
    let shown = texts
        .iter()
        .find(|t| t.galley.text() == title)
        .unwrap_or_else(|| panic!("the tab title {title:?} is painted; painted: {:?}", texts.iter().map(|t| t.galley.text().to_owned()).collect::<Vec<_>>()))
        .clone();
    let line = shown.visual_bounding_rect().y_range();
    let star = texts
        .iter()
        .filter(|t| t.galley.text().trim() == "*" && line.contains(t.visual_bounding_rect().center().y))
        .filter_map(star_start)
        .find(|&x| x >= ink_end(&shown) - 0.5);
    (shown, star)
}

#[test]
fn an_unsaved_document_sets_its_tab_mark_off_from_the_title() {
    let mut h = harness();
    assert!(!h.state().session.active().is_some_and(|st| st.is_dirty()), "a fresh document has no unsaved changes");
    assert_eq!(title_and_star(&h).1, None, "a tab without unsaved changes shows no *");

    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    h.run_steps(4);
    assert!(h.state().session.active().is_some_and(|st| st.is_dirty()), "the edit leaves unsaved changes");

    let (title, star) = title_and_star(&h);
    let star = star.expect("a modified tab paints its * after the title");
    // A space's width, not glyphs set against each other: the mark stands clear of the closing bracket.
    let gap = star - ink_end(&title);
    assert!(gap > 1.0, "the * stands a space clear of the title ({gap} points after it)");
}
