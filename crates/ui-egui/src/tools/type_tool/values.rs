//! Values and edits of the type controls: the Character and Paragraph panels, the Type Options section and the
//! type bar share one conversion from the target's runs to control values and one mapping from a control's change
//! to the `type.*` commands.
//!
//! A pass applies only the edit events of its own input (the controls report only those), so a second pass in one
//! frame never applies an earlier pass's events again.

use craft::behavior::{CancelReason, EditEvent, Mixed, Preview};
use craft::font_manager::axes::{FontAxis, NamedInstance};
use craft::text::ui::DocUnit;
use craft::text::ui::character::{
    BaselinePosition, Caps, CharacterChange, CharacterRows, CharacterValues, FaceAxes, Kerning, Leading, ParagraphChange, ParagraphDirection, ParagraphValues,
    TextAlign,
};
use craft::text::ui::type_bar::TypeBarChange;
use craft::text::ui::type_options::{TextAntiAlias, TextOrientation};
use craft::ui::runtime::env::UnitKind;
use photocraft_doc::Document;
use photocraft_doc::text::{CharStyle, Digits, Kinsoku, ListMarker, Mojikumi, ParagraphStyle};
use photocraft_engine::type_cmds::touched_paragraph_styles;
use photocraft_engine::type_extra_cmds::{feature_on, feature_on_at};

use super::chosen_preset::{begin_gestures, finish_gestures, in_force, in_force_in};
use super::defaults::{
    apply, apply_to_paragraphs, default_styles, formatting_params, formatting_targets, open_color_picker, paragraph_formatting_params, shown_scale,
    style_for_family, target, target_doc, target_text,
};
use super::editing::name_edit_history;
use super::fonts;
use super::options_bar::{kerning_at, styles_at_in};
use super::panel::{OPENTYPE_BUTTONS, opentype_command, toggle_opentype};
use super::{LayerId, PhotocraftApp, byte_of, json, text_layer};
use crate::panels::type_panels_ui::style_options::{character_values as style_character_values, digit_name, paragraph_values as style_paragraph_values};

/// The unit the type controls show lengths in (Preferences ▸ Units & Rulers ▸ Type); pixels follow the document's
/// resolution. Values stay in PostScript points; shown and typed points are of the size Units & Rulers ▸ Point/Pica Size
/// sets, which the root env carries (#26009).
pub(crate) fn doc_unit(app: &PhotocraftApp) -> DocUnit {
    let dpi = app.session.active().map_or(72.0, |d| d.doc.resolution_dpi.max(1.0));
    let kind = match app.session.prefs().units_and_rulers.type_units {
        photocraft_engine::prefs::TypeUnit::Points => UnitKind::Points,
        photocraft_engine::prefs::TypeUnit::Pixels => UnitKind::Pixels,
        photocraft_engine::prefs::TypeUnit::Millimeters => UnitKind::Millimetres,
    };
    DocUnit::new(kind, f64::from(dpi)).stored_points(photocraft_engine::prefs::PointSize::PostScript.per_inch())
}

/// The Character controls' rows: the default set with Superscript and Subscript, which set the engine's `baseline`. The
/// Character panel (`panel`) has the Tsume row too while Type › Language Options is on East Asian Features (#32330).
pub(crate) fn character_rows(app: &PhotocraftApp, panel: bool) -> CharacterRows {
    let rows = CharacterRows::default() | CharacterRows::SUPERSCRIPT;
    rows.with(CharacterRows::TSUME, panel && app.ui.view.language_features == "eastAsianFeatures")
}

/// Whether the Character panel's text is being edited (#17961): `true` with a caret or a range in a type layer's text,
/// `false` while type layers are only selected (the kerning list greys its numbers then), `None` with no type target,
/// where the panel edits the next layer's defaults and every row stays as it was.
pub(crate) fn editing_text(app: &PhotocraftApp) -> Option<bool> {
    if app.ui.text_edit.is_some() {
        return Some(true);
    }
    target(app).map(|_| false)
}

/// A value that is `None` where the selection mixes.
pub(crate) fn shown<T>(value: Option<T>) -> Mixed<T> {
    value.map_or(Mixed::Mixed, Mixed::Same)
}

/// The runs of `lens_and_styles` that overlap bytes `a..b`.
fn covering<S>(runs: impl Iterator<Item = (usize, S)>, a: usize, b: usize) -> Vec<S> {
    let mut at = 0;
    let mut out = Vec::new();
    for (len, style) in runs {
        if at < b && at + len > a {
            out.push(style);
        }
        at += len;
    }
    out
}

/// The character and paragraph styles the controls describe: the selected characters, the caret's style, every run
/// of the selected type layers, else the tool defaults. A preset chosen since the layers were selected shows the tool
/// defaults too (#31404). Neither list is empty.
fn target_styles(app: &PhotocraftApp) -> (Vec<CharStyle>, Vec<ParagraphStyle>) {
    target_styles_in(app, None)
}

/// [`target_styles`] with the target's layers read from `preview`, a preview of the target's document, when there is one.
fn target_styles_in(app: &PhotocraftApp, preview: Option<&Document>) -> (Vec<CharStyle>, Vec<ParagraphStyle>) {
    let (chars, paras, _) = runs_at_target(app, preview).unwrap_or_else(|| new_type_styles(app, default_styles(app)));
    (chars, paras)
}

/// The styles of the targeted paragraphs, never empty (see [`target_styles`]).
pub(super) fn target_paragraphs(app: &PhotocraftApp) -> Vec<ParagraphStyle> {
    target_styles(app).1
}

/// The target's character and paragraph styles, and whether the first vertical type among them turns its roman text
/// along the column, as the reference reads a mixed target; `None` where only horizontal type is targeted. Of selected type layers, only the vertical ones count.
type TargetStyles = (Vec<CharStyle>, Vec<ParagraphStyle>, Option<bool>);

/// What the controls describe without a target, or with a preset in force: the next type layer, from the tool defaults `(c, p)`.
fn new_type_styles(app: &PhotocraftApp, (mut c, p): (CharStyle, ParagraphStyle)) -> TargetStyles {
    if let Some(size) = super::options_bar::new_type_size(app) {
        c.size_pt = size;
    }
    // A preset in force describes the style, but the row still acts on any selected vertical layer.
    let targets = super::defaults::formatting_targets(app);
    let vertical = targets.is_empty() || targets.iter().any(|(t, _)| t.orientation == photocraft_doc::text::Orientation::Vertical);
    let roman = vertical.then_some(c.rotate_roman);
    (vec![c], vec![p], roman)
}

/// Whether the first of `chars` turns its roman text, for a target of one orientation; `None` for horizontal type.
fn roman_at_target(app: &PhotocraftApp, chars: &[CharStyle]) -> Option<bool> {
    target_text(app).is_none_or(|t| t.orientation == photocraft_doc::text::Orientation::Vertical).then(|| chars.first().is_some_and(|style| style.rotate_roman))
}

/// The styles of the target; `None` without one, and while a chosen preset describes the next text instead (#31404).
fn runs_at_target(app: &PhotocraftApp, preview: Option<&Document>) -> Option<TargetStyles> {
    if in_force_in(app, preview) {
        return None;
    }
    let (layer, range) = target(app)?;
    let st = target_doc(app)?;
    let preview = preview.filter(|doc| doc.id == st.doc.id);
    let doc = preview.unwrap_or(&st.doc);
    if app.ui.text_edit.is_some() {
        if let Some([a, b]) = range {
            let t = text_layer(doc, LayerId(layer))?;
            let (a, b) = (byte_of(&t.text, a), byte_of(&t.text, b));
            let chars = covering(t.char_runs().into_iter().map(|r| (r.len, r.style)), a, b);
            // Every run of the paragraphs the selection touches, as `type.setStyle` changes them, also the empty paragraph
            // after a trailing line break that the whole text reaches.
            let paras = touched_paragraph_styles(t, a, b);
            let roman = roman_at_target(app, &chars);
            return (!chars.is_empty() && !paras.is_empty()).then_some((chars, paras, roman));
        }
        let (mut c, p) = styles_at_in(doc, app)?;
        // A preview shows what OK leaves. OK edits the document, which ends the pending typing style as a whole.
        if preview.is_none() {
            super::insertion_style::shown(app, &mut c);
        }
        // A caret reaches every run of its paragraph.
        let paras = match (app.ui.text_edit.as_ref(), text_layer(doc, LayerId(layer))) {
            (Some(ed), Some(t)) => touched_paragraph_styles(t, byte_of(&t.text, ed.caret), byte_of(&t.text, ed.caret)),
            _ => Vec::new(),
        };
        let p = if paras.is_empty() { vec![p] } else { paras };
        // At a caret the kerning is the pair before it.
        if let Some((mode, kern)) = kerning_at(app, doc) {
            c.kerning = mode;
            c.kern = kern;
        }
        let roman = roman_at_target(app, std::slice::from_ref(&c));
        return Some((vec![c], p, roman));
    }
    let texts: Vec<_> = st.selected_layers().iter().copied().filter_map(|id| text_layer(doc, id)).collect();
    if texts.is_empty() {
        let (c, p) = styles_at_in(doc, app)?;
        let roman = roman_at_target(app, std::slice::from_ref(&c));
        return Some((vec![c], vec![p], roman));
    }
    let mut chars: Vec<CharStyle> = Vec::new();
    let mut roman = None;
    for t in &texts {
        let runs = t.char_runs();
        if roman.is_none() && t.orientation == photocraft_doc::text::Orientation::Vertical {
            roman = runs.first().map(|r| r.style.rotate_roman);
        }
        chars.extend(runs.into_iter().map(|r| r.style));
    }
    let paras: Vec<ParagraphStyle> = texts.iter().flat_map(|t| t.paragraph_runs().into_iter().map(|r| r.style)).collect();
    (!chars.is_empty() && !paras.is_empty()).then_some((chars, paras, roman))
}

/// The Character panel's Digits choices: the engine's `digits` name of each style and its label.
pub(crate) fn digit_entries() -> Vec<(String, String)> {
    [
        (Digits::AsTyped, tl!("As Typed")),
        (Digits::Western, tl!("Western")),
        (Digits::Contextual, tl!("Contextual")),
        (Digits::Devanagari, tl!("Devanagari")),
        (Digits::Bengali, tl!("Bengali")),
        (Digits::Gurmukhi, tl!("Gurmukhi")),
        (Digits::Gujarati, tl!("Gujarati")),
        (Digits::Odia, tl!("Odia")),
        (Digits::Tamil, tl!("Tamil")),
        (Digits::Telugu, tl!("Telugu")),
        (Digits::Kannada, tl!("Kannada")),
        (Digits::Malayalam, tl!("Malayalam")),
        (Digits::ArabicIndic, tl!("Arabic-Indic")),
        (Digits::Persian, tl!("Persian")),
    ]
    .into_iter()
    .map(|(d, label)| (digit_name(d).to_string(), label.to_string()))
    .collect()
}

/// The Character panel's languages, 59 as in the reference application (#20244): the BCP 47 tag the type command's
/// `language` key takes and the language's name in the interface language. A language with several variants lists
/// first the one new text takes when the interface is in that language ([`locale_language`]).
fn languages() -> [(&'static str, &'static str); 59] {
    [
        ("ar", tl!("Arabic")),
        ("bg", tl!("Bulgarian")),
        ("bn", tl!("Bengali")),
        ("ca", tl!("Catalan")),
        ("cs", tl!("Czech")),
        ("da", tl!("Danish")),
        ("de-DE", tl!("German")),
        ("de-1901", tl!("German (Traditional Spelling)")),
        ("de-CH", tl!("German (Switzerland)")),
        ("de-CH-1901", tl!("German (Switzerland, Traditional Spelling)")),
        ("el", tl!("Greek")),
        ("en-US", tl!("English (US)")),
        ("en-GB", tl!("English (UK)")),
        ("en-CA", tl!("English (Canada)")),
        ("es", tl!("Spanish")),
        ("et", tl!("Estonian")),
        ("fa", tl!("Persian")),
        ("fi", tl!("Finnish")),
        ("fr", tl!("French")),
        ("fr-CA", tl!("French (Canada)")),
        ("gu", tl!("Gujarati")),
        ("he", tl!("Hebrew")),
        ("hi", tl!("Hindi")),
        ("hr", tl!("Croatian")),
        ("hu", tl!("Hungarian")),
        ("id", tl!("Indonesian")),
        ("is", tl!("Icelandic")),
        ("it", tl!("Italian")),
        ("ja", tl!("Japanese")),
        ("ka", tl!("Georgian")),
        ("kn", tl!("Kannada")),
        ("ko", tl!("Korean")),
        ("lt", tl!("Lithuanian")),
        ("lv", tl!("Latvian")),
        ("ml", tl!("Malayalam")),
        ("mr", tl!("Marathi")),
        ("nb", tl!("Norwegian (Bokmål)")),
        ("nn", tl!("Norwegian (Nynorsk)")),
        ("nl", tl!("Dutch")),
        ("or", tl!("Odia")),
        ("pa", tl!("Punjabi")),
        ("pl", tl!("Polish")),
        ("pt-BR", tl!("Portuguese (Brazil)")),
        ("pt-PT", tl!("Portuguese (Portugal)")),
        ("ro", tl!("Romanian")),
        ("ru", tl!("Russian")),
        ("sk", tl!("Slovak")),
        ("sl", tl!("Slovenian")),
        ("sr", tl!("Serbian")),
        ("sv", tl!("Swedish")),
        ("ta", tl!("Tamil")),
        ("te", tl!("Telugu")),
        ("th", tl!("Thai")),
        ("tr", tl!("Turkish")),
        ("uk", tl!("Ukrainian")),
        ("ur", tl!("Urdu")),
        ("vi", tl!("Vietnamese")),
        ("zh-Hans", tl!("Chinese (Simplified)")),
        ("zh-Hant", tl!("Chinese (Traditional)")),
    ]
}

/// The Character panel's Language choices: [`languages`] as `(tag, name)` pairs, in alphabetical order of the name.
pub(crate) fn language_entries() -> Vec<(String, String)> {
    let mut entries: Vec<(String, String)> = languages().into_iter().map(|(tag, name)| (tag.to_string(), name.to_string())).collect();
    entries.sort_by_cached_key(|(_, name)| name.to_lowercase());
    entries
}

/// [`character_values`], with the state of the Character panel menu's Standard Vertical Roman Alignment (#16375) from
/// the same styles ([`RomanAlignment`]).
/// The menu shows no font, and its states are read every frame from the first one on, so without a target the font is
/// not looked up: that alone would build the text engine.
pub(crate) fn character_values_and_roman(app: &PhotocraftApp) -> (CharacterValues, RomanAlignment) {
    let (chars, turned) = menu_styles(app);
    let missing = fonts_missing(app, None, &chars);
    let mut values = shown_character_values(app, None, &chars, missing);
    show_layer_toggles(app, None, &chars, &mut values);
    (values, RomanAlignment::of(&chars, turned))
}

/// Standard Vertical Roman Alignment, as the Character panel's menu and Type › Language Options both show it: `upright`
/// is its check, `vertical` that vertical type (or, with no type layer, the next type) can take it. Among selected
/// layers only the vertical ones count; with horizontal type alone its own first characters do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RomanAlignment {
    pub(super) vertical: bool,
    pub(super) upright: bool,
}

impl RomanAlignment {
    fn of(chars: &[CharStyle], turned: Option<bool>) -> RomanAlignment {
        let upright = !turned.unwrap_or_else(|| chars.first().is_some_and(|c| c.rotate_roman));
        RomanAlignment { vertical: turned.is_some(), upright }
    }
}

/// The character styles a menu's marks describe, and whether the first vertical type among them is turned. No font is looked up.
fn menu_styles(app: &PhotocraftApp) -> (Vec<CharStyle>, Option<bool>) {
    let (chars, _, turned) = runs_at_target(app, None).unwrap_or_else(|| new_type_styles(app, super::defaults::default_styles_font_as_named(app)));
    (chars, turned)
}

/// The digit style and roman alignment Type › Language Options shows: the digits of the first characters described.
pub(super) fn language_marks(app: &PhotocraftApp) -> (Digits, RomanAlignment) {
    let (chars, turned) = menu_styles(app);
    (chars.first().map_or(Digits::AsTyped, |c| c.digits), RomanAlignment::of(&chars, turned))
}

/// The language new text takes when the interface is in `code` (an `interface.language` code such as `en`, `pt-br` or
/// `sr-latn`): the listed tag equal to it, else the first listed variant of its language (`en` reads `en-US`).
/// `None` for a language the list does not have.
pub(super) fn locale_language(code: &str) -> Option<&'static str> {
    fn primary(tag: &str) -> &str {
        tag.split('-').next().unwrap_or(tag)
    }
    let tags = languages().map(|(tag, _)| tag);
    tags.iter().find(|tag| tag.eq_ignore_ascii_case(code)).or_else(|| tags.iter().find(|tag| primary(tag).eq_ignore_ascii_case(primary(code)))).copied()
}

/// The character values at the target: equal values shown, differing ones mixed. Sizes show as the layer appears
/// (a 12 pt layer scaled 200 % reads 24 pt).
///
/// Several selected type layers whose font styles differ show a blank family, as the reference application does, also
/// where they share one family (#17900). One layer with several styles keeps its family, as do layers that differ
/// only in size (not measured).
pub(crate) fn character_values(app: &PhotocraftApp) -> CharacterValues {
    character_values_in(app, None)
}

/// [`character_values`] with the target's layers read from `preview`, a preview of the target's document, when there is
/// one.
pub(super) fn character_values_in(app: &PhotocraftApp, preview: Option<&Document>) -> CharacterValues {
    let (chars, _) = target_styles_in(app, preview);
    let missing = fonts_missing(app, preview, &chars);
    let mut v = shown_character_values(app, preview, &chars, missing);
    show_layer_toggles(app, preview, &chars, &mut v);
    if v.style.is_none() && several_type_layers(app, preview) {
        v.family = None;
    }
    v
}

/// Present the measured layer-selection toggles in the Character controls, the layers read from `preview` when there is
/// one.
fn show_layer_toggles(app: &PhotocraftApp, preview: Option<&Document>, chars: &[CharStyle], values: &mut CharacterValues) {
    if !several_type_layers(app, preview) {
        return;
    }
    values.faux_bold = Some(chars.iter().any(|c| c.faux_bold));
    values.faux_italic = Some(chars.iter().any(|c| c.faux_italic));
    values.underline = Some(chars.iter().any(|c| c.underline));
    if layer_caps_in(app, preview).is_some_and(|(caps, _)| caps == Caps::AllCaps) {
        values.caps = Some(Caps::AllCaps);
    }
}

/// Outside a text edit, more than one type layer of the active document is selected: the controls then describe all
/// their runs together. `preview` is a preview of the target's document that the controls describe instead.
fn several_type_layers(app: &PhotocraftApp, preview: Option<&Document>) -> bool {
    app.ui.text_edit.is_none()
        && !in_force_in(app, preview)
        && app.session.active().is_some_and(|st| st.selected_layers().iter().filter(|id| text_layer(&st.doc, **id).is_some()).nth(1).is_some())
}

/// [`shown_scale`] as the target would read with an open, changed box over several layers applied: the length of the
/// vertical axis of the box's map times the layer's transform. Two 60 pt type layers whose box is skewed by 23.26
/// degrees read 65.31 pt, as in the reference application (#25390). It follows the box however it changed, by a handle
/// or by the options bar's fields, in every mode (#26497): two 40 pt layers in Free Transform read 46.19 pt with an H
/// skew of 30 degrees typed in, 92.38 pt with W and H at 200% as well, and the same with a 30 degree angle and a V skew
/// of 20 degrees added, as the reference application reads them. A Skew corner on type slides its whole edge, so a
/// corner and an edge skew leave the same box and read alike. `None` with no such box, for a target the box does not
/// move, for one layer's box (not measured) and for a box that is not a parallelogram map of the layers' frame (warp,
/// distort, perspective, a placed object, a selection, mask, channel or path).
fn shown_scale_in_box(app: &PhotocraftApp) -> Option<f32> {
    let t = app.ui.transform.as_ref()?;
    if t.layers.len() < 2 || t.selection || t.target.is_some() || t.path.is_some() || t.placed.is_some() || t.session.warp().is_some() {
        return None;
    }
    if t.untouched() {
        return None;
    }
    let (id, _) = target(app)?;
    if !t.layers.contains(&id) {
        return None;
    }
    let layer = text_layer(&app.session.active()?.doc, LayerId(id))?;
    let (r, [a, b, opposite, d]) = (t.session.rect(), t.session.quad());
    let (w, h) = (r.x1 - r.x0, r.y1 - r.y0);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    // A distorted or perspective box has no single map of the layers: they read as today.
    let slack = 1e-4 * w.max(h);
    if (a.x + opposite.x - b.x - d.x).abs() > slack || (a.y + opposite.y - b.y - d.y).abs() > slack {
        return None;
    }
    // The box's map, from the corners at the top left, top right and bottom left: where it sends a unit step across
    // and a unit step down.
    let (across, down) = (((b.x - a.x) / w, (b.y - a.y) / w), ((d.x - a.x) / h, (d.y - a.y) / h));
    let [_, _, c, e, _, _] = layer.transform.m;
    let k = (across.0 * c + down.0 * e).hypot(across.1 * c + down.1 * e) as f32;
    (k.is_finite() && k > 1e-3).then_some(k)
}

/// [`shown_scale_in_box`], for the versions of the panels that show the size: a box changed by the options bar's fields
/// or by a drag changes it without a command or a document edit (#26497).
pub(crate) fn box_size_key(app: &PhotocraftApp) -> Option<u32> {
    shown_scale_in_box(app).map(f32::to_bits)
}

fn shown_character_values(app: &PhotocraftApp, preview: Option<&Document>, chars: &[CharStyle], missing: bool) -> CharacterValues {
    let mut values = chars.iter().map(|style| {
        let mut v = style_character_values(style);
        // A run with no language reads as an unlisted tag, so the Language select shows its blank face rather than
        // `Mixed`, and mixes only where the runs' languages differ.
        v.language.get_or_insert_with(String::new);
        v
    });
    let first = values.next().unwrap_or_default();
    let mut v = values.fold(first, |a, b| a.mixed_with(&b));
    // Each button shows what its Type › OpenType row shows, also where the runs differ. In a text edit that is the first
    // of `chars`, at a caret the caret's style as in the other controls; without a layer it is new type's.
    let in_force = in_force_in(app, preview);
    let as_rows = app.ui.text_edit.is_none() && !in_force;
    // The menu reads the document; over a preview the same run, the target layer's first, is read from the preview.
    let previewed = preview.filter(|doc| target_doc(app).is_some_and(|st| st.doc.id == doc.id));
    let previewed = previewed.and_then(|doc| target(app).and_then(|(id, _)| text_layer(doc, LayerId(id))));
    let row = |tag: &str, id: &str| match previewed {
        _ if !as_rows => None,
        Some(t) => Some(feature_on_at(t, 0, tag)),
        None => crate::view_cmds::checked(app, id),
    };
    let in_style = |tag: &str| chars.first().is_some_and(|style| feature_on(style, tag));
    v.opentype = OPENTYPE_BUTTONS.iter().filter(|&&(tag, id, _)| row(tag, id).unwrap_or_else(|| in_style(tag))).map(|&(tag, _, _)| tag).collect();
    // The tool defaults have no layer transform.
    let k = if in_force { 1.0 } else { shown_scale(app) };
    // While a box over several layers is open, the size follows it (#25390); the leading was not measured there.
    let size_k = shown_scale_in_box(app).filter(|_| !in_force).unwrap_or(k);
    v.size = v.size.map(|s| s * size_k);
    v.leading = v.leading.map(|l| match l {
        Leading::Fixed(p) => Leading::Fixed(p * k),
        other => other,
    });
    if missing {
        v.family = v.family.map(bracketed);
        v.style = v.style.map(bracketed);
    }
    v
}

/// The values the options bar shows: the runs' values folded as for [`character_values`] (the family kept), with the style of the target's first run where the runs'
/// styles differ (the family field stays blank for mixed families), as Photoshop's bar names the layer by its first run.
pub(crate) fn bar_character_values(app: &PhotocraftApp) -> CharacterValues {
    let (chars, _) = target_styles(app);
    let missing = fonts_missing(app, None, &chars);
    let mut v = shown_character_values(app, None, &chars, missing);
    if v.style.is_none()
        && let Some(first) = chars.first()
    {
        v.style = style_character_values(first).style.map(|s| if missing { bracketed(s) } else { s });
    }
    v
}

/// Every character style at the target is in a font the font database cannot supply: the family and style then show
/// in square brackets, as the reference application marks a missing font. A selection that mixes missing and
/// installed fonts keeps the plain names (not measured), as do the tool defaults and the wait for the font scan.
///
/// Read every frame, so it never waits for the shared text engine: while a background job sets type with it (the
/// Free Transform box's sharpened type, #25135), the answer last read for the same styles and fonts stands. A preview's
/// answer is kept beside the document's: both are read in one frame.
fn fonts_missing(app: &PhotocraftApp, preview: Option<&Document>, chars: &[CharStyle]) -> bool {
    /// The font generation, the styles asked about and the answer.
    type Answer = (u64, Vec<CharStyle>, bool);
    thread_local! {
        static LAST: std::cell::RefCell<[Option<Answer>; 2]> = const { std::cell::RefCell::new([None, None]) };
    }
    if target(app).is_none() || in_force_in(app, preview) {
        return false;
    }
    let at = usize::from(preview.is_some());
    let Some(engine) = photocraft_text::try_shared() else { return false };
    let generation = photocraft_text::fonts::shared_generation();
    let mut engine = match engine.try_lock() {
        Ok(engine) => engine,
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => {
            return LAST.with_borrow(|last| last.iter().flatten().any(|(g, styles, missing)| *g == generation && styles == chars && *missing));
        }
    };
    let missing = chars.iter().all(|c| photocraft_engine::type_extra_cmds::style_font_missing(&mut engine.fonts, c));
    LAST.with_borrow_mut(|last| last[at] = Some((generation, chars.to_vec(), missing)));
    missing
}

/// A missing font's family or style name as the type controls show it.
fn bracketed(name: String) -> String {
    format!("[{name}]")
}

/// The paragraph values at the target: equal values shown, differing ones mixed.
pub(crate) fn paragraph_values(app: &PhotocraftApp) -> ParagraphValues {
    let (_, paras) = target_styles(app);
    let mut values = paras.iter().map(style_paragraph_values);
    let first = values.next().unwrap_or_default();
    values.fold(first, |a, b| a.mixed_with(&b))
}

/// In the Paragraph panel, mixed alignment across layers shows the first paragraph of the bottommost selected type layer.
pub(super) fn paragraph_panel_values(app: &PhotocraftApp) -> ParagraphValues {
    let mut values = paragraph_values(app);
    if values.align.is_none()
        && app.ui.text_edit.is_none()
        && !in_force(app)
        && let Some(st) = app.session.active()
    {
        // The normalized selection is already ordered from bottom to top.
        let mut texts = st.selected_layers().iter().filter_map(|&id| text_layer(&st.doc, id));
        if let (Some(bottom), Some(_)) = (texts.next(), texts.next())
            && let Some(first) = bottom.paragraph_runs().first()
        {
            values.align = style_paragraph_values(&first.style).align;
        }
    }
    values
}

/// The kinsoku and mojikumi sets of the targeted paragraphs, mixed where they differ (#31542).
pub(super) fn kinsoku_mojikumi(app: &PhotocraftApp) -> (Mixed<Kinsoku>, Mixed<Mojikumi>) {
    let (_, paras) = target_styles(app);
    let Some(first) = paras.first() else { return (Mixed::Mixed, Mixed::Mixed) };
    (
        shown(paras.iter().all(|p| p.kinsoku == first.kinsoku).then(|| first.kinsoku.clone())),
        shown(paras.iter().all(|p| p.mojikumi == first.mojikumi).then(|| first.mojikumi.clone())),
    )
}

/// The kind of list a Paragraph panel list button stands for (#26175).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ListKind {
    Bulleted,
    Numbered,
}

/// The list the Paragraph panel shows pressed: the kind every targeted paragraph has, else none. Selected type layers
/// show the bottommost one's paragraphs, as the reference application does (a bulleted bottom layer under an unlisted
/// one shows Bulleted pressed, the other way round nothing); an edit shows the paragraphs its selection touches.
pub(super) fn paragraph_panel_list(app: &PhotocraftApp) -> Option<ListKind> {
    let (_, mut paras) = target_styles(app);
    if app.ui.text_edit.is_none()
        && !in_force(app)
        && let Some(st) = app.session.active()
        // The normalized selection is already ordered from bottom to top.
        && let Some(bottom) = st.selected_layers().iter().find_map(|&id| text_layer(&st.doc, id))
    {
        paras = bottom.paragraph_runs().into_iter().map(|r| r.style).collect();
    }
    let kind = |p: &ParagraphStyle| {
        p.list.as_ref().map(|l| match l.marker {
            ListMarker::Bullet { .. } => ListKind::Bulleted,
            ListMarker::Numbered { .. } => ListKind::Numbered,
        })
    };
    let first = kind(paras.first()?);
    paras.iter().all(|p| kind(p) == first).then_some(first).flatten()
}

/// Use the Paragraph panel's bottommost alignment only for measured ordinary layer selections.
pub(super) fn bar_paragraph_values(app: &PhotocraftApp) -> ParagraphValues {
    if ordinary_layer_selection(app, None) { paragraph_panel_values(app) } else { paragraph_values(app) }
}

/// Any of the formatted text is point text (no box): justification has no line width to fill.
pub(crate) fn point_text(app: &PhotocraftApp) -> bool {
    let Some(p) = formatting_params(app) else { return false };
    let layers: Vec<u64> = match p.get("layers").and_then(serde_json::Value::as_array) {
        Some(ids) => ids.iter().filter_map(serde_json::Value::as_u64).collect(),
        None => p.get("layer").and_then(serde_json::Value::as_u64).into_iter().collect(),
    };
    layers.into_iter().any(|layer| {
        let shape = app.session.active().and_then(|s| text_layer(&s.doc, LayerId(layer)).map(|t| t.shape.clone()));
        !matches!(shape, Some(photocraft_doc::text::TextShape::Box { .. } | photocraft_doc::text::TextShape::Area { .. }))
    })
}

/// The target's orientation, else the tool's. The Horizontal Type Mask tool is horizontal over a selected type layer,
/// but shows the text it edits as it runs, so the orientation button can turn a mask back (#34015).
pub(crate) fn orientation(app: &PhotocraftApp) -> TextOrientation {
    let tool_decides = app.ui.tool == crate::state::Tool::HorizontalTypeMask && app.ui.text_edit.is_none();
    let vertical = match target_text(app).filter(|_| !tool_decides) {
        Some(t) => t.orientation == photocraft_doc::text::Orientation::Vertical,
        None => app.ui.tool.is_vertical_type(),
    };
    if vertical { TextOrientation::Vertical } else { TextOrientation::Horizontal }
}

/// The `type.antiAlias.<id>` suffix of a method; a method the app has no command for gives `None`.
fn aa_id(aa: TextAntiAlias) -> Option<&'static str> {
    Some(match aa {
        TextAntiAlias::None => "none",
        TextAntiAlias::Sharp => "sharp",
        TextAntiAlias::Crisp => "crisp",
        TextAntiAlias::Strong => "strong",
        TextAntiAlias::Smooth => "smooth",
        TextAntiAlias::WindowsLcd => "windowsLcd",
        TextAntiAlias::Windows => "windows",
        _ => return None,
    })
}

/// The anti-aliasing methods whose `type.antiAlias.<id>` command exists, in menu order.
pub(crate) fn anti_alias_methods() -> Vec<TextAntiAlias> {
    TextAntiAlias::ALL
        .into_iter()
        .filter(|aa| aa_id(*aa).is_some_and(|id| photocraft_engine::commands::find(&format!("type.antiAlias.{id}")).is_some()))
        .collect()
}

/// The measured layer-selection behavior applies to ordinary type, excluding paths and warps.
fn ordinary_layer_selection(app: &PhotocraftApp, preview: Option<&Document>) -> bool {
    several_type_layers(app, preview)
        && super::defaults::formatting_targets(app).iter().all(|(t, _)| !matches!(t.shape, photocraft_doc::text::TextShape::Path { .. }) && t.warp.is_none())
}

/// Caps of the bottommost selected type layer's first run, and whether selected layers mix caps
/// across any effective character run. Text edits keep their existing run-based display and toggle behavior.
pub(super) fn layer_caps(app: &PhotocraftApp) -> Option<(Caps, bool)> {
    layer_caps_in(app, None)
}

/// [`layer_caps`] with the selected layers read from `preview`, a preview of the active document, when there is one.
fn layer_caps_in(app: &PhotocraftApp, preview: Option<&Document>) -> Option<(Caps, bool)> {
    if !ordinary_layer_selection(app, preview) {
        return None;
    }
    let st = app.session.active()?;
    let doc = preview.filter(|doc| doc.id == st.doc.id).unwrap_or(&st.doc);
    let mut caps = st.selected_layers().iter().filter_map(|&id| text_layer(doc, id)).flat_map(|t| t.char_runs()).map(|run| run.style.caps);
    let first = caps.next()?;
    let shown = match first {
        photocraft_doc::text::Caps::Normal => Caps::Normal,
        photocraft_doc::text::Caps::SmallCaps => Caps::SmallCaps,
        photocraft_doc::text::Caps::AllCaps => Caps::AllCaps,
    };
    Some((shown, caps.any(|value| value != first)))
}

/// Whether `preview` has the Japanese OpenType toggle `tag` (Kana, Roman Italics) on in the run the Type menu's
/// checkmark reads: the first Japanese run, in target order, of what the toggle would write. `None` when `preview` is not
/// of the target's document; `Some(false)` when that holds no Japanese run.
pub(super) fn japanese_toggle_in(app: &PhotocraftApp, preview: Option<&Document>, tag: &str) -> Option<bool> {
    let doc = preview.filter(|doc| target_doc(app).is_some_and(|st| st.doc.id == doc.id))?;
    let range = target(app).and_then(|(_, range)| range);
    // The layers `formatting_params` names, in its order.
    let layers = match &app.ui.text_edit {
        Some(ed) => vec![LayerId(ed.layer)],
        None => app.session.active().map_or_else(Vec::new, |st| st.selected_layers().to_vec()),
    };
    let on = layers.into_iter().filter_map(|id| text_layer(doc, id)).find_map(|t| {
        let [a, b] = range.unwrap_or([0, t.text.chars().count()]);
        photocraft_engine::type_extra_cmds::japanese_feature_state(t, a, b, tag)
    });
    Some(on.unwrap_or(false))
}

/// The bottommost selected type layer's anti-aliasing method for an ordinary multi-layer selection.
/// Otherwise use the target text layer. Use the tool default when the relevant layer is unavailable.
pub(crate) fn anti_alias(app: &PhotocraftApp) -> Option<TextAntiAlias> {
    let bottom = if ordinary_layer_selection(app, None) { super::defaults::formatting_targets(app).first().map(|(t, _)| *t) } else { target_text(app) };
    let name = match bottom.filter(|_| !in_force(app)) {
        Some(t) => photocraft_engine::type_extra_cmds::aa_name(t.antialias).to_string(),
        None => app.ui.tool_options.type_aa.clone(),
    };
    TextAntiAlias::ALL.into_iter().find(|aa| aa_id(*aa) == Some(name.as_str()))
}

/// The style names of the target's family; none while the font scan runs. A missing font has no styles of its own:
/// the bracketed style is the one entry, so the style field shows it.
pub(crate) fn style_names(app: &PhotocraftApp, values: &CharacterValues) -> Vec<String> {
    style_names_in(app, None, values)
}

/// [`style_names`] with the target's layers read from `preview`, a preview of the target's document, when there is one.
pub(super) fn style_names_in(app: &PhotocraftApp, preview: Option<&Document>, values: &CharacterValues) -> Vec<String> {
    if photocraft_text::try_shared().is_none() {
        return Vec::new();
    }
    let (chars, _) = target_styles_in(app, preview);
    if fonts_missing(app, preview, &chars) {
        return values.style.clone().into_iter().collect();
    }
    let family = values.family.clone().or_else(|| chars.first().map(|c| c.font_family.clone())).unwrap_or_default();
    fonts::styles(&family)
}

/// The variable-font axes and named instances of the target's face, cloned from the font engine.
pub(crate) struct TargetFace {
    axes: Vec<FontAxis>,
    instances: Vec<NamedInstance>,
    weight: Option<f32>,
    italic: bool,
}

impl TargetFace {
    /// The face as the Character controls take it.
    pub(crate) fn view(&self) -> FaceAxes<'_> {
        FaceAxes::new(&self.axes, &self.instances).weight(self.weight).italic(self.italic)
    }
}

/// The face of the target's family, `None` while the selection mixes families, the font scan runs, a job holds the
/// font engine or the face has no axes. The target's layers are read from `preview`, a preview of the target's document,
/// when there is one.
pub(crate) fn face_axes(app: &PhotocraftApp, preview: Option<&Document>) -> Option<TargetFace> {
    let (chars, _) = target_styles_in(app, preview);
    let first = chars.first()?;
    if chars.iter().any(|c| c.font_family != first.font_family) {
        return None;
    }
    let faces = fonts::faces_unless_busy(&first.font_family)?;
    let face = faces.iter().find(|f| f.italic == first.italic && !f.font_axes.is_empty()).or_else(|| faces.iter().find(|f| !f.font_axes.is_empty()))?;
    Some(TargetFace { axes: face.font_axes.clone(), instances: face.instances.clone(), weight: Some(f32::from(first.weight)), italic: first.italic })
}

/// What one change does.
enum Step {
    /// `type.setStyle` properties, or the tool defaults without a target.
    Style(serde_json::Value),
    /// A kerning value (`"metrics"`, `"optical"` or a number).
    Kerning(serde_json::Value),
    /// An OpenType feature switched on or off.
    OpenType { tag: &'static str, on: bool },
    /// A `type.antiAlias.*` or `type.orientation.*` command on the formatting scope.
    Command(String),
}

type Pending = (Step, Option<String>);

/// The value an event applies: a proposed or final value, or the value a cancelled gesture returns to.
fn applied<T: Clone>(event: &EditEvent<T>) -> Option<T> {
    match event {
        EditEvent::Update { value, .. } => Some(value.clone()),
        EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } => Some(after.clone()),
        EditEvent::Cancel { before: Some(Mixed::Same(value)), .. } => Some(value.clone()),
        _ => None,
    }
}

fn only_key(props: &serde_json::Value, key: &str) -> bool {
    props.as_object().is_some_and(|o| o.len() == 1 && o.contains_key(key))
}

/// Queues a step. A family and the style after it, both single steps, become one `{font, fontStyle}` call.
fn queue(pending: &mut Vec<Pending>, step: Step, key: Option<String>) {
    if key.is_none()
        && let Step::Style(next) = &step
        && only_key(next, "fontStyle")
        && let Some((Step::Style(last), None)) = pending.last_mut()
        && only_key(last, "font")
    {
        last["fontStyle"] = next["fontStyle"].clone();
        return;
    }
    pending.push((step, key));
}

fn collect<T: Clone>(pending: &mut Vec<Pending>, events: &[EditEvent<T>], step: impl Fn(&T) -> Option<Step>) {
    for event in events {
        if let Some(change) = applied(event)
            && let Some(step) = step(&change)
        {
            queue(pending, step, crate::history_keys::coalesce("type", event));
        }
    }
}

fn character_step(change: &CharacterChange) -> Option<Step> {
    let props = match change {
        CharacterChange::Family(f) => json!({"font": f}),
        CharacterChange::Style(s) => json!({"fontStyle": s}),
        CharacterChange::Size(v) => json!({"size": v, "metricsAsShown": true}),
        CharacterChange::Leading(Leading::Fixed(v)) => json!({"leading": v, "metricsAsShown": true}),
        CharacterChange::Leading(_) => json!({"leading": "auto"}),
        CharacterChange::Kerning(k) => {
            return Some(Step::Kerning(match k {
                Kerning::Metrics => json!("metrics"),
                Kerning::Optical => json!("optical"),
                Kerning::Manual(v) => json!(v.round()),
                _ => return None,
            }));
        }
        CharacterChange::Tracking(v) => json!({"tracking": v}),
        CharacterChange::Tsume(v) => json!({"tsume": v.round()}),
        CharacterChange::VerticalScale(v) => json!({"verticalScale": v}),
        CharacterChange::HorizontalScale(v) => json!({"horizontalScale": v}),
        CharacterChange::BaselineShift(v) => json!({"baselineShift": v}),
        CharacterChange::FauxBold(on) => json!({"fauxBold": on}),
        CharacterChange::FauxItalic(on) => json!({"fauxItalic": on}),
        CharacterChange::Caps(caps) => json!({"caps": match caps {
            Caps::AllCaps => "allCaps",
            Caps::SmallCaps => "smallCaps",
            _ => "normal",
        }}),
        CharacterChange::Position(p) => json!({"baseline": match p {
            BaselinePosition::Superscript => "superscript",
            BaselinePosition::Subscript => "subscript",
            _ => "normal",
        }}),
        CharacterChange::Underline(on) => json!({"underline": on}),
        CharacterChange::Strikethrough(on) => json!({"strikethrough": on}),
        CharacterChange::OpenType { tag, on, .. } => return Some(Step::OpenType { tag, on: *on }),
        CharacterChange::Language(tag) => json!({"language": tag}),
        CharacterChange::Digits(tag) => json!({"digits": tag}),
        CharacterChange::Axes(axes) => {
            let map: serde_json::Map<String, serde_json::Value> =
                axes.iter().map(|(tag, v)| (String::from_utf8_lossy(tag).trim().to_string(), json!(v))).collect();
            json!({"variations": map})
        }
        _ => return None,
    };
    Some(Step::Style(props))
}

/// The `align` value of `type.setStyle` for an alignment.
pub(super) fn align_name(align: TextAlign) -> Option<&'static str> {
    Some(match align {
        TextAlign::Left => "left",
        TextAlign::Center => "center",
        TextAlign::Right => "right",
        TextAlign::JustifyLeft => "justifyLeft",
        TextAlign::JustifyCenter => "justifyCenter",
        TextAlign::JustifyRight => "justifyRight",
        TextAlign::JustifyAll => "justifyAll",
        _ => return None,
    })
}

fn paragraph_props(change: &ParagraphChange) -> Option<serde_json::Value> {
    Some(match change {
        ParagraphChange::Align(a) => json!({"align": align_name(*a)?}),
        ParagraphChange::Direction(d) => json!({"direction": match d {
            ParagraphDirection::Automatic => "auto",
            ParagraphDirection::LeftToRight => "ltr",
            ParagraphDirection::RightToLeft => "rtl",
            _ => return None,
        }}),
        ParagraphChange::StartIndent(v) => json!({"startIndent": v}),
        ParagraphChange::EndIndent(v) => json!({"endIndent": v}),
        ParagraphChange::FirstLineIndent(v) => json!({"firstLineIndent": v}),
        ParagraphChange::SpaceBefore(v) => json!({"spaceBefore": v}),
        ParagraphChange::SpaceAfter(v) => json!({"spaceAfter": v}),
        ParagraphChange::Hyphenate(on) => json!({"hyphenate": on}),
        _ => return None,
    })
}

fn bar_step(change: &TypeBarChange) -> Option<Step> {
    match change {
        TypeBarChange::Character(c) => character_step(c),
        TypeBarChange::Paragraph(p) => paragraph_props(p).map(Step::Style),
        TypeBarChange::AntiAlias(aa) => aa_id(*aa).map(|id| Step::Command(format!("type.antiAlias.{id}"))),
        TypeBarChange::Orientation(o) => {
            let name = match o {
                TextOrientation::Horizontal => "horizontal",
                TextOrientation::Vertical => "vertical",
                _ => return None,
            };
            Some(Step::Command(format!("type.orientation.{name}")))
        }
        _ => None,
    }
}

/// The tool defaults a style change also sets, so new type follows the last choice.
/// A size change also overrides automatic sizing for this open document, even when editing a layer.
fn remember_defaults(app: &mut PhotocraftApp, props: &serde_json::Value) {
    if let Some(size) = props.get("size").and_then(serde_json::Value::as_f64) {
        super::options_bar::remember_size_choice(app, size as f32);
    }
    // The saved width and slant are compared with the family held before this choice.
    if let Some(props) = props.as_object() {
        super::defaults::drop_replaced_shape_defaults(app, props);
    }
    let o = &mut app.ui.tool_options;
    if let Some(v) = props.get("font").and_then(serde_json::Value::as_str) {
        // A family set without a style (a name typed into the Character panel's font field) keeps
        // the tool's style only where the family has it.
        if props.get("fontStyle").is_none() {
            o.type_style = style_for_family(v, &o.type_style);
        }
        o.type_font = v.into();
    }
    if let Some(v) = props.get("fontStyle").and_then(serde_json::Value::as_str) {
        o.type_style = v.into();
    }
    if let Some(v) = props.get("size").and_then(serde_json::Value::as_f64) {
        o.type_size = v as f32;
    }
    if let Some(v) = props.get("align").and_then(serde_json::Value::as_str) {
        o.type_align = v.into();
    }
    if let Some(v) = props.get("direction").and_then(serde_json::Value::as_str) {
        o.type_direction = v.into();
    }
}

/// A kerning value at a collapsed caret goes to the pair before it, else to the selection (or the whole layer).
fn apply_kerning(app: &mut PhotocraftApp, v: serde_json::Value, key: Option<String>) {
    match app.ui.text_edit.clone().filter(|e| e.caret == e.anchor) {
        Some(ed) if ed.caret > 0 => {
            let _ = app.run("type.edit", json!({"layer": ed.layer, "range": [ed.caret - 1, ed.caret], "kerning": v}));
        }
        Some(_) => {}
        None => apply(app, json!({ "kerning": v }), key),
    }
}

fn run_command(app: &mut PhotocraftApp, id: &str) {
    if let Some(aa) = id.strip_prefix("type.antiAlias.") {
        app.ui.tool_options.type_aa = aa.into();
    }
    if let Some(params) = formatting_params(app)
        && let Err(e) = app.run(id, params)
    {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

/// A click on an alignment or direction button that every paragraph `type.setStyle` would style already has: it
/// records no history state (#31464). Mixed paragraphs or layers still get the change. Without a type target the
/// click sets the tool defaults, which records nothing anyway.
pub(super) fn presses_the_shown_paragraph_button(app: &PhotocraftApp, props: &serde_json::Value) -> bool {
    if !(only_key(props, "align") || only_key(props, "direction")) || formatting_params(app).is_none() {
        return false;
    }
    let targets = formatting_targets(app);
    // Without a layer to compare the command runs and reports why it cannot.
    !targets.is_empty()
        && targets.into_iter().all(|(t, range)| {
            let (a, b) = range.map_or((0, t.text.len()), |[a, b]| (byte_of(&t.text, a), byte_of(&t.text, b)));
            // The engine's own walk over the paragraphs, on a copy, so both agree on which ones the click reaches.
            let changes = std::cell::Cell::new(false);
            photocraft_engine::type_cmds::style_paragraphs(&mut t.clone(), a, b, &|style| {
                let mut styled = style.clone();
                photocraft_engine::type_cmds::apply_para_props(&mut styled, props);
                changes.set(changes.get() || styled != *style);
            });
            !changes.get()
        })
}

fn run(app: &mut PhotocraftApp, pending: Vec<Pending>) {
    for (step, key) in pending {
        match step {
            Step::Style(props) => {
                remember_defaults(app, &props);
                if presses_the_shown_paragraph_button(app, &props) {
                    continue;
                }
                if let Some(family) = props.get("font").and_then(serde_json::Value::as_str) {
                    photocraft_text::served::request(family);
                }
                apply(app, props, key);
            }
            Step::Kerning(v) => apply_kerning(app, v, key),
            Step::OpenType { tag, on } => {
                if let Some(id) = opentype_command(tag) {
                    // The toggle takes the state the button showed.
                    toggle_opentype(app, id, !on);
                }
            }
            Step::Command(id) => run_command(app, &id),
        }
    }
}

/// Applies the Character controls' events in order, one history step per gesture.
pub(crate) fn apply_character_events(app: &mut PhotocraftApp, events: &[EditEvent<CharacterChange>]) {
    super::options_bar::begin_size_gestures(app, events);
    begin_gestures(app, events);
    let mut pending = Vec::new();
    let accepted: Vec<_> = events.iter().filter(|event| super::options_bar::gesture_matches_document(app, event)).cloned().collect();
    let mixed_capped = layer_caps(app).is_some_and(|(caps, mixed)| caps == Caps::AllCaps && mixed);
    collect(&mut pending, &accepted, |change| match change {
        // The displayed All Caps button was on. A mixed selection still sets all caps.
        CharacterChange::Caps(Caps::Normal) if mixed_capped => character_step(&CharacterChange::Caps(Caps::AllCaps)),
        _ => character_step(change),
    });
    run(app, pending);
    finish_gestures(app, events);
    super::options_bar::finish_size_gestures(app, events);
}

/// The document and `type.setStyle` target a paragraph gesture began on. A field applies as it is typed in and once more
/// when it loses the focus, and the press that takes the focus may have moved the caret or ended the edit by then.
#[derive(Clone, Default)]
struct ParagraphTarget {
    document: Option<u64>,
    /// `None`: the defaults for new type.
    params: Option<serde_json::Value>,
    /// The name of the control the gesture began in.
    label: Option<std::sync::Arc<str>>,
}

/// Applies the Paragraph controls' events in order, one history step per gesture. In an edit of an existing
/// type layer they are part of its one Edit Type Layer state, also when they open it (#31465).
pub(crate) fn apply_paragraph_events(app: &mut PhotocraftApp, events: &[EditEvent<ParagraphChange>]) {
    begin_gestures(app, events);
    // Runs every frame: only a change names the edit's state.
    let mut changes = false;
    // The target of a gesture that the host's change cancelled in this pass, for the `Set` of the text its field still holds:
    // a press that moves the caret or ends the edit also takes the focus, and the field then commits what it shows.
    let mut cancelled: Option<ParagraphTarget> = None;
    for event in events {
        let key = event.id().map(|id| egui::Id::unique("photocraft.paragraph-gesture-target").with(id));
        let document = app.session.active_tracked().map(|st| st.source());
        if let (EditEvent::Begin { label, .. }, Some(key)) = (event, key) {
            let params = paragraph_formatting_params(app);
            let target = ParagraphTarget { document, params, label: Some(label.clone()) };
            app.ctx().data_mut(|data| data.insert_temp(key, target));
        }
        let mut begun = key.and_then(|key| app.ctx().data(|data| data.get_temp::<ParagraphTarget>(key)));
        if let EditEvent::Cancel { reason: CancelReason::HostChanged, .. } = event {
            cancelled = begun.clone();
        }
        if let EditEvent::Set { label, .. } = event
            && cancelled.as_ref().is_some_and(|target| target.label.as_ref() == Some(label))
        {
            begun = cancelled.take();
        }
        if let Some(props) = applied(event).as_ref().and_then(paragraph_props)
            && begun.as_ref().is_none_or(|begun| begun.document == document)
        {
            remember_defaults(app, &props);
            changes = true;
            if !presses_the_shown_paragraph_button(app, &props) {
                let target = begun.map_or_else(|| paragraph_formatting_params(app), |begun| begun.params);
                apply_to_paragraphs(app, target, props, crate::history_keys::coalesce("type", event));
            }
        }
        if let (EditEvent::Commit { .. } | EditEvent::Cancel { .. }, Some(key)) = (event, key) {
            app.ctx().data_mut(|data| data.remove_temp::<ParagraphTarget>(key));
        }
    }
    if changes {
        name_edit_history(app);
    }
    finish_gestures(app, events);
}

/// Applies the type bar's and the Type Options section's events in order, one history step per gesture.
pub(crate) fn apply_bar_events(app: &mut PhotocraftApp, events: &[EditEvent<TypeBarChange>]) {
    super::options_bar::begin_size_gestures(app, events);
    begin_gestures(app, events);
    let mut pending = Vec::new();
    let accepted: Vec<_> = events.iter().filter(|event| super::options_bar::gesture_matches_document(app, event)).cloned().collect();
    collect(&mut pending, &accepted, bar_step);
    run(app, pending);
    finish_gestures(app, events);
    super::options_bar::finish_size_gestures(app, events);
}

/// One Character change; callers with several events of a pass use [`apply_character_events`].
#[allow(dead_code)] // the single-event entry of contract tl.P8
pub(crate) fn apply_character(app: &mut PhotocraftApp, event: &EditEvent<CharacterChange>) {
    apply_character_events(app, std::slice::from_ref(event));
}

/// One Paragraph change; callers with several events of a pass use [`apply_paragraph_events`].
#[allow(dead_code)] // the single-event entry of contract tl.P8
pub(crate) fn apply_paragraph(app: &mut PhotocraftApp, event: &EditEvent<ParagraphChange>) {
    apply_paragraph_events(app, std::slice::from_ref(event));
}

/// One type bar change; callers with several events of a pass use [`apply_bar_events`].
#[allow(dead_code)] // the single-event entry of contract tl.P8
pub(crate) fn apply_bar(app: &mut PhotocraftApp, event: &EditEvent<TypeBarChange>) {
    apply_bar_events(app, std::slice::from_ref(event));
}

/// Feeds the font hover preview from the control whose preview starts, moves or ends in this pass; a control whose
/// preview did not change reports nothing and never ends the preview another control shows (#5152). A served family
/// previews once the lead has rested on it.
pub(crate) fn follow_family(app: &mut PhotocraftApp, owner: crate::type_font_preview::PreviewOwner, preview: Preview<String>, rested: Option<&str>) {
    match preview {
        Preview::Shows(family) => crate::type_font_preview::follow_from(app, Some(owner), Some(&family), rested),
        Preview::Ended => crate::type_font_preview::follow_from(app, Some(owner), None, None),
        _ => {
            if let Some(family) = rested {
                crate::type_font_preview::follow_from(app, Some(owner), Some(family), Some(family));
            }
        }
    }
}

/// The colour a mixed well opens the picker at: white, the reference application's start for a target whose
/// characters differ (#19548). The picked colour then replaces the mixed one on every targeted character.
const MIXED_PICKER_START: [f32; 3] = [1.0, 1.0, 1.0];

/// Opens the text colour picker for a colour well click; `None` (a mixed swatch) starts at [`MIXED_PICKER_START`].
pub(crate) fn pick_color(app: &mut PhotocraftApp, rgb: Option<[f32; 3]>) {
    let _ = open_color_picker(app, rgb.unwrap_or(MIXED_PICKER_START));
}

#[cfg(test)]
#[path = "character_panel_super_sub_tests.rs"]
mod character_panel_super_sub_tests;

#[cfg(test)]
#[path = "character_mixed_fields_tests.rs"]
mod character_mixed_fields_tests;

#[cfg(test)]
#[path = "paragraph_panel_pressed_alignment_tests.rs"]
mod paragraph_panel_pressed_alignment_tests;

#[cfg(test)]
#[path = "paragraph_edit_history_name_tests.rs"]
mod paragraph_edit_history_name_tests;
