//! The Glyphs panel body: the framework's `GlyphsPanel` over PhotoCraft's text engine.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, LazyLock, Mutex};

use craft::font_manager::glyphs::{CATEGORIES, CellInfo, GlyphCell, GlyphSource, GlyphsPanel};
use craft::ui::contract::Bind;
use photocraft_text::glyphs::Alternate;
use serde_json::json;

use super::run;
use crate::PhotocraftApp;
use crate::type_tool;

/// The category that lists the selected character with its alternates (#30303), a [`CATEGORIES`] id.
const ALTERNATES: &str = "Alternates for Selection";

/// The glyph cells of the shared text engine. It holds no lock between calls.
#[derive(Default)]
pub(crate) struct PhotoGlyphs {
    /// The one selected character while [`ALTERNATES`] shows. The panel's face is that character's then.
    selected: Option<char>,
}

/// The alternates read so far in one face: the panel asks for every shown cell in every pass.
#[derive(Default)]
struct KnownAlternates {
    /// The face, by family and style, and the fonts' revision it was read at.
    face: (String, String),
    revision: u64,
    of: HashMap<char, Arc<Vec<Alternate>>>,
}

static KNOWN: LazyLock<Mutex<KnownAlternates>> = LazyLock::new(Mutex::default);

/// Runs `read` on the known alternates of the face, emptied when they are another face's or the fonts changed.
fn known<T>(family: &str, style: &str, read: impl FnOnce(&mut KnownAlternates) -> T) -> T {
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    let revision = fonts_revision();
    if known.revision != revision || known.face.0 != family || known.face.1 != style {
        *known = KnownAlternates { face: (family.into(), style.into()), revision, of: HashMap::new() };
    }
    read(&mut known)
}

/// The alternates of `c` in the face.
fn alternates_of(family: &str, style: &str, c: char) -> Arc<Vec<Alternate>> {
    known(family, style, |known| {
        let read = || {
            let st = char_style_for(family, style);
            Arc::new(photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner()).fonts.alternate_glyphs(&st, c))
        };
        Arc::clone(known.of.entry(c).or_insert_with(read))
    })
}

/// The character and the alternate that glyph `gid` of the face is listed as.
fn alternate_of_glyph(family: &str, style: &str, gid: u32) -> Option<(char, Alternate)> {
    known(family, style, |known| known.of.iter().find_map(|(c, all)| Some((*c, all.iter().find(|a| a.glyph == gid)?.clone()))))
}

/// `c` and its alternates as cells: an alternate with a code point of its own is that character, any other its glyph.
/// Empty without alternates.
fn alternate_cells(family: &str, style: &str, c: char) -> Vec<GlyphCell> {
    let alternates = alternates_of(family, style, c);
    if alternates.is_empty() {
        return Vec::new();
    }
    std::iter::once(GlyphCell::Char(c)).chain(alternates.iter().map(|a| a.encoded.map_or(GlyphCell::Glyph(a.glyph), GlyphCell::Char))).collect()
}

/// Changes when the fonts do.
fn fonts_revision() -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (photocraft_text::fonts::shared_generation(), photocraft_text::served::generation()).hash(&mut hasher);
    hasher.finish()
}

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
        other => photocraft_text::glyphs::in_category(c, other),
    }
}

impl GlyphSource for PhotoGlyphs {
    /// The face's mapped characters in the category, or the selected character with its alternates; the engine lists
    /// no other unencoded glyphs.
    fn cells(&self, family: &str, style: &str, category: &str) -> Vec<GlyphCell> {
        if category == ALTERNATES {
            return self.selected.map(|c| alternate_cells(family, style, c)).unwrap_or_default();
        }
        let st = char_style_for(family, style);
        let charmap = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner()).fonts.charmap_for_style(&st);
        charmap.into_iter().filter(|c| category == CATEGORIES[0] || in_category(*c, category)).map(GlyphCell::Char).collect()
    }

    fn glyph(&self, family: &str, style: &str, cell: GlyphCell, px: u32) -> Option<egui::ColorImage> {
        let (c, st) = match cell {
            GlyphCell::Char(c) => (c, char_style_for(family, style)),
            GlyphCell::Glyph(gid) => {
                let (c, alternate) = alternate_of_glyph(family, style, gid)?;
                (c, type_tool::alternate_style(&char_style_for(family, style), &alternate.feature))
            }
            _ => return None,
        };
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
        (fonts_revision(), self.selected).hash(&mut hasher);
        hasher.finish()
    }

    fn describe(&self, family: &str, style: &str, cell: GlyphCell) -> CellInfo {
        let mut info = CellInfo::default();
        match cell {
            GlyphCell::Char(c) => info.has_alternates = !alternates_of(family, style, c).is_empty(),
            // An alternate without a code point is named by the character it stands for.
            GlyphCell::Glyph(gid) => info.name = alternate_of_glyph(family, style, gid).map(|(c, _)| c.to_string()),
            _ => {}
        }
        info
    }

    fn alternates(&self, family: &str, style: &str, cell: GlyphCell) -> Vec<GlyphCell> {
        let GlyphCell::Char(c) = cell else { return Vec::new() };
        alternate_cells(family, style, c)
    }
}

/// The one selected character while the panel lists its alternates: its index, the character and its style.
fn listed_character(app: &PhotocraftApp) -> Option<(usize, char, photocraft_doc::text::CharStyle)> {
    if app.ui.type_panels.glyph_settings.category != ALTERNATES {
        return None;
    }
    type_tool::selected_character(app)
}

/// The family and style of a character style, as the panel names them.
fn face_of(style: &photocraft_doc::text::CharStyle) -> (String, String) {
    let family = if style.font_family.is_empty() { photocraft_text::fonts::DEFAULT_FAMILY.to_string() } else { style.font_family.clone() };
    (family, type_tool::selected_style(style))
}

/// What the panel shows of the document: the font of the type being edited or of the active type layer, and whether
/// a glyph has somewhere to go, and the character whose alternates it lists.
pub(crate) fn panel_key(app: &PhotocraftApp) -> ((String, String), bool, Option<char>) {
    (face(app), can_insert(app), listed_character(app).map(|(_, c, _)| c))
}

/// Font family and style the panel shows: the font of the character whose alternates it lists, else its own choice,
/// else the type selection's font.
fn face(app: &PhotocraftApp) -> (String, String) {
    if let Some((_, _, style)) = listed_character(app) {
        return face_of(&style);
    }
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
        return face_of(&r.style);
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
    let listed = listed_character(app);
    // The alternates are those of the selected character's own font, so the panel offers no other one then.
    let (families, styles) =
        if listed.is_some() { Default::default() } else { (type_tool::families_unless_scanning(), type_tool::styles_unless_scanning(&family)) };
    let source = PhotoGlyphs { selected: listed.as_ref().map(|(_, c, _)| *c) };
    let out = GlyphsPanel::new(tl!("Glyphs"), &source, Bind::bound(&mut family), Bind::bound(&mut style), Bind::bound(&mut app.ui.type_panels.glyph_settings))
        .families(&families)
        .styles(&styles)
        .can_insert(can)
        .show(ui);
    if out.font_changed {
        let mut fonts = type_tool::font_state(app);
        fonts.settings.note_recent(&family);
        type_tool::finish_font_state(app, fonts);
        app.ui.type_panels.glyph_face = Some((family.clone(), style.clone()));
    }
    if out.alternate.is_some() {
        // What a pick in the popup writes is not measured (#30303), so it writes nothing and says where a pick does.
        app.ui.status = tl!("To set an alternate, select the character in the text and double-click the alternate in Alternates for Selection").into();
    }
    match (out.activated, listed) {
        (Some(cell), Some((at, c, st))) if sets_alternate(cell, c, &st) => {
            let chosen = match cell {
                GlyphCell::Glyph(gid) => alternates_of(&family, &style, c).iter().find(|a| a.glyph == gid).map(|a| a.feature.clone()),
                _ => None,
            };
            // The reference application turns the standard ligatures of the character off with the alternate.
            let props = if chosen.is_some() { json!({ "ligatures": false }) } else { json!({}) };
            if let Err(e) = type_tool::set_alternate(app, at, &st, chosen.as_ref(), props) {
                app.ui.status = e;
                app.ui.status_error = true;
            }
        }
        (Some(GlyphCell::Char(c)), _) if !insert(app, &c.to_string()) => {
            app.ui.status = tl!("Select a type layer or click into text to insert glyphs").into();
        }
        _ => {}
    }
}

/// Whether picking `cell` changes the glyph of the selected character `c` in `style` and not the text: an alternate
/// without a code point does, and `c` itself while an alternate is set, which goes back to the character's own glyph.
fn sets_alternate(cell: GlyphCell, c: char, style: &photocraft_doc::text::CharStyle) -> bool {
    match cell {
        GlyphCell::Glyph(_) => true,
        GlyphCell::Char(picked) => picked == c && style.features.iter().any(|f| f.value > 0 && photocraft_text::glyphs::is_alternate_feature(&f.tag)),
        _ => false,
    }
}

/// Inserts `g` into the type being edited (replacing the selection), else at the end of the active type layer.
/// Returns whether it was inserted.
pub(crate) fn insert(app: &mut PhotocraftApp, g: &str) -> bool {
    let p = if let Some(ed) = app.ui.text_edit.clone() {
        let (a, b) = (ed.caret.min(ed.anchor), ed.caret.max(ed.anchor));
        json!({ "layer": ed.layer, "text": g, "range": [a, b], "coalesce": ed.session })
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
#[path = "glyphs_alternates_tests.rs"]
mod alternates_tests;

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
