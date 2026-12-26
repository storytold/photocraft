//! The Glyphs panel body: the framework's `GlyphsPanel` over PhotoCraft's text engine.

use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, PoisonError};

use craft::font_manager::glyphs::{CATEGORIES, GlyphCell, GlyphSource, GlyphsPanel, GlyphsWords};
use craft::ui::contract::Bind;
use photocraft_text::glyphs::{FaceCategories, in_category};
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

/// What the id of an OpenType feature's category starts with; the feature's tag follows.
const FEATURE: &str = "feature:";

/// The shown name of the OpenType feature `tag`. `None` for one the list leaves out: contextual alternates, positional
/// forms and unicase, as in the reference application, and every other tag without a name here, such as those that
/// shape the syllables of an Indic script.
fn feature_name(tag: &str) -> Option<String> {
    let numbered = |prefix: &str, last: u8| {
        tag.strip_prefix(prefix).filter(|n| n.bytes().all(|b| b.is_ascii_digit())).and_then(|n| n.parse::<u8>().ok()).filter(|n| (1..=last).contains(n))
    };
    if let Some(n) = numbered("ss", 20) {
        return Some(tl!("Stylistic Set {n}").replace("{n}", &n.to_string()));
    }
    if let Some(n) = numbered("cv", 99) {
        return Some(tl!("Character Variant {n}").replace("{n}", &n.to_string()));
    }
    let name = match tag {
        "aalt" => tl!("Access All Alternates"),
        "afrc" => tl!("Alternative Fractions"),
        "c2pc" => tl!("Petite Capitals From Capitals"),
        "c2sc" => tl!("Small Capitals From Capitals"),
        "case" => tl!("Case-Sensitive Forms"),
        "ccmp" => tl!("Glyph Composition/Decomposition"),
        "clig" => tl!("Contextual Ligatures"),
        "cswh" => tl!("Contextual Swash"),
        "dlig" => tl!("Discretionary Ligatures"),
        "dnom" => tl!("Denominators"),
        "expt" => tl!("Expert Forms"),
        "falt" => tl!("Final Glyph on Line Alternates"),
        "frac" => tl!("Fractions"),
        "fwid" => tl!("Full Widths"),
        "hkna" => tl!("Horizontal Kana Alternates"),
        "hist" => tl!("Historical Forms"),
        "hlig" => tl!("Historical Ligatures"),
        "hojo" => tl!("Hojo Kanji Forms"),
        "hngl" => tl!("Hangul Forms"),
        "hwid" => tl!("Half Widths"),
        "ital" => tl!("Italics"),
        "jp78" => tl!("JIS78 Forms"),
        "jp83" => tl!("JIS83 Forms"),
        "jp90" => tl!("JIS90 Forms"),
        "jp04" => tl!("JIS2004 Forms"),
        "liga" => tl!("Standard Ligatures"),
        "lnum" => tl!("Lining Figures"),
        "locl" => tl!("Localized Forms"),
        "mgrk" => tl!("Mathematical Greek"),
        "nalt" => tl!("Alternate Annotation Forms"),
        "nlck" => tl!("NLC Kanji Forms"),
        "numr" => tl!("Numerators"),
        "onum" => tl!("Oldstyle Figures"),
        "ordn" => tl!("Ordinals"),
        "ornm" => tl!("Ornaments"),
        "pcap" => tl!("Petite Capitals"),
        "pkna" => tl!("Proportional Kana"),
        "pnum" => tl!("Proportional Figures"),
        "pwid" => tl!("Proportional Widths"),
        "qwid" => tl!("Quarter Widths"),
        "rlig" => tl!("Required Ligatures"),
        "ruby" => tl!("Ruby Notation Forms"),
        "salt" => tl!("Stylistic Alternates"),
        "sinf" => tl!("Scientific Inferiors"),
        "smcp" => tl!("Small Capitals"),
        "smpl" => tl!("Simplified Forms"),
        "subs" => tl!("Subscript"),
        "sups" => tl!("Superscript"),
        "swsh" => tl!("Swash"),
        "titl" => tl!("Titling Alternates"),
        "tnam" => tl!("Traditional Name Forms"),
        "tnum" => tl!("Tabular Figures"),
        "trad" => tl!("Traditional Forms"),
        "twid" => tl!("Third Widths"),
        "vert" => tl!("Vertical Alternates"),
        "vkna" => tl!("Vertical Kana Alternates"),
        "vrt2" => tl!("Vertical Alternates and Rotation"),
        "zero" => tl!("Slashed Zero"),
        _ => return None,
    };
    Some(name.to_owned())
}

/// The shown name of a [`photocraft_text::glyphs::CATEGORIES`] or [`photocraft_text::glyphs::SCRIPTS`] id.
fn category_name(id: &str) -> &str {
    match id {
        "Basic Latin and Latin 1" => tl!("Basic Latin and Latin 1"),
        "Extended Latin A" => tl!("Extended Latin A"),
        "Extended Latin B" => tl!("Extended Latin B"),
        "Punctuation" => tl!("Punctuation"),
        "Open & Close Punctuation" => tl!("Open & Close Punctuation"),
        "Dashes & Quotes" => tl!("Dashes & Quotes"),
        "Superscript & Subscript" => tl!("Superscript & Subscript"),
        "Currency" => tl!("Currency"),
        "Numbers" => tl!("Numbers"),
        "Math Symbols" => tl!("Math Symbols"),
        "Symbols" => tl!("Symbols"),
        "Greek" => tl!("Greek"),
        "Cyrillic" => tl!("Cyrillic"),
        "Arabic" => tl!("Arabic"),
        "Hebrew" => tl!("Hebrew"),
        "Devanagari" => tl!("Devanagari"),
        "Bengali" => tl!("Bengali"),
        "Tamil" => tl!("Tamil"),
        "Malayalam" => tl!("Malayalam"),
        "Telugu" => tl!("Telugu"),
        "Gujarati" => tl!("Gujarati"),
        "Gurumukhi" => tl!("Gurumukhi"),
        other => other,
    }
}

/// The face [`face_categories`] read last: its family, style and source revision, and what it offers.
type ReadFace = (String, String, u64, Arc<FaceCategories>);

/// What the face adds to the category list. The panel asks on every pass, so the last face read is kept until the face
/// or the installed fonts change.
fn face_categories(family: &str, style: &str) -> Arc<FaceCategories> {
    static LAST: Mutex<Option<ReadFace>> = Mutex::new(None);
    let revision = PhotoGlyphs.revision();
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((f, s, r, found)) = last.as_ref()
        && (f.as_str(), s.as_str(), *r) == (family, style, revision)
    {
        return Arc::clone(found);
    }
    let st = char_style_for(family, style);
    let found = Arc::new(photocraft_text::shared().lock().unwrap_or_else(PoisonError::into_inner).fonts.face_categories(&st));
    *last = Some((family.to_owned(), style.to_owned(), revision, Arc::clone(&found)));
    found
}

impl GlyphSource for PhotoGlyphs {
    /// The face's mapped characters in the category. The entire font also has every other glyph but glyph 0: the
    /// spaces with a glyph of their own as characters, then the glyphs text has no character for, by id (#30302). An
    /// OpenType feature has the glyphs it puts into text (#30306).
    fn cells(&self, family: &str, style: &str, category: &str) -> Vec<GlyphCell> {
        let st = char_style_for(family, style);
        let mut eng = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(tag) = category.strip_prefix(FEATURE) {
            let found = eng.fonts.feature_glyphs(&st, tag);
            drop(eng);
            let mut chars: Vec<char> = found.iter().filter_map(|(_, c)| *c).collect();
            chars.sort_unstable();
            let unencoded = found.into_iter().filter(|(_, c)| c.is_none()).map(|(id, _)| GlyphCell::Glyph(id));
            return chars.into_iter().map(GlyphCell::Char).chain(unencoded).collect();
        }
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

    /// The reference application's groups: the fixed entries, the Unicode groups, the scripts the face covers and its
    /// OpenType features (#30306).
    fn category_groups(&self, words: &GlyphsWords, family: &str, style: &str) -> Vec<Vec<(String, String)>> {
        let face = face_categories(family, style);
        let shared = |id: &str| (id.to_owned(), words.category_name(id).to_owned());
        let named = |id: &&str| ((*id).to_owned(), category_name(id).to_owned());
        vec![
            vec![shared("Alternates for Selection"), shared(CATEGORIES[0])],
            photocraft_text::glyphs::CATEGORIES.iter().map(named).collect(),
            face.scripts.iter().map(named).collect(),
            face.features.iter().filter_map(|tag| Some((format!("{FEATURE}{tag}"), feature_name(tag)?))).collect(),
        ]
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
#[path = "glyphs_unencoded_tests.rs"]
mod unencoded_tests;

#[cfg(test)]
#[path = "glyphs_categories_tests.rs"]
mod categories_tests;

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
