//! Preferences ▸ Type ▸ Enable Type layer glyph alternates (#17395): with it on, a mouse drag that selects exactly one
//! character of the text being edited shows, after a short wait, a flyout under the selection with that glyph's
//! OpenType alternates (the face's `aalt`, `salt` and stylistic-set substitutes), four to a row. Keyboard selections
//! and word double-clicks show none, and a glyph without alternates shows none.
//!
//! The flyout only shows the alternates: what a click on a cell writes is not measured in the reference application,
//! so a cell does nothing yet. The flyout keeps the keyboard focus in the text editor, so typing goes on as before.
//!
//! The type edit menu's Show Alternates for Selection (#19579) opens the same popup at once, whatever the preference
//! says, for a selection within one line: the alternates of its last character that is not white space (the
//! reference application showed the alternates of "o" for "Hello " selected). There a click on a cell sets that
//! character to the alternate, one `type.setStyle` in the edit's history step, and the edit stays live.

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use craft::behavior::{DisplayOrder, ItemSource};
use craft::font_manager::glyphs::{GlyphCell, GlyphSource, glyph_painter};
use craft::ui::contract::{ActivateOn, Bind, CollectionEvent, SelectMode, ShowCollection as _, ShowContainer as _};
use craft::ui::list::{ThumbAspect, ThumbSize};
use craft::ui::popover::Popover;
use craft::ui::runtime::focus::Initial;
use craft::ui::tile_grid::{CaptionPlace, Tile, TileGrid};
use photocraft_doc::text::{CharStyle, FontFeature};
use serde_json::{Map, Value, json};

use super::layout::{deform, doc_point_on_line, layout};
use super::{LayerId, PhotocraftApp, text_layer};

/// How long the pointer's selection stays before the flyout shows, in seconds: the reference application shows it
/// after one to three seconds.
const DELAY_S: f64 = 1.0;
/// The cells in a row of the flyout, as in the reference application.
pub(crate) const COLUMNS: usize = 4;

/// The flyout's state between passes, kept in `TypeState::glyph_flyout`.
#[derive(Clone, Debug, Default)]
pub(crate) struct FlyoutState {
    /// The edit session whose text was being dragged over in the last pass: the pass it stops is the drag's end. A
    /// session that began since takes no end of it.
    dragging: Option<String>,
    flyout: Option<Flyout>,
}

impl FlyoutState {
    /// The Type tool's own drag, of the press that began the edit `session`, ended: the next pass of the text
    /// editor takes it as the end of its drag, if it still runs that edit (#27103). Kept here, so a move and a release
    /// that came in one pass count too.
    pub(super) fn tool_drag_ended(&mut self, session: String) {
        self.dragging = Some(session);
    }
}

/// The flyout of one selected character: armed by the drag that selected it, shown once the wait is over; or the
/// popup the type edit menu opened for the selection (#19579), shown at once.
#[derive(Clone, Debug)]
struct Flyout {
    /// The edit session, the type layer and the index of the character whose alternates show.
    session: String,
    layer: u64,
    at: usize,
    /// The selection it was opened for, in characters: a selection change drops it.
    range: [usize; 2],
    /// Opened by the type edit menu: shown without the wait and the preference, and a cell sets the alternate.
    from_menu: bool,
    /// The document's revision at the drag: an edit of the text under the selection (an undo) drops the flyout.
    revision: u64,
    /// When the drag ended, in the context's input time.
    since: f64,
    /// The character, its style and its alternates, read when the wait is over.
    cells: Option<Cells>,
    /// Whether the flyout is open: false once a close rule (Escape, a press outside) closed it.
    open: bool,
}

#[derive(Clone, Debug)]
struct Cells {
    c: char,
    style: CharStyle,
    alternates: Vec<FontFeature>,
}

/// Runs after the text editor each pass: arms the flyout when the editor's drag ended on one selected character, drops
/// it when the selection moved off that character, and shows it once the wait is over.
pub(super) fn after_editor(app: &mut PhotocraftApp, ui: &mut egui::Ui, view: &craft::behavior::CanvasView, id: LayerId, editor: &egui::Response) {
    let session = app.ui.text_edit.as_ref().map(|ed| ed.session.clone()).unwrap_or_default();
    let dragging = editor.dragged_by(egui::PointerButton::Primary);
    let dragged = std::mem::replace(&mut app.canvas_tools.type_tool.glyph_flyout.dragging, dragging.then(|| session.clone()));
    let drag_ended = !dragging && dragged.is_some_and(|of| of == session);
    // The preference gates the drag's flyout only; the menu's popup shows because the menu was asked (#19579).
    let hover = app.session.prefs().type_.enable_glyph_alternates;
    if !hover && app.canvas_tools.type_tool.glyph_flyout.flyout.as_ref().is_some_and(|f| !f.from_menu) {
        app.canvas_tools.type_tool.glyph_flyout.flyout = None;
    }
    let selected = super::selected_range(app);
    let now = ui.input(|i| i.time);
    let revision = app.session.active().map_or(0, |st| st.revision);
    if hover
        && drag_ended
        && let Some([at, end]) = selected.filter(|[a, b]| b - a == 1)
    {
        let flyout = Flyout { session: session.clone(), layer: id.0, at, range: [at, end], from_menu: false, revision, since: now, cells: None, open: true };
        app.canvas_tools.type_tool.glyph_flyout.flyout = Some(flyout);
    }
    let Some(mut flyout) = app.canvas_tools.type_tool.glyph_flyout.flyout.take() else { return };
    if flyout.session != session || flyout.layer != id.0 || flyout.revision != revision || selected != Some(flyout.range) || !flyout.open {
        return;
    }
    let wait = if flyout.from_menu { 0.0 } else { DELAY_S - (now - flyout.since) };
    if wait > 0.0 {
        craft::ui::runtime::frame::request_repaint_after(ui.ctx(), wait);
        app.canvas_tools.type_tool.glyph_flyout.flyout = Some(flyout);
        return;
    }
    if flyout.cells.is_none() {
        flyout.cells = read_cells(app, id, flyout.at);
    }
    let Some(cells) = flyout.cells.clone() else { return };
    if cells.alternates.is_empty() {
        return;
    }
    let Some(at) = below_character(app, view, id, flyout.at) else { return };
    if let Some(i) = show(ui, &cells, at, &mut flyout.open, flyout.from_menu) {
        // The pick closes the popup; the style change it makes moves the revision, which would drop it as well.
        if let Err(e) = pick(app, flyout.at, &cells, i) {
            app.ui.status = e;
            app.ui.status_error = true;
        }
        return;
    }
    app.canvas_tools.type_tool.glyph_flyout.flyout = Some(flyout);
}

/// Type edit menu ▸ Show Alternates for Selection (#19579): opens the alternates popup at once for the last character
/// of the selection that is not white space (the last one when all are), under that character. The edit stays live.
/// A selection over several lines, or a character whose face has no alternates for it, opens nothing and says why.
pub(crate) fn show_for_selection(app: &mut PhotocraftApp) -> Result<(), String> {
    let (session, layer) = app.ui.text_edit.as_ref().map(|ed| (ed.session.clone(), ed.layer)).ok_or_else(|| tl!("No text is being edited").to_string())?;
    let one_line = selection_in_one_line(app);
    let range = super::selected_range(app).filter(|_| one_line).ok_or_else(|| tl!("Select characters within one line").to_string())?;
    let id = LayerId(layer);
    let at = shown_character(app, id, range).ok_or_else(|| tl!("No text is being edited").to_string())?;
    let cells =
        read_cells(app, id, at).filter(|c| !c.alternates.is_empty()).ok_or_else(|| tl!("The selected character has no alternates in its font").to_string())?;
    let revision = app.session.active().map_or(0, |st| st.revision);
    let flyout = Flyout { session, layer, at, range, from_menu: true, revision, since: 0.0, cells: Some(cells), open: true };
    app.canvas_tools.type_tool.glyph_flyout.flyout = Some(flyout);
    Ok(())
}

/// Whether the selected characters of the running edit lie on one line of its layout, as Show Alternates for Selection
/// needs (#19579): one word, a word with its space or two words of one line, but not a paragraph over several lines.
/// With only a caret, no.
pub(crate) fn selection_in_one_line(app: &PhotocraftApp) -> bool {
    let Some([a, b]) = super::selected_range(app) else { return false };
    let Some(ed) = app.ui.text_edit.as_ref() else { return false };
    let id = LayerId(ed.layer);
    let Some(st) = app.session.active() else { return false };
    let Some(layer) = text_layer(&st.doc, id) else { return false };
    // The canvas lays out the edited layer every pass (`layout`), so this revision's layout is usually cached.
    let cached = app
        .type_layout
        .as_ref()
        .filter(|(key, _)| *key == (st.doc.id.0, st.revision, photocraft_text::fonts::shared_generation()))
        .and_then(|(_, laid)| laid.get(&id.0))
        .map(Arc::clone);
    let Some(l) = cached.or_else(|| Some(Arc::new(photocraft_text::shared().lock().ok()?.layout(layer, st.doc.resolution_dpi)))) else { return false };
    let (start, end) = super::byte_range(&layer.text, a, b);
    let mut lines = l.clusters.iter().filter(|c| c.range.start < end && c.range.end > start).map(|c| c.line);
    let first = lines.next();
    lines.all(|line| Some(line) == first)
}

/// The character of selection `[a, b]` whose alternates the menu's popup shows: the last that is not white space, else
/// the last.
fn shown_character(app: &PhotocraftApp, id: LayerId, [a, b]: [usize; 2]) -> Option<usize> {
    let text = &text_layer(&app.session.active()?.doc, id)?.text;
    let chars: Vec<char> = text.chars().skip(a).take(b.saturating_sub(a)).collect();
    let last = chars.iter().rposition(|c| !c.is_whitespace()).or_else(|| chars.len().checked_sub(1))?;
    Some(a + last)
}

/// Sets character `at` of the running edit to alternate `i` of `cells`: one `type.setStyle` on that character, in the
/// edit's history step.
fn pick(app: &mut PhotocraftApp, at: usize, cells: &Cells, i: usize) -> Result<(), String> {
    let chosen = cells.alternates.get(i).ok_or_else(|| tl!("That alternate is not offered").to_string())?;
    set_alternate(app, at, &cells.style, &cells.alternates, Some(chosen), json!({}))
}

/// Sets character `at` of the running edit, in `style`, to alternate `chosen` of those `offered`, or back to its own
/// glyph with `None`: one `type.setStyle` on that character with the other properties of `props`, in the edit's
/// history step.
pub(crate) fn set_alternate(
    app: &mut PhotocraftApp,
    at: usize,
    style: &CharStyle,
    offered: &[FontFeature],
    chosen: Option<&FontFeature>,
    props: Value,
) -> Result<(), String> {
    let mut params = super::formatting_params(app).ok_or_else(|| tl!("No text is being edited").to_string())?;
    params["range"] = json!([at, at + 1]);
    params["features"] = Value::Object(alternate_features(style, offered, chosen));
    if let (Some(params), Value::Object(props)) = (params.as_object_mut(), props) {
        params.extend(props);
    }
    app.run("type.setStyle", params)?;
    super::name_edit_history(app);
    Ok(())
}

/// Whether feature `f` of a character's style picks one of its alternates `offered`: a feature made for that, or one
/// that is a text format too (ordinals) where it reaches one of them.
pub(crate) fn picks_alternate(f: &FontFeature, offered: &[FontFeature]) -> bool {
    photocraft_text::glyphs::is_alternate_feature(&f.tag) || offered.iter().any(|o| o.tag == f.tag)
}

/// The `features` of a `type.setStyle` that shapes a character in `style` as alternate `chosen`: the alternate
/// features `style` sets go off and `chosen` goes on, as [`alternate_style`] previews it.
fn alternate_features(style: &CharStyle, offered: &[FontFeature], chosen: Option<&FontFeature>) -> Map<String, Value> {
    let mut features: Map<String, Value> = style.features.iter().filter(|f| picks_alternate(f, offered)).map(|f| (f.tag.clone(), json!(0))).collect();
    if let Some(chosen) = chosen {
        features.insert(chosen.tag.clone(), json!(chosen.value));
    }
    features
}

/// The one selected character of the running edit: its index, the character and the style of its run. `None` with only
/// a caret or a longer selection.
pub(crate) fn selected_character(app: &PhotocraftApp) -> Option<(usize, char, CharStyle)> {
    let layer = LayerId(super::editing::active_edit(app)?.layer);
    let [at, _] = super::selected_range(app).filter(|[a, b]| b - a == 1)?;
    let (c, style) = character(app, layer, at)?;
    Some((at, c, style))
}

/// Character `at` of layer `id` and the style of its run.
fn character(app: &PhotocraftApp, id: LayerId, at: usize) -> Option<(char, CharStyle)> {
    let layer = text_layer(&app.session.active()?.doc, id)?;
    let (byte, c) = layer.text.char_indices().nth(at)?;
    let mut start = 0;
    let style = layer
        .char_runs()
        .iter()
        .find(|run| {
            let end = start + run.len;
            let inside = (start..end).contains(&byte);
            start = end;
            inside
        })
        .map(|run| run.style.clone())?;
    Some((c, style))
}

/// Character `at` of layer `id`, the style of its run, and its alternates in that style's face.
fn read_cells(app: &PhotocraftApp, id: LayerId, at: usize) -> Option<Cells> {
    let (c, style) = character(app, id, at)?;
    let alternates = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner()).fonts.glyph_alternates(&style, c);
    Some(Cells { c, style, alternates })
}

/// The screen point under the middle of character `at`: its line's descent below the baseline, along the path for
/// type on a path.
fn below_character(app: &mut PhotocraftApp, view: &craft::behavior::CanvasView, id: LayerId, at: usize) -> Option<egui::Pos2> {
    let (l, aff, text) = layout(app, id)?;
    let byte = text.char_indices().nth(at)?.0;
    let cluster = l.clusters.iter().find(|c| c.range.contains(&byte))?;
    let line = l.lines.get(cluster.line)?;
    // Type on a path or warped: the point bends with the text, as the caret and selection do.
    let warp = deform(app, id, &l);
    let p = doc_point_on_line(&l, &aff, warp.as_ref(), cluster.x + cluster.advance / 2.0, line.baseline + line.descent, line.baseline);
    Some(view.to_screen(craft::behavior::kurbo::Point::new(p.x, p.y)))
}

/// The flyout: a grid of the alternates, [`COLUMNS`] to a row, hung under the character. With `picks` (the menu's
/// popup) a click on a cell closes it and returns that cell's index.
fn show(ui: &mut egui::Ui, cells: &Cells, at: egui::Pos2, open: &mut bool, picks: bool) -> Option<usize> {
    let source = Alternates(cells.clone());
    let family = if cells.style.font_family.is_empty() { photocraft_text::fonts::DEFAULT_FAMILY } else { &cells.style.font_family };
    // The pictures are cached by family, style and cell: the style names the character too, so the alternates of
    // another character in the same face are not taken for these.
    let key = format!("{} {:?} U+{:04X}", super::selected_style(&cells.style), cells.style.features, u32::from(cells.c));
    let ctx = ui.ctx().clone();
    let label = tl!("Glyph alternates");
    let mut picked = None;
    let _ = Popover::new(label.to_owned(), Bind::bound(open)).at_point(at).initial_focus(Initial::Keep).show(ui, |ui, body| {
        let grid = TileGrid::<usize>::new(label.to_owned())
            .thumb_size(ThumbSize::Medium)
            .caption(CaptionPlace::None)
            .select(if picks { SelectMode::Single } else { SelectMode::None })
            .card_columns(cells.alternates.len().min(COLUMNS))
            .natural_height(true);
        // The drag's flyout keeps its cells inert: what a click writes there is not measured (#17395). The menu's
        // popup picks on a click and leaves the key focus in the text editor, so the edit stays live.
        let grid = if picks { grid.activate(ActivateOn::Click).focus_on_press(false) } else { grid };
        let events = grid
            .show_items(ui, &Indices(cells.alternates.len()), &mut |i, _| {
                let name = crate::i18n::fmt(tl!("Alternate {n} of {count}"), &[("n", &(i + 1).to_string()), ("count", &cells.alternates.len().to_string())]);
                Tile::new(name).thumb(ThumbAspect::SQUARE, glyph_painter(&ctx, &source, family, &key, GlyphCell::Glyph(*i as u32)))
            })
            .response
            .events;
        for event in events {
            if picks
                && let CollectionEvent::Activate(i) = event
                && i < cells.alternates.len()
            {
                picked = Some(i);
                body.request_close();
            }
        }
    });
    picked
}

/// The style of alternate `feature` of a character in `style`: the alternate features `style` already sets give way
/// to it.
pub(crate) fn alternate_style(style: &CharStyle, offered: &[FontFeature], feature: &FontFeature) -> CharStyle {
    let mut style = style.clone();
    style.features.retain(|f| !picks_alternate(f, offered));
    style.features.push(feature.clone());
    style
}

/// The pictures of the flyout's cells: cell `Glyph(i)` is alternate `i`.
struct Alternates(Cells);

impl GlyphSource for Alternates {
    fn cells(&self, _family: &str, _style: &str, _category: &str) -> Vec<GlyphCell> {
        (0..self.0.alternates.len()).map(|i| GlyphCell::Glyph(i as u32)).collect()
    }

    fn glyph(&self, _family: &str, _style: &str, cell: GlyphCell, px: u32) -> Option<egui::ColorImage> {
        let GlyphCell::Glyph(i) = cell else { return None };
        let feature = self.0.alternates.get(i as usize)?;
        let style = alternate_style(&self.0.style, &self.0.alternates, feature);
        let (n, alpha) = {
            let mut engine = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
            photocraft_text::glyphs::preview(&mut engine, &style, self.0.c, px)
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

/// The flyout's cells by index.
struct Indices(usize);

impl DisplayOrder<usize> for Indices {
    fn len(&self) -> usize {
        self.0
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.0).then_some(*key)
    }
}

impl ItemSource<usize> for Indices {}

#[cfg(test)]
#[path = "glyph_alternates_flyout_tests.rs"]
mod glyph_alternates_flyout_tests;
#[cfg(test)]
#[path = "show_alternates_tests.rs"]
mod show_alternates_tests;
