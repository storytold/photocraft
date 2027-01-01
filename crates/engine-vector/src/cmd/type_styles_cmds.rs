//! Character Styles and Paragraph Styles (Window › Character Styles / Paragraph Styles).
//!
//! `type.characterStyle.*` and `type.paragraphStyle.*`: new, duplicate, delete, rename, set
//! (Style Options), apply, redefine (from the selected text), clear override and list. The style
//! model is [`photocraft_doc::TextStyles`]; text runs keep fully resolved attributes plus a style
//! reference, so whatever differs from the referenced styles is a local override ("+").
//!
//! Text targets: `layer` (one type layer) or `layers` (several), default the selected type
//! layers; `range: [startChar, endChar]` restricts a single layer to part of its text.
//! Changing a style's definition re-renders every type layer that uses it, keeping overrides.

use std::collections::HashSet;

use photocraft_doc::text::{CharStyle, ParagraphStyle, SpacingRange};
use photocraft_doc::text_styles::{self as ts, CharacterStyleDef, ParagraphStyleDef, StyleAttrs};
use photocraft_doc::{Document, LayerContent, LayerId, TextLayer, TextStyles};
use serde_json::{Map, Value, json};

use crate::commands::CommandSpec;
use crate::type_cmds::{
    KERN_MAX, KERN_MIN, LEADING_MAX_PT, LEADING_MIN_PT, SCALE_MAX_PERCENT, apply_char_props, apply_para_props, check_kerning, check_list, check_list_marker,
    check_size_tracking, check_spacing, refresh_at, type_size_in_range, warn_kinsoku_mojikumi,
};
use crate::type_restyle::{Op, Target, apply_styles, reached_paragraphs};
use crate::{EngineError, Result, Session};

const FAMILY: &str = photocraft_text::fonts::DEFAULT_FAMILY;
/// The baseline shift limit of a style, narrower than the one of `type.setStyle`.
const STYLE_BASELINE_SHIFT_MAX_PT: f64 = 1296.0;

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

fn exhausted_id(paragraph: bool) -> EngineError {
    EngineError::Other(format!("{} style id space exhausted", if paragraph { "paragraph" } else { "character" }))
}

fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}

fn text_of(doc: &Document, id: LayerId) -> Option<&TextLayer> {
    match &doc.layer(id)?.content {
        LayerContent::Text(t) => Some(t),
        _ => None,
    }
}

/// Type layers a style command acts on: `layer`, `layers`, else the selected type layers.
fn targets(s: &Session, p: &Value) -> Result<Vec<LayerId>> {
    let Some(st) = s.active() else { return Ok(Vec::new()) };
    let ids: Vec<LayerId> = if let Some(id) = crate::commands::explicit_layer(s, p)? {
        vec![id]
    } else if let Some(a) = p.get("layers").and_then(Value::as_array) {
        a.iter().filter_map(Value::as_u64).map(LayerId).collect()
    } else {
        st.selected_layers().to_vec()
    };
    Ok(ids.into_iter().filter(|id| text_of(&st.doc, *id).is_some()).collect())
}

fn has_target(s: &Session) -> std::result::Result<(), String> {
    has_doc(s)?;
    if targets(s, &Value::Null).is_ok_and(|targets| !targets.is_empty()) { Ok(()) } else { Err("select a type layer".into()) }
}

fn byte_at(text: &str, ci: usize) -> usize {
    text.char_indices().nth(ci).map_or(text.len(), |(b, _)| b)
}

/// `range` in characters → bytes (whole text when absent).
fn range_of(text: &str, p: &Value) -> (usize, usize) {
    match p.get("range").and_then(Value::as_array) {
        Some(r) if r.len() == 2 => {
            let a = r[0].as_u64().unwrap_or(0) as usize;
            let b = r[1].as_u64().unwrap_or(a as u64) as usize;
            (byte_at(text, a.min(b)), byte_at(text, a.max(b)))
        }
        _ => (0, text.len()),
    }
}

fn id_param(cmd: &str, p: &Value) -> Result<Option<u32>> {
    crate::commands::u32_id_param(cmd, p, "id")
}

// ---------- attribute parameters ----------

/// A character style with every field changed from the default, to see which fields a set of
/// Character-panel keys touches.
fn perturbed_char() -> CharStyle {
    use photocraft_doc::text::{Caps, Digits, FontBaseline, FontFeature, FontVariation, Kerning};
    CharStyle {
        font_family: "\u{1}".into(),
        font_style: "\u{1}".into(),
        postscript_name: Some("\u{1}".into()),
        weight: 1,
        italic: true,
        size_pt: -1.0,
        color: photocraft_doc::Color::rgba(0.123, 0.456, 0.789, 0.5),
        tracking: -12345.0,
        tsume: -1.0,
        leading_pt: Some(-1.0),
        baseline_shift_pt: -1.0,
        horizontal_scale: -1.0,
        vertical_scale: -1.0,
        underline: true,
        strikethrough: true,
        faux_bold: true,
        faux_italic: true,
        kerning: Kerning::Off,
        kern: -12345.0,
        caps: Caps::AllCaps,
        baseline: FontBaseline::Subscript,
        ligatures: false,
        discretionary_ligatures: true,
        features: vec![FontFeature { tag: "\u{1}".into(), value: 9 }],
        variations: vec![FontVariation { axis: "\u{1}".into(), value: -1.0 }],
        language: Some("\u{1}".into()),
        digits: Digits::Malayalam,
        rotate_roman: true,
        style_sheet: None,
    }
}

fn perturbed_para() -> ParagraphStyle {
    use photocraft_doc::text::{TextAlign, TextDirection};
    ParagraphStyle {
        align: TextAlign::JustifyAll,
        first_line_indent_pt: -1.0,
        start_indent_pt: -1.0,
        end_indent_pt: -1.0,
        space_before_pt: -1.0,
        space_after_pt: -1.0,
        auto_leading: -1.0,
        direction: TextDirection::Rtl,
        hyphenate: true,
        every_line_composer: true,
        hanging_punctuation: true,
        hyphenate_word_size: 0,
        hyphenate_after_first: 0,
        hyphenate_before_last: 0,
        hyphenate_limit: u32::MAX,
        hyphenation_zone: -1.0,
        hyphenate_capitalized: false,
        style_sheet: None,
        list: Some(photocraft_doc::text::ListStyle {
            tier: 7,
            start: 7,
            ..photocraft_doc::text::ListStyle::numbered(photocraft_doc::text::Numbering::UpperRoman, "\u{1}")
        }),
        kinsoku: photocraft_doc::text::Kinsoku::Other("\u{1}".into()),
        mojikumi: photocraft_doc::text::Mojikumi::Other("\u{1}".into()),
        word_spacing: SpacingRange::new(-9.0, -9.0, -9.0),
        letter_spacing: SpacingRange::new(-9.0, -9.0, -9.0),
        glyph_scaling: SpacingRange::new(-9.0, -9.0, -9.0),
    }
}

/// Fields set by Character/Paragraph-panel keys (`size`, `font`, `align`, …): the fields whose
/// value is the same whatever they were before.
fn touched<T: serde::Serialize + Default + Clone>(perturbed: T, apply: impl Fn(&mut T)) -> StyleAttrs {
    let (mut a, mut b) = (T::default(), perturbed);
    apply(&mut a);
    apply(&mut b);
    let obj = |x: &T| match serde_json::to_value(x) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    };
    let all_b = obj(&b);
    obj(&a).into_iter().filter(|(k, v)| k != "style_sheet" && all_b.get(k) == Some(v)).collect()
}

/// Refuses size, tracking, kerning, leading, baseline shift and scales outside the ranges of the
/// character style options (#28057), under the panel spelling and the model spelling.
fn check_ranges(cmd: &str, obj: &Map<String, Value>) -> Result<()> {
    // `type.setStyle` refuses a size outside the type size range; a style does the same instead of clamping it.
    if let Some(x) = obj.get("size") {
        check_size_tracking(&serde_json::json!({ "size": x })).map_err(|m| bad(cmd, m))?;
    }
    if let Some(x) = obj.get("size_pt")
        && !x.as_f64().is_some_and(type_size_in_range)
    {
        return Err(bad(cmd, "size_pt must be between 0.01 and 1296 pt"));
    }
    // These panel keys have the same ranges as in `type.setStyle`.
    for key in ["tracking", "leading", "horizontalScale", "verticalScale"] {
        if let Some(x) = obj.get(key) {
            check_size_tracking(&Value::Object(std::iter::once((key.to_string(), x.clone())).collect())).map_err(|m| bad(cmd, m))?;
        }
    }
    // Only numbers: the kerning words and `null` / `"auto"` leading keep their own handling.
    let leading = (f64::from(LEADING_MIN_PT), f64::from(LEADING_MAX_PT));
    for (key, (min, max)) in [
        ("kerning", (KERN_MIN, KERN_MAX)),
        ("kern", (KERN_MIN, KERN_MAX)),
        ("leading_pt", leading),
        ("baselineShift", (-STYLE_BASELINE_SHIFT_MAX_PT, STYLE_BASELINE_SHIFT_MAX_PT)),
        ("baseline_shift_pt", (-STYLE_BASELINE_SHIFT_MAX_PT, STYLE_BASELINE_SHIFT_MAX_PT)),
        ("vertical_scale", (0.0, SCALE_MAX_PERCENT / 100.0)),
        ("horizontal_scale", (0.0, SCALE_MAX_PERCENT / 100.0)),
    ] {
        if let Some(x) = obj.get(key).and_then(Value::as_f64)
            && !(min..=max).contains(&x)
        {
            return Err(bad(cmd, format!("{key} must be between {min} and {max}")));
        }
    }
    Ok(())
}

/// Largest indent or paragraph space of a style, either side of zero, in points.
const PARA_SPACING_MAX_PT: f64 = 1296.0;
/// The indents and spacing, under their panel and model keys.
const PARA_SPACING_KEYS: [&str; 10] = [
    "startIndent",
    "endIndent",
    "firstLineIndent",
    "spaceBefore",
    "spaceAfter",
    "start_indent_pt",
    "end_indent_pt",
    "first_line_indent_pt",
    "space_before_pt",
    "space_after_pt",
];
/// The `caps` words: the panel forms, then the model values.
const CAPS_WORDS: [&str; 8] = ["normal", "small", "smallCaps", "all", "allCaps", "Normal", "SmallCaps", "AllCaps"];

/// Refuses values a style would otherwise store out of range or read as a default.
fn check_style_values(obj: &Map<String, Value>) -> std::result::Result<(), String> {
    let max = PARA_SPACING_MAX_PT;
    for key in PARA_SPACING_KEYS {
        if let Some(v) = obj.get(key)
            && !v.as_f64().is_some_and(|x| (-max..=max).contains(&x))
        {
            return Err(format!("{key} must be between -{max} and {max} pt"));
        }
    }
    if let Some(v) = obj.get("caps")
        && !v.as_str().is_some_and(|word| CAPS_WORDS.contains(&word))
    {
        return Err(format!("caps must be one of: {}", CAPS_WORDS.join(", ")));
    }
    if let Some(kerning) = obj.get("kerning") {
        check_kerning(&serde_json::json!({ "kerning": kerning }))?;
    }
    // The model field and the `type.setStyle` key share this name: a style takes the model's value.
    if let Some(v) = obj.get("tsume")
        && !v.as_f64().is_some_and(|share| (0.0..=1.0).contains(&share))
    {
        return Err("tsume in a style must be a share between 0 and 1 (0.6 is 60 %)".into());
    }
    Ok(())
}

/// Whether the Character/Paragraph-panel key `key` with `value` sets anything in a style.
fn usable_panel_key(key: &str, value: &Value) -> bool {
    match key {
        // A value that is not a boolean or an integer that fits `u16` would be stored as 1 or truncated.
        "features" => value
            .as_object()
            .is_some_and(|m| !m.is_empty() && m.values().all(|v| v.as_bool().is_some() || v.as_u64().is_some_and(|x| u16::try_from(x).is_ok()))),
        "variations" => value.as_object().is_some_and(|m| !m.is_empty() && m.values().all(Value::is_number)),
        _ => {
            let one = Value::Object(std::iter::once((key.to_string(), value.clone())).collect());
            let chr = touched(perturbed_char(), |st| {
                apply_char_props(st, &one);
            });
            let para = touched(perturbed_para(), |st| {
                apply_para_props(st, &one);
            });
            !chr.is_empty() || !para.is_empty()
        }
    }
}

/// Refuses, before a floating selection drops, unusable `attrs` of the style commands that take them, and
/// every parameter `type.characterStyle.rename` and `.set` refuse when they run (the style, its name, paragraph
/// attributes): such a call changes nothing and adds no History step.
pub(crate) fn check_params(s: &Session, id: &str, p: &Value) -> Result<()> {
    if matches!(id, "type.characterStyle.new" | "type.characterStyle.set" | "type.paragraphStyle.new" | "type.paragraphStyle.set") {
        let (_, paragraph) = parse_attrs(id, p.get("attrs").unwrap_or(&Value::Null))?;
        if matches!(id, "type.characterStyle.new" | "type.characterStyle.set") {
            refuse_paragraph_attrs(id, &paragraph)?;
        }
    }
    if matches!(id, "type.characterStyle.rename" | "type.characterStyle.set")
        && let Some(st) = s.active()
    {
        let style = lookup_id(id, &st.doc.text_styles, p, false, false)?;
        check_name_param(id, &st.doc.text_styles, style, p)?;
        if id == "type.characterStyle.rename" {
            new_name(id, p, false)?;
        }
    }
    Ok(())
}

/// Splits `attrs` into character and paragraph attribute sets. Keys may be model field names
/// (`size_pt`, `align`: values as in `type.info`) or the Character/Paragraph panel keys of
/// `type.setStyle` (`size`, `font`, `align`, …).
fn parse_attrs(cmd: &str, v: &Value) -> Result<(StyleAttrs, StyleAttrs)> {
    let Some(obj) = v.as_object() else {
        return if v.is_null() { Ok((Map::new(), Map::new())) } else { Err(bad(cmd, "`attrs` must be an object")) };
    };
    let char_keys: HashSet<String> = ts::char_attrs(&CharStyle::default()).keys().cloned().collect();
    let para_keys: HashSet<String> = ts::para_attrs(&ParagraphStyle::default()).keys().cloned().collect();
    let (mut c, mut pa, mut friendly) = (Map::new(), Map::new(), Map::new());
    check_ranges(cmd, obj)?;
    check_style_values(obj).map_err(|m| bad(cmd, m))?;
    check_spacing(v).map_err(|m| bad(cmd, m))?;
    // The hyphenation limits under their model names get the range check `type.setStyle` gives the panel
    // spelling: a negative or huge zone or word size would reach layout and the saved document.
    for (model, panel) in [
        ("hyphenate_word_size", "hyphenateWordSize"),
        ("hyphenate_after_first", "hyphenateAfterFirst"),
        ("hyphenate_before_last", "hyphenateBeforeLast"),
        ("hyphenate_limit", "hyphenateLimit"),
        ("hyphenation_zone", "hyphenationZone"),
    ] {
        if let Some(x) = obj.get(model) {
            check_size_tracking(&serde_json::json!({ panel: x })).map_err(|m| bad(cmd, m))?;
        }
    }
    for (k, x) in obj {
        // Names shared by the model and the panels (`color`, `align`, `caps`, …) are read as
        // model values when they parse as such, else as panel values ("#ff0000", "center").
        let one: StyleAttrs = std::iter::once((k.clone(), x.clone())).collect();
        // A `list` object without `marker` is the `type.setStyle` form (which refuses a typo or
        // an empty object): the model form would read it as the default bullet, since it
        // ignores unknown keys.
        let list_command_form = k == "list" && x.as_object().is_some_and(|o| !o.contains_key("marker"));
        if list_command_form {
            friendly.insert(k.clone(), x.clone());
        } else if char_keys.contains(k) && ts::validate::<CharStyle>(&one).is_ok() {
            c.insert(k.clone(), x.clone());
        } else if para_keys.contains(k) && ts::validate::<ParagraphStyle>(&one).is_ok() {
            pa.insert(k.clone(), x.clone());
        } else {
            friendly.insert(k.clone(), x.clone());
        }
    }
    // `apply_char_props` ignores a 0 % vertical scale (#17962); a style stores it, as it does
    // for `vertical_scale: 0`.
    if friendly.get("verticalScale").and_then(Value::as_f64) == Some(0.0) {
        friendly.remove("verticalScale");
        c.insert("vertical_scale".into(), Value::from(0.0));
    }
    if !friendly.is_empty() {
        let f = Value::Object(friendly.clone());
        check_list(&f).map_err(|m| bad(cmd, m))?;
        // Every key has to set something on its own, else it would be dropped without a word.
        let unusable: Vec<&str> = friendly.iter().filter(|(k, x)| !usable_panel_key(k, x)).map(|(k, _)| k.as_str()).collect();
        if !unusable.is_empty() {
            return Err(bad(cmd, format!("unknown or unusable style attributes: {}", unusable.join(", "))));
        }
        let mut fc = touched(perturbed_char(), |st| {
            apply_char_props(st, &f);
        });
        let family = f.get("font").or_else(|| f.get("family")).and_then(Value::as_str);
        if let Some(family) = family
            && fc.get("font_family").and_then(Value::as_str) == Some(family)
            && f.get("fontStyle").and_then(Value::as_str).is_none()
            && f.get("postscriptName").and_then(Value::as_str).is_none()
        {
            // Choosing a family for text can resolve or clear its face. A sparse style stores
            // only the chosen family. An exact PostScript alias is a face choice and is
            // normalized to its actual family. Model fields already in `c` stay authored.
            fc.remove("font_style");
            fc.remove("postscript_name");
        }
        let fp = touched(perturbed_para(), |st| {
            apply_para_props(st, &f);
        });
        // `features` and `variations` objects add to what is there, so `touched` cannot see them:
        // a style stores what they build from nothing, so the object is the style's whole list
        // (the given features replace the ones it held, unlike `type.setStyle` on text).
        let mut built = CharStyle::default();
        apply_char_props(&mut built, &f);
        let built = ts::char_attrs(&built);
        for key in ["features", "variations"] {
            if let Some(value) = built.get(key).filter(|_| f.get(key).is_some()) {
                fc.insert(key.into(), value.clone());
            }
        }
        c.extend(fc);
        pa.extend(fp);
    }
    ts::validate::<CharStyle>(&c).map_err(|e| bad(cmd, e))?;
    ts::validate::<ParagraphStyle>(&pa).map_err(|e| bad(cmd, e))?;
    // Spacing under its model names (shares, not percent) is held to the limits of the panel keys.
    for (key, limits) in
        [("word_spacing", SpacingRange::WORD_LIMITS), ("letter_spacing", SpacingRange::LETTER_LIMITS), ("glyph_scaling", SpacingRange::GLYPH_LIMITS)]
    {
        let range: Option<SpacingRange> = pa.get(key).and_then(|v| serde_json::from_value(v.clone()).ok());
        if range.is_some_and(|r| !r.is_valid(limits)) {
            return Err(bad(
                cmd,
                format!("{key} must be between {} and {} (shares, not percent: 1 = 100 %), with minimum <= desired <= maximum", limits.0, limits.1),
            ));
        }
    }
    // A model-form list (`{"marker":{"Bullet":{"marker":…}}}`) bypasses `check_list`: its marker
    // and suffix are held to the same one-line rule here.
    if let Some(list) = pa.get("list") {
        let list: Option<photocraft_doc::text::ListStyle> = serde_json::from_value(list.clone()).map_err(|e| bad(cmd, e.to_string()))?;
        if let Some(list) = &list {
            check_list_marker(list).map_err(|m| bad(cmd, m))?;
        }
    }
    check_set_names(&pa).map_err(|m| bad(cmd, m))?;
    Ok((c, pa))
}

/// Refuses a model-form `kinsoku` or `mojikumi` (`{"Other": name}`) whose name is empty, longer than a PSD reads back, or
/// one a PSD reads as no set or a built-in set (`None`, the names of the built-in sets), so a saved style does not lose the
/// set when the file is opened again.
fn check_set_names(pa: &StyleAttrs) -> std::result::Result<(), String> {
    use photocraft_doc::text::{Kinsoku, MAX_SET_NAME, Mojikumi};
    let kinsoku = pa.get("kinsoku").and_then(|v| serde_json::from_value::<Kinsoku>(v.clone()).ok());
    let mojikumi = pa.get("mojikumi").and_then(|v| serde_json::from_value::<Mojikumi>(v.clone()).ok());
    for (key, name, reads_back) in [
        (
            "kinsoku",
            kinsoku.and_then(|k| if let Kinsoku::Other(n) = k { Some(n) } else { None }),
            photocraft_text::psd::kinsoku_name_reads_back as fn(&str) -> bool,
        ),
        ("mojikumi", mojikumi.and_then(|k| if let Mojikumi::Other(n) = k { Some(n) } else { None }), photocraft_text::psd::mojikumi_name_reads_back),
    ] {
        if name.is_some_and(|n| !reads_back(&n)) {
            return Err(format!("{key} names a set of 1 to {MAX_SET_NAME} bytes that is not \"None\" or the name of a built-in set"));
        }
    }
    Ok(())
}

// ---------- restyling ----------

/// Whether every paragraph that a change to `target` reaches has the paragraph style `id` (`None` = Basic) already. A
/// deleted line break can leave runs of two styles in one paragraph, which the change makes one: all of them count.
fn paragraph_style_in_use(doc: &Document, target: &[Target], id: Option<u32>) -> bool {
    let has = |style: &ParagraphStyle| style.style_sheet.filter(|i| *i != 0) == id;
    target.iter().all(|&(layer, range)| {
        let Some(t) = text_of(doc, layer) else { return false };
        let mut at = 0;
        let mut others = Vec::new();
        for run in t.paragraph_runs() {
            if !has(&run.style) {
                others.push(at..at + run.len);
            }
            at += run.len;
        }
        reached_paragraphs(t, range).iter().all(|(pr, style, reached)| !reached || (has(style) && !others.iter().any(|o| o.start < pr.end && o.end > pr.start)))
    })
}

/// Replaces the document's styles with `new` and re-resolves every type layer (as one history
/// step), applying `op` to `target` (layer + optional byte range).
fn commit(s: &mut Session, label: &str, new: TextStyles, target: &[Target], op: Op) -> Result<usize> {
    s.edit(label, |doc, _| Ok(apply_styles(doc, &new, target, op)))
}

/// Edits a style list without a history state, as in the reference application (#27593, #31560). A
/// command that carries a text edit's coalesce key (New) is part of that edit's state; any other key,
/// such as a script's, changes nothing.
fn edit_style_list<R>(s: &mut Session, label: &str, f: impl FnOnce(&mut Document, &mut Option<LayerId>) -> Result<R>) -> Result<R> {
    let is_text_edit = |key: &String| key.starts_with("type-");
    let record = s.coalesce_request.as_ref().is_some_and(is_text_edit);
    let text_edit = s.active().and_then(|st| st.coalesce.clone()).filter(is_text_edit);
    if !record {
        // A playing action that makes one state starts it from the document before this edit, as it did when the edit
        // made a state of its own. The text edit's key was read above: the first capture of an action ends coalescing.
        s.begin_unrecorded_action_edit();
    }
    let out = s.edit_with(label, record, f)?;
    // An unrecorded edit ends the coalescing. A text edit in progress goes on, so what is typed
    // next still joins its one state and Cancel takes all of it back. Its Undo Typing steps are
    // forgotten, as at any edit outside the text edit: a step back would restore the list from
    // before this edit, while the journal (an Actions recording) keeps the edit.
    if !record && let Some(st) = s.active_mut() {
        if text_edit.is_some() {
            st.type_steps = Default::default();
        }
        st.coalesce = text_edit;
    }
    Ok(out)
}

/// Replaces the document's styles with `new`, which changes only a style list and nothing
/// that text uses but a name.
fn commit_style_list(s: &mut Session, label: &str, new: TextStyles) -> Result<()> {
    edit_style_list(s, label, |doc, _| {
        doc.text_styles = new;
        Ok(())
    })
}

/// Whether any type layer of `doc` has text in character style `id`.
fn character_style_in_use(doc: &Document, id: u32) -> bool {
    doc.walk().into_iter().any(|(_, _, l)| matches!(&l.content, LayerContent::Text(t) if t.runs.iter().any(|r| r.style.style_sheet == Some(id))))
}

/// Whether any type layer of `doc` has a paragraph in paragraph style `id`.
fn text_uses_paragraph_style(doc: &Document, id: u32) -> bool {
    doc.walk().into_iter().any(|(_, _, l)| matches!(&l.content, LayerContent::Text(t) if t.paragraphs.iter().any(|r| r.style.style_sheet == Some(id))))
}

/// The reference application's History name of the state that deleting a paragraph style in use adds (#31560).
const DELETED_PARAGRAPH_STYLE_IN_USE: &str = "Apply named Paragraph Style";

/// Deletes a paragraph style with `edit` as one history state, or as part of the text edit whose key the command
/// carries. For a style `in_use` the state before it loses the style too, so one Undo doesn't bring the style back, as
/// in the reference application (#31560). A state with other content keeps the style, and the text that uses it. In
/// non-linear history the states a step is made after are listed between it and the state it was made from; the
/// delete then adds a copy of its document there, named like the state before it, so its one Undo lands on the deleted
/// style too and those states stay. Only a delete that made its own state does any of this: one a script joined to
/// the state before it (`coalesce`) leaves every state as it is.
fn delete_paragraph_style(s: &mut Session, in_use: bool, edit: impl FnOnce(&mut Document, &mut Option<LayerId>) -> Result<()>) -> Result<()> {
    let in_text_edit = s.coalesce_request.as_ref().is_some_and(|key| key.starts_with("type-"));
    let before = s.active().ok_or(EngineError::NoDocument)?.doc.clone();
    s.edit(if in_use { DELETED_PARAGRAPH_STYLE_IN_USE } else { "Delete Style" }, edit)?;
    if in_use
        && !in_text_edit
        && let Some(st) = s.active_mut()
        && st.history.recorded_before().is_some_and(|recorded| std::sync::Arc::ptr_eq(&recorded, &before))
    {
        let after = st.doc.clone();
        // Taking the step back (a compound command's rollback) still gives `before` back, with its style.
        st.history.replace_state_documents(|doc| std::sync::Arc::ptr_eq(doc, &before).then(|| after.clone()));
        st.add_stand_in_state();
    }
    Ok(())
}

/// Target list with byte ranges (`range` applies only to a single layer).
fn target_ranges(s: &Session, p: &Value) -> Result<Vec<Target>> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let ids = targets(s, p)?;
    if ids.is_empty() {
        return Err(EngineError::Other("no type layer to apply the style to".into()));
    }
    Ok(ids
        .into_iter()
        .map(|id| {
            let r = (p.get("range").is_some() && p.get("layers").is_none()).then(|| text_of(&st.doc, id).map(|t| range_of(&t.text, p))).flatten();
            (id, r)
        })
        .collect())
}

/// The run and paragraph at the start of the target (for new/redefine), with the layer and the
/// run's byte range.
fn sample(s: &Session, p: &Value) -> Option<(CharStyle, ParagraphStyle, LayerId, (usize, usize))> {
    let st = s.active()?;
    let id = *targets(s, p).ok()?.first()?;
    let t = text_of(&st.doc, id)?;
    let (a, _) = range_of(&t.text, p);
    let mut at = 0;
    let mut run = None;
    for r in t.char_runs() {
        let (s0, e0) = (at, at + r.len);
        at = e0;
        if a < e0 || e0 == t.text.len() {
            run = Some((r.style, (s0, e0)));
            break;
        }
    }
    let (run, span) = run?;
    let mut at = 0;
    let paras = t.paragraph_runs();
    let para = paras.iter().find(|r| {
        let hit = a < at + r.len || at + r.len == t.text.len();
        at += r.len;
        hit
    })?;
    Some((run, para.style.clone(), id, span))
}

/// Character / paragraph style state of the target: (char id, char override, para id, para
/// override), over the whole target (mixed ids → None).
fn current(s: &Session, p: &Value) -> Option<Value> {
    let st = s.active()?;
    let styles = &st.doc.text_styles;
    let tr = target_ranges(s, p).ok()?;
    let (mut chars, mut paras) = (Vec::new(), Vec::new());
    let (mut c_over, mut p_over) = (false, false);
    for (id, r) in &tr {
        let t = text_of(&st.doc, *id)?;
        let (a, b) = r.unwrap_or((0, t.text.len()));
        let pr = t.paragraph_runs();
        let mut at = 0;
        let mut para_spans = Vec::new();
        for x in &pr {
            let (s0, e0) = (at, at + x.len);
            at = e0;
            if (s0 < b && e0 > a) || (a == b && a >= s0 && (a < e0 || e0 == t.text.len())) || t.text.is_empty() {
                paras.push(x.style.style_sheet.unwrap_or(0));
                p_over |= !styles.para_overrides(&x.style).is_empty();
            }
            para_spans.push((s0, e0, x.style.style_sheet));
        }
        let mut at = 0;
        for x in t.char_runs() {
            let (s0, e0) = (at, at + x.len);
            at = e0;
            let targeted = |s0: usize, e0: usize| (s0 < b && e0 > a) || (a == b && a >= s0 && a <= e0) || t.text.is_empty();
            if targeted(s0, e0) {
                chars.push(x.style.style_sheet.unwrap_or(0));
                // One run can cover paragraphs of different styles: each part overrides its own paragraph's (#31484).
                // A part is (start, end, paragraph style, end of its paragraph).
                let mut parts: Vec<_> = para_spans.iter().filter(|p| p.0 < e0 && p.1 > s0).map(|p| (p.0.max(s0), p.1.min(e0), p.2, p.1)).collect();
                if parts.is_empty() {
                    let own = para_spans.iter().rev().find(|p| p.0 <= s0);
                    parts.push((s0, e0, own.and_then(|p| p.2), own.map_or(e0, |p| p.1)));
                }
                // A caret belongs to the paragraph it is in: a part ending at the end of its paragraph does not own a caret
                // there, unless that is the end of the text.
                let len = t.text.len();
                let owns = |ps: usize, pe: usize, para_end: usize| {
                    if a == b && !t.text.is_empty() { a >= ps && (a < pe || (a == pe && (pe < para_end || pe == len))) } else { targeted(ps, pe) }
                };
                c_over |= parts.into_iter().any(|(ps, pe, pref, para_end)| owns(ps, pe, para_end) && !styles.char_overrides(&x.style, pref, FAMILY).is_empty());
            }
        }
    }
    let one = |v: &Vec<u32>| (!v.is_empty() && v.iter().all(|x| *x == v[0])).then(|| v[0]);
    Some(json!({ "character": one(&chars), "characterOverride": c_over, "paragraph": one(&paras), "paragraphOverride": p_over }))
}

// ---------- commands ----------

fn styles(s: &Session) -> Result<TextStyles> {
    Ok(s.active().ok_or(EngineError::NoDocument)?.doc.text_styles.clone())
}

fn char_json(d: &CharacterStyleDef, styles: &TextStyles) -> Value {
    json!({ "id": d.id, "name": d.name, "attrs": d.attrs, "resolved": styles.resolve_char_def(None, Some(d), FAMILY) })
}

fn para_json(d: &ParagraphStyleDef, styles: &TextStyles) -> Value {
    json!({ "id": d.id, "name": d.name, "paragraphAttrs": d.para_attrs, "characterAttrs": d.char_attrs, "resolved": { "paragraph": styles.resolve_para_def(Some(d)), "character": styles.resolve_char_def(Some(d), None, FAMILY) } })
}

/// Styles with an id already seen are dropped (id lookups resolve to the first, so the first wins)
/// and named in `warnings`. `listed` is the id of the entry the list starts with (Basic Paragraph,
/// or No Character Style), which is always id 0 (`para_style(0)` is Basic Paragraph whatever id
/// its definition stores): a stored style with that id could never be selected either.
fn first_by_id<'a, T>(defs: &'a [T], listed: u32, id: impl Fn(&T) -> u32, name: impl Fn(&T) -> &str, warnings: &mut Vec<String>) -> Vec<&'a T> {
    let mut seen = HashSet::from([listed]);
    let mut out = Vec::new();
    for d in defs {
        if seen.insert(id(d)) {
            out.push(d);
        } else {
            warnings.push(format!("duplicate style id {} (`{}`) ignored: the first style with that id wins", id(d), name(d)));
        }
    }
    out
}

fn list(s: &Session, p: &Value, paragraph: bool) -> Result<Value> {
    let st = styles(s)?;
    let cur = current(s, p);
    let mut warnings = Vec::new();
    Ok(if paragraph {
        // Basic Paragraph is addressed by id 0, not by the id its definition happens to store: a
        // stored style with that id is a different, selectable style.
        let mut basic = para_json(&st.basic, &st);
        basic["id"] = json!(0);
        let mut v = vec![basic];
        v.extend(first_by_id(&st.paragraph, 0, |d| d.id, |d| &d.name, &mut warnings).into_iter().map(|d| para_json(d, &st)));
        json!({ "styles": v, "current": cur, "warnings": warnings })
    } else {
        let mut v = vec![json!({ "id": 0, "name": ts::NO_CHARACTER_STYLE, "attrs": {} })];
        v.extend(first_by_id(&st.character, 0, |d| d.id, |d| &d.name, &mut warnings).into_iter().map(|d| char_json(d, &st)));
        json!({ "styles": v, "current": cur, "warnings": warnings })
    })
}

fn new_style(s: &mut Session, p: &Value, paragraph: bool) -> Result<Value> {
    let cmd = if paragraph { "type.paragraphStyle.new" } else { "type.characterStyle.new" };
    let mut st = styles(s)?;
    let (mut ca, mut pa) = parse_attrs(cmd, p.get("attrs").unwrap_or(&Value::Null))?;
    if !paragraph {
        refuse_paragraph_attrs(cmd, &pa)?;
    }
    // With a type layer targeted, the style starts from the text's formatting (as Photoshop).
    let from_text = p.get("fromSelection").and_then(Value::as_bool).unwrap_or(true);
    if from_text {
        crate::commands::explicit_layer(s, p)?;
    }
    if from_text && let Some((run, para, _, _)) = sample(s, p) {
        if paragraph {
            let base_c = st.resolve_char(None, None, FAMILY);
            let mut c = ts::diff_attrs(&CharStyle { style_sheet: None, ..run }, &base_c);
            c.extend(ca);
            ca = c;
            let mut pp = ts::diff_attrs(&para, &st.resolve_para(None));
            pp.extend(pa);
            pa = pp;
        } else {
            let base_c = st.resolve_char(para.style_sheet, None, FAMILY);
            let mut c = ts::diff_attrs(&run, &base_c);
            c.extend(ca);
            ca = c;
        }
    }
    let name = p
        .get("name")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| st.unique_name(paragraph, if paragraph { "Paragraph Style" } else { "Character Style" }));
    let id = if paragraph {
        let id = st.next_para_id().ok_or_else(|| exhausted_id(true))?;
        st.paragraph.push(ParagraphStyleDef { id, name: name.clone(), para_attrs: pa, char_attrs: ca });
        id
    } else {
        let id = st.next_char_id().ok_or_else(|| exhausted_id(false))?;
        st.character.push(CharacterStyleDef { id, name: name.clone(), attrs: ca });
        id
    };
    let apply = p.get("apply").and_then(Value::as_bool).unwrap_or(false);
    let (target, op) = if apply {
        let op = if paragraph { Op { set_para: Some(Some(id)), ..Op::default() } } else { Op { set_char: Some(Some(id)), ..Op::default() } };
        (target_ranges(s, p)?, op)
    } else {
        (Vec::new(), Op::default())
    };
    let label = if paragraph { "New Paragraph Style" } else { "New Character Style" };
    if apply {
        commit(s, label, st, &target, op)?;
    } else {
        commit_style_list(s, label, st)?;
    }
    let mut out = json!({ "id": id, "name": name });
    // A character style does not take them.
    warn_kinsoku_mojikumi(p.get("attrs").filter(|_| paragraph).unwrap_or(&Value::Null), &mut out);
    Ok(out)
}

fn lookup_id(cmd: &str, st: &TextStyles, p: &Value, paragraph: bool, allow_default: bool) -> Result<u32> {
    let id = id_param(cmd, p)?.ok_or_else(|| bad(cmd, "missing `id`"))?;
    let ok = if paragraph { st.para_style(id).is_some() } else { st.char_style(id).is_some() };
    if !(ok || (allow_default && id == 0)) {
        return Err(bad(cmd, format!("no style with id {id}")));
    }
    if id == 0 && !allow_default {
        return Err(bad(cmd, if paragraph { "Basic Paragraph can't be changed this way" } else { "\"None\" is not a style" }));
    }
    Ok(id)
}

fn duplicate(s: &mut Session, p: &Value, paragraph: bool) -> Result<Value> {
    let cmd = if paragraph { "type.paragraphStyle.duplicate" } else { "type.characterStyle.duplicate" };
    let mut st = styles(s)?;
    let id = lookup_id(cmd, &st, p, paragraph, paragraph)?;
    let (new_id, name) = if paragraph {
        let src = st.para_style(id).cloned().unwrap_or_default();
        let nid = st.next_para_id().ok_or_else(|| exhausted_id(true))?;
        let taken: HashSet<_> = st.paragraph.iter().chain([&st.basic]).map(|style| style.name.as_str()).collect();
        // Each collision extends the previous candidate, including the two spaces (#31495).
        let mut name = src.name;
        for number in 1..=taken.len() + 1 {
            name.push_str(&format!("  Copy {number}"));
            if !taken.contains(name.as_str()) {
                break;
            }
        }
        st.paragraph.push(ParagraphStyleDef { id: nid, name: name.clone(), ..src });
        (nid, name)
    } else {
        let src = st.char_style(id).cloned().unwrap_or_default();
        let name = format!("{} copy", src.name);
        let nid = st.next_char_id().ok_or_else(|| exhausted_id(false))?;
        let pos = st.character.iter().position(|d| d.id == id).map_or(0, |i| i + 1);
        st.character.insert(pos, CharacterStyleDef { id: nid, name: name.clone(), ..src });
        (nid, name)
    };
    commit_style_list(s, "Duplicate Style", st)?;
    Ok(json!({ "id": new_id, "name": name }))
}

fn delete(s: &mut Session, p: &Value, paragraph: bool) -> Result<Value> {
    let cmd = if paragraph { "type.paragraphStyle.delete" } else { "type.characterStyle.delete" };
    let st = styles(s)?;
    let id = lookup_id(cmd, &st, p, paragraph, false)?;
    let in_use = paragraph && s.active().is_some_and(|d| text_uses_paragraph_style(&d.doc, id));
    // Text keeps its look: references are dropped and the attributes become overrides.
    let mut n = 0;
    let edit = |doc: &mut Document, _: &mut Option<LayerId>| {
        if paragraph {
            doc.text_styles.paragraph.retain(|d| d.id != id);
        } else {
            doc.text_styles.character.retain(|d| d.id != id);
        }
        let (dpi, format) = (doc.resolution_dpi, doc.pixel_format());
        let ids: Vec<LayerId> = doc.walk().into_iter().map(|(_, _, l)| l.id).collect();
        for lid in ids {
            let Some(LayerContent::Text(t)) = doc.layer_mut(lid).map(|l| &mut l.content) else { continue };
            let mut hit = false;
            if paragraph {
                for r in &mut t.paragraphs {
                    if r.style.style_sheet == Some(id) {
                        r.style.style_sheet = None;
                        hit = true;
                    }
                }
            } else {
                for r in &mut t.runs {
                    if r.style.style_sheet == Some(id) {
                        r.style.style_sheet = None;
                        hit = true;
                    }
                }
            }
            if hit {
                let shown = (t.cache.clone(), t.cache_from_file);
                refresh_at(dpi, format, t);
                // The text keeps its attributes. Drawn again, text whose font isn't installed
                // would change its look, with no state to undo that.
                if shown.0.is_some() {
                    (t.cache, t.cache_from_file) = shown;
                }
                n += 1;
            }
        }
        Ok(())
    };
    if paragraph {
        delete_paragraph_style(s, in_use, edit)?;
    } else {
        edit_style_list(s, "Delete Style", edit)?;
    }
    Ok(json!({ "deleted": id, "layers": n }))
}

/// Why a character style can't take a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StyleNameFault {
    /// The name is empty or only spaces.
    Empty,
    /// Another character style has the name.
    InUse,
}

impl StyleNameFault {
    fn error(self, cmd: &str, name: &str) -> EngineError {
        bad(
            cmd,
            match self {
                StyleNameFault::Empty => "the style name is empty".to_owned(),
                StyleNameFault::InUse => format!("another character style is already named \"{name}\""),
            },
        )
    }
}

/// Whether character style `id` can be named `name`: not empty and no other character style's name. A name the style
/// has already is fine, also when a file gave it to two styles. Names compare exactly, without the spaces around them.
pub fn check_character_style_name(styles: &TextStyles, id: u32, name: &str) -> std::result::Result<(), StyleNameFault> {
    let name = name.trim();
    if styles.char_style(id).is_some_and(|d| d.name.trim() == name) {
        return Ok(());
    }
    if name.is_empty() {
        return Err(StyleNameFault::Empty);
    }
    if styles.character.iter().any(|d| d.id != id && d.name.trim() == name) {
        return Err(StyleNameFault::InUse);
    }
    Ok(())
}

/// [`check_character_style_name`] of the `name` in the parameters of `cmd`, when it has one.
fn check_name_param(cmd: &str, styles: &TextStyles, id: u32, p: &Value) -> Result<()> {
    let Some(name) = p.get("name").and_then(Value::as_str).map(str::trim) else { return Ok(()) };
    check_character_style_name(styles, id, name).map_err(|fault| fault.error(cmd, name))
}

/// The `name` that a rename needs. An empty one of a character style is for [`check_name_param`] to judge.
fn new_name(cmd: &str, p: &Value, paragraph: bool) -> Result<String> {
    p.get("name").and_then(Value::as_str).map(str::trim).filter(|n| !(paragraph && n.is_empty())).map(str::to_string).ok_or_else(|| bad(cmd, "missing `name`"))
}

/// A character style stores no paragraph attribute (`kinsoku`, `align`, …): `type.characterStyle.set` refuses
/// them, and so does `type.characterStyle.new`, rather than answer success for a value it drops.
fn refuse_paragraph_attrs(cmd: &str, attrs: &StyleAttrs) -> Result<()> {
    if attrs.is_empty() { Ok(()) } else { Err(bad(cmd, "character styles have no paragraph attributes")) }
}

fn rename(s: &mut Session, p: &Value, paragraph: bool) -> Result<Value> {
    let cmd = if paragraph { "type.paragraphStyle.rename" } else { "type.characterStyle.rename" };
    let mut st = styles(s)?;
    let id = lookup_id(cmd, &st, p, paragraph, false)?;
    if !paragraph {
        check_name_param(cmd, &st, id, p)?;
    }
    let name = new_name(cmd, p, paragraph)?;
    if paragraph {
        if let Some(d) = st.para_style_mut(id) {
            d.name = name.clone();
        }
    } else if let Some(d) = st.char_style_mut(id) {
        d.name = name.clone();
    }
    commit_style_list(s, "Rename Style", st)?;
    Ok(json!({ "id": id, "name": name }))
}

fn prepare_options(mut st: TextStyles, p: &Value, paragraph: bool) -> Result<(TextStyles, u32)> {
    let cmd = if paragraph { "type.paragraphStyle.set" } else { "type.characterStyle.set" };
    let id = lookup_id(cmd, &st, p, paragraph, paragraph)?;
    let (ca, pa) = parse_attrs(cmd, p.get("attrs").unwrap_or(&Value::Null))?;
    let replace = p.get("replace").and_then(Value::as_bool).unwrap_or(false);
    let clear: Vec<String> =
        p.get("clear").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
    let name = p.get("name").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()).map(str::to_string);
    let merge = |dst: &mut StyleAttrs, src: StyleAttrs| {
        if replace {
            dst.clear();
        }
        dst.extend(src);
        for k in &clear {
            dst.remove(k);
        }
    };
    if paragraph {
        let d = st.para_style_mut(id).ok_or_else(|| bad(cmd, "no such style"))?;
        merge(&mut d.char_attrs, ca);
        if replace {
            d.para_attrs.clear();
        }
        d.para_attrs.extend(pa);
        for k in &clear {
            d.para_attrs.remove(k);
        }
        if let Some(n) = name.filter(|_| id != 0) {
            d.name = n;
        }
    } else {
        refuse_paragraph_attrs(cmd, &pa)?;
        check_name_param(cmd, &st, id, p)?;
        let d = st.char_style_mut(id).ok_or_else(|| bad(cmd, "no such style"))?;
        merge(&mut d.attrs, ca);
        if let Some(n) = name {
            d.name = n;
        }
    }
    Ok((st, id))
}

/// `styles` with the Style Options `p` applied by the command's rules, for a dialog that holds an edit until OK.
pub fn edited_styles(styles: &TextStyles, p: &Value, paragraph: bool) -> Result<TextStyles> {
    Ok(prepare_options(styles.clone(), p, paragraph)?.0)
}

/// Apply Style Options to an isolated document, using exactly the command's resolution and
/// rendering logic. The source document and the caller's session/history remain untouched.
pub fn preview_options(doc: &Document, p: &Value, paragraph: bool) -> Result<Document> {
    let (new, _) = prepare_options(doc.text_styles.clone(), p, paragraph)?;
    let mut shown = doc.clone();
    apply_styles(&mut shown, &new, &[], Op::default());
    Ok(shown)
}

/// The reference application's History names for two steps, which Redefine records one after the other (#27592, #31558).
const CLEAR_CHARACTER_OVERRIDES: &str = "Clear Character Overrides";
const MODIFY_CHARACTER_STYLE: &str = "Modify named Character Style";
const CLEAR_PARAGRAPH_OVERRIDES: &str = "Clear Paragraph Overrides";
const MODIFY_PARAGRAPH_STYLE: &str = "Modify named Paragraph Style";

/// Whether the active layer is type with text in the named character or paragraph style `id`.
fn active_layer_uses(s: &Session, id: u32, paragraph: bool) -> bool {
    let text = s.active().and_then(|st| text_of(&st.doc, st.active_layer?));
    text.is_some_and(|t| {
        if paragraph {
            id != 0 && t.paragraph_runs().iter().any(|run| run.style.style_sheet == Some(id))
        } else {
            t.char_runs().iter().any(|run| run.style.style_sheet == Some(id))
        }
    })
}

/// Whether `target` is one type layer, and every paragraph of it that the range touches is in a named style.
fn in_named_paragraph_styles(s: &Session, target: &[Target]) -> bool {
    let [(layer, range)] = target else { return false };
    let Some(t) = s.active().and_then(|st| text_of(&st.doc, *layer)) else { return false };
    let (a, b) = range.unwrap_or((0, t.text.len()));
    let mut at = 0;
    t.paragraph_runs().into_iter().all(|run| {
        let start = at;
        at += run.len;
        let touched = range.is_none() || (start < b && at > a) || (a == b && a >= start && (a < at || at == t.text.len()));
        !touched || run.style.style_sheet.is_some_and(|id| id != 0)
    })
}

fn set_options(s: &mut Session, p: &Value, paragraph: bool) -> Result<Value> {
    let state = |s: &Session| s.active().and_then(|st| st.history.row_id(st.history.past_len()));
    let before = state(s);
    let (st, id) = prepare_options(styles(s)?, p, paragraph)?;
    let in_use = paragraph || s.active().is_some_and(|d| character_style_in_use(&d.doc, id));
    let layers = if in_use {
        commit(s, "Style Options", st, &[], Op::default())?
    } else {
        commit_style_list(s, "Style Options", st)?;
        0
    };
    let mut v = list(s, &json!({}), paragraph)?;
    v["layers"] = json!(layers);
    // A style of a layer that isn't active was not measured and keeps the name (#27592, #31558), as Basic Paragraph does,
    // and so does a state that an earlier command made and this one joined.
    if state(s) != before
        && active_layer_uses(s, id, paragraph)
        && let Some(st) = s.active_mut()
    {
        st.history.set_current_label(if paragraph { MODIFY_PARAGRAPH_STYLE } else { MODIFY_CHARACTER_STYLE });
    }
    v["id"] = json!(id);
    warn_kinsoku_mojikumi(p.get("attrs").unwrap_or(&Value::Null), &mut v);
    Ok(v)
}

/// `type.characterStyle.load`: adds the character styles of a PSD or PSB file to the active document.
pub const LOAD_CHARACTER_STYLES: &str = "type.characterStyle.load";
/// `type.paragraphStyle.load`: adds the paragraph styles of a PSD or PSB file to the active document.
pub const LOAD_PARAGRAPH_STYLES: &str = "type.paragraphStyle.load";

/// What a load does with a style whose name the document already has.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Duplicates {
    Replace,
    Skip,
}

/// The command that loads one kind of style, and the kind's name in its messages.
fn load_command(paragraph: bool) -> (&'static str, &'static str) {
    if paragraph { (LOAD_PARAGRAPH_STYLES, "paragraph") } else { (LOAD_CHARACTER_STYLES, "character") }
}

/// The styles of one kind in the file a load names, the other list left empty: `data` (base64, the web's picker) or
/// `path`. Any `data`, a null too, wins over `path`: the automation policy lets a call with `data` through as one that
/// opens no file.
fn file_styles(p: &Value, paragraph: bool) -> Result<TextStyles> {
    use photocraft_io::text_styles_map as map;
    let (cmd, kind) = load_command(paragraph);
    let (name, found) = match (p.get("data"), p.get("path").and_then(Value::as_str)) {
        (Some(data), _) => {
            let bytes = data.as_str().and_then(photocraft_paint::tile::b64_decode).ok_or_else(|| bad(cmd, "`data` is not base64"))?;
            ("the file", map::styles_of_bytes(bytes))
        }
        #[cfg(any(unix, windows))]
        (None, Some(path)) => (path, map::styles_of_file(std::path::Path::new(path))),
        #[cfg(not(any(unix, windows)))]
        (None, Some(path)) => return Err(EngineError::Other(format!("cannot read {path}: no file system on the web"))),
        (None, None) => return Err(bad(cmd, "missing `path` (.psd or .psb file) or `data`")),
    };
    let mut styles = found.map_err(|e| EngineError::Other(format!("no {kind} styles were loaded, {name} could not be read as a PSD or PSB file: {e}")))?;
    if paragraph {
        styles.character.clear();
        // Every document has Basic Paragraph: a file's sheet of that name is neither counted nor loaded (#31490).
        styles.paragraph.retain(|d| d.name != ts::BASIC_PARAGRAPH);
    } else {
        styles.paragraph.clear();
    }
    if style_count(&styles) == 0 {
        return Err(EngineError::Other(format!("no {kind} styles were loaded, {name} has none")));
    }
    Ok(styles)
}

fn style_count(styles: &TextStyles) -> usize {
    styles.character.len() + styles.paragraph.len()
}

/// Splits the styles of a file into those whose names `own` has and the new ones.
fn split_known(file: TextStyles, own: &TextStyles) -> (TextStyles, TextStyles) {
    let (known_c, new_c) = file.character.into_iter().partition(|d| own.character.iter().any(|o| o.name == d.name));
    let (known_p, new_p) = file.paragraph.into_iter().partition(|d| own.paragraph.iter().any(|o| o.name == d.name));
    (TextStyles { character: known_c, paragraph: known_p, ..Default::default() }, TextStyles { character: new_c, paragraph: new_p, ..Default::default() })
}

/// The styles of a file that a load brings into the active document.
#[derive(Clone, Debug, PartialEq)]
pub struct StylesToLoad {
    /// Those whose names the document has.
    known: TextStyles,
    new: TextStyles,
}

impl StylesToLoad {
    pub fn unique(&self) -> usize {
        style_count(&self.new)
    }

    pub fn duplicates(&self) -> usize {
        style_count(&self.known)
    }
}

/// The styles a load of the file in `p` finds. Reads the file and changes nothing: the panel asks its question with
/// these, and asks again when they are others at the answer.
pub fn styles_to_load(s: &Session, p: &Value, paragraph: bool) -> Result<StylesToLoad> {
    let (known, new) = split_known(file_styles(p, paragraph)?, &styles(s)?);
    Ok(StylesToLoad { known, new })
}

/// What a load does with the file in `p` for the active document: the answer for names it has, and the file's styles
/// split into those it has and the new ones. Refuses what the load must refuse before it changes anything: an
/// unusable `duplicates`, a file that is unreadable or holds no style of the kind, known names without an answer, and new
/// names without a free style id.
fn load_plan(s: &Session, p: &Value, paragraph: bool) -> Result<(Option<Duplicates>, StylesToLoad)> {
    let (cmd, kind) = load_command(paragraph);
    let choice = match p.get("duplicates") {
        None | Some(Value::Null) => None,
        Some(v) => Some(match v.as_str() {
            Some("replace") => Duplicates::Replace,
            Some("skip") => Duplicates::Skip,
            _ => return Err(bad(cmd, format!("`duplicates` must be \"replace\" or \"skip\", got {v}"))),
        }),
    };
    let found = styles_to_load(s, p, paragraph)?;
    let (added, duplicates) = (found.unique(), found.duplicates());
    if duplicates > 0 && choice.is_none() {
        return Err(EngineError::Other(format!(
            "no {kind} styles were loaded: {added} of the file are unique and {duplicates} are duplicates of names the document has; pass `duplicates`: \"replace\" or \"skip\""
        )));
    }
    if added > 0 {
        crate::type_extra_cmds::check_ids_free(s, &found.new)?;
    }
    Ok((choice, found))
}

fn load_styles(s: &mut Session, p: &Value, paragraph: bool) -> Result<Value> {
    let (choice, StylesToLoad { known, new }) = load_plan(s, p, paragraph)?;
    // `float_cmds` leaves a floating selection floating for the loads, so that the file is read once and every refusal
    // above comes before the piece drops. The Move is a step of its own, whatever key the caller gave the load.
    if s.active().is_some_and(|st| photocraft_engine_core::float_cmds::floating(st).is_some()) {
        let key = s.coalesce_request.take();
        let dropped = photocraft_engine_core::float_cmds::drop_floating(s);
        s.coalesce_request = key;
        dropped?;
    }
    let (added, duplicates, mut layers) = (style_count(&new), style_count(&known), 0);
    let label = if paragraph { "Load Paragraph Styles" } else { "Load Character Styles" };
    let replace = duplicates > 0 && choice == Some(Duplicates::Replace);
    if replace {
        let before = styles(s)?;
        let mut st = before.clone();
        for own in &mut st.character {
            if let Some(def) = known.character.iter().find(|d| d.name == own.name) {
                own.attrs.clone_from(&def.attrs);
            }
        }
        for own in &mut st.paragraph {
            if let Some(def) = known.paragraph.iter().find(|d| d.name == own.name) {
                own.para_attrs.clone_from(&def.para_attrs);
                own.char_attrs.clone_from(&def.char_attrs);
            }
        }
        // A file whose settings the document already has takes no step.
        if st != before {
            layers = commit(s, label, st, &[], Op::default())?;
        }
    }
    // The new names never belong to a step, whatever the answer: undoing Replace keeps them, as after Skip. They come
    // last: Undo can't remove them, so a Replace that fails must not leave them behind.
    if added > 0 {
        crate::type_extra_cmds::add_styles_outside_history(s, label, &new)?;
    }
    let (replaced, skipped) = if replace { (duplicates, 0) } else { (0, duplicates) };
    Ok(json!({ "added": added, "replaced": replaced, "skipped": skipped, "layers": layers }))
}

fn apply(s: &mut Session, p: &Value, paragraph: bool) -> Result<Value> {
    let cmd = if paragraph { "type.paragraphStyle.apply" } else { "type.characterStyle.apply" };
    let st = styles(s)?;
    let id = match p.get("id") {
        None | Some(Value::Null) => 0,
        Some(_) => lookup_id(cmd, &st, p, paragraph, true)?,
    };
    let target = target_ranges(s, p)?;
    let clear = p.get("clearOverrides").and_then(Value::as_bool).unwrap_or(false);
    let r = Some(id).filter(|i| *i != 0);
    // The style in use takes no step, as in the reference application: local attributes stay unless `clearOverrides` asks (#31485).
    if paragraph && !clear && s.active().is_some_and(|d| paragraph_style_in_use(&d.doc, &target, r)) {
        return Ok(json!({ "id": id, "layers": 0, "current": current(s, p) }));
    }
    let op = if paragraph {
        Op { set_para: Some(r), clear_para: clear, clear_char: clear, ..Op::default() }
    } else {
        Op { set_char: Some(r), clear_char: clear, ..Op::default() }
    };
    // None, Basic Paragraph and several layers at once were not measured and keep the name (#27592, #31558).
    let label = match (r, target.as_slice()) {
        (Some(_), [_]) if paragraph => "Apply named Paragraph Style",
        _ if paragraph => "Apply Paragraph Style",
        (Some(_), [_]) => "Apply named Character Style",
        _ => "Apply Character Style",
    };
    let n = commit(s, label, st, &target, op)?;
    Ok(json!({ "id": id, "layers": n, "current": current(s, p) }))
}

fn clear_override(s: &mut Session, p: &Value, paragraph: bool) -> Result<Value> {
    let st = styles(s)?;
    let target = target_ranges(s, p)?;
    let op = if paragraph { Op { clear_para: true, clear_char: true, ..Op::default() } } else { Op { clear_char: true, ..Op::default() } };
    // In a text edit and on text in Basic Paragraph it was not measured and keeps the name (#27592, #31558).
    let label = match paragraph {
        _ if s.coalesce_request.is_some() => "Clear Override",
        true if in_named_paragraph_styles(s, &target) => CLEAR_PARAGRAPH_OVERRIDES,
        true => "Clear Override",
        false => CLEAR_CHARACTER_OVERRIDES,
    };
    let n = commit(s, label, st, &target, op)?;
    Ok(json!({ "layers": n, "current": current(s, p) }))
}

/// The basic character attributes: the font with its style, size, leading, kerning (automatic and manual), tracking and
/// colour. Redefine stores them all when the text has overrides, differs from the redefined style and is evenly formatted.
const BASIC_CHAR_ATTRS: [&str; 11] =
    ["font_family", "font_style", "postscript_name", "weight", "italic", "size_pt", "leading_pt", "kerning", "kern", "tracking", "color"];

/// Whether all targeted text is formatted like `run`, the sampled run. A caret targets the sampled run alone.
fn evenly_formatted(s: &Session, p: &Value, run: &CharStyle) -> Result<bool> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    Ok(target_ranges(s, p)?.into_iter().all(|(id, range)| {
        let Some(t) = text_of(&st.doc, id) else { return true };
        let (a, b) = range.unwrap_or((0, t.text.len()));
        let mut at = 0;
        t.char_runs().into_iter().all(|r| {
            let start = at;
            at += r.len;
            start >= b || at <= a || a == b || r.style == *run
        })
    }))
}

fn redefine(s: &mut Session, p: &Value, paragraph: bool) -> Result<Value> {
    let cmd = if paragraph { "type.paragraphStyle.redefine" } else { "type.characterStyle.redefine" };
    let mut st = styles(s)?;
    let (run, para, layer, span) = sample(s, p).ok_or_else(|| bad(cmd, "select type to redefine the style from"))?;
    let id = match id_param(cmd, p)? {
        Some(_) => lookup_id(cmd, &st, p, paragraph, paragraph)?,
        None if paragraph => para.style_sheet.unwrap_or(0),
        None => run.style_sheet.ok_or_else(|| bad(cmd, "the selected text has no character style"))?,
    };
    // Redefine was measured outside a text edit, on text with something the style lacks (#27592, #31558).
    let mut two_states = s.coalesce_request.is_none() && span.0 < span.1;
    // All the text that lets go of its overrides in the first state, when that is more than the sampled run.
    let mut cleared = Vec::new();
    if paragraph {
        cleared = target_ranges(s, p)?;
        let overridden = current(s, p).is_some_and(|c| c["paragraphOverride"] == true || c["characterOverride"] == true);
        // The style of the text itself was measured, on one active layer in named styles.
        let active = s.active().is_some_and(|d| d.active_layer == Some(layer));
        two_states &= id != 0 && para.style_sheet == Some(id) && active && overridden && in_named_paragraph_styles(s, &cleared);
        let char_keys: HashSet<String> = run.style_sheet.and_then(|c| st.char_style(c)).map(|d| d.attrs.keys().cloned().collect()).unwrap_or_default();
        let c_over: StyleAttrs = st.char_overrides(&run, Some(id).filter(|i| *i != 0), FAMILY).into_iter().filter(|(k, _)| !char_keys.contains(k)).collect();
        let base_para = st.resolve_para(Some(id));
        let p_over = ts::diff_attrs(&para, &base_para);
        // Overrides past the sampled run are not the style's to take.
        two_states &= !(c_over.is_empty() && p_over.is_empty());
        let d = st.para_style_mut(id).ok_or_else(|| bad(cmd, "no such style"))?;
        d.char_attrs.extend(c_over);
        d.para_attrs.extend(p_over);
    } else {
        // Against the style in use: `id` can name another one, which the text may differ from without any override.
        let overridden = !st.char_overrides(&run, para.style_sheet, FAMILY).is_empty();
        let fill = overridden && evenly_formatted(s, p, &run)?;
        let in_style = run.style_sheet == Some(id);
        let run = CharStyle { style_sheet: Some(id), ..run };
        let over = st.char_overrides(&run, para.style_sheet, FAMILY);
        two_states &= !(in_style && over.is_empty());
        let d = st.char_style_mut(id).ok_or_else(|| bad(cmd, "no such style"))?;
        // Text that already looks like another style than its own adds nothing to that one.
        if fill && !over.is_empty() {
            d.attrs.extend(ts::char_attrs(&run).into_iter().filter(|(k, _)| BASIC_CHAR_ATTRS.contains(&k.as_str())));
        }
        d.attrs.extend(over);
    }
    // The sampled run gets the style (its overrides are now part of it); others follow.
    let target = [(layer, Some(span))];
    let op = if paragraph { Op { set_para: Some(Some(id).filter(|i| *i != 0)), ..Op::default() } } else { Op { set_char: Some(Some(id)), ..Op::default() } };
    // Two states, as in the reference application: the text lets go of its overrides, then the style takes them.
    // Anything else stays the one state it was.
    if two_states {
        let old = styles(s)?;
        let written = s.active().and_then(|st| text_of(&st.doc, layer)).cloned();
        let (clear, modify) = if paragraph { (CLEAR_PARAGRAPH_OVERRIDES, MODIFY_PARAGRAPH_STYLE) } else { (CLEAR_CHARACTER_OVERRIDES, MODIFY_CHARACTER_STYLE) };
        s.edit(clear, |doc, _| {
            let drop = Op { clear_char: true, clear_para: paragraph, ..Op::default() };
            if !cleared.is_empty() {
                apply_styles(doc, &old, &cleared, drop);
            }
            // The paragraphs keep their styles until the second state: the run can go on into one of another style.
            // Their overrides were dropped above, for the requested paragraphs only: the run's span can reach others.
            Ok(apply_styles(doc, &old, &target, Op { set_char: op.set_char, clear_para: false, ..drop }))
        })?;
        let modified = s.edit(modify, |doc, _| {
            // From the text as it was before the first state: a run over paragraphs of different styles can have more
            // overrides than the style took, and those stay.
            if let (Some(LayerContent::Text(t)), Some(written)) = (doc.layer_mut(layer).map(|l| &mut l.content), written) {
                *t = written;
            }
            Ok(apply_styles(doc, &st, &target, op))
        });
        return match modified {
            Ok(n) => Ok(json!({ "id": id, "layers": n, "current": current(s, p) })),
            Err(error) => {
                s.rollback();
                Err(error)
            }
        };
    }
    let n = commit(s, if paragraph { "Redefine Paragraph Style" } else { "Redefine Character Style" }, st, &target, op)?;
    Ok(json!({ "id": id, "layers": n, "current": current(s, p) }))
}

macro_rules! target_doc {
    () => {
        r#""layer":id? | "layers":[id]? (default: the selected type layers),"range":[startChar,endChar]? (one layer; default all text)"#
    };
}
macro_rules! attrs_doc {
    () => {
        r##""attrs":{model fields as in type.info ("size_pt":36,"font_family":"Inter","align":"Center","tsume":0..=1,…) or Character/Paragraph panel keys as in type.setStyle ("size":36,"font":"Inter","color":"#rrggbb","align":"center",…; a "features" or "variations" object sets the style's whole list, it does not add to the features the style has)}"##
    };
}

macro_rules! style_specs {
    ($paragraph:expr, $prefix:literal, $noun:literal) => {
        vec![
            CommandSpec {
                id: concat!($prefix, ".new"),
                label: concat!("New ", $noun, " Style"),
                menu: &[],
                shortcut: None,
                params: concat!(r#"{"name":str?,"#, attrs_doc!(), r#"?,"fromSelection":bool=true (start from the targeted text's formatting),"apply":bool=false,"#, target_doc!(), r#"} → {"id","name"}"#),
                enabled: has_doc,
                journal: true,
                run: |s, p| new_style(s, p, $paragraph),
            },
            CommandSpec { id: concat!($prefix, ".duplicate"), label: "Duplicate Style", menu: &[], shortcut: None, params: r#"{"id":u32}"#, enabled: has_doc, journal: true, run: |s, p| duplicate(s, p, $paragraph) },
            CommandSpec { id: concat!($prefix, ".delete"), label: "Delete Style", menu: &[], shortcut: None, params: r#"{"id":u32} (text keeps its formatting as overrides)"#, enabled: has_doc, journal: true, run: |s, p| delete(s, p, $paragraph) },
            CommandSpec { id: concat!($prefix, ".rename"), label: "Rename Style", menu: &[], shortcut: None, params: r#"{"id":u32,"name":str}"#, enabled: has_doc, journal: true, run: |s, p| rename(s, p, $paragraph) },
            CommandSpec {
                id: concat!($prefix, ".set"),
                label: concat!($noun, " Style Options"),
                menu: &[],
                shortcut: None,
                params: concat!(r#"{"id":u32 (paragraph: 0 = Basic Paragraph),"name":str?,"#, attrs_doc!(), r#","replace":bool=false (drop attributes not given),"clear":[field]?} (text using the style updates, overrides kept)"#),
                enabled: has_doc,
                journal: true,
                run: |s, p| set_options(s, p, $paragraph),
            },
            CommandSpec {
                id: concat!($prefix, ".apply"),
                label: concat!("Apply ", $noun, " Style"),
                menu: &[],
                shortcut: None,
                params: concat!(r#"{"id":u32|0|null (0/null: None / Basic Paragraph),"clearOverrides":bool=false (Alt-click),"#, target_doc!(), "}"),
                enabled: has_target,
                journal: true,
                run: |s, p| apply(s, p, $paragraph),
            },
            CommandSpec {
                id: concat!($prefix, ".redefine"),
                label: concat!("Redefine ", $noun, " Style"),
                menu: &[],
                shortcut: None,
                params: concat!(r#"{"id":u32? (default: the targeted text's style),"#, target_doc!(), "} (the style takes the formatting of the start of the targeted text)"),
                enabled: has_target,
                journal: true,
                run: |s, p| redefine(s, p, $paragraph),
            },
            CommandSpec { id: concat!($prefix, ".clearOverride"), label: "Clear Override", menu: &[], shortcut: None, params: concat!("{", target_doc!(), "}"), enabled: has_target, journal: true, run: |s, p| clear_override(s, p, $paragraph) },
            CommandSpec {
                id: concat!($prefix, ".list"),
                label: concat!("List ", $noun, " Styles"),
                menu: &[],
                shortcut: None,
                params: concat!("{", target_doc!(), r#"} → {"styles":[{"id","name",attributes,"resolved"}],"current":{"character":id|null (mixed),"characterOverride":bool,"paragraph":id|null,"paragraphOverride":bool},"warnings":[string] (a style whose id repeats an earlier one is left out and named)}"#),
                enabled: has_doc,
                journal: false,
                run: |s, p| list(s, p, $paragraph),
            },
        ]
    };
}

macro_rules! load_spec {
    ($paragraph:expr, $id:expr, $label:literal) => {
        CommandSpec {
            id: $id,
            label: $label,
            menu: &[],
            shortcut: None,
            params: r#"{"path":".psd or .psb file"?,"data":base64 bytes? (instead of a path),"duplicates":"replace"|"skip"? (for names the document has; without it such a file is refused with both counts)} → {"added","replaced","skipped","layers"}"#,
            enabled: has_doc,
            journal: true,
            run: |s, p| load_styles(s, p, $paragraph),
        }
    };
}

pub fn specs() -> Vec<CommandSpec> {
    let mut v = style_specs!(false, "type.characterStyle", "Character");
    v.push(load_spec!(false, LOAD_CHARACTER_STYLES, "Load Character Styles"));
    v.extend(style_specs!(true, "type.paragraphStyle", "Paragraph"));
    v.push(load_spec!(true, LOAD_PARAGRAPH_STYLES, "Load Paragraph Styles"));
    v
}

#[cfg(test)]
#[path = "../character_styles_history_names_tests.rs"]
mod character_styles_history_names_tests;
#[cfg(test)]
#[path = "../paragraph_styles_history_names_tests.rs"]
mod paragraph_styles_history_names_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "../character_style_set_ranges_tests.rs"]
mod character_style_set_ranges_tests;

#[cfg(test)]
#[path = "../paragraph_style_set_invalid_values_tests.rs"]
mod paragraph_style_set_invalid_values_tests;

#[cfg(test)]
#[path = "../character_styles_redefine_tests.rs"]
mod character_styles_redefine_tests;

#[cfg(test)]
#[path = "../character_styles_list_history_tests.rs"]
mod character_styles_list_history_tests;

#[cfg(test)]
#[path = "../paragraph_styles_list_history_tests.rs"]
mod paragraph_styles_list_history_tests;

#[cfg(test)]
#[path = "../paragraph_styles_duplicate_tests.rs"]
mod paragraph_styles_duplicate_tests;

#[cfg(test)]
#[path = "../paragraph_styles_click_in_use_tests.rs"]
mod paragraph_styles_click_in_use_tests;

#[cfg(test)]
#[path = "../character_style_set_features_tests.rs"]
mod character_style_set_features_tests;

#[cfg(test)]
#[path = "../character_style_name_check_tests.rs"]
mod character_style_name_check_tests;
