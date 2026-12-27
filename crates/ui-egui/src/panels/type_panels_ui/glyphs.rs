//! The Glyphs panel body: the framework's `GlyphsPanel` over PhotoCraft's text engine.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, PoisonError};

use craft::font_catalog::FaceInfo;
use craft::font_manager::glyphs::{CATEGORIES, FontType, GlyphCell, GlyphSource, GlyphsPanel};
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
    /// The face's mapped characters in the category. The entire font also has every other glyph but glyph 0: the
    /// spaces with a glyph of their own as characters, then the glyphs text has no character for, by id (#30302).
    fn cells(&self, family: &str, style: &str, category: &str) -> Vec<GlyphCell> {
        let st = char_style_for(family, style);
        let mut eng = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
        let mut chars = eng.fonts.charmap_for_style(&st);
        if category != CATEGORIES[0] {
            drop(eng);
            return chars.into_iter().filter(|c| in_category(*c, category)).map(GlyphCell::Char).collect();
        }
        let unlisted = photocraft_text::glyphs::unlisted_glyphs(&mut eng, &st);
        drop(eng);
        chars.extend(unlisted.iter().filter_map(|(_, c)| *c));
        chars.sort_unstable();
        let unencoded = unlisted.into_iter().filter(|(_, c)| c.is_none()).map(|(id, _)| GlyphCell::Glyph(id));
        chars.into_iter().map(GlyphCell::Char).chain(unencoded).collect()
    }

    fn glyph(&self, family: &str, style: &str, cell: GlyphCell, px: u32) -> Option<egui::ColorImage> {
        let st = char_style_for(family, style);
        let (n, alpha) = {
            let mut eng = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
            match cell {
                GlyphCell::Char(c) => photocraft_text::glyphs::preview(&mut eng, &st, c, px),
                GlyphCell::Glyph(id) => photocraft_text::glyphs::preview_glyph(&mut eng, &st, id, px)?,
                _ => return None,
            }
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

/// Font family and style the panel shows: its own choice, else the type selection's font.
fn face(app: &PhotocraftApp) -> (String, String) {
    // PLAN: assumed `TypePanelsUi.glyph_face: Option<(String, String)>` (panels-w42), the panel's own pick.
    if let Some((family, style)) = &app.ui.type_panels.glyph_face {
        return (family.clone(), if style.is_empty() { tl!("Regular").into() } else { style.clone() });
    }
    let layer = app.ui.text_edit.as_ref().map(|e| photocraft_doc::LayerId(e.layer)).or_else(|| app.session.active().and_then(|s| s.active_layer));
    if let Some(st) = app.session.active()
        && let Some(id) = layer
        && let Some(photocraft_doc::LayerContent::Text(tl)) = st.doc.layer(id).map(|l| &l.content)
        && let Some(r) = tl.char_runs().first()
    {
        let family = if r.style.font_family.is_empty() { photocraft_text::fonts::DEFAULT_FAMILY.to_string() } else { r.style.font_family.clone() };
        return (family, type_tool::selected_style(&r.style));
    }
    (photocraft_text::fonts::DEFAULT_FAMILY.into(), tl!("Regular").into())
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

/// The font type of each of `families`: online for one the host serves, else by its `faces`. `None`, which shows no
/// icon, for a family with both variable and static faces.
fn types_of(families: &[String], served: &[String], faces: &[FaceInfo]) -> Vec<Option<FontType>> {
    // Whether the family has a static and a variable face, by its name as the catalog groups families.
    let mut has: HashMap<String, (bool, bool)> = HashMap::new();
    for face in faces {
        let (fixed, variable) = has.entry(face.family.to_ascii_lowercase()).or_default();
        *(if face.variable { variable } else { fixed }) = true;
    }
    families
        .iter()
        .map(|family| match has.get(&family.to_ascii_lowercase()) {
            _ if served.contains(family) => Some(FontType::Online),
            Some((true, false)) => Some(FontType::OpenType),
            Some((false, true)) => Some(FontType::Variable),
            _ => None,
        })
        .collect()
}

/// [`types_of`] the font list, kept until the list is a new one: the panel draws every frame.
fn family_types(families: &Arc<Vec<String>>) -> Arc<Vec<Option<FontType>>> {
    type Cached = Option<(Arc<Vec<String>>, Arc<Vec<Option<FontType>>>)>;
    static TYPES: Mutex<Cached> = Mutex::new(None);
    if families.is_empty() {
        return Arc::default();
    }
    let mut cached = TYPES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((of, types)) = cached.as_ref()
        && Arc::ptr_eq(of, families)
    {
        return Arc::clone(types);
    }
    let types = Arc::new(types_of(families, &photocraft_text::served::families(), &photocraft_text::fonts::catalog().faces()));
    *cached = Some((Arc::clone(families), Arc::clone(&types)));
    types
}

/// The `glyphs` registry body.
pub(crate) fn body(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let (mut family, mut style) = face(app);
    let can = can_insert(app);
    let families = type_tool::families_unless_scanning();
    let family_types = family_types(&families);
    let styles = type_tool::styles_unless_scanning(&family);
    let out =
        GlyphsPanel::new(tl!("Glyphs"), &PhotoGlyphs, Bind::bound(&mut family), Bind::bound(&mut style), Bind::bound(&mut app.ui.type_panels.glyph_settings))
            .families(&families)
            .family_types(&family_types)
            .styles(&styles)
            .can_insert(can)
            .show(ui);
    if out.font_changed {
        let mut fonts = type_tool::font_state(app);
        fonts.settings.note_recent(&family);
        type_tool::finish_font_state(app, fonts);
        app.ui.type_panels.glyph_face = Some((family, style));
    }
    match out.activated {
        Some(GlyphCell::Char(c)) if !insert(app, &c.to_string()) => {
            app.ui.status = tl!("Select a type layer or click into text to insert glyphs").into();
        }
        // An insertion takes a character, and this glyph has none that text can hold.
        Some(GlyphCell::Glyph(_)) => {
            app.ui.status_error = true;
            app.ui.status = tl!("This glyph has no character that can be inserted into text").into();
        }
        _ => {}
    }
}

/// Inserts `g` into the type being edited (replacing the selection), else at the end of the active type layer.
/// Returns whether it was inserted.
pub(crate) fn insert(app: &mut PhotocraftApp, g: &str) -> bool {
    let p = if let Some(ed) = app.ui.text_edit.clone() {
        let (a, b) = (ed.caret.min(ed.anchor), ed.caret.max(ed.anchor));
        // A glyph in a text edit is part of the edit's one state, named like typing (#30295).
        json!({ "layer": ed.layer, "text": g, "range": [a, b], "coalesce": ed.session, "label": "Edit Type Layer" })
    } else {
        json!({ "text": g })
    };
    let Some(r) = run(app, "type.insertText", p) else { return false };
    if let (Some(e), Some(c)) = (app.ui.text_edit.as_mut(), r["caret"].as_u64()) {
        e.caret = c as usize;
        e.anchor = e.caret;
    }
    true
}

#[cfg(test)]
#[path = "glyphs_font_icons_tests.rs"]
mod glyphs_font_icons_tests;

#[cfg(test)]
#[path = "glyphs_unencoded_tests.rs"]
mod unencoded_tests;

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
        assert!(insert(&mut app, "→"));
        assert!(insert(&mut app, "€"));
        assert_eq!(text_of_active(&app), "ab→€");
        assert_eq!(app.ui.text_edit.as_ref().map(|e| (e.caret, e.anchor)), Some((4, 4)));
        app.ui.text_edit = None;
        assert!(insert(&mut app, "!"));
        assert_eq!(text_of_active(&app), "ab→€!");
    }
}

#[cfg(test)]
#[path = "glyphs_history_tests.rs"]
mod history_tests;
