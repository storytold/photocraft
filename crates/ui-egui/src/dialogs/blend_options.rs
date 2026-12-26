//! The Blending rows that Fill, Stroke and the Smart Filter Blending Options dialog share: the mode list is the
//! Layers panel's, so a mode has one key and one shortcut everywhere. Fill, Stroke and Fade grey the modes the active
//! document's colour mode and depth can't use (#13806, #14647); Fill's adds the painting modes Behind and Clear.

use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamKind, ParamResult};
use craft::ui::runtime::env::{Label, UnitKind};
use craft::ui::runtime::memory::{MemoryStage, SaveKey, saved_value, set_saved_value};
use photocraft_color::BlendMode;
use serde_json::{Map, Value, json};

use crate::PhotocraftApp;

pub(crate) const PRESERVE: &str = "preserveTransparency";

/// A blend-mode row `key` over the Layers panel's mode list (`group` adds Pass Through), opening on `current`.
pub(crate) fn blend_param(key: &str, label: impl Into<Label>, group: bool, current: BlendMode) -> Param {
    let modes = crate::panels::blend_options(group, current)
        .into_iter()
        .map(|(m, name)| (crate::panels::blend_entry(m.key().to_string(), m), Label::from(name)))
        .collect();
    Param::new(key, label, ParamKind::blend(modes, Some(current.key().to_string())))
}

/// A Mode row `"mode"`, labelled `label`, opening on Normal, with the modes the active document can't use greyed
/// (listed, never chosen). A remembered mode that is greyed opens as Normal: the framework drops a saved value that
/// names a disabled option.
/// With `threshold`, for a caller whose Normal snaps pixels in Indexed Color and Bitmap documents (Fill, #17476), the
/// first entry reads Threshold there; its key stays `normal`. Stroke and Fade blend Normal by its opacity, so they keep
/// the name.
pub(crate) fn document_mode_param(app: &PhotocraftApp, label: impl Into<Label>, threshold: bool) -> Param {
    let doc = app.session.active().map(|st| &st.doc);
    let greyed = doc.map_or(&[][..], |doc| photocraft_engine::fill_cmds::greyed_modes(doc.mode, doc.depth));
    let threshold = threshold && doc.is_some_and(|doc| photocraft_engine::fill_cmds::normal_is_threshold(doc.mode));
    let modes = crate::panels::blend_options(false, BlendMode::Normal)
        .into_iter()
        .map(|(m, name)| {
            let name = if threshold && m == BlendMode::Normal { Label::from(tl!("Threshold")) } else { Label::from(name) };
            (crate::panels::blend_entry(m.key().to_string(), m), name)
        })
        .collect();
    Param::new("mode", label, ParamKind::blend(modes, Some(BlendMode::Normal.key().to_string()))).disabled_options(greyed.iter().map(|m| m.key().to_string()))
}

/// The keys of Fill's Behind and Clear entries: `edit.fill`'s mode names.
pub(crate) const BEHIND: &str = "behind";
pub(crate) const CLEAR: &str = "clear";

/// Fill's Mode `row` with the painting modes Behind and Clear after Dissolve (#14646). Without `transparency` (the
/// Background layer, a mask, a channel, an Indexed Color or Bitmap document) they are listed greyed, with the modes
/// the row already greys.
pub(crate) fn with_painting_modes(mut row: Param, transparency: bool) -> Param {
    let mut greyed: Vec<String> =
        crate::panels::blend_options(false, BlendMode::Normal).into_iter().map(|(m, _)| m.key().to_string()).filter(|k| !row.option_enabled(k)).collect();
    if let ParamKind::Blend { modes, .. } = &mut row.kind {
        let after_dissolve = modes.iter().position(|(entry, _)| entry.key == BlendMode::Dissolve.key()).map_or(modes.len(), |i| i + 1);
        modes.splice(
            after_dissolve..after_dissolve,
            [
                (crate::panels::painting_mode_entry(BEHIND.to_string(), true), Label::from(tl!("Behind"))),
                (crate::panels::painting_mode_entry(CLEAR.to_string(), false), Label::from(tl!("Clear"))),
            ],
        );
    }
    if !transparency {
        greyed.extend([BEHIND.to_string(), CLEAR.to_string()]);
    }
    row.disabled_options(greyed)
}

/// The mode a blend row `key` holds; Normal when the field is missing or unreadable.
pub(crate) fn blend_mode(fields: &DialogFields, key: &str) -> BlendMode {
    fields.text(key).and_then(photocraft_engine::commands::parse_blend).unwrap_or(BlendMode::Normal)
}

/// The Blending section, Mode, Opacity (percent) and Preserve Transparency: the rows Fill and Stroke share. A
/// `forced` Preserve Transparency ([`forced_preserve_transparency`]) shows greyed at that state and is not remembered.
/// `threshold` names Normal Threshold in Indexed Color and Bitmap documents, for Fill, whose Normal snaps there; Stroke
/// blends Normal by its opacity and keeps the name.
pub(crate) fn blending_rows(app: &PhotocraftApp, forced: Option<bool>, threshold: bool) -> Vec<Param> {
    let reader = craft::ui::runtime::env::Env::of_root(app.ctx()).units().reader(None);
    // The app's own number format, not only the root env's: a dialog opened before the first frame reads the fallback
    // env, which knows no region.
    let format = app.framework.host().i18n_shared().map_or_else(|| crate::i18n::framework_i18n().format(), |i18n| i18n.format());
    let decimal = format.number_ungrouped(0.5, 1).chars().find(|c| !c.is_ascii_digit()).unwrap_or_else(|| reader.decimal_separator());
    // The typed-character filter of `numeric_only` reads the reader's decimal symbol, so the reader takes the app's too.
    let opacity_codec = craft::behavior::NumberCodec::new(reader.decimal(decimal), 0).parse_with(move |text| opacity_typed(text, decimal));
    vec![
        Param::section(tl!("Blending")),
        document_mode_param(app, tl!("Mode:"), threshold),
        // Whole percents from 1 (New Layer's row starts at 0): a typed 0 is clamped to 1 with the range alert (#14649),
        // and a typed fraction is rounded half up with the same alert, its Enter leaving the dialog open (#17483).
        // The other separator is dropped and a second decimal symbol ends the number (#17484). A typed letter never
        // reaches the text: the field takes digits, the decimal mark and minus only (#19862).
        // The alert names its bounds without the % that stays beside the field (#16899).
        Param::new("opacity", tl!("Opacity:"), ParamKind::number(Some(1.0), Some(100.0), 100.0, 1.0, 0))
            .unit(UnitKind::Percent)
            .whole_only()
            .numeric_only()
            .codec(opacity_codec)
            .alert_without_unit(),
        preserve_row(forced),
    ]
}

/// The Preserve Transparency row of Fill, Stroke and Fill Path. `forced` ([`forced_preserve_transparency`]) shows it
/// greyed at that state.
pub(crate) fn preserve_row(forced: Option<bool>) -> Param {
    let row = Param::new(PRESERVE, tl!("Preserve Transparency"), ParamKind::bool(forced.unwrap_or(false)));
    if forced.is_none() {
        return row;
    }
    // No value enables it, so neither the user nor automation can change the target's state.
    row.enabled_when_in(PRESERVE, Vec::<FieldValue>::new()).not_remembered()
}

/// The Preserve Transparency that Fill's or Stroke's `target` (as `edit.fill` takes it) forces: off on the Background
/// layer or other pixels without transparency, on with Lock Transparent Pixels. `None` for other layers, masks and
/// channels, where the box offers the remembered choice.
pub(crate) fn forced_preserve_transparency(app: &PhotocraftApp, target: &Value) -> Option<bool> {
    let st = app.session.active()?;
    let id = st.active_layer?;
    if photocraft_engine::channel_cmds::gray_target(&json!({ "target": target })).is_some() {
        return None;
    }
    // The Background also carries the transparency lock, so it is tested first.
    if st.doc.is_background(id) || st.doc.layer(id)?.surface().is_some_and(|s| !s.format().alpha) {
        return Some(false);
    }
    st.doc.effective_locks(id).transparency.then_some(true)
}

/// Remembers the choices of `result`. A forced Preserve Transparency is not among them, so the choice remembered
/// before is kept for the next open.
pub(crate) fn remember_blending(ctx: &egui::Context, result: &ParamResult) {
    let key = SaveKey::named(super::params::memory_scope(&result.key));
    let before = remembered_preserve(ctx, &key);
    result.remember(ctx);
    if let Some(before) = before
        && let Some(mut saved) = saved_value::<Option<DialogFields>>(ctx, &key)
        && !saved.contains(PRESERVE)
    {
        saved.set(PRESERVE, before);
        set_saved_value(ctx, &key, Some(saved));
    }
}

/// The Preserve Transparency remembered under `key`.
pub(crate) fn remembered_preserve(ctx: &egui::Context, key: &SaveKey) -> Option<FieldValue> {
    saved_value::<Option<DialogFields>>(ctx, key).and_then(|saved| saved.get(PRESERVE).cloned())
}

/// The opening fields of the dialog `key` (Fill or Stroke) over [`blending_rows`]: Opacity 1 when the remembered
/// Opacity is below the row's 1% minimum, empty otherwise. The framework drops a remembered value the row can't hold,
/// so a 0% saved before the row started at 1 would reopen at the 100% default, a full-strength edit (#14649).
pub(crate) fn opening_fields(ctx: &egui::Context, key: &str) -> DialogFields {
    let saved: Option<DialogFields> = MemoryStage::peek_saved(ctx, &SaveKey::named(super::params::memory_scope(key)));
    let mut fields = DialogFields::new();
    if saved.and_then(|saved| saved.number("opacity")).is_some_and(|opacity| opacity < 1.0) {
        fields.set("opacity", 1.0);
    }
    fields
}

/// The engine params of [`blending_rows`].
pub(crate) fn blending_params(fields: &DialogFields) -> Map<String, Value> {
    let mut p = Map::new();
    if let Some(mode) = fields.text("mode") {
        p.insert("mode".into(), json!(mode));
    }
    if let Some(opacity) = fields.number("opacity") {
        p.insert("opacity".into(), json!(opacity));
    }
    if let Some(on) = fields.bool("preserveTransparency") {
        p.insert("preserveTransparency".into(), json!(on));
    }
    p
}

#[cfg(test)]
mod document_modes_tests;

/// The Opacity row's reading of typed text (#17484): every character that is neither an ASCII digit nor the region's
/// decimal symbol `decimal` is dropped first, so the other separator is ignored ("12.3" on a comma region is 123). A
/// second decimal symbol ends the number and drops the fraction read so far: the whole part is then returned with a
/// fraction under one half, which the row's whole-number rule rounds back to it with the integer alert, as measured
/// ("1,5,3" is 1). `None` for text without a digit, which brings the previous value back without an alert.
pub(crate) fn opacity_typed(text: &str, decimal: char) -> Option<f64> {
    /// What a number cut short by a second decimal symbol carries, so it is a fraction that rounds down.
    const CUT_SHORT: f64 = 0.25;
    let kept: String = text.chars().filter(|&c| c.is_ascii_digit() || c == decimal).collect();
    if !kept.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    let mut parts = kept.split(decimal);
    let whole = parts.next().filter(|w| !w.is_empty()).unwrap_or("0");
    let fraction = parts.next().unwrap_or("");
    if parts.next().is_some() {
        return whole.parse::<f64>().ok().filter(|w| w.is_finite()).map(|w| w + CUT_SHORT);
    }
    format!("{whole}.{fraction}").parse::<f64>().ok().filter(|v| v.is_finite())
}
