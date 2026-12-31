//! Preferences ▸ Type ▸ Check Spelling as You Type (#8204): while a type layer is edited, every word the spelling
//! checker does not know gets a wavy underline over the canvas, in the theme's error colour on the overlay halo. The
//! underline is drawn on the canvas only: it never reaches the layer, the history, an export or a saved file.
//!
//! The words are Edit ▸ Check Spelling's (the Character panel language of each word, the user dictionary, words with
//! digits skipped), less words in all caps, URLs and e-mail addresses, and less the words Ignore All took this run.
//! A word the caret is in, or the selection covers, is not underlined: the word being typed is marked once the caret
//! leaves it, and the placeholder a new text starts with selected is not marked. A right-click on an underlined word
//! opens the type edit menu with its suggestions, Ignore All and Add to Dictionary (`canvas_tool_menu`).
//!
//! Words in a language with no bundled dictionary are not checked; a notice names the language once per edit.

use std::collections::{BTreeSet, HashSet};
use std::hash::{Hash, Hasher};

use photocraft_text::spell::{Skip, misspellings_for_layer_with, unchecked_languages};

use super::host::LayerHost;
use super::{LayerId, PhotocraftApp, text_layer};

/// The wave's height either side of its centre line and the length of one of its strokes, in widths of its line.
const WAVE_AMPLITUDE: f32 = 1.5;
const WAVE_STEP: f32 = 2.0;
/// The notice for words no dictionary checks, its `{languages}` the language tags.
const UNCHECKED_TITLE: &str = "No spelling dictionary for {languages}";
const UNCHECKED_LINE: &str = "Words in these languages are not checked for spelling.";

/// Spell check as you type's state between passes, kept in `TypeState::spell`.
#[derive(Clone, Debug, Default)]
pub(crate) struct SpellState {
    /// What `found` was checked for: the document, its revision, the layer, and a hash of the edit session and the
    /// accepted words. The session is in it because a document opened again keeps its ids and starts at the same
    /// revision with other text.
    key: Option<(u64, u64, u64, u64)>,
    /// The misspelled words of the edited text, as character ranges, in text order.
    found: Vec<[usize; 2]>,
    /// The languages of the edited text that no dictionary checks, as of `found`.
    unchecked: Vec<String>,
    /// The words underlined in the last pass, as character ranges.
    marked: Vec<[usize; 2]>,
    /// The document, layer and edit session `marked` was drawn for.
    marked_for: Option<(u64, u64, String)>,
    /// The words Ignore All took this run, in the checker's lowercase form. Never saved.
    ignored: BTreeSet<String>,
    /// The edit session whose notice named these languages without a dictionary.
    noticed: Option<(String, Vec<String>)>,
}

/// Underlines the misspelled words of the edited layer `id` over the canvas `canvas`. Runs after the text editor.
pub(super) fn show(app: &mut PhotocraftApp, ui: &egui::Ui, canvas: egui::Rect, view: &craft::behavior::CanvasView, id: LayerId) {
    app.canvas_tools.type_tool.spell.marked.clear();
    app.canvas_tools.type_tool.spell.marked_for = None;
    if !app.session.prefs().type_.check_spelling_as_you_type {
        return;
    }
    let Some(ed) = app.ui.text_edit.clone() else { return };
    // A Type Mask's text becomes a selection, not type.
    if ed.mask || ed.layer != id.0 {
        return;
    }
    refresh(app, id, &ed.session);
    let (lo, hi, caret) = (ed.anchor.min(ed.caret), ed.anchor.max(ed.caret), ed.caret);
    // A word is kept unless the selection overlaps it (half-open: a word that only touches the selection's far end is
    // not covered by it) or the caret is in it or at either of its ends.
    let marked: Vec<[usize; 2]> =
        app.canvas_tools.type_tool.spell.found.iter().copied().filter(|&[a, b]| !(a < hi && lo < b) && !(a <= caret && caret <= b)).collect();
    if marked.is_empty() {
        return;
    }
    let (ink, halo, ink_width, halo_width) = {
        let env = craft::ui::runtime::env::Env::of(ui);
        let tokens = env.tokens.tokens();
        let colors = &tokens.color;
        (color32(colors.status.bad.solid), color32(colors.overlay.halo), tokens.stroke.medium, tokens.stroke.heavy)
    };
    let painter = ui.painter_at(canvas);
    // One layout and one pass over its clusters serve every marked word.
    let ranges: Vec<std::ops::Range<usize>> = marked.iter().map(|&[a, b]| a..b).collect();
    let segments = LayerHost::new(app, id).underline_segments_of(&ranges);
    // Only the words that got a wave count as underlined: not one on an overset line or past a path's end.
    let mut drawn = Vec::with_capacity(marked.len());
    for (word, word_segments) in marked.into_iter().zip(segments) {
        let mut any = false;
        for [p, q] in word_segments {
            let points = wave(view.to_screen(p), view.to_screen(q), ink_width);
            if points.len() < 2 {
                continue;
            }
            // The halo under the wave keeps it readable on any image.
            painter.add(egui::Shape::line(points.clone(), egui::Stroke::new(halo_width, halo)));
            painter.add(egui::Shape::line(points, egui::Stroke::new(ink_width, ink)));
            any = true;
        }
        if any {
            drawn.push(word);
        }
    }
    let spell = &mut app.canvas_tools.type_tool.spell;
    spell.marked = drawn;
    spell.marked_for = app.session.active().map(|st| (st.doc.id.0, id.0, ed.session.clone()));
}

/// Checks the edited text again when it, the user dictionary or the ignored words changed, and posts the notice for
/// languages without a dictionary.
fn refresh(app: &mut PhotocraftApp, id: LayerId, session: &str) {
    let Some(st) = app.session.active() else { return };
    let Some(layer) = text_layer(&st.doc, id) else { return };
    let user = &app.session.prefs().user_dictionary;
    let ignored = &app.canvas_tools.type_tool.spell.ignored;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    session.hash(&mut hasher);
    user.hash(&mut hasher);
    ignored.hash(&mut hasher);
    let key = (st.doc.id.0, st.revision, id.0, hasher.finish());
    if app.canvas_tools.type_tool.spell.key == Some(key) {
        // Unchanged since the last pass: `notice_unchecked` posts the notice only if this edit has not had it.
        let unchecked = app.canvas_tools.type_tool.spell.unchecked.clone();
        notice_unchecked(app, session, unchecked);
        return;
    }
    let mut accepted: HashSet<String> = user.iter().map(|w| w.to_lowercase()).collect();
    accepted.extend(ignored.iter().cloned());
    let found = misspellings_for_layer_with(layer, &accepted, 0, Skip { all_caps: true, urls: true });
    let found = char_ranges(&layer.text, found.iter().map(|m| (m.misspelling.start, m.misspelling.end)));
    let unchecked = unchecked_languages(layer, Skip { all_caps: true, urls: true });
    let spell = &mut app.canvas_tools.type_tool.spell;
    spell.key = Some(key);
    spell.found = found;
    spell.unchecked = unchecked.clone();
    notice_unchecked(app, session, unchecked);
}

/// Byte ranges of `text`, in text order, as character ranges: one pass over the text for all of them.
fn char_ranges(text: &str, bytes: impl Iterator<Item = (usize, usize)>) -> Vec<[usize; 2]> {
    let (mut at, mut chars) = (0usize, 0usize);
    let mut to_chars = |byte: usize| {
        let byte = byte.min(text.len());
        if byte > at {
            chars += text.get(at..byte).map_or(0, |s| s.chars().count());
            at = byte;
        }
        chars
    };
    bytes.map(|(a, b)| [to_chars(a), to_chars(b)]).collect()
}

/// Names the languages of the edit that no dictionary checks, once per edit session and language.
fn notice_unchecked(app: &mut PhotocraftApp, session: &str, languages: Vec<String>) {
    let spell = &mut app.canvas_tools.type_tool.spell;
    if !spell.noticed.as_ref().is_some_and(|(s, _)| s.as_str() == session) {
        spell.noticed = Some((session.to_string(), Vec::new()));
    }
    let Some((_, seen)) = spell.noticed.as_mut() else { return };
    let new: Vec<String> = languages.into_iter().filter(|l| !seen.contains(l)).collect();
    if new.is_empty() {
        return;
    }
    seen.extend(new.iter().cloned());
    let id = crate::notices::post(app, UNCHECKED_TITLE, vec![UNCHECKED_LINE.to_owned()], crate::notices::Tone::Neutral, None);
    if let Some(notice) = app.ui.notices.iter_mut().find(|notice| notice.id == id) {
        notice.args = vec![("languages".to_owned(), new.join(", "))];
    }
}

/// A zigzag along the screen segment `p`–`q`, drawn with a line `width` points wide: it alternates between the two sides
/// of the segment, which itself lies below the text.
fn wave(p: egui::Pos2, q: egui::Pos2, width: f32) -> Vec<egui::Pos2> {
    let (amplitude, step) = (WAVE_AMPLITUDE * width, (WAVE_STEP * width).max(1.0));
    let along = q - p;
    let length = along.length();
    if !length.is_finite() || length < f32::EPSILON {
        return Vec::new();
    }
    let dir = along / length;
    let normal = egui::vec2(-dir.y, dir.x);
    let steps = (length / step).ceil().clamp(1.0, 4096.0) as usize;
    (0..=steps)
        .map(|i| {
            let side = if i % 2 == 0 { -amplitude } else { amplitude };
            p + along * (i as f32 / steps as f32) + normal * side
        })
        .collect()
}

fn color32(c: craft::theme::Rgba) -> egui::Color32 {
    let [r, g, b, a] = c.0;
    egui::Color32::from_rgba_unmultiplied(r, g, b, a)
}

/// Ignore All in the type edit menu: `word` is not underlined, nor offered spelling rows, for the rest of the run.
pub(crate) fn ignore_all(app: &mut PhotocraftApp, word: &str) {
    // The checker's own form: typographic apostrophes as `'`, no possessive ending, no outer quotes, lowercase.
    let word = word.replace(['\u{2019}', '\u{2018}', '\u{02BC}'], "'");
    let word = word.strip_suffix("'s").or_else(|| word.strip_suffix("'S")).filter(|w| !w.is_empty()).unwrap_or(&word);
    let word = word.trim_matches('\'').to_lowercase();
    if !word.is_empty() {
        app.canvas_tools.type_tool.spell.ignored.insert(word);
    }
}

/// The words underlined in the last pass, as character ranges `[start, end]` of the edited text: `ui.inspect`'s
/// `misspelledWords`, so an agent reads what the canvas shows. Empty without an edit or with the preference off.
pub(crate) fn marked_words(app: &PhotocraftApp) -> Vec<[usize; 2]> {
    let (Some(ed), Some(st)) = (app.ui.text_edit.as_ref(), app.session.active()) else { return Vec::new() };
    // The preference turned off since the last pass takes the underlines away at the next one.
    if !app.session.prefs().type_.check_spelling_as_you_type {
        return Vec::new();
    }
    let spell = &app.canvas_tools.type_tool.spell;
    // The ranges belong to the edit they were drawn for, not to a later one on another layer or document.
    if spell.marked_for.as_ref().is_some_and(|(doc, layer, session)| *doc == st.doc.id.0 && *layer == ed.layer && *session == ed.session) {
        spell.marked.clone()
    } else {
        Vec::new()
    }
}

/// The words Ignore All took this run, as `edit.checkSpelling`'s `ignore` takes them.
pub(crate) fn ignored_words(app: &PhotocraftApp) -> Vec<String> {
    app.canvas_tools.type_tool.spell.ignored.iter().cloned().collect()
}

#[cfg(test)]
#[path = "spell_underline_tests.rs"]
mod spell_underline_tests;
