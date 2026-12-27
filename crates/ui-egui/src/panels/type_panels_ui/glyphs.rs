//! The Glyphs panel body: the framework's `GlyphsPanel` over PhotoCraft's text engine.

use std::hash::{Hash, Hasher};

use craft::font_manager::glyphs::{CATEGORIES, GlyphCell, GlyphSource, GlyphsPanel};
use craft::ui::contract::Bind;
use serde_json::json;

use super::run;
use crate::PhotocraftApp;
use crate::type_tool;

/// The glyph cells of the shared text engine. It holds no lock between calls.
pub(crate) struct PhotoGlyphs;

/// The style of `family`'s named face `style`, as the engine's face lookup takes it.
fn char_style_for(family: &str, style: &str) -> photocraft_doc::text::CharStyle {
    let mut st = photocraft_doc::text::CharStyle { font_family: family.into(), ..Default::default() };
    photocraft_engine::type_cmds::apply_char_props(&mut st, &json!({ "fontStyle": style }));
    st
}

/// Whether `c` belongs to the panel's `category` (a [`CATEGORIES`] id).
fn in_category(c: char, category: &str) -> bool {
    let u = c as u32;
    match category {
        "Latin" => ["Basic Latin", "Latin 1", "Latin Extended-A", "Latin Extended-B"].iter().any(|name| photocraft_text::glyphs::in_category(c, name)),
        "Letterlike Symbols" => (0x2100..=0x214F).contains(&u),
        "Superscripts and Subscripts" => (0x2070..=0x209F).contains(&u) || matches!(u, 0xB9 | 0xB2 | 0xB3),
        // Alternates belong to a text selection's glyph, which the engine does not list per face.
        "Alternates for Selection" => false,
        other => photocraft_text::glyphs::in_category(c, other),
    }
}

impl GlyphSource for PhotoGlyphs {
    /// The face's mapped characters in the category; the engine lists no unencoded glyphs.
    fn cells(&self, family: &str, style: &str, category: &str) -> Vec<GlyphCell> {
        let st = char_style_for(family, style);
        let charmap = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner()).fonts.charmap_for_style(&st);
        charmap.into_iter().filter(|c| category == CATEGORIES[0] || in_category(*c, category)).map(GlyphCell::Char).collect()
    }

    fn glyph(&self, family: &str, style: &str, cell: GlyphCell, px: u32) -> Option<egui::ColorImage> {
        let GlyphCell::Char(c) = cell else { return None };
        let st = char_style_for(family, style);
        let (n, alpha) = {
            let mut eng = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
            photocraft_text::glyphs::preview(&mut eng, &st, c, px)
        };
        if n == 0 {
            return None;
        }
        let pixels: Vec<u8> = alpha.iter().flat_map(|a| [255, 255, 255, *a]).collect();
        Some(egui::ColorImage::from_rgba_unmultiplied([n as usize, n as usize], &pixels))
    }

    fn ready(&self) -> bool {
        photocraft_text::try_shared().is_some()
    }

    fn revision(&self) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (photocraft_text::fonts::shared_generation(), photocraft_text::served::generation()).hash(&mut hasher);
        hasher.finish()
    }
}

/// What the panel shows of the document: the font of the type being edited or of the active type layer, and whether
/// a glyph has somewhere to go.
pub(crate) fn panel_key(app: &PhotocraftApp) -> ((String, String), bool) {
    (face(app), can_insert(app))
}

/// Font family and style the panel shows: its own choice, else the font at the caret or the selection's start,
/// or without a text edit the layer's first. The style is the engine's untranslated `fontStyle`, as in the panel's
/// style list.
fn face(app: &PhotocraftApp) -> (String, String) {
    // PLAN: assumed `TypePanelsUi.glyph_face: Option<(String, String)>` (panels-w42), the panel's own pick.
    if let Some((family, style)) = &app.ui.type_panels.glyph_face {
        return (family.clone(), if style.is_empty() { "Regular".into() } else { style.clone() });
    }
    if let Some((st, _)) = type_tool::styles_at(app) {
        return font_of(&st);
    }
    (photocraft_text::fonts::DEFAULT_FAMILY.into(), "Regular".into())
}

/// The family and style of `st`, as the panel names them.
fn font_of(st: &photocraft_doc::text::CharStyle) -> (String, String) {
    let family = if st.font_family.is_empty() { photocraft_text::fonts::DEFAULT_FAMILY } else { &st.font_family };
    (family.into(), type_tool::selected_style(st))
}

/// Whether a glyph has somewhere to go: a text edit, or an active type layer.
fn can_insert(app: &PhotocraftApp) -> bool {
    app.ui.text_edit.is_some()
        || app
            .session
            .active()
            .and_then(|s| s.active_layer.and_then(|id| s.doc.layer(id)))
            .is_some_and(|l| matches!(l.content, photocraft_doc::LayerContent::Text(_)))
}

/// The `glyphs` registry body.
pub(crate) fn body(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let (mut family, mut style) = face(app);
    let can = can_insert(app);
    let families = type_tool::families_unless_scanning();
    let styles = type_tool::styles_unless_scanning(&family);
    let out =
        GlyphsPanel::new(tl!("Glyphs"), &PhotoGlyphs, Bind::bound(&mut family), Bind::bound(&mut style), Bind::bound(&mut app.ui.type_panels.glyph_settings))
            .families(&families)
            .styles(&styles)
            .can_insert(can)
            .show(ui);
    if out.font_changed {
        let mut fonts = type_tool::font_state(app);
        fonts.settings.note_recent(&family);
        type_tool::finish_font_state(app, fonts);
        // The panel keeps the style's name when the family changes; a glyph must not take one the family has not.
        let styles = type_tool::styles_unless_scanning(&family);
        if !styles.contains(&style)
            && let Some(other) = styles.iter().find(|s| *s == "Regular").or(styles.first())
        {
            style.clone_from(other);
        }
        app.ui.type_panels.glyph_face = Some((family.clone(), style.clone()));
    }
    if let Some(GlyphCell::Char(c)) = out.activated
        && !insert(app, &c.to_string(), Some((&family, &style)))
    {
        app.ui.status = tl!("Select a type layer or click into text to insert glyphs").into();
    }
}

/// Whether a glyph in the font `family` and `style` must bring it along (#30288). Not where the text has that font: the
/// glyph takes it with its other settings (a weight slider value). Nor over a selection with several fonts, where it
/// takes the first one.
fn brings_font(app: &PhotocraftApp, (family, style): (&str, &str)) -> bool {
    let mut fonts = styles_replaced(app).into_iter().map(|st| font_of(&st));
    fonts.next().is_some_and(|first| (first.0.as_str(), first.1.as_str()) != (family, style) && fonts.all(|other| other == first))
}

/// The styles of the runs a glyph inserted now replaces: those of the selection; at a caret the one before it, at the
/// start the one after it, as `type.insertText` takes them.
fn styles_replaced(app: &PhotocraftApp) -> Vec<photocraft_doc::text::CharStyle> {
    let Some(text) = type_tool::target_text(app) else { return Vec::new() };
    let len = text.text.len();
    let byte = |chars: usize| text.text.char_indices().nth(chars).map_or(len, |(at, _)| at);
    let (a, b) = app.ui.text_edit.as_ref().map_or((len, len), |ed| (byte(ed.caret.min(ed.anchor)), byte(ed.caret.max(ed.anchor))));
    let (a, b) = if a < b { (a, b) } else { (a.saturating_sub(1), a.max(1)) };
    let mut end = 0;
    text.char_runs()
        .into_iter()
        .filter_map(|run| {
            let start = end;
            end += run.len;
            // Empty text has one empty run: the style of what is typed first.
            (len == 0 || (start < b && end > a)).then_some(run.style)
        })
        .collect()
}

/// The size and baseline shift the user set at a bare caret (what typing there would take), where they differ from the
/// run the glyph joins; the glyph then carries them, as the font (#30288).
fn pending_metrics(app: &PhotocraftApp) -> (Option<f32>, Option<f32>) {
    let (size, shift) = type_tool::insertion_style::pending_metrics(app);
    let Some(run) = styles_replaced(app).into_iter().next() else { return (None, None) };
    (size.filter(|size| *size != run.size_pt), shift.filter(|shift| *shift != run.baseline_shift_pt))
}

/// Inserts `g` into the type being edited (replacing the selection), else at the end of the active type layer, in
/// `font` (a family and style; default, and over a selection with several fonts: the font there), and in the size and
/// baseline shift set at a bare caret. Returns whether it was inserted.
pub(crate) fn insert(app: &mut PhotocraftApp, g: &str, font: Option<(&str, &str)>) -> bool {
    let font = font.filter(|font| brings_font(app, *font));
    let (size, shift) = pending_metrics(app);
    let mut p = if let Some(ed) = app.ui.text_edit.clone() {
        let (a, b) = (ed.caret.min(ed.anchor), ed.caret.max(ed.anchor));
        json!({ "layer": ed.layer, "text": g, "range": [a, b], "coalesce": ed.session })
    } else {
        json!({ "text": g })
    };
    if let Some((family, style)) = font {
        p["font"] = json!(family);
        p["fontStyle"] = json!(style);
    }
    if let Some(size) = size {
        p["size"] = json!(size);
    }
    if let Some(shift) = shift {
        p["baselineShift"] = json!(shift);
    }
    let Some(r) = run(app, "type.insertText", p) else { return false };
    if let (Some(e), Some(c)) = (app.ui.text_edit.as_mut(), r["caret"].as_u64()) {
        e.caret = c as usize;
        e.anchor = e.caret;
    }
    true
}

#[cfg(test)]
#[path = "glyphs_insert_font_tests.rs"]
mod insert_font_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn text_of_active(app: &PhotocraftApp) -> String {
        let st = app.session.active().unwrap();
        let Some(photocraft_doc::LayerContent::Text(t)) = st.active_layer.and_then(|id| st.doc.layer(id)).map(|l| &l.content) else { panic!("not text") };
        t.text.clone()
    }

    #[test]
    fn glyph_insertion_and_recent() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 300, "height": 120, "background": "white"})).unwrap();
        app.run("type.create", json!({"x": 10, "y": 60, "text": "ab"})).unwrap();
        app.sync_views();
        let layer = app.session.active().unwrap().active_layer.unwrap().0;
        app.ui.text_edit = Some(crate::state::TextEdit {
            layer,
            document: None,
            caret: 2,
            anchor: 2,
            session: "glyphs".into(),
            created: false,
            mask: false,
            mask_start_mode: None,
        });
        assert!(insert(&mut app, "→", None));
        assert!(insert(&mut app, "€", None));
        assert_eq!(text_of_active(&app), "ab→€");
        assert_eq!(app.ui.text_edit.as_ref().map(|e| (e.caret, e.anchor)), Some((4, 4)));
        app.ui.text_edit = None;
        assert!(insert(&mut app, "!", None));
        assert_eq!(text_of_active(&app), "ab→€!");
    }

    fn app_with_edit(text: &str) -> (Box<PhotocraftApp>, u64) {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 300, "height": 120, "background": "white"})).unwrap();
        app.run("type.create", json!({"x": 10, "y": 60, "text": text, "size": 12})).unwrap();
        app.sync_views();
        let layer = app.session.active().unwrap().active_layer.unwrap().0;
        let document = app.session.active().unwrap().doc.id.0;
        let n = text.chars().count();
        app.ui.text_edit = Some(crate::state::TextEdit {
            layer,
            document: Some(document),
            caret: n,
            anchor: n,
            session: "glyphs".into(),
            created: false,
            mask: false,
            mask_start_mode: None,
        });
        (app, layer)
    }

    #[test]
    fn a_glyph_takes_the_size_and_baseline_shift_set_at_the_caret() {
        let (mut app, layer) = app_with_edit("ab");
        app.ui.text_edit.as_mut().unwrap().document = None;
        let st = app.session.active().unwrap();
        let mut style = photocraft_doc::text::CharStyle { size_pt: 30.0, baseline_shift_pt: 5.0, ..Default::default() };
        style.font_family = "Inter".into();
        app.ui.type_insertion_style = Some(crate::state::TypeInsertionStyle {
            document: st.doc.id.0,
            layer,
            session: "glyphs".into(),
            revision: st.revision,
            caret: 2,
            style,
            show_run_font: false,
            size_explicit: true,
            baseline_shift_explicit: true,
            toggles: serde_json::Map::new(),
        });
        assert!(insert(&mut app, "→", None));
        let st = app.session.active().unwrap();
        let Some(photocraft_doc::LayerContent::Text(t)) = st.doc.layer(photocraft_doc::LayerId(layer)).map(|l| &l.content) else { panic!("not text") };
        let runs: Vec<_> = t.char_runs().into_iter().map(|r| (r.len, r.style.size_pt, r.style.baseline_shift_pt)).collect();
        assert_eq!(runs.len(), 2, "the glyph is a run of its own: {runs:?}");
        assert_eq!((runs[1].1, runs[1].2), (30.0, 5.0));
        assert_eq!(runs[0].1, 12.0);
    }
}
