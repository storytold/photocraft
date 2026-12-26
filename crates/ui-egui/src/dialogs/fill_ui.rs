//! Edit › Fill… (Shift+F5, Shift+Backspace): Photoshop's Fill dialog in front of `edit.fill`.
//!
//! Contents (Foreground, Background, Color, Content-Aware, Pattern, History, Black, 50% Gray,
//! White) with the content's own options, then Blending: Mode, Opacity and Preserve
//! Transparency. OK remembers the choices in the saved tier.

use craft::ui::contract::Bind;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::Label;
use craft::ui::runtime::memory::{MemoryStage, SaveKey, saved_value, set_saved_value};
use craft::ui::runtime::requests::ColorRequest;
use photocraft_color::BlendMode;
use photocraft_engine::fill_cmds::REMEMBERED_COLOR;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::blend_options::{
    BEHIND, CLEAR, blending_params, blending_rows, forced_preserve_transparency, opening_fields, remember_blending, with_painting_modes,
};
use crate::dialogs::params::{captured, open_param};

/// The command of the dialog, which is also its dialog key.
pub const COMMAND: &str = "edit.fill";
const REMEMBER: &str = "photocraft.dialog.edit.fill";
const REMEMBER_INKS: &str = "photocraft.dialog.edit.fill.inks";

/// The Contents menu: (param, label), in Photoshop's order. Color… opens the Color Picker on every choice (#17470).
pub const CONTENTS: [(&str, &str); 9] = [
    ("foreground", "Foreground Color"),
    ("background", "Background Color"),
    ("color", "Color…"),
    ("contentAware", "Content-Aware"),
    ("pattern", "Pattern"),
    ("history", "History"),
    ("black", "Black"),
    ("gray", "50% Gray"),
    ("white", "White"),
];

/// The Contents Fill opens on and Alt+Reset restores: Content-Aware, as in the reference (#14642).
const DEFAULT_CONTENTS: &str = "contentAware";
/// The Contents that stands in for Content-Aware where it can't fill.
const NO_SELECTION_CONTENTS: &str = "foreground";

/// Whether Content-Aware can fill `target`: it fills a selection from around it, and only on layer pixels (the engine
/// refuses masks, alpha channels and Quick Mask).
fn surroundings_available(app: &PhotocraftApp, target: &Value) -> bool {
    let pixels = !matches!(target.as_str(), Some("mask" | "filterMask" | "vectorMask" | "quickMask")) && target.get("channel").is_none();
    // An 8-bit Multichannel document whose pixels live only in the ink channels writes every ink
    // channel; `edit.fill` refuses Content-Aware there, so Foreground is the supported default for
    // open and reset (#17479). A real layer keeps the ordinary layer path.
    let layerless_inks = pixels && target.as_str() == Some("pixels") && app.session.active().is_some_and(|st| st.doc.is_multichannel_inks_only());
    pixels && !layerless_inks && app.session.active().is_some_and(|st| st.doc.selection.is_some())
}

/// The Contents the dialog opens on when nothing is remembered, which Alt+Reset also restores: where Content-Aware
/// can't fill (no selection, #17461; a mask, alpha channel or Quick Mask) Foreground Color, whatever the default is. A
/// remembered Content-Aware is dropped there too, as the entry is greyed; neither is saved, so the next open where it
/// can fill shows the remembered or default Contents again.
fn opening_contents(surroundings: bool) -> &'static str {
    if surroundings { DEFAULT_CONTENTS } else { NO_SELECTION_CONTENTS }
}

/// Marks the Fill that Delete / Backspace opens with a selection on the Background (#18438).
fn delete_key_id() -> egui::Id {
    egui::Id::unique("photocraft.fill.deleteKeyBackground")
}

/// Runs `f`, which opens Fill for Delete / Backspace with a selection on the Background (#18438): that Fill starts on
/// Content-Aware, Color Adaptation on, Normal, 100 % and Preserve Transparency off, whatever an earlier Fill
/// remembered, and doesn't remember its own values. Edit › Fill and its other keys are unchanged.
pub(crate) fn opened_by_delete_key<R>(ctx: &egui::Context, f: impl FnOnce() -> R) -> R {
    ctx.data_mut(|d| d.insert_temp(delete_key_id(), true));
    let r = f();
    ctx.data_mut(|d| d.remove::<bool>(delete_key_id()));
    r
}

/// The blend modes Fill greys on a mask or a single channel (#17488, #27910): the colour-only modes, which one channel
/// can't take, and Behind and Clear.
const CHANNEL_GREYED_MODES: [BlendMode; 6] =
    [BlendMode::DarkerColor, BlendMode::LighterColor, BlendMode::Hue, BlendMode::Saturation, BlendMode::Color, BlendMode::Luminosity];

/// The target Fill edits: a layer mask or channel the panels target, else the paint target.
fn fill_target(app: &PhotocraftApp) -> Value {
    let target = app.with_mask_target(COMMAND, json!({}));
    if let Some(target) = target.get("target") {
        return target.clone();
    }
    // Every ink of a Multichannel document targeted (#19850): Fill writes every ink through the layer pixels' path, as
    // `edit.fill` reads that target, not the first ink alone that the canvas paints first.
    if app.session.active().is_some_and(|st| st.channel_view.all_inks && st.doc.mode == photocraft_doc::ColorMode::Multichannel) {
        return json!("pixels");
    }
    crate::canvas::paint_target(app)
}

/// Whether Fill opens on the Quick Mask channel.
fn quick_mask(app: &PhotocraftApp) -> bool {
    fill_target(app).as_str() == Some("quickMask")
}

/// Whether Fill's `target` (as `edit.fill` takes it) is one channel: a mask, the Quick Mask, an alpha or spot channel, or
/// a colour channel targeted alone (#27910). Two or more colour channels together are not measured and keep every option.
fn single_channel(target: &Value) -> bool {
    photocraft_engine::channel_cmds::gray_target(&json!({ "target": target })).is_some()
        || target.get("color").is_some()
        || target.get("colors").and_then(Value::as_array).is_some_and(|colors| colors.len() == 1)
}

/// The keys of the Mode entries greyed on a [`single_channel`].
fn channel_greyed_keys() -> impl Iterator<Item = String> {
    CHANNEL_GREYED_MODES.iter().map(|m| m.key().to_string()).chain(["behind".to_string(), "clear".to_string()])
}

/// Whether Fill's `target` (as `edit.fill` takes it) has transparency for Behind and Clear: not the Background
/// layer, a mask, a channel, or an Indexed Color or Bitmap document.
fn has_transparency(app: &PhotocraftApp, target: &Value) -> bool {
    let Some(st) = app.session.active() else { return false };
    if photocraft_engine::fill_cmds::normal_is_threshold(st.doc.mode) {
        return false;
    }
    if st.active_layer.is_some_and(|id| st.doc.is_background(id)) && target.as_str() == Some("pixels") {
        return false;
    }
    photocraft_engine::channel_cmds::read_target_surface(&st.doc, st.active_layer, &json!({ "target": target })).is_ok_and(|s| s.format().alpha)
}

/// The Contents entries Fill greys now: the dialog's list and the selection bar's fill menu (#29038).
pub(crate) fn greyed_contents(app: &PhotocraftApp) -> Vec<&'static str> {
    greyed_on(app, quick_mask(app), surroundings_available(app, &fill_target(app)))
}

/// Content-Aware is listed greyed where it can't fill, as in the reference without a selection (#17462).
/// History is greyed whenever `edit.fill` would refuse its source, by the engine's own check (#17464). On the Quick
/// Mask channel the fill from surroundings and History are greyed too (#17488). Indexed Color and Bitmap documents
/// also grey the entries `edit.fill` refuses there (#17476).
fn greyed_on(app: &PhotocraftApp, quick_mask: bool, surroundings: bool) -> Vec<&'static str> {
    let st = app.session.active();
    let mut greyed = st.map_or(&[][..], |st| photocraft_engine::fill_cmds::greyed_contents(st.doc.mode)).to_vec();
    if !surroundings {
        greyed.push("contentAware");
    }
    if quick_mask || st.is_none_or(|st| !photocraft_engine::history_source::fill_source_usable(st)) {
        greyed.push("history");
    }
    greyed.sort_unstable();
    greyed.dedup();
    greyed
}

/// The Preserve Transparency `target` forces, `None` where the user sets it. It has no meaning on a mask or a channel:
/// greyed off there (#17488, #27910).
fn forced_preserve(app: &PhotocraftApp, target: &Value) -> Option<bool> {
    if single_channel(target) { Some(false) } else { forced_preserve_transparency(app, target) }
}

/// The dialog's rows, with the Preserve Transparency the target forces; `surroundings` is [`surroundings_available`].
fn rows(app: &PhotocraftApp, first_pattern: Option<String>, preserve: Option<bool>, surroundings: bool) -> Vec<Param> {
    let quick_mask = quick_mask(app);
    let contents = CONTENTS.iter().map(|(k, l)| (k.to_string(), Label::from(tl!(l)))).collect();
    // Three groups, as in the reference: the colours, then Content-Aware, Pattern and History, then Black, 50% Gray and
    // White, each below a separator (#14643). The indexes are positions in `CONTENTS`.
    let mut contents =
        Param::new("contents", tl!("Contents:"), ParamKind::choice(contents, Some(opening_contents(surroundings).into()))).separated_at(3).separated_at(6);
    let greyed = greyed_on(app, quick_mask, surroundings);
    if !greyed.is_empty() {
        contents = contents.disabled_options(greyed);
    }
    // Each choice of Color…, also while it is the current one, opens "Color Picker (Fill Color)" at the colour under
    // `color`, which has no row of its own (#17470).
    contents = contents.option_picks_color("color", "color", tl!("Fill Color"));
    let mut rows = vec![
        contents,
        Param::new("pattern", tl!("Custom Pattern:"), ParamKind::pattern(first_pattern)).visible_when("contents", "pattern"),
        // Script lays the pattern out tile by tile in the chosen script's own dialog, opened by OK (#17428).
        Param::new("script", tl!("Script"), ParamKind::bool(false)).visible_when("contents", "pattern"),
        Param::new("scriptName", tl!("Script"), ParamKind::choice(super::fill_script_ui::script_options(), Some("brickFill".into())))
            .visible_when("contents", "pattern")
            .enabled_when("script", true)
            .hide_caption()
            .beside_previous(),
        Param::new("colorAdaptation", tl!("Color Adaptation"), ParamKind::bool(true)).visible_when("contents", "contentAware"),
    ];
    // A lock forces Preserve Transparency on. An editable checkbox keeps its value
    // when the user switches back from Behind or Clear (#16707).
    let transparency = preserve.is_none() && has_transparency(app, &fill_target(app));
    rows.extend(blending_rows(app, preserve, true).into_iter().map(|row| match row.key.as_str() {
        "mode" => with_painting_modes(row, transparency),
        "preserveTransparency" => row.enabled_when_in("mode", BlendMode::LAYER_MODES.map(|m| m.key())),
        _ => row,
    }));
    if single_channel(&fill_target(app)) {
        // The modes the document greys stay greyed; the channel adds its own (#17488, #27910).
        for row in rows.iter_mut().filter(|row| row.key == "mode") {
            let greyed: Vec<String> =
                BlendMode::LAYER_MODES.iter().map(|m| m.key().to_string()).filter(|k| !row.option_enabled(k)).chain(channel_greyed_keys()).collect();
            *row = row.clone().disabled_options(greyed);
        }
    }
    // Enter on a closed list is the dialog's OK, as in the reference application; Space and Alt+Down open the list.
    rows.into_iter().map(|row| if matches!(row.key.as_str(), "contents" | "scriptName" | "mode") { row.choice_submits_on_enter(true) } else { row }).collect()
}

/// Photoshop's Fill defaults, which Alt+Reset restores instead of the last-used values; a forced Preserve Transparency
/// keeps its state.
fn defaults(foreground: [f32; 3], first_pattern: Option<String>, inks: Option<[f32; 4]>, preserve: Option<bool>) -> DialogFields {
    let mut f = DialogFields::new();
    f.set("contents", DEFAULT_CONTENTS);
    f.set("color", FieldValue::Color(foreground));
    f.set(crate::color_picker_ui::ink_field("color"), crate::color_picker_ui::ink_value(craft::theme::Srgba::from_rgb_array(foreground), inks));
    if let Some(id) = first_pattern {
        f.set("pattern", id);
    }
    f.set("colorAdaptation", true);
    f.set("mode", BlendMode::Normal.key().to_string());
    f.set("opacity", 100.0);
    f.set("preserveTransparency", preserve.unwrap_or(false));
    f
}

/// Open Fill with the current editing target captured, so live UI changes cannot redirect confirmation.
pub fn open(app: &mut PhotocraftApp) -> DialogId {
    let target = fill_target(app);
    // Alpha and Quick Mask belong to the document, independently of its active layer.
    let layer_bound = target.as_str() != Some("quickMask") && target.get("channel").is_none();
    let preserve = forced_preserve(app, &target);
    let surroundings = surroundings_available(app, &target);
    let mut held = json!({ "target": target });
    if let Some(st) = app.session.active() {
        held["document"] = json!(st.doc.id.0);
        held["exactRgb"] = json!(st.doc.depth == photocraft_doc::SampleType::F32);
        if layer_bound {
            held["layer"] = json!(st.active_layer);
        }
    }
    let [r, g, b, _] = app.session.tools.foreground;
    let first = app.session.patterns.items.first().map(|p| p.id.clone());
    let patterns = crate::panels::preset_browser::pattern_swatches(app);
    let rows = rows(app, first.clone(), preserve, surroundings);
    let inks = crate::color_picker_ui::ink_value(craft::theme::Srgba::rgb(r, g, b), app.session.tools.picked_role_cmyk(0));
    let mut reset = defaults([r, g, b], first, app.session.tools.picked_role_cmyk(0), preserve);
    reset.set("contents", opening_contents(surroundings));
    let delete_key = app.ctx().data(|d| d.get_temp::<bool>(delete_key_id())).unwrap_or(false);
    let mut fields = opening_fields(app.ctx(), COMMAND);
    // The picker starts on the remembered fill colour, which the dialog keeps over this one; the foreground until then.
    fields.set("color", FieldValue::Color([r, g, b]));
    let remembered: Option<DialogFields> = MemoryStage::peek_saved(app.ctx(), &SaveKey::named(REMEMBER_INKS));
    let remembered_inks = remembered.as_ref().and_then(|saved| saved.get(&crate::color_picker_ui::ink_field("color"))).cloned();
    fields.set(crate::color_picker_ui::ink_field("color"), remembered_inks.unwrap_or(inks));
    remembered_color(app, &mut fields);
    let title = Label::from(tl!("Fill"));
    if delete_key {
        fields.set("contents", "contentAware");
        fields.set("colorAdaptation", true);
        fields.set("mode", BlendMode::Normal.key().to_string());
        fields.set("opacity", 100.0);
        fields.set("preserveTransparency", preserve.unwrap_or(false));
        return crate::dialogs::params::open_param_unsaved(app, COMMAND, fields, held, move |fields| {
            ParamDialog::new(COMMAND, title.clone(), rows.clone())
                .values(Bind::bound(fields))
                .reset_to(reset.clone())
                .patterns(crate::panels::preset_browser::pattern_source(patterns.clone()))
        });
    }
    open_param(app, COMMAND, fields, held, move |fields| {
        ParamDialog::new(COMMAND, title.clone(), rows.clone())
            .values(Bind::bound(fields))
            .remember(SaveKey::named(REMEMBER))
            .reset_to(reset.clone())
            .patterns(crate::panels::preset_browser::pattern_source(patterns.clone()))
    })
}

/// Opens Fill on `contents`, a [`CONTENTS`] key, for the selection bar's fill menu (#29038): Color Adaptation on, Script
/// off, Normal, 100 % and Preserve Transparency off (on where a transparency lock forces it), whatever an earlier Fill
/// remembered. The colour and the pattern stay the last used ones, and OK remembers the choices as for Edit › Fill.
/// `color` also opens the Color Picker over the dialog, as choosing Color… in its list does; its Cancel leaves Fill open.
pub(crate) fn open_on(app: &mut PhotocraftApp, contents: &'static str) -> DialogId {
    let preserve = forced_preserve(app, &fill_target(app)).unwrap_or(false);
    let id = open(app);
    let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id) else { return id };
    dialog.set_field("contents", contents.into());
    dialog.set_field("colorAdaptation", true.into());
    dialog.set_field("script", false.into());
    dialog.set_field("mode", BlendMode::Normal.key().to_string().into());
    dialog.set_field("opacity", 100.0.into());
    dialog.set_field("preserveTransparency", preserve.into());
    if contents == "color" {
        let color = dialog.fields().color("color").map(craft::theme::Srgba::from_rgb_array);
        crate::color_picker_ui::open_for_request(app, id, ColorRequest::new("color", color).title(tl!("Fill Color")));
    }
    id
}

/// The `edit.fill` params that fill what the dialog would fill, with `contents` and no dialog.
pub(crate) fn params_for(app: &PhotocraftApp, contents: &str) -> Value {
    json!({ "contents": contents, "target": fill_target(app) })
}

/// The colour of the last successful Color fill, from the dialog or a script ([`REMEMBERED_COLOR`]): Color starts on it,
/// with its inks when the fill gave some (#17471). The dialog opens with its remembered values over `fields`, so the
/// colour goes into them; Contents and the other choices stay as remembered.
fn remembered_color(app: &PhotocraftApp, fields: &mut DialogFields) {
    let Some(entry) = app.session.prefs().dialogs.get(REMEMBERED_COLOR) else { return };
    let exact = app
        .session
        .active()
        .filter(|st| st.doc.depth == photocraft_doc::SampleType::F32)
        .and_then(|_| entry.get("exactRgb"))
        .and_then(|value| serde_json::from_value::<[f32; 3]>(value.clone()).ok())
        .filter(|rgb| rgb.iter().all(|value| value.is_finite()));
    let Some(color) = exact.or_else(|| entry.get("color").and_then(Value::as_str).and_then(crate::color_picker_ui::parse_hex)) else { return };
    // The opener's key, which replaces REMEMBER: the one the dialog reads and OK writes.
    let key = SaveKey::named(crate::dialogs::params::memory_scope(COMMAND));
    let mut saved = MemoryStage::peek_saved::<Option<DialogFields>>(app.ctx(), &key).unwrap_or_default();
    if saved.color("color") != Some(color) {
        saved.set("color", FieldValue::Color(color));
        set_saved_value(app.ctx(), &key, Some(saved));
    }
    fields.set("color", FieldValue::Color(color));
    // Always replaced: inks an earlier fill of the same RGB left behind must not ride along with an RGB-only fill.
    let inks: Option<[f32; 4]> = entry.get("colorCmyk").and_then(|v| serde_json::from_value(v.clone()).ok());
    fields.set(crate::color_picker_ui::ink_field("color"), crate::color_picker_ui::ink_value(craft::theme::Srgba::from_rgb_array(color), inks));
}

/// The `edit.fill` params of the dialog's fields: only the options of the chosen contents, and the captured target.
pub fn params(f: &DialogFields, held: &Value) -> Value {
    let contents = f.text("contents").unwrap_or("foreground");
    let mut p = blending_params(f);
    if matches!(f.text("mode"), Some(BEHIND | CLEAR)) {
        // The disabled box keeps its value in the dialog only.
        p.remove("preserveTransparency");
    }
    p.insert("contents".into(), json!(contents));
    match contents {
        "color" => {
            if let Some(c) = f.color("color") {
                p.insert("color".into(), crate::color_picker_ui::PickerDomain::for_form(held).color_value(craft::theme::Srgba::from_rgb_array(c)));
                if let Some(inks) = crate::color_picker_ui::request_inks(f, "color", craft::theme::Srgba::from_rgb_array(c)) {
                    p.insert("colorCmyk".into(), json!(inks));
                }
            }
        }
        "pattern" => {
            if let Some(id) = f.text("pattern") {
                p.insert("pattern".into(), json!(id));
            }
            if f.bool("script") == Some(true) {
                p.insert("script".into(), json!(f.text("scriptName").unwrap_or("brickFill")));
            }
        }
        "contentAware" => {
            if let Some(on) = f.bool("colorAdaptation") {
                p.insert("colorAdaptation".into(), json!(on));
            }
        }
        _ => {}
    }
    if let Some(target) = held.get("target") {
        p.insert("target".into(), target.clone());
    }
    Value::Object(p)
}

/// Whether the dialog `key` is the Fill dialog.
pub(crate) fn owns(key: &str) -> bool {
    key == COMMAND
}

/// OK is held until the document and layer are the ones the dialog opened on.
pub(crate) fn check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    let captured = &captured(app, &result.key);
    let st = app.session.active().ok_or_else(|| Label::from(tl!("The document is closed")))?;
    if captured.get("document").and_then(Value::as_u64) != Some(st.doc.id.0) || captured.get("layer").is_some_and(|layer| layer != &json!(st.active_layer)) {
        return Err(Label::from(tl!("The document or active layer changed. Open Fill again.")));
    }
    Ok(())
}

/// Fill with the confirmed choices; they are remembered only when the fill succeeded.
pub(crate) fn run(app: &mut PhotocraftApp, ctx: &egui::Context, result: ParamResult) {
    let captured = captured(app, &result.key);
    // The Mode entries the dialog greyed on a mask or a channel: the channel's and the document's.
    let greyed: Vec<String> = if captured.get("target").is_some_and(single_channel) {
        let document = app.session.active().map_or(&[][..], |st| photocraft_engine::fill_cmds::greyed_modes(st.doc.mode, st.doc.depth));
        channel_greyed_keys().chain(document.iter().map(|m| m.key().to_string())).collect()
    } else {
        Vec::new()
    };
    let p = params(&result.fields, &captured);
    // With Script on, OK opens the script's dialog, whose OK fills; Cancel there fills nothing. The choice of script is
    // remembered either way, as the reference application reopens on the last script.
    if let Some(script) = p.get("script").and_then(Value::as_str).map(str::to_owned) {
        remember_choices(ctx, &result, &greyed);
        if super::fill_script_ui::open(app, &script, p.clone(), &captured).is_some() {
            return;
        }
    }
    match app.run(COMMAND, p) {
        Ok(_) => {
            remember_choices(ctx, &result, &greyed);
            // The framework remembers visible parameter rows only; keep their ink companion in the same saved tier.
            let mut inks = DialogFields::new();
            if let Some(value) = result.fields.get(&crate::color_picker_ui::ink_field("color")) {
                inks.set(crate::color_picker_ui::ink_field("color"), value.clone());
            }
            set_saved_value(ctx, &SaveKey::named(REMEMBER_INKS), Some(inks));
        }
        Err(e) => report_error(app, e),
    }
}

/// Reports a failed `edit.fill` from the Fill dialog or its script dialog: a pattern Indexed Color can't take is an
/// alert with OK, as in the reference (#17476); a hidden channel already got its alert from `PhotocraftApp::run`
/// (#28468); anything else goes to the status notice.
pub(crate) fn report_error(app: &mut PhotocraftApp, e: String) {
    if e == photocraft_engine::fill_cmds::PATTERN_MODE_REFUSAL {
        let _ = crate::dialogs::alerts::alert(app, tl!(photocraft_engine::fill_cmds::PATTERN_MODE_REFUSAL));
    } else if e != photocraft_engine::hidden_target::FILL_CHANNEL_HIDDEN {
        crate::notices::error(app, e);
    }
}

/// Remembers the choices of `result`. A Mode remembered before that the dialog `greyed` on a mask or a channel is
/// kept for the next fill elsewhere (#17488, #27910).
fn remember_choices(ctx: &egui::Context, result: &ParamResult, greyed: &[String]) {
    let kept_mode = (!greyed.is_empty()).then(|| remembered_mode(ctx, &result.key)).flatten();
    remember_blending(ctx, result);
    if let Some(mode) = kept_mode.filter(|mode| greyed.contains(mode)) {
        keep_mode(ctx, &result.key, mode);
    }
}

/// The Mode the dialog `key` remembers.
fn remembered_mode(ctx: &egui::Context, key: &str) -> Option<String> {
    let saved = saved_value::<Option<DialogFields>>(ctx, &SaveKey::named(super::params::memory_scope(key)))?;
    saved.text("mode").map(str::to_owned)
}

/// Puts `mode` back as the Mode the dialog `key` remembers.
fn keep_mode(ctx: &egui::Context, key: &str, mode: String) {
    let save = SaveKey::named(super::params::memory_scope(key));
    if let Some(mut saved) = saved_value::<Option<DialogFields>>(ctx, &save) {
        saved.set("mode", mode);
        set_saved_value(ctx, &save, Some(saved));
    }
}

#[cfg(test)]
mod color_entry_tests;
#[cfg(test)]
mod content_aware_greyed_tests;
#[cfg(test)]
mod enter_confirms_tests;
#[cfg(test)]
#[path = "fill_history_greyed_tests.rs"]
mod fill_history_greyed_tests;
#[cfg(test)]
#[path = "fill_quick_mask_greyed_tests.rs"]
mod fill_quick_mask_greyed_tests;
#[cfg(test)]
mod fill_threshold_mode_tests;
#[cfg(test)]
mod list_separators_tests;
#[cfg(test)]
mod mask_channel_greyed_tests;
#[cfg(test)]
mod no_selection_fallback_tests;
#[cfg(test)]
mod opacity_alert_tests;
#[cfg(test)]
mod opacity_fraction_tests;
#[cfg(test)]
mod opacity_separator_tests;
#[cfg(test)]
mod preserve_transparency_state_tests;
#[cfg(test)]
mod reset_contents_tests;
#[cfg(test)]
mod scripted_color_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod eyedropper_tests;
