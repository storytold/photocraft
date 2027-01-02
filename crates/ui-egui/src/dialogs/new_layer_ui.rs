//! Layer › New › Layer… (⇧⌘N): Photoshop's New Layer dialog. Name and Color, Use previous layer to
//! create clipping mask, Mode and Opacity, and Fill with neutral color with a swatch of that colour,
//! OK and Cancel in a column on the right (#17371); OK runs `layer.new.layer` with them. The Layers
//! panel's New Layer button makes a layer without asking, and ⌥-click opens the dialog, as in Photoshop.
//!
//! Layer › New Adjustment Layer's entries ask with the same dialog first, without the neutral fill row; OK runs the
//! entry's `layer.newAdjustmentLayer.*` command with the values. The Layers panel's adjustment button still makes
//! the layer at once (#25572).
//!
//! Layer › New Fill Layer › Solid Color… asks with the same rows first; its OK opens the Color Picker, whose OK makes
//! the layer with the step's values in one history state (#26628).

use craft::theme::Srgba;
use craft::ui::contract::{Bind, Props as _, Show as _};
use craft::ui::dialog::{ButtonPlace, DialogId};
use craft::ui::display::Icon;
use craft::ui::patterns::form_dialogs::{DialogFields, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::primitives::IconSpec;
use craft::ui::runtime::env::{Label, UnitKind};
use craft::ui::value_drag::SliderScale;
use photocraft_doc::{BlendMode, DocId, Document, LabelColor};
use photocraft_engine::new_layer::neutral_color;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::params;

/// The command the dialog stands for; it is also the dialog's key.
pub const COMMAND: &str = "layer.new.layer";
/// The key of the menu's Pattern Fill properties form. It is not the command's id: the generic step editor of Record
/// Again and paused playback keys its dialog by that id and must reach its own family.
const PATTERN_LAYER: &str = "patternFillLayerProperties";

/// The commands of Layer › New Adjustment Layer's entries.
pub(crate) const ADJUSTMENT_PREFIX: &str = "layer.newAdjustmentLayer.";

/// The key prefix of an adjustment layer's New Layer step: the step's key is this followed by the entry's command, so
/// the command's own editor (Record Again on a recorded step opens it under the bare command id) stays with the
/// generic command dialogs.
pub(crate) const STEP_PREFIX: &str = "newAdjustmentLayerStep:";

/// The key prefix of a fill layer's New Layer step, followed by the fill's command (#26628). Its OK runs no command:
/// it opens the fill's own dialog, which makes the layer.
pub(crate) const FILL_STEP_PREFIX: &str = "newFillLayerStep:";

/// Whether the hosted dialog with `key` is this one: New Layer, or an adjustment or fill layer's New Layer step.
pub(crate) fn owns(key: &str) -> bool {
    matches!(key, COMMAND | PATTERN_LAYER) || key.starts_with(STEP_PREFIX) || key.starts_with(FILL_STEP_PREFIX)
}

/// The label colour row of New Layer and New Group: "None" with a crossed chip, then each colour with its chip, as in
/// the reference application (#17371).
pub(crate) fn color_param() -> Param {
    let name = |c: LabelColor| if c == LabelColor::None { tl!("None") } else { crate::layer_menu_ui::color_name(c) };
    let options = LabelColor::ALL.into_iter().map(|c| (c.id().to_string(), Label::from(name(c)))).collect();
    LabelColor::ALL.into_iter().fold(Param::new("color", tl!("Color:"), ParamKind::choice(options, Some(LabelColor::None.id().to_string()))), |row, c| {
        let chip = crate::panels::layers_tree::ui_label(c).map_or_else(IconSpec::no_color_swatch, |label| IconSpec::swatch(label.swatch().into()));
        row.option_icon(c.id(), chip)
    })
}

/// New Layer's opacity row (#17373): a whole-percent field whose arrow opens a 0-100 % slider, as in the reference
/// application. The arrow is no Tab stop. Its keys step as the reference application's do (#19639): Shift+arrow adds
/// or takes ten from the value as it is, Alt+arrow steps by one (Alt+Down opens no slider), Page Up and Page Down do
/// nothing, in the field and in its slider. Up and Down over typed text step the typed number and select the whole
/// text (#19641). The slider opens as a strip with its knob under the arrow at the field's value (#19642).
/// Hovering the field or the slider's knob shows the range (#19643). Enter in the open slider only closes it,
/// keeping its value, and gives the field back its focus with the text selected (#19644); Escape there closes it and
/// undoes only its last drag or arrow step (#19645).
pub(crate) fn layer_opacity_param() -> Param {
    Param::new("opacity", tl!("Opacity:"), ParamKind::range(0.0, 100.0, 100.0, SliderScale::Linear))
        .decimals(0)
        .unit(UnitKind::Percent)
        .popup_slider_under_thumb()
        .popup_slider_close_on_enter()
        .popup_slider_escape_undoes_step()
        .dialog_step_keys()
        .step_from_typed()
        .tooltip(tl!("Minimum: 0%, Maximum: 100%"))
}

/// New Layer's Opacity field reads typed text as the field does by default (the region's decimal mark, "50%"), and a
/// cleared field as 0 %, as the reference application does (#17372). Text the region's number format does not read
/// is read as [`unread_opacity`] does (#19646).
fn new_layer_opacity_param(ctx: &egui::Context) -> Param {
    let reader = craft::ui::runtime::env::Env::of_root(ctx).units().reader(Some(UnitKind::Percent));
    let decimal = reader.decimal_separator();
    layer_opacity_param().codec(craft::behavior::NumberCodec::new(reader, 0).empty_as(0.0).or_parse(move |text| unread_opacity(text, decimal)))
}

/// What New Layer's Opacity field makes of typed text the region's number format does not read, as the reference
/// application does (#19646): a number in exponent form ("1e2") is that number, other text with a digit ("33.6" where
/// the decimal mark is a comma, "1,2,3") is 0 %, and text without a digit is no number, so the field keeps its value.
fn unread_opacity(text: &str, decimal: char) -> Option<f64> {
    exponent_form(text, decimal).or_else(|| text.chars().any(|c| c.is_ascii_digit()).then_some(0.0))
}

/// `text` as a number in exponent form, its mantissa written with the region's `decimal` mark: "1e2", "-2,5E1".
fn exponent_form(text: &str, decimal: char) -> Option<f64> {
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let (mantissa, exponent) = text.trim().split_once(['e', 'E'])?;
    let (sign, unsigned) = mantissa.strip_prefix('-').map_or(("", mantissa.strip_prefix('+').unwrap_or(mantissa)), |rest| ("-", rest));
    let (whole, fraction) = unsigned.split_once(decimal).unwrap_or((unsigned, "0"));
    let power = exponent.strip_prefix(['-', '+']).unwrap_or(exponent);
    if !(digits(whole) && digits(fraction) && digits(power)) {
        return None;
    }
    format!("{sign}{whole}.{fraction}e{exponent}").parse::<f64>().ok().filter(|number| number.is_finite())
}

pub(crate) fn layer_mode_param(doc: &Document) -> Param {
    super::blend_options::blend_param("mode", tl!("Mode:"), false, BlendMode::Normal)
        .disabled_options(photocraft_engine::new_layer::greyed_modes(doc).iter().map(|mode| mode.key()))
        .beside_next()
}

/// Open the dialog for the active document, with the name the layer would get.
pub fn open(app: &mut PhotocraftApp) -> Result<DialogId, String> {
    open_with_origin(app, Value::Null)
}

/// The Alt-footer markers (with Ctrl held too, [`photocraft_engine::new_layer::FOOTER_CTRL`]) are
/// per-open captured state, never remembered dialog fields.
pub(crate) fn from_footer_request(p: &Value) -> bool {
    use photocraft_engine::new_layer::{FOOTER_CTRL, FOOTER_ORIGIN};
    p.as_object().is_some_and(|fields| {
        fields.get(FOOTER_ORIGIN).and_then(Value::as_bool) == Some(true)
            && fields.iter().all(|(k, v)| (k == FOOTER_ORIGIN || k == FOOTER_CTRL) && v.as_bool() == Some(true))
    })
}

/// Opens the dialog for the footer's Alt+click `request` (see [`from_footer_request`]); OK runs
/// the command with its markers.
pub(crate) fn open_from_footer(app: &mut PhotocraftApp, request: &Value) -> Result<DialogId, String> {
    open_with_origin(app, request.clone())
}

/// The character of "Use previous layer to create clipping mask" its access key P underlines: the first "p" of
/// "clipping", as in the reference application (#18168).
const CLIPPING_P: usize = 32;

/// `name_key`: whether Name carries the access key N (Pattern Fill's form always does; New Layer gives it up while its
/// neutral fill box, which also has N, is enabled).
fn properties_rows(name: String, mode_row: Param, opacity_row: Param, name_key: bool) -> Vec<Param> {
    // Layer names are not limited to the single-line field's default 1024 characters.
    let name_row = Param::new("name", tl!("Name:"), ParamKind::text(name)).max_chars(usize::MAX).beside_next();
    vec![
        if name_key { name_row.access_key('N') } else { name_row },
        color_param().access_key('C'),
        // Underline the first "p" of "clipping", as for New Layer.
        Param::new("clipToPrevious", tl!("Use previous layer to create clipping mask"), ParamKind::bool(false)).access_key_at('P', CLIPPING_P),
        mode_row.access_key('M'),
        opacity_row.access_key('O'),
    ]
}

fn open_with_origin(app: &mut PhotocraftApp, origin: Value) -> Result<DialogId, String> {
    let doc = &app.session.active().ok_or("no document open")?.doc;
    if let Some(reason) = photocraft_engine::new_layer::mode_refusal(doc.mode) {
        return Err(reason.to_string());
    }
    let name = doc.next_layer_suggestion();
    let mode_row = layer_mode_param(doc);
    let opacity_row = new_layer_opacity_param(app.ctx());
    Ok(params::open_param(app, COMMAND, DialogFields::new(), origin, move |fields: &mut DialogFields| {
        let neutral_modes: Vec<String> =
            BlendMode::LAYER_MODES.into_iter().filter(|m| neutral_color(*m).is_some()).map(|mode| mode.key().to_string()).collect();
        // The rows of the reference application: Name and Color, the clipping check box, Mode and Opacity, then the
        // neutral fill and its swatch; OK and Cancel stand in a column on the right. Each row has the reference
        // application's Alt+letter access key (#18168); Name and the neutral fill share N (see below).
        // The form cycles presses of a shared letter, so a second Alt+N would leave the neutral box for Name (#26988):
        // while the box is enabled Name gives up N and every Alt+N toggles the box, as in the reference application;
        // while it is greyed (or the mode has no neutral colour) Alt+N focuses Name.
        let neutral_enabled = neutral_color(mode(fields)).is_some();
        let mut rows = properties_rows(name.clone(), mode_row.clone(), opacity_row.clone(), !neutral_enabled);
        rows.extend([
            Param::new("fillNeutral", tl!("Fill with neutral color"), ParamKind::bool(false))
                .enabled_when_in("mode", neutral_modes)
                .beside_next()
                .access_key('N'),
            neutral_swatch(),
        ]);
        ParamDialog::command(COMMAND, tl!("New Layer"), rows).values(Bind::bound(fields)).shaped(|dialog| dialog.button_place(ButtonPlace::Side))
    }))
}

/// The context a Pattern Fill creation depends on: the document, the layer it goes above, and what the form shows for
/// a layer the fill would take over (`reuse`). A change of any of them since the form opened makes the omitted
/// properties mean something else, so each stage compares against this.
fn pattern_insertion(app: &PhotocraftApp) -> Option<Value> {
    let st = app.session.active()?;
    Some(json!({"document": st.doc.id.0, "insert": st.active_layer.map(|layer| layer.0), "reuse": reuse_baseline(app)}))
}

/// What the Pattern Fill properties form opens with now, as the creation command's reuse of an empty layer reads it.
pub(crate) fn reuse_baseline(app: &PhotocraftApp) -> Value {
    app.session.active().map(|st| serde_json::to_value(pattern_opening(&st.doc, st.active_layer)).unwrap_or(Value::Null)).unwrap_or(Value::Null)
}

/// The values the Pattern Fill properties form opens with. A new layer starts from the form's defaults and the numbered
/// name. When the active layer is an empty pixel layer, which the Pattern Fill takes over, the form shows that layer's own
/// label, mode and opacity (and its name unless it is a default one the fill renames), so leaving a row alone keeps them
/// and choosing the form's default for a row is a real change.
fn pattern_opening(doc: &Document, active: Option<photocraft_doc::LayerId>) -> DialogFields {
    let numbered = doc.next_numbered_layer_name("Pattern Fill");
    let Some(layer) = photocraft_engine::pattern_cmds::reused_layer(doc, active) else {
        return DialogFields::from_pairs([("name", numbered)]);
    };
    let name = if photocraft_engine::pattern_cmds::is_default_layer_name(&layer.name) { numbered } else { layer.name.clone() };
    let mut fields = DialogFields::from_pairs([("name", name)]);
    fields.set("color", layer.label.id());
    fields.set("mode", layer.blend.key());
    fields.set("opacity", f64::from(layer.opacity * 100.0).round().clamp(0.0, 100.0));
    fields
}

/// Menu creation asks for the new layer's properties before opening Pattern Fill. This form
/// never remembers values, and the document changes only after both windows are confirmed.
pub(crate) fn open_pattern(app: &mut PhotocraftApp) -> Result<DialogId, String> {
    let st = app.session.active().ok_or("no document open")?;
    let doc = &st.doc;
    if photocraft_engine::pattern_cmds::resolve_id(&app.session, "").is_none() {
        return Err("no patterns".into());
    }
    let opening = pattern_opening(doc, st.active_layer);
    let name = opening.text("name").unwrap_or_default().to_owned();
    let mode_row = layer_mode_param(doc);
    let opacity_row = new_layer_opacity_param(app.ctx());
    let captured = pattern_insertion(app).ok_or("no document open")?;
    Ok(params::open_param_unsaved(app, PATTERN_LAYER, opening, captured, move |fields| {
        let rows = properties_rows(name.clone(), mode_row.clone(), opacity_row.clone(), true);
        ParamDialog::command(PATTERN_LAYER, tl!("New Layer"), rows).values(Bind::bound(fields)).shaped(|dialog| dialog.button_place(ButtonPlace::Side))
    }))
}

/// Whether `id` is a Layer › New Adjustment Layer entry run without params (none, null or an empty object), which asks
/// with the New Layer dialog first. Any other value, a scalar or an array included, goes to the engine, which refuses it.
pub(crate) fn asks_adjustment_first(id: &str, params: &serde_json::Value) -> bool {
    id.starts_with(ADJUSTMENT_PREFIX)
        && match params {
            Value::Null => true,
            Value::Object(fields) => fields.is_empty(),
            _ => false,
        }
}

/// Opens the New Layer step of the adjustment layer `command` makes (`layer.newAdjustmentLayer.<kind>`): Name (the
/// layer's numbered default name), Color, the clipping check box, Mode and Opacity, each at its default every time.
pub(crate) fn open_adjustment(app: &mut PhotocraftApp, command: &str) -> Result<DialogId, String> {
    let kind = command.strip_prefix(ADJUSTMENT_PREFIX).ok_or("not a new adjustment layer command")?;
    open_step(app, format!("{STEP_PREFIX}{command}"), |doc| match photocraft_engine::adjust_params::default_for(kind, doc.mode) {
        Ok(adjustment) => Ok(doc.next_layer_name(adjustment.layer_label())),
        Err(error) => Err(error.to_string()),
    })
}

/// The command of Layer › New Fill Layer › Solid Color….
const SOLID_COLOR_FILL: &str = "layer.newFillLayer.solidColor";

/// Opens the New Layer step of Layer › New Fill Layer › Solid Color… (#26628): the rows of an adjustment layer's step,
/// the name the fill would get ("Color Fill N"), each at its default every time. OK goes on to the Color Picker.
pub(crate) fn open_solid_color_fill(app: &mut PhotocraftApp) -> Result<DialogId, String> {
    open_step(app, format!("{FILL_STEP_PREFIX}{SOLID_COLOR_FILL}"), |doc| Ok(doc.next_numbered_layer_name("Color Fill")))
}

/// The `layer.newFillLayer.solidColor` params a fill layer's New Layer step stands for: the layer's name (none for an
/// empty field, so the fill takes its numbered name), colour tag, mode, opacity as a fraction and clipping.
pub(crate) fn fill_layer_params(f: &DialogFields) -> Value {
    let p = params(f);
    // An unticked box leaves `clipped` out: a fill made inside a clipping stack joins it, as New Layer's does.
    let clipped = p["clipToPrevious"].as_bool().filter(|clip| *clip);
    json!({"name": p.get("name"), "labelColor": p["color"], "mode": p["mode"], "opacity": p["opacity"], "clipped": clipped})
}

/// Opens a New Layer step under `key` for the active document, with the name `name` gives in the Name field and no
/// neutral fill row. It remembers nothing: every opening shows the defaults.
fn open_step(app: &mut PhotocraftApp, key: String, name: impl FnOnce(&Document) -> Result<String, String>) -> Result<DialogId, String> {
    let doc = &app.session.active().ok_or("no document open")?.doc;
    let name = name(doc)?;
    let mode_row = layer_mode_param(doc);
    let opacity_row = new_layer_opacity_param(app.ctx());
    let open_key = key.clone();
    // The step belongs to the document it opened on: OK is refused once another has been activated (like Rename Layers).
    let captured = json!({"gen": app.session.active_generation(), "document": doc.id.0});
    Ok(params::open_param_unsaved(app, &open_key, DialogFields::new(), captured, move |fields: &mut DialogFields| {
        let rows = vec![
            Param::new("name", tl!("Name:"), ParamKind::text(name.clone())).max_chars(usize::MAX).beside_next().access_key('N'),
            color_param().access_key('C'),
            Param::new("clipToPrevious", tl!("Use previous layer to create clipping mask"), ParamKind::bool(false)).access_key_at('P', CLIPPING_P),
            mode_row.clone().access_key('M'),
            opacity_row.clone().access_key('O'),
        ];
        ParamDialog::command(&key, tl!("New Layer"), rows).values(Bind::bound(fields)).shaped(|dialog| dialog.button_place(ButtonPlace::Side))
    }))
}

/// The command an adjustment layer's New Layer step stands for, and the parameters OK gives it for the step's values
/// `p`: the values, with the layer's colour tag under `layerColor` (`color` is the adjustment's own, Photo Filter's
/// RGB). `None` for any other dialog key.
pub(crate) fn step_command(key: &str, mut p: Value) -> Option<(String, Value)> {
    let command = key.strip_prefix(STEP_PREFIX)?;
    if let Some(fields) = p.as_object_mut() {
        fields.remove("fillNeutral");
        if let Some(tag) = fields.remove("color") {
            fields.insert("layerColor".into(), tag);
        }
    }
    Some((command.to_string(), p))
}

/// The document an adjustment layer's New Layer step opened on: it closes with that document.
pub(crate) fn document(captured: &Value) -> Option<DocId> {
    captured.get("gen")?;
    captured.get("document").and_then(Value::as_u64).map(DocId)
}

/// Refuses an adjustment layer step's OK once another document has been activated since it opened.
pub(crate) fn check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    if !result.key.starts_with(STEP_PREFIX) && !result.key.starts_with(FILL_STEP_PREFIX) {
        return Ok(());
    }
    let captured = params::captured(app, &result.key);
    if captured.get("gen").and_then(Value::as_u64) != Some(app.session.active_generation()) {
        return Err(Label::from(tl!("The document changed. Open New Layer again.")));
    }
    Ok(())
}

/// OK: makes a pixel layer or carries the fill-layer properties to the next dialog.
pub(crate) fn run(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    // A Solid Color fill's step goes on to the Color Picker, which makes the layer with the step's values (#26628).
    if result.key.strip_prefix(FILL_STEP_PREFIX) == Some(SOLID_COLOR_FILL) {
        if crate::solid_fill_ui::open_new_with(app, fill_layer_params(&result.fields)).is_none() {
            super::alerts::report(app, Err(tl!("no document open").to_string()));
        }
        return;
    }
    if result.key == PATTERN_LAYER {
        let outcome = open_pattern_fill(app, &result.fields).map(|_| Value::Null);
        super::alerts::report(app, outcome);
        return;
    }
    if let Some((command, p)) = step_command(&result.key, params(&result.fields)) {
        let outcome = app.run(&command, p);
        super::alerts::report(app, outcome);
        return;
    }
    let mut p = params(&result.fields);
    if let Value::Object(origin) = params::captured(app, COMMAND) {
        for (k, v) in origin {
            p[k] = v;
        }
    }
    let result = app.run(COMMAND, p);
    // PLAN: assumed `dialogs::alerts::report(app, Result<Value, String>)` (dialogs-w21)
    super::alerts::report(app, result);
}

fn open_pattern_fill(app: &mut PhotocraftApp, fields: &DialogFields) -> Result<DialogId, String> {
    if pattern_insertion(app).as_ref() != Some(&params::captured(app, PATTERN_LAYER)) {
        return Err(tl!("The active document or insertion layer changed. Reopen the dialog.").into());
    }
    let opening = app.session.active().map(|st| pattern_opening(&st.doc, st.active_layer)).unwrap_or_default();
    crate::pattern_fill_ui::open_new_with_props(app, pattern_properties(fields, &opening), reuse_baseline(app))
}

/// The properties the user changed on the Pattern Fill form: each value that differs from what the form opened with
/// (`opening`). A row left alone is left out, so the creation command keeps its own naming, reuse policy and ATN export;
/// a row set to the form's default while the reused layer has another value differs from what it opened with and is
/// kept, so the fill applies it.
fn pattern_properties(fields: &DialogFields, opening: &DialogFields) -> Value {
    let mut all = properties_params(fields, "labelColor", "clipped");
    let base = properties_params(opening, "labelColor", "clipped");
    if let Some(props) = all.as_object_mut() {
        props.retain(|key, value| base.get(key) != Some(value));
    }
    all
}

fn mode(f: &DialogFields) -> BlendMode {
    f.text("mode").and_then(photocraft_engine::commands::parse_blend).filter(|m| *m != BlendMode::PassThrough).unwrap_or(BlendMode::Normal)
}

fn flag(f: &DialogFields, k: &str) -> bool {
    f.bool(k).unwrap_or(false)
}

/// The `layer.new.layer` params the dialog stands for (opacity is a percentage in the dialog).
pub fn params(f: &DialogFields) -> Value {
    let mut p = properties_params(f, "color", "clipToPrevious");
    // Only modes with a neutral color can fill with one (the checkbox is off for the others).
    p["fillNeutral"] = json!(flag(f, "fillNeutral") && neutral_color(mode(f)).is_some());
    p
}

fn properties_params(f: &DialogFields, color_key: &str, clip_key: &str) -> Value {
    // Whole percents (#17372): a value set with a fraction, as automation can, is rounded as a typed one is.
    let opacity = f.number("opacity").filter(|o| o.is_finite()).unwrap_or(100.0).round().clamp(0.0, 100.0) / 100.0;
    let mut p = json!({
        (clip_key): flag(f, "clipToPrevious"),
        (color_key): f.text("color").and_then(LabelColor::from_id).unwrap_or_default().id(),
        "mode": mode(f).label(),
        "opacity": opacity,
    });
    // Omit a blank name so the creation command chooses its usual name.
    if let Some(name) = f.text("name").filter(|n| !n.trim().is_empty()) {
        p["name"] = json!(name.trim_matches(' '));
    }
    p
}

/// The read-only swatch after Fill with neutral color: the chosen mode's neutral colour, or a crossed empty swatch in a
/// mode without one. It is no Tab stop and keeps no value; its name says the colour it shows.
fn neutral_swatch() -> Param {
    Param::custom("neutralColor", tl!("Neutral color"), |ui, fields, _| {
        let neutral = neutral_color(mode(fields));
        let spec = neutral.map_or_else(IconSpec::no_color_swatch, |([r, g, b], _)| IconSpec::swatch(Srgba::rgb(r, g, b)));
        let color = match neutral.map(|(_, name)| name) {
            Some("white") => tl!("white"),
            Some("black") => tl!("black"),
            Some(_) => tl!("50% gray"),
            None => tl!("none"),
        };
        Icon::new(spec).label(crate::i18n::fmt(tl!("Neutral color: {color}"), &[("color", color)])).show(ui)
    })
    .on_set(|_, _, _| Err("neutralColor is read-only: the swatch shows the mode's neutral color".to_string()))
    .full_width()
}

/// Helpers the tests of the hosted dialogs share.
#[cfg(test)]
pub(crate) mod testing {
    use craft::ui::dialog::DialogId;
    use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog};
    use serde_json::Value;

    use crate::PhotocraftApp;

    /// The dialog on top of the stack.
    pub(crate) fn top(app: &PhotocraftApp) -> DialogId {
        app.framework.dialogs.stack().top().expect("a dialog is open")
    }

    /// The values of the open hosted dialog `id`.
    pub(crate) fn fields(app: &PhotocraftApp, id: DialogId) -> &DialogFields {
        app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("a hosted dialog").fields()
    }

    /// Sets `field` as the control surface would.
    pub(crate) fn set(app: &mut PhotocraftApp, id: DialogId, field: &str, value: Value) -> Result<(), String> {
        let ctx = app.ctx().clone();
        app.framework.dialogs.set_json_field(&ctx, id, field, value)
    }
}

#[cfg(test)]
#[path = "new_layer_name_trim_tests.rs"]
mod new_layer_name_trim_tests;

#[cfg(test)]
#[path = "new_layer_name_length_tests.rs"]
mod new_layer_name_length_tests;

#[cfg(test)]
#[path = "new_layer_layout_tests.rs"]
mod new_layer_layout_tests;

#[cfg(test)]
#[path = "new_layer_greyed_modes_tests.rs"]
mod new_layer_greyed_modes_tests;

#[cfg(test)]
#[path = "new_layer_access_keys_tests.rs"]
mod new_layer_access_keys_tests;

#[cfg(test)]
#[path = "pattern_fill_new_layer_step_tests.rs"]
mod pattern_fill_new_layer_step_tests;

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::testing::{fields, set, top};
    use super::*;

    fn app() -> Box<PhotocraftApp> {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
        app
    }

    fn top_layer(app: &PhotocraftApp) -> &photocraft_doc::Layer {
        app.session.active().unwrap().doc.layers.last().unwrap()
    }

    /// The menu (and its shortcut) opens the dialog; OK makes the layer it describes in one step.
    #[test]
    fn menu_opens_the_dialog_and_ok_makes_the_layer() {
        let mut app = app();
        let ctx = app.ctx().clone();
        let layers = app.session.active().unwrap().doc.layers.len();
        crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
        assert_eq!(app.session.active().unwrap().doc.layers.len(), layers, "nothing made until OK");
        let id = top(&app);
        assert!(set(&mut app, id, "fillNeutral", json!(true)).is_err(), "Normal has no neutral color");
        set(&mut app, id, "name", json!("Dodge & Burn")).unwrap();
        set(&mut app, id, "mode", json!(BlendMode::Overlay.key().to_string())).unwrap();
        set(&mut app, id, "opacity", json!(60.0)).unwrap();
        set(&mut app, id, "color", json!("violet")).unwrap();
        set(&mut app, id, "fillNeutral", json!(true)).unwrap();
        let steps = app.session.active().unwrap().history.past_len();
        crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
        let l = top_layer(&app);
        assert_eq!((l.name.as_str(), l.blend, l.label), ("Dodge & Burn", BlendMode::Overlay, LabelColor::Violet));
        assert!((l.opacity - 0.6).abs() < 1e-6);
        assert!(l.surface().unwrap().tile_count() > 0, "filled with 50% gray");
        assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1);
    }

    /// #15539: Opacity sits on the Mode row, right of the Mode dropdown, and keeps its % unit.
    #[test]
    fn opacity_shares_the_mode_row() {
        use egui::accesskit::Role;
        use egui_kittest::Harness;
        use egui_kittest::kittest::{NodeT, Queryable};
        let mut app = app();
        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
        let mut h = Harness::builder()
            .with_size(egui::vec2(1280.0, 800.0))
            .with_max_steps(64)
            .with_context(ctx)
            .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
        PhotocraftApp::setup_context(&h.ctx, Default::default());
        h.run_steps(4);
        let mode = h.query_all_by_role(Role::ComboBox).find(|n| n.accesskit_node().label().as_deref() == Some("Mode")).expect("Mode").rect();
        let opacity = h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().as_deref() == Some("Opacity")).expect("Opacity").rect();
        assert!((mode.center().y - opacity.center().y).abs() < 1.0, "Mode {mode:?} and Opacity {opacity:?} share a row");
        assert!(mode.right() <= opacity.left(), "Opacity is right of Mode");
        assert_eq!(layer_opacity_param().unit, Some(UnitKind::Percent));
    }

    /// #17366: the dialog's prefilled name is the name `layer.new.layer` gives when the Name field
    /// is empty or spaces only — the suggestion and the command default come from one rule.
    #[test]
    fn the_prefilled_name_is_the_name_the_command_would_give() {
        let mut app = app();
        app.run("layer.new.layer", json!({ "name": "Layer 7" })).unwrap();
        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
        let id = top(&app);
        let prefill = fields(&app, id).text("name").map(|n| n.to_string()).unwrap_or_default();
        assert_eq!(prefill, "Layer 8", "the prefill counts up from the highest Layer N");
        set(&mut app, id, "name", json!("   ")).unwrap();
        crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
        assert_eq!(top_layer(&app).name.as_str(), prefill, "spaces only gets the name the dialog suggested");
    }

    #[test]
    fn params_follow_photoshop_rules() {
        let mut f = DialogFields::new();
        f.set("name", "  ");
        f.set("mode", "hue");
        f.set("opacity", 250.0);
        f.set("fillNeutral", true);
        f.set("color", "plaid");
        f.set("clipToPrevious", true);
        let p = params(&f);
        assert_eq!(p, json!({"clipToPrevious": true, "color": "none", "mode": "Hue", "opacity": 1.0, "fillNeutral": false}));
    }
}

#[cfg(test)]
#[path = "new_layer_opacity_slider_tests.rs"]
mod new_layer_opacity_slider_tests;

#[cfg(test)]
#[path = "new_layer_opacity_field_tests.rs"]
mod new_layer_opacity_field_tests;

#[cfg(test)]
#[path = "new_layer_opacity_step_keys_tests.rs"]
mod new_layer_opacity_step_keys_tests;

#[cfg(test)]
#[path = "new_layer_opacity_typed_step_tests.rs"]
mod new_layer_opacity_typed_step_tests;

#[cfg(test)]
#[path = "new_layer_opacity_popup_placement_tests.rs"]
mod new_layer_opacity_popup_placement_tests;

#[cfg(test)]
#[path = "new_layer_opacity_popup_enter_tests.rs"]
mod new_layer_opacity_popup_enter_tests;

#[cfg(test)]
#[path = "new_layer_opacity_popup_escape_tests.rs"]
mod new_layer_opacity_popup_escape_tests;

#[cfg(test)]
#[path = "new_layer_opacity_invalid_text_tests.rs"]
mod new_layer_opacity_invalid_text_tests;

#[cfg(test)]
#[path = "new_layer_opacity_tooltip_tests.rs"]
mod new_layer_opacity_tooltip_tests;

#[cfg(test)]
#[path = "new_adjustment_layer_step_tests.rs"]
mod new_adjustment_layer_step_tests;

#[cfg(test)]
#[path = "solid_fill_new_layer_step_tests.rs"]
mod solid_fill_new_layer_step_tests;
