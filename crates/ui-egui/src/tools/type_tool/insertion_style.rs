//! A caret's pending style is view state; inserted runs still travel through `type.edit`.
//! Styled Copy/Cut while editing keeps character runs in-app (#18251).
use craft::text::ui::editor::{EditKind, TextSelection};

use super::options_bar::styles_at;
use super::{LayerId, PhotocraftApp, json, text_layer};
use crate::state::{StyledTextClipboard, TextEdit, TypeInsertionStyle};

pub(in crate::tools) fn pending(app: &PhotocraftApp) -> Option<&TypeInsertionStyle> {
    let ed = app.ui.text_edit.as_ref()?;
    let p = app.ui.type_insertion_style.as_ref()?;
    let st = app.session.active()?;
    (st.doc.id.0 == p.document && ed.layer == p.layer && ed.session == p.session && ed.caret == ed.anchor && ed.caret == p.caret && st.revision == p.revision)
        .then_some(p)
}

/// The size, baseline shift and character toggles the user set at a bare caret, which the next inserted character takes
/// as a typed one does ([`pending_run`]), as character keys. `None` without any waiting here.
pub(crate) fn pending_settings(app: &PhotocraftApp) -> Option<serde_json::Value> {
    let p = pending(app)?;
    let mut settings = p.toggles.clone();
    if p.size_explicit {
        settings.insert("size".into(), json!(p.style.size_pt));
    }
    if p.baseline_shift_explicit {
        settings.insert("baselineShift".into(), json!(p.style.baseline_shift_pt));
    }
    (!settings.is_empty()).then_some(serde_json::Value::Object(settings))
}

/// Backspace/Delete select the removed character before replacing it; the typing font survives that.
fn pending_across_deletion(app: &PhotocraftApp, start: usize, end: usize, kind: EditKind) -> Option<TypeInsertionStyle> {
    if kind != EditKind::Deleted {
        return None;
    }
    let ed = app.ui.text_edit.as_ref()?;
    let p = app.ui.type_insertion_style.as_ref()?;
    let st = app.session.active()?;
    (st.doc.id.0 == p.document && ed.layer == p.layer && ed.session == p.session && st.revision == p.revision && (p.caret == start || p.caret == end))
        .then(|| p.clone())
}

pub(super) fn shown(app: &PhotocraftApp, c: &mut photocraft_doc::text::CharStyle) {
    if let Some(p) = pending(app) {
        // The pending style is a snapshot. Apply its font fields when show_run_font is false,
        // the parts of a pasted style, its explicit size and baseline shift, and its toggles (including resets). All other
        // fields come from the caret's current inherited style, which can change after Backspace (#33788).
        let (size, shift) = (c.size_pt, c.baseline_shift_pt);
        if !p.show_run_font {
            c.font_family.clone_from(&p.style.font_family);
            c.font_style.clone_from(&p.style.font_style);
            c.weight = p.style.weight;
            c.italic = p.style.italic;
            c.postscript_name.clone_from(&p.style.postscript_name);
            c.variations.clone_from(&p.style.variations);
        }
        // The parts of a pasted style that no toggle holds (#28247).
        keep_pasted_parts(c, p);
        c.size_pt = if p.size_explicit { p.style.size_pt } else { size };
        c.baseline_shift_pt = if p.baseline_shift_explicit { p.style.baseline_shift_pt } else { shift };
        apply_toggles(c, &p.toggles);
    }
}

fn apply_toggles(style: &mut photocraft_doc::text::CharStyle, toggles: &serde_json::Map<String, serde_json::Value>) {
    if !toggles.is_empty() {
        photocraft_engine::type_cmds::apply_char_props(style, &serde_json::Value::Object(toggles.clone()));
    }
}

fn update_caret_style(app: &mut PhotocraftApp, update: impl FnOnce(&mut TypeInsertionStyle, &photocraft_doc::TextLayer)) -> bool {
    if app.ui.text_edit.as_ref().is_none_or(|ed| ed.caret != ed.anchor) {
        return false;
    }
    crate::type_transform::finish(app);
    let Some(ed) = app.ui.text_edit.as_ref() else { return false };
    // Empty layers already have a persistent typing run; there are no earlier letters to protect.
    if app.session.active().and_then(|st| text_layer(&st.doc, LayerId(ed.layer))).is_some_and(|t| t.text.is_empty()) {
        return false;
    }
    let Some((mut style, _)) = styles_at(app) else { return false };
    let Some(st) = app.session.active() else { return false };
    let Some(t) = text_layer(&st.doc, LayerId(ed.layer)) else { return false };
    let (show_run_font, size_explicit, baseline_shift_explicit, toggles) = if let Some(p) = pending(app) {
        if p.show_run_font {
            keep_requested_font(&mut style, &p.style);
            keep_pasted_parts(&mut style, p);
        }
        (p.show_run_font, p.size_explicit, p.baseline_shift_explicit, p.toggles.clone())
    } else {
        (false, false, false, serde_json::Map::new())
    };
    let mut next = TypeInsertionStyle {
        document: st.doc.id.0,
        layer: ed.layer,
        session: ed.session.clone(),
        revision: st.revision,
        caret: ed.caret,
        style,
        show_run_font,
        size_explicit,
        baseline_shift_explicit,
        toggles,
    };
    update(&mut next, t);
    app.ui.type_insertion_style = Some(next);
    // A style waiting at the caret leaves the revision the paste's name is keyed to.
    app.ctx().data_mut(|data| data.remove::<PasteLabel>(paste_label_key()));
    true
}

pub(super) fn set_font(app: &mut PhotocraftApp, props: &serde_json::Value) -> bool {
    if props.get("font").is_none() && props.get("fontStyle").is_none() {
        return false;
    }
    update_caret_style(app, |next, _| {
        photocraft_engine::type_cmds::apply_char_props(&mut next.style, props);
        next.show_run_font = false;
        next.size_explicit |= props.get("size").is_some_and(serde_json::Value::is_number);
        next.baseline_shift_explicit |= props.get("baselineShift").is_some_and(serde_json::Value::is_number);
        for (key, value) in &mut next.toggles {
            if let Some(set) = props.get(key) {
                value.clone_from(set);
            }
        }
    })
}

/// A size entered in the options bar, Character panel or task bar at a bare caret in non-empty text (#34075) is for
/// the characters typed next there. `metricsAsShown` sizes are in the points those fields show, so a scaled layer
/// stores its own. `false` when the size is not the caret's, or is one the layer cannot store.
pub(super) fn set_size(app: &mut PhotocraftApp, props: &serde_json::Value) -> bool {
    let Some(mut size) = props.get("size").and_then(serde_json::Value::as_f64) else { return false };
    if props.get("metricsAsShown").and_then(serde_json::Value::as_bool) == Some(true) {
        // A free-transform box released but not committed still changes the layer's scale: read the scale after it.
        if app.ui.text_edit.as_ref().is_some_and(|ed| ed.caret == ed.anchor) {
            crate::type_transform::finish(app);
        }
        size = photocraft_engine::type_cmds::stored_type_size(size, f64::from(super::defaults::shown_scale(app)));
    }
    // A size the layer refuses would refuse the next letters with it.
    if photocraft_engine::type_cmds::check_size_tracking(&json!({ "size": size })).is_err() {
        return clear_inherited_size(app, size);
    }
    let set = update_caret_style(app, |next, _| {
        next.style.size_pt = size as f32;
        next.size_explicit = true;
    });
    if set {
        drop_if_inherited(app);
    }
    set
}

/// A size the layer cannot store that the caret's run itself has (imported text can inherit one) is that run's size set
/// back: it ends the pending size, keeping a pending font and toggles. Any other such size is left to `type.setStyle`,
/// which refuses it.
fn clear_inherited_size(app: &mut PhotocraftApp, size: f64) -> bool {
    let Some(inherited) = inherited_size(app) else { return false };
    if !same_size(size as f32, inherited) {
        return false;
    }
    let set = update_caret_style(app, |next, _| {
        next.style.size_pt = inherited;
        next.size_explicit = false;
    });
    if set {
        drop_if_inherited(app);
    }
    set
}

/// The size of the run the caret inherits from, without the size waiting at the caret.
fn inherited_size(app: &mut PhotocraftApp) -> Option<f32> {
    let waiting = app.ui.type_insertion_style.take();
    let size = styles_at(app).map(|(c, _)| c.size_pt);
    app.ui.type_insertion_style = waiting;
    size
}

/// A size that went through the fields' unit and the layer's scale comes back with a rounding error.
fn same_size(a: f32, b: f32) -> bool {
    (a - b).abs() <= (b * 1e-5).min(1e-3)
}

/// ⇧⌘> / ⇧⌘< (with or without ⌥) at a bare caret in non-empty text (#17903): steps only the pending
/// typing size in layer-shown points, leaving existing characters untouched.
pub(super) fn step_size(app: &mut PhotocraftApp, by: f32) -> bool {
    update_caret_style(app, |next, t| {
        next.style.size_pt = (next.style.size_pt + by / t.shown_scale())
            .clamp(photocraft_engine::type_cmds::TYPE_SIZE_MIN_PT as f32, photocraft_engine::type_cmds::TYPE_SIZE_MAX_PT as f32);
        next.size_explicit = true;
    })
}

/// ⇧⌥↑ / ⇧⌥↓ at a bare caret in non-empty text (#17903): steps only the pending baseline shift.
pub(super) fn step_baseline_shift(app: &mut PhotocraftApp, by: f32) -> bool {
    update_caret_style(app, |next, _| {
        let base = if next.style.baseline_shift_pt.is_finite() { next.style.baseline_shift_pt } else { 0.0 };
        next.style.baseline_shift_pt =
            (base + by).clamp(-photocraft_engine::type_cmds::BASELINE_SHIFT_MAX_PT, photocraft_engine::type_cmds::BASELINE_SHIFT_MAX_PT);
        next.baseline_shift_explicit = true;
    })
}

/// ⇧⌘K/U/B/I/ at a bare caret in non-empty text (#28585): flips the toggle for the characters typed next only.
/// `flipped` gives the `type.edit` run key and value that turn it over in the caret's style. The reset keys (#28588)
/// give their setting's default.
pub(super) fn toggle(app: &mut PhotocraftApp, flipped: impl FnOnce(&photocraft_doc::text::CharStyle) -> Option<(&'static str, serde_json::Value)>) {
    update_caret_style(app, |next, _| {
        if let Some((key, value)) = flipped(&next.style) {
            next.toggles.insert(key.to_owned(), value);
            apply_toggles(&mut next.style, &next.toggles);
        }
    });
    drop_if_inherited(app);
}

/// Set back to what the caret inherits, nothing is pending: typing joins the run it is in. A size that went through
/// the fields' unit and the layer's scale comes back with a rounding error, which is no change either.
fn drop_if_inherited(app: &mut PhotocraftApp) {
    let Some(mut next) = app.ui.type_insertion_style.take() else { return };
    if let Some((inherited, _)) = styles_at(app) {
        if same_size(next.style.size_pt, inherited.size_pt) {
            next.style.size_pt = inherited.size_pt;
            next.size_explicit = false;
        }
        if next.style == inherited {
            return;
        }
    }
    app.ui.type_insertion_style = Some(next);
}

/// The run key that carries what a pasted style replaces as a whole: the face, its axes, the features, the roman
/// rotation and the character style.
const PASTED_STYLE: &str = "pastedStyle";

/// Paste Text Attributes at a caret (#28247): the characters typed next get the first style of the styled copy, no
/// existing character changes. Without a copied style nothing happens. Whether the document changed.
pub(crate) fn paste_attributes_at_caret(app: &mut PhotocraftApp) -> Result<bool, String> {
    let Some(clip) = app.ui.styled_text_clipboard.as_ref() else { return Ok(false) };
    let Some((_, copied)) = clip.runs.first() else { return Ok(false) };
    let copied = copied.clone();
    let source_sheet = clip.character_styles.iter().find(|sheet| Some(sheet.id) == copied.style_sheet).cloned();
    // The copy may come from another document, where the same id names another character style.
    let sheet = source_sheet.as_ref().and_then(|source| {
        let styles = &app.session.active()?.doc.text_styles.character;
        styles.iter().find(|sheet| sheet.name == source.name && sheet.attrs == source.attrs).map(|sheet| sheet.id)
    });
    let mut props = run_props(0, 0, &copied, source_sheet.as_ref());
    if let Some(props) = props.as_object_mut() {
        // The range is known only once something is typed.
        props.remove("start");
        props.remove("end");
    }
    let styled = update_caret_style(app, |next, _| {
        photocraft_engine::type_cmds::apply_char_props(&mut next.style, &props);
        keep_requested_font(&mut next.style, &copied);
        next.style.variations.retain(|axis| axis.value.is_finite());
        next.style.features.clone_from(&copied.features);
        next.style.rotate_roman = copied.rotate_roman;
        next.style.style_sheet = sheet;
        next.show_run_font = false;
        next.size_explicit = props.get("size").is_some();
        next.baseline_shift_explicit = props.get("baselineShift").is_some();
        next.toggles = props.as_object().cloned().unwrap_or_default();
        // The font, size and baseline shift are kept in `style`, where a later choice at this caret changes them.
        for key in ["font", "weight", "italic", "size", "baselineShift"] {
            next.toggles.remove(key);
        }
    });
    if styled {
        return Ok(false);
    }
    // A layer without text has no characters to protect: its typing run takes the style, as a font chosen there does.
    let Some(ed) = app.ui.text_edit.as_ref().filter(|ed| ed.caret == ed.anchor) else { return Ok(false) };
    let params = json!({"layer": ed.layer, "runs": [run_props(0, 0, &copied, source_sheet.as_ref())], "coalesce": ed.session});
    app.run("type.edit", params).map(|_| true)
}

/// Takes over the parts of a pasted style that no toggle holds.
fn keep_pasted_parts(style: &mut photocraft_doc::text::CharStyle, from: &TypeInsertionStyle) {
    if from.toggles.contains_key(PASTED_STYLE) {
        style.features.clone_from(&from.style.features);
        style.rotate_roman = from.style.rotate_roman;
        style.style_sheet = from.style.style_sheet;
    }
}

fn keep_requested_font(style: &mut photocraft_doc::text::CharStyle, chosen: &photocraft_doc::text::CharStyle) {
    style.font_family.clone_from(&chosen.font_family);
    style.font_style.clone_from(&chosen.font_style);
    style.weight = chosen.weight;
    style.italic = chosen.italic;
    style.postscript_name.clone_from(&chosen.postscript_name);
    style.variations.clone_from(&chosen.variations);
}

/// Runs a command that changes no character at the caret, so the style chosen there for the characters typed next stays.
pub(crate) fn run_keeping_caret_style(app: &mut PhotocraftApp, command: &str, params: serde_json::Value) -> Result<(), String> {
    let kept = pending(app).cloned();
    app.run(command, params)?;
    if let (Some(mut kept), Some(st)) = (kept, app.session.active()) {
        kept.revision = st.revision;
        app.ui.type_insertion_style = Some(kept);
    }
    Ok(())
}

/// Keeps pending choices after a character change at the same caret. Metrics just written to the
/// document are inherited from it, and pending overrides for other metrics stay in the layer's own units.
pub(super) fn rebase(app: &mut PhotocraftApp, mut kept: TypeInsertionStyle, props: &serde_json::Value) {
    let Some((mut style, _)) = styles_at(app) else { return };
    let Some(st) = app.session.active() else { return };
    let chosen = &kept.style;
    // A font the change itself sets replaces the requested one the caret was holding.
    if props.get("font").is_some() || props.get("fontStyle").is_some() {
        kept.show_run_font = false;
    } else {
        keep_requested_font(&mut style, chosen);
    }
    if props.get("size").is_some() {
        kept.size_explicit = false;
    } else if kept.size_explicit {
        style.size_pt = chosen.size_pt;
    }
    if props.get("baselineShift").is_some() || props.get("baselineShiftBy").is_some() {
        kept.baseline_shift_explicit = false;
    } else if kept.baseline_shift_explicit {
        style.baseline_shift_pt = chosen.baseline_shift_pt;
    }
    // So do the parts of a pasted style that no toggle holds, with what the change itself set on top.
    if kept.toggles.contains_key(PASTED_STYLE) {
        keep_pasted_parts(&mut style, &kept);
        let own = json!({"features": props.get("features"), "rotateRoman": props.get("rotateRoman")});
        photocraft_engine::type_cmds::apply_char_props(&mut style, &own);
    }
    // A toggle the change set itself is in the document now; the other pending ones stay.
    // The engine ignores a vertical scale of 0 %, so that one replaces nothing.
    kept.toggles.retain(|key, _| props.get(key).is_none_or(|value| key == "verticalScale" && value.as_f64() == Some(0.0)));
    apply_toggles(&mut style, &kept.toggles);
    // An axis the change set itself wins over the chosen font's saved value; the others stay as chosen.
    if let Some(axes) = props.get("variations").and_then(serde_json::Value::as_object) {
        for (axis, value) in axes {
            let Some(value) = value.as_f64() else { continue };
            match style.variations.iter_mut().find(|v| v.axis == *axis) {
                Some(v) => v.value = value as f32,
                None => style.variations.push(photocraft_doc::text::FontVariation { axis: axis.clone(), value: value as f32 }),
            }
        }
    }
    kept.style = style;
    kept.revision = st.revision;
    app.ui.type_insertion_style = Some(kept);
}

/// How many characters `text` adds once the engine stores it: a CRLF pair becomes one `\n` (a lone CR is one
/// character either way), so a pasted Windows line break moves the caret by one, not two.
pub(super) fn stored_chars(text: &str) -> usize {
    text.chars().count().saturating_sub(text.matches("\r\n").count())
}

/// Plain text as the engine stores it after a paste (`\r\n` and lone `\r` become `\n`).
fn normalised_plain(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Remembers the character runs of `selection` for a later styled paste (#18251).
pub(super) fn remember_selection(app: &mut PhotocraftApp, selection: TextSelection) {
    let range = selection.range();
    if range.is_empty() {
        return;
    }
    app.ui.styled_text_clipboard = None;
    remember_range(app, range.start, range.end);
}

fn remember_range(app: &mut PhotocraftApp, a: usize, b: usize) {
    let Some(layer) = app.ui.text_edit.as_ref().map(|ed| ed.layer) else { return };
    let Some(doc) = app.session.active().map(|st| &st.doc) else { return };
    let Some(t) = text_layer(doc, LayerId(layer)) else { return };
    let n = t.text.chars().count();
    let (a, b) = (a.min(b).min(n), a.max(b).min(n));
    if a >= b {
        return;
    }
    let text: String = t.text.chars().skip(a).take(b - a).collect();
    let (ba, bb) = super::byte_range(&t.text, a, b);
    let mut at = 0usize;
    let mut runs = Vec::new();
    for r in t.char_runs() {
        let (rs, re) = (at, at.saturating_add(r.len));
        at = re;
        let start = rs.max(ba);
        let end = re.min(bb);
        if start < end {
            let len = t.text.get(start..end).map(|s| s.chars().count()).unwrap_or(0);
            if len > 0 {
                runs.push((len, r.style.clone()));
            }
        }
    }
    if runs.is_empty() {
        return;
    }
    let paragraph = Some(photocraft_engine::type_cmds::shown_paragraph_style_at(t, ba));
    let character_styles =
        doc.text_styles.character.iter().filter(|sheet| runs.iter().any(|(_, style)| style.style_sheet == Some(sheet.id))).cloned().collect();
    app.ui.styled_text_clipboard = Some(StyledTextClipboard { text, runs, character_styles, paragraph });
}

/// The in-app styled copy while `text`, just read from the clipboard, is still that copy; a replaced copy is forgotten.
fn current_copy<'a>(app: &'a mut PhotocraftApp, text: &str) -> Option<&'a StyledTextClipboard> {
    let clip = app.ui.styled_text_clipboard.as_ref()?;
    if normalised_plain(text) != clip.text || app.services.type_clipboard.as_mut().is_some_and(|clipboard| !clipboard.owns_paste()) {
        app.ui.styled_text_clipboard = None;
    }
    app.ui.styled_text_clipboard.as_ref()
}

/// Whether Paste Text Attributes may run: as Paste, the clipboard must hold text, from any application (#28245). A host
/// without a text probe knows its own styled copy and what the window's clipboard reports.
pub(crate) fn paste_attributes_enabled(app: &PhotocraftApp) -> bool {
    app.ui.text_edit.is_some()
        && crate::menus::is_enabled(app, "edit.paste")
        && (app.services.clipboard_has_text.is_some()
            || app.ui.styled_text_clipboard.as_ref().is_some_and(|clip| !clip.text.is_empty())
            || plain_paste_enabled(app))
}

/// The style Paste Text Attributes applies: the first one of the styled copy, while that copy is on the clipboard
/// (#28245). `None` for text from elsewhere, which carries no attributes. A host without a clipboard reader (the web
/// build) can check a copy only during a paste event, so there the last styled copy counts whatever replaced it. With
/// it, the paragraph style of the copy's first character (#28246).
pub(crate) fn copied_attributes(
    app: &mut PhotocraftApp,
) -> Result<Option<(photocraft_doc::text::CharStyle, Option<photocraft_doc::text::ParagraphStyle>)>, String> {
    if app.ui.styled_text_clipboard.is_none() {
        return Ok(None);
    }
    let clip = match app.services.clipboard_get_text.as_mut() {
        Some(read) => {
            let Some(text) = read()? else { return Ok(None) };
            current_copy(app, &text)
        }
        None => app.ui.styled_text_clipboard.as_ref(),
    };
    Ok(clip.and_then(|clip| clip.runs.first().map(|(_, style)| (style.clone(), clip.paragraph.clone()))))
}

/// When `text` still matches the in-app styled copy, its character runs for a paste at `start`.
fn matching_styled_runs(app: &mut PhotocraftApp, text: &str, start: usize) -> Option<Vec<serde_json::Value>> {
    let clip = current_copy(app, text)?;
    let mut at = start;
    let mut out = Vec::with_capacity(clip.runs.len());
    for (len, style) in &clip.runs {
        let end = at.saturating_add(*len);
        let sheet = clip.character_styles.iter().find(|sheet| Some(sheet.id) == style.style_sheet);
        out.push(run_props(at, end, style, sheet));
        at = end;
    }
    Some(out)
}

/// `type.edit` run keys for one character style over `start..end`.
fn run_props(
    start: usize,
    end: usize,
    style: &photocraft_doc::text::CharStyle,
    style_sheet: Option<&photocraft_doc::text_styles::CharacterStyleDef>,
) -> serde_json::Value {
    use photocraft_doc::text::{Caps, Digits, FontBaseline, Kerning};
    let rgb = style.color.to_rgb();
    // A non-finite copied axis would encode as null and make the command reject the entire run.
    let variations: Vec<_> = style.variations.iter().filter(|axis| axis.value.is_finite()).collect();
    let mut run = json!({
        "start": start,
        "end": end,
        "font": style.font_family,
        "weight": style.weight,
        "italic": style.italic,
        "size": style.size_pt,
        // The float channels and the alpha, not an 8-bit opaque hex; a CMYK or Lab colour arrives as its sRGB conversion.
        "color": [rgb[0], rgb[1], rgb[2], style.color.alpha],
        "tracking": style.tracking,
        "tsume": f64::from(style.tsume) * 100.0,
        "baselineShift": style.baseline_shift_pt,
        "horizontalScale": style.horizontal_scale * 100.0,
        "verticalScale": style.vertical_scale * 100.0,
        "underline": style.underline,
        "strikethrough": style.strikethrough,
        "fauxBold": style.faux_bold,
        "fauxItalic": style.faux_italic,
        "ligatures": style.ligatures,
        "discretionaryLigatures": style.discretionary_ligatures,
        "pastedStyle": {
            "fontStyle": style.font_style,
            "postscriptName": style.postscript_name,
            "features": style.features,
            "variations": variations,
            "rotateRoman": style.rotate_roman,
            "styleSheet": style_sheet,
        },
    });
    run["leading"] = match style.leading_pt {
        Some(pt) => json!(pt),
        None => json!("auto"),
    };
    run["kerning"] = match style.kerning {
        Kerning::Optical => json!("optical"),
        Kerning::Off => json!(style.kern),
        Kerning::Metrics => json!("metrics"),
    };
    run["caps"] = json!(match style.caps {
        Caps::AllCaps => "all",
        Caps::SmallCaps => "small",
        Caps::Normal => "normal",
    });
    run["baseline"] = json!(match style.baseline {
        FontBaseline::Superscript => "superscript",
        FontBaseline::Subscript => "subscript",
        FontBaseline::Normal => "normal",
    });
    // `null` clears a language the caret's own style carried, so a copied run without one pastes without one.
    run["language"] = style.language.as_ref().map_or(serde_json::Value::Null, |lang| json!(lang));
    run["digits"] = json!(match style.digits {
        Digits::AsTyped => "asTyped",
        Digits::Western => "western",
        Digits::Contextual => "contextual",
        Digits::Devanagari => "devanagari",
        Digits::Bengali => "bengali",
        Digits::Gurmukhi => "gurmukhi",
        Digits::Gujarati => "gujarati",
        Digits::Odia => "odia",
        Digits::Tamil => "tamil",
        Digits::Telugu => "telugu",
        Digits::Kannada => "kannada",
        Digits::Malayalam => "malayalam",
        Digits::ArabicIndic => "arabicIndic",
        Digits::Persian => "persian",
    });
    drop_out_of_limit_metrics(&mut run);
    run
}

/// Removes the metric keys `type.edit` would refuse (an imported size or a scaled leading outside its limits), so the
/// pasted run inherits that metric from the caret's style instead of the whole paste being refused.
fn drop_out_of_limit_metrics(run: &mut serde_json::Value) {
    for key in ["size", "tracking", "tsume", "leading", "baselineShift", "horizontalScale", "verticalScale", "kerning"] {
        let Some(value) = run.get(key).cloned() else { continue };
        let probe = json!({ key: value });
        let refused = photocraft_engine::type_cmds::check_size_tracking(&probe).is_err() || photocraft_engine::type_cmds::check_kerning(&probe).is_err();
        if refused && let Some(object) = run.as_object_mut() {
            object.remove(key);
        }
    }
}

fn pending_run(p: &TypeInsertionStyle, start: usize, end: usize) -> serde_json::Value {
    let mut run = json!({
        "start": start,
        "end": end,
        "font": p.style.font_family,
        "weight": p.style.weight,
        "italic": p.style.italic,
    });
    // A family alone picks that family's default face; the chosen subfamily keeps the
    // chosen face, also one without a PostScript name.
    if !p.style.font_style.is_empty() {
        run["fontStyle"] = json!(p.style.font_style);
    }
    // Inherited metrics are already copied by the text edit, including imported values
    // outside the command's limits for authored metrics.
    if p.size_explicit {
        run["size"] = json!(p.style.size_pt);
    }
    if p.baseline_shift_explicit {
        run["baselineShift"] = json!(p.style.baseline_shift_pt);
    }
    for (key, value) in &p.toggles {
        run[key] = value.clone();
    }
    // Setting weight clears an inherited wght axis; restore the chosen font's axes last.
    run["variations"] = p.style.variations.iter().map(|v| (v.axis.clone(), json!(v.value))).collect::<serde_json::Map<_, _>>().into();
    if let Some(face) = &p.style.postscript_name {
        run["postscriptName"] = json!(face);
    }
    // A pasted style replaces these as a whole; the font may have been chosen again since the paste.
    if let Some(pasted) = run.get_mut(PASTED_STYLE) {
        pasted["fontStyle"] = json!(p.style.font_style);
        pasted["postscriptName"] = json!(p.style.postscript_name);
        pasted["variations"] = json!(p.style.variations);
        pasted["features"] = json!(p.style.features);
        pasted["rotateRoman"] = json!(p.style.rotate_roman);
        // Paste without Formatting takes the features and axes from `pastedStyle`, but the roman rotation only as a
        // single key.
        run["rotateRoman"] = json!(p.style.rotate_roman);
    }
    run
}

/// Add font patches only for a typed or committed insertion that needs a fallback.
fn typed_runs(
    app: &PhotocraftApp,
    pending: Option<&TypeInsertionStyle>,
    start: usize,
    text: &str,
) -> Option<(photocraft_doc::text::CharStyle, Vec<serde_json::Value>)> {
    if !app.session.prefs().type_.missing_glyph_protection() || text.is_empty() {
        return None;
    }
    let style = pending.map(|p| p.style.clone()).or_else(|| styles_at(app).map(|(style, _)| style))?;
    let mut engine = photocraft_text::try_shared()?.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let text = normalised_plain(text);
    let mut by_grapheme = std::collections::HashMap::new();
    let mut spans: Vec<(usize, usize, Option<String>)> = Vec::new();
    let mut has_fallback = false;
    let mut byte = 0;
    let mut at = start;
    // The line segmenter's emergency breakpoints are exact extended-grapheme boundaries.
    let breaks = craft::text::segment::emergency_breaks(&text, 0..text.len());
    for next in breaks.into_iter().chain(std::iter::once(text.len())) {
        let grapheme = &text[byte..next];
        let fallback = by_grapheme.entry(grapheme).or_insert_with(|| engine.fonts.typing_fallback(&style, grapheme)).clone();
        has_fallback |= fallback.is_some();
        let end = at + grapheme.chars().count();
        if let Some((_, last_end, _)) = spans.last_mut().filter(|(_, _, family)| *family == fallback) {
            *last_end = end;
        } else {
            spans.push((at, end, fallback));
        }
        byte = next;
        at = end;
    }
    if !has_fallback {
        return None;
    }
    let mut runs = Vec::new();
    for (from, to, fallback) in spans {
        if let Some(family) = fallback {
            let mut run = pending.map_or_else(|| json!({"start": from, "end": to}), |p| pending_run(p, from, to));
            run["font"] = json!(family);
            run["fontStyle"] = json!("");
            run["weight"] = json!(style.weight);
            run["italic"] = json!(style.italic);
            if let Some(object) = run.as_object_mut() {
                object.remove("postscriptName");
                object.remove("variations");
            }
            if let Some(pasted) = run.get_mut(PASTED_STYLE) {
                // The rest of the pasted style stays; the face is the fallback's, named as the engine names one.
                let face = engine.fonts.face_at_weight(&family, style.weight, style.italic, None);
                let (label, postscript) = face.map_or((String::new(), None), |face| match face.postscript_name {
                    None => (face.style, None),
                    name => (String::new(), name),
                });
                pasted["fontStyle"] = json!(label);
                pasted["postscriptName"] = json!(postscript);
                pasted["variations"] = json!([]);
            }
            runs.push(run);
        } else if let Some(p) = pending {
            runs.push(pending_run(p, from, to));
        }
    }
    Some((style, runs))
}

/// Replace and style the inserted characters atomically, including paste and a composition's marked text.
pub(super) fn replace(app: &mut PhotocraftApp, start: usize, end: usize, text: &str, kind: EditKind) -> bool {
    let Some(ed) = app.ui.text_edit.clone() else { return false };
    if kind == EditKind::Pasted && super::editing::active_edit(app).is_none() {
        return false;
    }
    let styled_runs = (kind == EditKind::Pasted).then(|| matching_styled_runs(app, text, start)).flatten();
    let mut pending = pending(app).cloned().or_else(|| pending_across_deletion(app, start, end, kind));
    let typed = if matches!(kind, EditKind::Typed | EditKind::Committed) { typed_runs(app, pending.as_ref(), start, text) } else { None };
    let caret = start.saturating_add(stored_chars(text));
    let mut params = json!({"layer": ed.layer, "replace": {"start": start, "end": end, "text": text}, "coalesce": ed.session});
    if let Some(runs) = &styled_runs {
        params["runs"] = json!(runs);
    } else if let Some((_, runs)) = &typed {
        params["runs"] = json!(runs);
    } else if let Some(p) = &pending
        && !text.is_empty()
    {
        params["runs"] = json!([pending_run(p, start, caret)]);
    }
    if let Err(e) = app.run("type.edit", params) {
        app.ui.status = e;
        app.ui.status_error = true;
        return false;
    }
    super::edit_marks::text_changed(app);
    if kind == EditKind::Pasted {
        super::editing::name_edit_history(app);
        set_paste_label(app, &ed, "Undo Paste Text");
    }
    if let Some(ed) = app.ui.text_edit.as_mut() {
        ed.caret = caret;
        ed.anchor = caret;
    }
    if let Some((style, _)) = typed
        && let Some(st) = app.session.active()
    {
        let p = pending.get_or_insert_with(|| TypeInsertionStyle {
            document: st.doc.id.0,
            layer: ed.layer,
            session: ed.session,
            revision: st.revision,
            caret,
            style,
            show_run_font: true,
            size_explicit: false,
            baseline_shift_explicit: false,
            toggles: serde_json::Map::new(),
        });
        p.show_run_font = true;
    }
    app.ui.type_insertion_style = if styled_runs.is_some() {
        None
    } else {
        pending.and_then(|mut p| {
            p.caret = caret;
            p.revision = app.session.active()?.revision;
            Some(p)
        })
    };
    true
}

/// The explicit plain-paste action uses the editor's range and the engine's normal insertion rule.
pub(crate) const PASTE_PLAIN: &str = "edit.pasteSpecial.pasteWithoutFormatting";

fn availability_key() -> egui::Id {
    egui::Id::unique("plain-paste-availability")
}

/// One UI body's menu sizing and rendering share the fallback clipboard's availability. Menu sizing
/// registers enabled rows for navigation, so it must not substitute a different disabled state.
pub(crate) fn with_plain_paste_availability<R>(app: &mut PhotocraftApp, body: impl FnOnce(&mut PhotocraftApp) -> R) -> R {
    struct Restore {
        ctx: egui::Context,
        previous: Option<bool>,
    }
    impl Drop for Restore {
        fn drop(&mut self) {
            self.ctx.data_mut(|data| match self.previous {
                Some(value) => {
                    data.insert_temp(availability_key(), value);
                }
                None => data.remove::<bool>(availability_key()),
            });
        }
    }
    if app.services.clipboard_has_text.is_some()
        || craft::ui::runtime::measure::active(app.ctx())
        || app.ctx().data(|data| data.get_temp::<bool>(availability_key())).is_some()
    {
        return body(app);
    }
    let available = app.ui.text_edit.is_some() && craft::ui::runtime::commands::ClipboardHandle::of(app.ctx()).has(&["text/plain"]);
    let ctx = app.ctx().clone();
    let previous = ctx.data_mut(|data| {
        let previous = data.get_temp::<bool>(availability_key());
        data.insert_temp(availability_key(), available);
        previous
    });
    let _restore = Restore { ctx, previous };
    body(app)
}

/// The name Edit > Undo takes after a paste into the open edit. It is kept beside the history step, which the paste
/// shares with the rest of the edit, and holds only while nothing else changes the document or the style waiting at the
/// caret.
#[derive(Clone)]
struct PasteLabel {
    name: &'static str,
    document: u64,
    revision: u64,
    layer: u64,
    session: String,
}

fn paste_label_key() -> egui::Id {
    egui::Id::unique("type-paste-undo-label")
}

fn set_paste_label(app: &PhotocraftApp, ed: &TextEdit, name: &'static str) {
    let Some(st) = app.session.active() else { return };
    let label = PasteLabel { name, document: st.doc.id.0, revision: st.revision, layer: ed.layer, session: ed.session.clone() };
    app.ctx().data_mut(|data| data.insert_temp(paste_label_key(), label));
}

/// The open edit's character runs: what Paste Text Attributes changes, so a caller can tell a paste
/// that changed the formatting from one that only advanced the revision (#28249).
pub(crate) fn edit_char_runs(app: &PhotocraftApp) -> Option<Vec<photocraft_doc::text::TextRun>> {
    let ed = app.ui.text_edit.as_ref()?;
    let st = app.session.active()?;
    Some(text_layer(&st.doc, LayerId(ed.layer))?.char_runs())
}

/// Edit > Undo's name after Paste Text Attributes changed the open edit (#28249).
pub(crate) fn name_attributes_paste(app: &PhotocraftApp) {
    if let Some(ed) = &app.ui.text_edit {
        set_paste_label(app, ed, "Undo Paste Formatting");
    }
}

pub(crate) fn plain_paste_enabled(app: &PhotocraftApp) -> bool {
    use craft::ui::runtime::commands::ClipboardHandle;
    let editing = app.ui.text_edit.is_some();
    if app.services.clipboard_has_text.is_some() {
        // The host's text probe, kept until the window gains focus or the app copies (#18253): menus never read the
        // clipboard on idle frames.
        editing && crate::menus::clipboard_kinds(app).0
    } else {
        editing
            && app
                .ctx()
                .data(|data| data.get_temp::<bool>(availability_key()))
                .unwrap_or_else(|| !craft::ui::runtime::measure::active(app.ctx()) && ClipboardHandle::of(app.ctx()).has(&["text/plain"]))
    }
}

pub(crate) fn plain_paste(app: &mut PhotocraftApp) -> Result<serde_json::Value, String> {
    use craft::ui::runtime::commands::ClipboardHandle;
    let ed = app.ui.text_edit.clone().ok_or("no text is being edited")?;
    let text = match app.services.clipboard_get_text.as_mut() {
        Some(read) => read()?,
        None => ClipboardHandle::of(app.ctx()).read_text().map_err(|error| error.to_string())?,
    }
    .filter(|text| !text.is_empty())
    .ok_or("the clipboard holds no text")?;
    let pending = pending(app).cloned();
    crate::type_transform::finish(app);
    // Finishing this edit's box may advance its revision, but cannot transfer a typing style to another caret.
    app.ui.type_insertion_style = pending.and_then(|mut p| {
        let st = app.session.active()?;
        let edit = app.ui.text_edit.as_ref()?;
        if st.doc.id.0 != p.document || edit.layer != p.layer || edit.session != p.session || edit.caret != edit.anchor || edit.caret != p.caret {
            return None;
        }
        p.revision = st.revision;
        Some(p)
    });
    let start = ed.caret.min(ed.anchor);
    let mut params = json!({"layer": ed.layer, "start": start, "end": ed.caret.max(ed.anchor), "text": text, "coalesce": ed.session});
    if let Some(p) = &app.ui.type_insertion_style {
        params["runs"] = json!([pending_run(p, start, start.saturating_add(stored_chars(&text)))]);
    }
    let reply = app.run(PASTE_PLAIN, params)?;
    if let Some(caret) = reply["caret"].as_u64().and_then(|n| usize::try_from(n).ok())
        && let Some(edit) = app.ui.text_edit.as_mut()
    {
        edit.caret = caret;
        edit.anchor = caret;
    }
    app.ui.type_insertion_style = app.ui.type_insertion_style.take().and_then(|mut p| {
        p.caret = app.ui.text_edit.as_ref()?.caret;
        p.revision = app.session.active()?.revision;
        Some(p)
    });
    set_paste_label(app, &ed, "Undo Paste Text with no Formatting");
    super::focus_editor(app.ctx());
    Ok(reply)
}

/// Edit > Undo's name right after a paste (of text or of its formatting) into the open edit.
pub(crate) fn plain_paste_undo_label(app: &PhotocraftApp) -> Option<&'static str> {
    let ed = app.ui.text_edit.as_ref()?;
    let st = app.session.active()?;
    let label = app.ctx().data(|data| data.get_temp::<PasteLabel>(paste_label_key()))?;
    (label.document == st.doc.id.0 && label.revision == st.revision && label.layer == ed.layer && label.session == ed.session).then_some(label.name)
}

#[cfg(test)]
#[path = "paste_without_formatting_tests.rs"]
mod paste_without_formatting_tests;

#[cfg(test)]
#[path = "bare_caret_toggle_keys_tests.rs"]
mod bare_caret_toggle_keys_tests;

#[cfg(test)]
#[path = "styled_text_clipboard_tests.rs"]
mod styled_text_clipboard_tests;

#[cfg(test)]
#[path = "missing_glyph_runs_tests.rs"]
mod missing_glyph_runs_tests;

#[cfg(test)]
#[path = "paste_attributes_caret_tests.rs"]
mod paste_attributes_caret_tests;

#[cfg(test)]
#[path = "paste_undo_name_tests.rs"]
mod paste_undo_name_tests;

#[cfg(test)]
#[path = "paste_attributes_undo_name_tests.rs"]
mod paste_attributes_undo_name_tests;

#[cfg(test)]
#[path = "paste_attributes_clipboard_tests.rs"]
mod paste_attributes_clipboard_tests;
