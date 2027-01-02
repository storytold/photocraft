//! Per-filter blending and shared target validation for Smart Filter editors.
//! Preview and commit dispatch the existing engine commands against the captured filter.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use craft::behavior::{NumberCodec, Reader};
use craft::i18n::Format;
use craft::ui::contract::Bind;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::{Env, Label};
use craft::ui::value_drag::SliderScale;
use photocraft_color::BlendMode;
use photocraft_doc::{DocId, LayerContent, LayerId};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::blend_options::{blend_mode, blend_param};
use crate::dialogs::params::{captured, open_param};

/// The command of the Blending Options dialog, which is also its dialog key.
pub const COMMAND: &str = "layer.smartFilter.blendingOptions";

/// The "Don't show again" preference of the notice about the filters above the edited one.
pub(crate) const FILTERS_ABOVE_PREF: &str = "layer.smartFilter.blendingOptions.filtersAbove";

#[cfg(test)]
mod modes_by_document_tests;
#[cfg(test)]
mod opacity_field_tests;
#[cfg(test)]
mod stacked_preview_tests;

/// Identify the Smart Filter at `layer`/`index` (document, revision, filter) so a stale dialog can be told apart from a current one.
fn snapshot(app: &PhotocraftApp, layer: LayerId, index: usize) -> Result<Value, String> {
    let st = app.session.active().ok_or("no document open")?;
    if app.session.job_on(st.doc.id).is_some() {
        return Err(tl!("Wait for the current job to finish.").into());
    }
    let sm = match &st.doc.layer(layer).ok_or("Smart Object no longer exists")?.content {
        LayerContent::Smart(sm) => sm,
        _ => return Err("the layer is not a Smart Object".into()),
    };
    let filter = sm.smart_filters.get(index).ok_or("Smart Filter no longer exists")?;
    Ok(json!({"doc": st.doc.id.0, "revision": st.revision, "layer": layer.0, "index": index, "filter": filter}))
}

/// The Smart Filter target an editor captures at open: the filter's snapshot. A closed document cancels the
/// dialogs that hold its target, so the snapshot alone tells a stale target from a current one.
pub(crate) fn target(app: &PhotocraftApp, layer: LayerId, index: usize) -> Result<Value, String> {
    snapshot(app, layer, index)
}

/// Whether `captured` is a Smart Filter target made by [`target`].
pub(crate) fn is_target(captured: &Value) -> bool {
    ["doc", "revision", "layer", "index", "filter"].iter().all(|k| captured.get(k).is_some())
}

/// The document a captured Smart Filter target names: the family's dialogs close with it.
pub(crate) fn document(captured: &Value) -> Option<DocId> {
    if !is_target(captured) {
        return None;
    }
    captured.get("doc").and_then(Value::as_u64).map(DocId)
}

/// Revision and filter identity catch every edit made since the target was captured.
pub(crate) fn validate_target(app: &PhotocraftApp, target: &Value) -> Result<(LayerId, usize), String> {
    let layer = LayerId(target.get("layer").and_then(Value::as_u64).ok_or("invalid Smart Filter target")?);
    let index = target.get("index").and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok()).ok_or("invalid Smart Filter index")?;
    if snapshot(app, layer, index)? != *target {
        return Err(tl!("The document or Smart Filter changed. Reopen its dialog.").into());
    }
    Ok((layer, index))
}

/// The Opacity row's codec with no Opacity held yet: relative text is no value.
#[cfg(test)]
fn opacity_codec(reader: Reader, format: &Format) -> NumberCodec {
    opacity_codec_from(reader, format, Arc::new(AtomicU64::new(f64::NAN.to_bits())))
}

/// The Opacity row's codec: whole percents, typed or pasted as digits, minus, the relative signs `+ * /` and the decimal
/// mark of `format`, the app's own number format; letters are dropped. The root env's `reader` alone is not enough: a
/// dialog opened before the first frame reads the fallback env, which knows no region. The mark comes from the
/// format's separators, as a region's own digits are no marks. A leading `+`, `*` or `/` applies to the Opacity the
/// dialog held (`+10` over 50 is 60), as the inline slider row's number field did: `start` holds that value as `f64`
/// bits, which the dialog's builder refreshes each frame; while it is NaN, relative text is no value. The codec filters
/// the whole draft, so pasted text meets the same set as typed keys: the decimal mark the format does not write, `%` and
/// parentheses are dropped from a paste (`2,5` reads 25 where the mark is `.`), as in the Fill and Stroke Opacity row.
/// Keeping pasted text whole needs a typed-keys-only filter on the form dialog's row, which craft-libs does not offer.
fn opacity_codec_from(reader: Reader, format: &Format, start: Arc<AtomicU64>) -> NumberCodec {
    let read = NumberCodec::new(reader.decimal(format.separators().0), 0);
    // A fraction can only be pasted, which was not measured: inside the range it rounds without the alert, as before.
    read.clone().refuse_letters().parse_with(move |text| {
        let start = Some(f64::from_bits(start.load(Ordering::Relaxed))).filter(|start| start.is_finite());
        let number = read.reader().read(text, start).ok()?;
        Some(if (0.0..=100.0).contains(&number) { number.round() } else { number })
    })
}

/// Open on the filter's recorded mode (Normal if unavailable) and opacity (shown as a percentage). A filter with
/// others above it first says, with OK and "Don't show again", that those do not preview while it is edited (#26617).
pub fn open(app: &mut PhotocraftApp, layer: LayerId, index: usize) -> Result<DialogId, String> {
    use photocraft_color::{BlendMode::Normal, ColorMode, SampleType};

    let target = self::target(app, layer, index)?;
    let st = app.session.active().ok_or("no document open")?;
    let Some(LayerContent::Smart(sm)) = st.doc.layer(layer).map(|l| &l.content) else { return Err("the layer is not a Smart Object".into()) };
    let filter = sm.smart_filters.get(index).ok_or("Smart Filter no longer exists")?;
    // Only these Smart Filter lists were measured to match Fill. The captured target keeps the original mode.
    let greyed = match (st.doc.mode, st.doc.depth) {
        (ColorMode::Lab | ColorMode::Grayscale, SampleType::U8) | (ColorMode::Rgb, SampleType::F32) => {
            photocraft_engine::pixel_fill::greyed_modes(st.doc.mode, st.doc.depth)
        }
        _ => &[],
    };
    let blend = if greyed.contains(&filter.blend) { Normal } else { filter.blend };
    let stacked_under = sm.smart_filters.len() > index.saturating_add(1);
    let name = crate::smart_ui::filter_label(filter).to_string();
    let title = Label::from(crate::i18n::fmt(tl!("Blending Options ({filter})"), &[("filter", name.as_str())]));
    let reader = Env::of_root(app.ctx()).units().reader(None);
    let start = Arc::new(AtomicU64::new((f64::from(filter.opacity) * 100.0).to_bits()));
    let opacity_codec = opacity_codec_from(reader, &crate::i18n::framework_i18n().format(), start.clone());
    let params = vec![
        blend_param("blend", tl!("Mode"), false, blend).disabled_options(greyed.iter().map(|m| m.key())),
        Param::read_only_text("blendNote", "", tl!("Dissolve is approximated: it blends without Photoshop's dither."))
            .visible_when("blend", BlendMode::Dissolve.key().to_string()),
        // Whole percents (#26620): the field refuses a typed decimal mark, so a typed `37.6` reads 376, and a value
        // typed past 0..100 commits as the nearest end with the range alert, titled as this dialog, which stays open.
        Param::new("opacity", tl!("Opacity"), ParamKind::range(0.0, 100.0, 100.0, SliderScale::Linear))
            .popup_slider()
            .whole_only()
            .refuse_typed_decimal()
            .codec(opacity_codec),
    ];
    let mut fields = DialogFields::new();
    fields.set("blend", blend.key().to_string());
    fields.set("opacity", f64::from(filter.opacity) * 100.0);
    app.filter_preview = None;
    let id = open_param(app, COMMAND, fields, target, move |f| {
        // The value an edit of the Opacity field starts from, for a pasted relative value.
        let held = f.number("opacity").unwrap_or(f64::NAN);
        start.store(held.to_bits(), Ordering::Relaxed);
        ParamDialog::new(COMMAND, title.clone(), params.clone()).values(Bind::bound(f)).previews(true)
    });
    if stacked_under {
        // A child of the dialog: answered before the dialog's own OK, and closed with it.
        let _ = crate::dialogs::alerts::info_once_in(
            app,
            tl!(
                "Smart filters stacked on top of this filter will not preview while this filter is being edited. They will be applied after committing the filter parameters dialog."
            ),
            FILTERS_ABOVE_PREF,
            id,
        );
    }
    Ok(id)
}

/// Whether the dialog `key` is the Blending Options dialog rather than another Smart Filter editor.
pub(crate) fn owns(key: &str) -> bool {
    key == COMMAND
}

/// UI opacity is always percent; the engine gets a fraction, including 1% = 0.01.
fn blend_params(fields: &DialogFields) -> Result<Value, String> {
    let opacity = fields.number("opacity").ok_or(tl!("Opacity must be between 0% and 100%."))?;
    Ok(json!({"blend": blend_mode(fields, "blend").label(), "opacity": opacity / 100.0}))
}

/// The command a confirmed Blending Options dialog runs on the validated `target`.
pub(crate) fn blend_command(app: &PhotocraftApp, target: &Value, fields: &DialogFields) -> Result<(String, Value), String> {
    let (layer, index) = validate_target(app, target)?;
    let mut params = blend_params(fields)?;
    if let Some(p) = params.as_object_mut() {
        p.insert("layer".into(), json!(layer.0));
        p.insert("index".into(), json!(index));
        if target["filter"]["visible"].as_bool() == Some(false) {
            p.insert("showFilter".into(), json!(true));
        }
    }
    Ok((COMMAND.into(), params))
}

/// The command a confirmed parameter editor of a Smart Filter runs on the validated `target`: `layer.smartFilter.setParams`.
pub(crate) fn params_command(app: &PhotocraftApp, target: &Value, command: &str, params: Value) -> Result<(String, Value), String> {
    let (layer, index) = validate_target(app, target)?;
    // An adjustment's dialog opens on all the recorded settings and may remove keys, so OK
    // replaces them: merged, a removed one stays stored and can override the edit (a stale
    // Channel Mixer `gray` is read over `red`, a stale Color Lookup `data` over `lut`).
    if command == "filter.mockup.settings" {
        return Ok((
            "layer.smartFilter.setParams".into(),
            json!({
                "layer": layer.0, "index": index,
                "params": {
                    "__mockupDepth": params["depth"],
                    "__mockupLighting": params["environmentLighting"],
                    "__mockupTexture": params["fineTexture"],
                    "__mockupAccent": params["accentHighlightsAndShadows"],
                    "__mockupNormals": params["surfaceNormals"],
                    "__mockupSegmentation": params["colorSegmentation"],
                    "__mockupColorMask": params["colorMasking"],
                    "__mockupMaskColor": params["color"],
                    "__mockupColorTolerance": params["colorTolerance"]
                }
            }),
        ));
    }
    let replace = command.starts_with("image.adjustments.");
    // A plug-in filter records `{"id", "params"}` while its dialog holds the plug-in's parameters at the top level:
    // nest them as a run records them, all of them, so they replace the recorded ones.
    // Nested explicitly, so a plug-in parameter named `params` is not read as the nested object.
    if command == photocraft_engine::plugin_cmds::RUN {
        let mut fields = params.as_object().cloned().unwrap_or_default();
        let id = fields.remove("id").unwrap_or_default();
        fields.retain(|k, _| !k.starts_with("__"));
        let params = photocraft_engine::plugin_cmds::recorded_params(&json!({"id": id, "params": fields})).map_err(|e| e.to_string())?;
        return Ok(("layer.smartFilter.setParams".into(), json!({"layer": layer.0, "index": index, "params": params, "replace": true})));
    }
    Ok(("layer.smartFilter.setParams".into(), json!({"layer": layer.0, "index": index, "params": params, "replace": replace})))
}

/// OK is held until the captured target still names the filter.
pub(crate) fn check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    let captured = captured(app, &result.key);
    validate_target(app, &captured).map(|_| ()).map_err(Label::from)
}

/// Run the confirmed blending on the captured filter.
pub(crate) fn run(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    let captured = captured(app, &result.key);
    let done = blend_command(app, &captured, &result.fields).and_then(|(command, params)| app.run(&command, params));
    if let Err(e) = done {
        crate::notices::error(app, e);
    }
}

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
mod hidden_filter_tests;
