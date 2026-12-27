//! The Glyphs panel body: the framework's `GlyphsPanel` over PhotoCraft's text engine.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use craft::font_manager::glyphs::{CATEGORIES, CellInfo, GlyphCell, GlyphFont, GlyphSource, GlyphsPanel, RecentGlyph};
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

/// The faces [`describe_char`] keeps characters of: more than the panel's own and those of the 25 recent glyphs.
const KEPT_FACES: usize = 32;

/// What [`describe_char`] found per face (family and style) and character.
type Described = HashMap<(String, String), HashMap<char, CellInfo>>;

/// The glyph id of `c` in `family`'s face `style` and its Unicode name. Kept until the fonts change or too many faces
/// were asked for: the panel asks for every shown cell in every frame.
fn describe_char(family: &str, style: &str, revision: u64, c: char) -> CellInfo {
    thread_local! {
        static FACES: RefCell<(u64, Described)> = RefCell::default();
    }
    let face = (family.to_owned(), style.to_owned());
    let kept = FACES.with_borrow(|(at, faces)| (*at == revision).then(|| faces.get(&face)?.get(&c).cloned()).flatten());
    kept.unwrap_or_else(|| {
        let mut info = CellInfo::default();
        let st = char_style_for(family, style);
        info.gid = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner()).fonts.glyph_id_for_style(&st, c);
        info.name = photocraft_text::glyphs::char_name(c);
        FACES.with_borrow_mut(|(at, faces)| {
            if *at != revision || (faces.len() >= KEPT_FACES && !faces.contains_key(&face)) {
                faces.clear();
            }
            *at = revision;
            faces.entry(face).or_default().insert(c, info.clone());
        });
        info
    })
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

    /// The glyph id and the character's Unicode name, which the panel's tooltips show (#30330).
    fn describe(&self, family: &str, style: &str, cell: GlyphCell) -> CellInfo {
        match cell {
            GlyphCell::Char(c) => describe_char(family, style, self.revision(), c),
            GlyphCell::Glyph(id) => {
                let mut info = CellInfo::default();
                info.gid = Some(id);
                info
            }
            _ => CellInfo::default(),
        }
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

/// What the panel shows of the app: its font (see [`face`]), whether a glyph has
/// somewhere to go, and the recent glyphs, which change without a command when it has nowhere to go.
pub(crate) fn panel_key(app: &PhotocraftApp) -> ((String, String), bool, &[RecentGlyph]) {
    (face(app), can_insert(app), &app.ui.type_panels.glyph_settings.recent)
}

/// Font family and style the panel shows: its own choice, else the font where an insertion goes, so that a grid glyph
/// takes the font of the text there, not that of the layer's first run.
fn face(app: &PhotocraftApp) -> (String, String) {
    // PLAN: assumed `TypePanelsUi.glyph_face: Option<(String, String)>` (panels-w42), the panel's own pick.
    if let Some((family, style)) = &app.ui.type_panels.glyph_face {
        return (family.clone(), if style.is_empty() { "Regular".into() } else { style.clone() });
    }
    font_at_insertion(app).unwrap_or_else(|| (photocraft_text::fonts::DEFAULT_FAMILY.into(), "Regular".into()))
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
        Some(GlyphCell::Char(c)) if !insert(app, &c.to_string(), out.font.as_ref()) => {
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

/// The family and style of the text where an insertion goes: the first selected character, else the one before the
/// caret (the first at the start); the end of the active type layer when no text is being edited.
fn font_at_insertion(app: &PhotocraftApp) -> Option<(String, String)> {
    let st = app.session.active()?;
    let (id, a, b) = match &app.ui.text_edit {
        Some(ed) => (photocraft_doc::LayerId(ed.layer), ed.caret.min(ed.anchor), ed.caret.max(ed.anchor)),
        None => (st.active_layer?, usize::MAX, usize::MAX),
    };
    let Some(photocraft_doc::LayerContent::Text(tl)) = st.doc.layer(id).map(|l| &l.content) else { return None };
    let at = if a < b { a } else { a.saturating_sub(1).min(tl.text.chars().count().saturating_sub(1)) };
    let byte = tl.text.char_indices().nth(at).map_or(tl.text.len(), |(i, _)| i);
    let mut start = 0usize;
    let runs = tl.char_runs();
    let run = runs
        .iter()
        .find(|r| {
            let end = start + r.len;
            let hit = byte >= start && byte < end;
            start = end;
            hit
        })
        .or(runs.last())?;
    let family = if run.style.font_family.is_empty() { photocraft_text::fonts::DEFAULT_FAMILY.to_string() } else { run.style.font_family.clone() };
    Some((family, type_tool::selected_style(&run.style)))
}

/// Inserts `g` into the type being edited (replacing the selection), else at the end of the active type layer, in
/// `font` (the one the glyph was shown in) unless the text there already has it. Returns whether it was inserted.
pub(crate) fn insert(app: &mut PhotocraftApp, g: &str, font: Option<&GlyphFont>) -> bool {
    // A glyph in the font of the text around it joins the run and keeps its settings (a weight slider value).
    let font =
        font.filter(|f| !f.family.is_empty() && font_at_insertion(app).is_none_or(|(family, style)| (family, style) != (f.family.clone(), f.style.clone())));
    let mut p = if let Some(ed) = app.ui.text_edit.clone() {
        let (a, b) = (ed.caret.min(ed.anchor), ed.caret.max(ed.anchor));
        // A glyph in a text edit is part of the edit's one state, named like typing (#30295).
        json!({ "layer": ed.layer, "text": g, "range": [a, b], "coalesce": ed.session, "label": "Edit Type Layer" })
    } else {
        json!({ "text": g })
    };
    if let Some(f) = font {
        p["font"] = json!(f.family);
        // The engine's face lookup knows no empty style; the panel's own fallback is its `Regular`.
        let style = if f.style.is_empty() { "Regular" } else { f.style.as_str() };
        p["fontStyle"] = json!(style);
    }
    let Some(r) = run(app, "type.insertText", p) else { return false };
    if let (Some(e), Some(c)) = (app.ui.text_edit.as_mut(), r["caret"].as_u64()) {
        e.caret = c as usize;
        e.anchor = e.caret;
    }
    true
}

#[cfg(test)]
#[path = "glyphs_tooltips_tests.rs"]
mod tooltips_tests;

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
        assert!(insert(&mut app, "→", None));
        assert!(insert(&mut app, "€", None));
        assert_eq!(text_of_active(&app), "ab→€");
        assert_eq!(app.ui.text_edit.as_ref().map(|e| (e.caret, e.anchor)), Some((4, 4)));
        app.ui.text_edit = None;
        assert!(insert(&mut app, "!", None));
        assert_eq!(text_of_active(&app), "ab→€!");
    }

    #[test]
    fn a_glyph_is_inserted_in_the_font_it_is_given_unless_the_text_has_it() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 300, "height": 120, "background": "white"})).unwrap();
        app.run("type.create", json!({"x": 10, "y": 60, "text": "ab", "font": "Inter"})).unwrap();
        app.sync_views();
        let runs = |app: &PhotocraftApp| {
            let st = app.session.active().unwrap();
            let Some(photocraft_doc::LayerContent::Text(t)) = st.active_layer.and_then(|id| st.doc.layer(id)).map(|l| &l.content) else { panic!("not text") };
            t.char_runs().into_iter().map(|r| (r.len, r.style.font_family)).collect::<Vec<_>>()
        };
        let (family, style) = font_at_insertion(&app).unwrap();
        // The font the text has: the glyph joins its run.
        assert!(insert(&mut app, "→", Some(&GlyphFont::new(family, style))));
        assert_eq!(runs(&app).len(), 1);
        // Another font: the glyph is a run of its own (3 bytes), and the text keeps its font.
        assert!(insert(&mut app, "€", Some(&GlyphFont::new("Georgia", "Regular"))));
        let after = runs(&app);
        assert_eq!(after.iter().map(|r| r.0).collect::<Vec<_>>(), [5, 3], "{after:?}");
        assert_eq!(after[1].1, "Georgia");
        assert_ne!(after[0].1, "Georgia");
        // Where the glyph went is the font of the text there now.
        assert_eq!(font_at_insertion(&app).map(|f| f.0), Some("Georgia".to_string()));
    }

    #[test]
    fn the_panel_follows_the_font_at_the_insertion_point_not_the_first_run() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 300, "height": 120, "background": "white"})).unwrap();
        app.run("type.create", json!({"x": 10, "y": 60, "text": "ab", "font": "Inter"})).unwrap();
        app.sync_views();
        let runs = |app: &PhotocraftApp| {
            let st = app.session.active().unwrap();
            let Some(photocraft_doc::LayerContent::Text(t)) = st.active_layer.and_then(|id| st.doc.layer(id)).map(|l| &l.content) else { panic!("not text") };
            t.char_runs().into_iter().map(|r| (r.len, type_tool::selected_style(&r.style))).collect::<Vec<_>>()
        };
        // A Regular run, then a Bold one.
        assert!(insert(&mut app, "c", Some(&GlyphFont::new("Inter", "Bold"))));
        // With the layer only selected the glyph goes to the end, in what a grid cell reports: the panel's font.
        let (family, style) = face(&app);
        assert_eq!(style, "Bold");
        assert!(insert(&mut app, "€", Some(&GlyphFont::new(family, style))));
        assert_eq!(runs(&app), [(2, "Regular".to_string()), (4, "Bold".to_string())]);
        // At a caret in the first run the panel shows that run's font.
        let layer = app.session.active().unwrap().active_layer.unwrap().0;
        app.ui.text_edit = Some(crate::state::TextEdit {
            layer,
            document: None,
            caret: 1,
            anchor: 1,
            session: "glyphs".into(),
            created: false,
            mask: false,
            mask_start_mode: None,
        });
        assert_eq!(face(&app).1, "Regular");
    }
}

#[cfg(test)]
#[path = "glyphs_history_tests.rs"]
mod history_tests;
