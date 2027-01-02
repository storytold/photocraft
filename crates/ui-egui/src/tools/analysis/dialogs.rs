//! The Set Measurement Scale, Select Data Points and Place Scale Marker dialogs: parameter forms hosted on the dialog
//! host, answered through the `ParamFamily` row of `dialogs.rs`.

use craft::behavior::{CancelReason, IconId, NumberCodec};
use craft::ui::buttons::Button;
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, CanvasGesture, Props as _, Sampler as _, Scroll, Show as _, ShowContainer as _};
use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StandardPrompt, dialog_id};
use craft::ui::display::{Divider, Elide, Icon, Text};
use craft::ui::layout_components::{Row, Stack};
use craft::ui::patterns::form_dialogs::{CustomContext, DialogFields, FieldValue, HostedParamDialog, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::primitives::IconSpec;
use craft::ui::runtime::env::{Env, Label};
use craft::ui::text::NumberField;
use photocraft_doc::{DocId, Document, MeasurementScale};
use photocraft_engine::analysis_cmds;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::document_display::CanvasHost;
use crate::dialogs::params;
use crate::state::Tool;

const MARKER_FONT: &str = "Times New Roman";
const MARKER_SIZE: &str = "4";

/// The three analysis dialogs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Image › Analysis › Set Measurement Scale.
    Scale,
    /// Image › Analysis › Select Data Points.
    DataPoints,
    /// Image › Analysis › Place Scale Marker.
    ScaleMarker,
}

impl Kind {
    /// The engine command the dialog answers for; it is also the dialog's key.
    fn command(self) -> &'static str {
        match self {
            Kind::Scale => "image.analysis.setMeasurementScale",
            Kind::DataPoints => "image.analysis.selectDataPoints",
            Kind::ScaleMarker => "image.analysis.placeScaleMarker",
        }
    }

    fn of(key: &str) -> Option<Kind> {
        [Kind::Scale, Kind::DataPoints, Kind::ScaleMarker].into_iter().find(|k| k.command() == key)
    }
}

/// The four group headings paired with the engine's keys, in display order.
fn point_groups() -> impl Iterator<Item = (&'static str, &'static [&'static str])> {
    [tl!("Common"), tl!("Selections"), tl!("Ruler Tool"), tl!("Count Tool")].into_iter().zip(analysis_cmds::DATA_POINT_GROUPS)
}

/// Session-only defaults. A form OK can still be cancelled at the existing-marker question.
fn marker_defaults_id() -> egui::Id {
    egui::Id::unique("photocraft.scale-marker.defaults")
}

/// Opens the dialog of `kind` with the values the document and the session hold now. `Err` when the dialog needs a
/// document and none is open.
pub(crate) fn open(app: &mut PhotocraftApp, kind: Kind) -> Result<DialogId, String> {
    let no_document = || tl!("No document is open.").to_owned();
    let mut fields = DialogFields::new();
    let mut captured = Value::Null;
    let mut marker_unit = String::new();
    match kind {
        Kind::Scale => {
            let id = scale_id();
            if app.framework.dialogs.get_by_id::<HostedParamDialog>(id).is_some() {
                return Ok(id);
            }
            let doc = app.session.active().ok_or_else(no_document)?.doc.clone();
            let previous = crate::tool_memory::selected(app);
            captured = json!({"document": doc.id.0, "previousTool": previous});
            let ctx = app.ctx().clone();
            crate::canvas::tools::cancel_document_gesture(app, &ctx, doc.id);
            app.ui.spring = None;
            app.stylus.tool_before_eraser = None;
            app.ui.tool = Tool::Ruler;
            let sc = &doc.measurement.scale;
            fields.set("preset", "custom");
            fields.set("pixelLength", sc.pixel_length);
            fields.set("logicalLength", sc.logical_length);
            fields.set("units", sc.units.clone());
        }
        Kind::DataPoints => {
            let points = &app.session.analysis.data_points;
            for &(key, _) in analysis_cmds::COLUMNS {
                fields.set(key, points.contains(key));
            }
        }
        Kind::ScaleMarker => {
            let doc = &app.session.active().ok_or_else(no_document)?.doc;
            let scale = &doc.measurement.scale;
            marker_unit = format!("x {} {}", scale.logical_length, scale.units);
            let last = app.ctx().data(|data| data.get_temp::<DialogFields>(marker_defaults_id())).unwrap_or_default();
            let max = if scale.pixel_length > 0.0 && scale.pixel_length.is_finite() {
                // Keep a whole step count when division rounds one float below it.
                (f64::from(doc.size.width) / scale.pixel_length).next_up().floor().clamp(1.0, 1e7)
            } else {
                1.0
            };
            fields.set("length", last.number("length").unwrap_or(1.0).min(max));
            publish_length_top(app);
            fields.set("font", last.text("font").unwrap_or(MARKER_FONT));
            fields.set("fontSize", MARKER_SIZE);
            fields.set("displayText", last.bool("displayText").unwrap_or(true));
            fields.set("textPosition", last.text("textPosition").unwrap_or("bottom"));
            fields.set("color", last.text("color").unwrap_or("black"));
        }
    }
    let scale_canvas = app.session.active_index().filter(|_| kind == Kind::Scale).map(|index| CanvasHost::primary(app, index).canvas_id());
    Ok(params::open_param(app, kind.command(), fields, captured, move |f: &mut DialogFields| form(kind, f, scale_canvas, &marker_unit)))
}

fn scale_id() -> DialogId {
    dialog_id(Kind::Scale.command())
}

/// The document bound to the scale form, for the host's document-close and canvas-routing checks.
pub(crate) fn document(captured: &Value) -> Option<DocId> {
    captured.get("document").and_then(Value::as_u64).map(DocId)
}

/// The top scale dialog can measure only the active document it opened on.
pub(super) fn measuring(app: &PhotocraftApp) -> bool {
    app.framework.dialogs.stack().top() == Some(scale_id())
        && app.ui.tool == Tool::Ruler
        && app.framework.captured.get(Kind::Scale.command()).and_then(document).is_some_and(|id| app.session.active().is_some_and(|st| st.doc.id == id))
}

pub(super) fn pixel_length(app: &PhotocraftApp) -> Option<f64> {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(scale_id())?.fields().number("pixelLength")
}

pub(super) fn set_pixel_length(app: &mut PhotocraftApp, length: f64) {
    if let Some(form) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(scale_id())
        && form.fields().number("pixelLength") != Some(length)
    {
        form.set_field("pixelLength", FieldValue::Number(length));
    }
}

/// OK and every cancellation path give the canvas and previous tool back together.
fn finish_scale(app: &mut PhotocraftApp, ctx: &egui::Context, captured: &Value) {
    if let Some(doc) = document(captured) {
        crate::canvas::tools::cancel_document_gesture(app, ctx, doc);
    }
    super::canvas::clear_scale_ruler(app);
    if let Some(previous) = captured.get("previousTool").and_then(|tool| serde_json::from_value(tool.clone()).ok()) {
        app.ui.tool = previous;
    }
}

pub(crate) fn cancel(app: &mut PhotocraftApp, ctx: &egui::Context, id: DialogId) {
    if id == scale_id() {
        let captured = params::captured(app, Kind::Scale.command());
        finish_scale(app, ctx, &captured);
    }
}

/// Whether `key` is the key of one of these dialogs.
pub(crate) fn owns(key: &str) -> bool {
    Kind::of(key).is_some()
}

/// The engine command and params OK runs with for `fields`.
pub(crate) fn command(kind: Kind, f: &DialogFields) -> Option<(&'static str, Value)> {
    let id = kind.command();
    Some(match kind {
        Kind::Scale => {
            (id, json!({"preset": "custom", "pixelLength": f.number("pixelLength"), "logicalLength": f.number("logicalLength"), "units": f.text("units")}))
        }
        Kind::DataPoints => {
            let chosen = |source: &str| -> Vec<&'static str> { analysis_cmds::available(source).into_iter().filter(|c| f.bool(c) == Some(true)).collect() };
            (id, json!({"selection": chosen("selection"), "ruler": chosen("ruler"), "count": chosen("count")}))
        }
        Kind::ScaleMarker => {
            let selected_font = f.text("font").unwrap_or(MARKER_FONT);
            let font = marker_font(selected_font, &mut photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner()));
            let size = f.text("fontSize").and_then(|size| size.parse::<u32>().ok());
            let mut params = json!({"length": f.number("length"), "fontSize": size, "displayText": f.bool("displayText"), "textPosition": f.text("textPosition"), "color": f.text("color")});
            if let Some(font) = font {
                params["font"] = json!(font);
            }
            (id, params)
        }
    })
}

/// A marker's font choice names an installed family; otherwise no font is sent and the type is set in the default
/// family.
fn marker_font<'a>(selected: &'a str, text: &mut photocraft_text::TextEngine) -> Option<&'a str> {
    text.has_family(selected).then_some(selected)
}

/// OK: runs the dialog's command; an engine refusal goes to the status line. Place Scale Marker on a document that
/// already holds a marker asks first whether to remove it (#16519).
pub(crate) fn run(app: &mut PhotocraftApp, ctx: &egui::Context, result: ParamResult) {
    let Some(kind) = Kind::of(&result.key) else { return };
    let Some((id, values)) = command(kind, &result.fields) else { return };
    let outcome = if kind == Kind::Scale {
        let captured = params::captured(app, id);
        finish_scale(app, ctx, &captured);
        match document(&captured) {
            Some(doc) => app.with_document(doc, |app| app.run(id, values)),
            None => Err(tl!("No document is open.").to_owned()),
        }
    } else if kind == Kind::ScaleMarker {
        if !ask_existing_marker(app, &values, &result.fields) {
            place(app, values, result.fields);
        }
        return;
    } else {
        app.run(id, values)
    };
    report(app, outcome);
}

/// Keep the selected font even when the command falls back to an installed one.
fn place(app: &mut PhotocraftApp, params: Value, fields: DialogFields) {
    let outcome = app.run(Kind::ScaleMarker.command(), params);
    if outcome.is_ok() {
        app.ctx().data_mut(|data| data.insert_temp(marker_defaults_id(), fields));
    }
    report(app, outcome);
}

/// An engine refusal goes to the status line; a cancellation says nothing.
fn report(app: &mut PhotocraftApp, outcome: Result<Value, String>) {
    if let Err(error) = outcome
        && error != "cancelled"
    {
        app.ui.status = error;
        app.ui.status_error = true;
    }
}

/// The tag of the question Place Scale Marker asks when the document already holds a marker: the marker settings the
/// dialog's OK gave, for the document `doc` under the measurement scale `scale` (its `length` counts steps of that scale).
pub(crate) struct ExistingScaleMarker {
    doc: u64,
    scale: MeasurementScale,
    params: Value,
    fields: DialogFields,
}

/// When the active document already holds a scale marker, opens the reference's question: Remove (the default)
/// replaces it, Keep places the new marker beside it, Cancel places nothing. True when the question is open.
fn ask_existing_marker(app: &mut PhotocraftApp, params: &Value, fields: &DialogFields) -> bool {
    let Some(state) = app.session.active() else { return false };
    if !analysis_cmds::has_scale_marker(&state.doc) {
        return false;
    }
    let tag = ExistingScaleMarker { doc: state.doc.id.0, scale: state.doc.measurement.scale.clone(), params: params.clone(), fields: fields.clone() };
    let prompt = StandardPrompt::custom(tl!("Remove existing scale markers?").to_owned())
        .title(tl!("PhotoCraft"))
        .button(PromptChoice::Proceed, tl!("Remove"))
        .button(PromptChoice::Alternate, tl!("Keep"))
        .button(PromptChoice::Cancel, tl!("Cancel"))
        .tag(tag);
    if crate::dialogs::alerts::open_prompt(app, prompt).is_err() {
        // Another question is open: this one cannot be asked, so nothing is placed.
        crate::dialogs::alerts::report_error(app, tl!("Answer the open question first."));
    }
    true
}

/// The `PROMPTS` entry of that question: Remove runs the marker with `"existing": "remove"`, Keep with `"keep"`,
/// Cancel places nothing. `false` for another family's answer.
pub(crate) fn existing_marker_answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(ExistingScaleMarker { doc, scale, mut params, fields }) = answer.take_tag::<ExistingScaleMarker>() else { return false };
    let existing = match answer.choice {
        PromptChoice::Proceed => "remove",
        PromptChoice::Alternate => "keep",
        _ => return true,
    };
    if app.session.active().map(|st| st.doc.id.0) != Some(doc) {
        crate::dialogs::alerts::report_error(app, tl!("The document changed. Place the scale marker again."));
        return true;
    }
    // The length counts steps of the captured scale, so a change can alter both the graphic and its caption.
    if app.session.active().map(|st| &st.doc.measurement.scale) != Some(&scale) {
        crate::dialogs::alerts::report_error(app, tl!("The measurement scale changed. Place the scale marker again."));
        return true;
    }
    params["existing"] = json!(existing);
    place(app, params, fields);
    true
}

/// The most characters of the scale readout that set its width: about the width of the dialog's fields.
const READOUT_CHARS: usize = 46;

pub(super) const MAX_PIXEL_LENGTH: f64 = 1e7;

/// The Measurement Scale readout: `<px> pixel(s) = <length, 4 decimals> <units>`, with `decimal` as the decimal mark,
/// as the reference shows it while the values are typed (#17414). The Default preset reads 1 pixel(s) = 1 pixels.
/// Blank units read `last_units`, the last units typed (#17413).
pub(crate) fn scale_readout(f: &DialogFields, decimal: char, last_units: &str) -> String {
    let (pixels, length, units) = if f.text("preset") == Some("default") {
        (1.0, 1.0, "pixels")
    } else {
        let units = f.text("units").filter(|units| !units.trim().is_empty()).unwrap_or(last_units);
        (f.number("pixelLength").unwrap_or(1.0), f.number("logicalLength").unwrap_or(1.0), units)
    };
    scale_text(pixels, length, units, decimal)
}

/// `<px> pixel(s) = <length, 4 decimals> <units>`, with `decimal` as the decimal mark. The dialog readout and the status
/// bar share it.
pub(crate) fn scale_text(pixels: f64, length: f64, units: &str, decimal: char) -> String {
    let mark = |n: String| if decimal == '.' { n } else { n.replace('.', &decimal.to_string()) };
    format!("{} pixel(s) = {} {units}", mark(pixels.to_string()), mark(format!("{length:.4}")))
}

fn scale_ruler_note(ui: &mut egui::Ui, canvas: Option<egui::Id>) {
    Row::new().show(ui, |ui, cx| {
        // The dialog runs every pass, even when the canvas replays its cached draw.
        if let Some(canvas) = canvas {
            cx.pass_canvas_gesture(canvas, CanvasGesture::PRIMARY);
        }
        Icon::new(IconSpec::svg(IconId::new("info"))).show(ui);
        let note = tl!("The Ruler tool has been activated while this dialog is open. You may use it to measure the pixel length for use in your scale.");
        let sample: String = note.chars().take(READOUT_CHARS).collect();
        Text::new(note).sample(Label::from(sample)).show(ui);
    });
}

fn options(pairs: &[(&str, &str)]) -> Vec<(String, Label)> {
    pairs.iter().map(|(key, name)| ((*key).to_owned(), Label::from((*name).to_owned()))).collect()
}

fn data_point_bulk_buttons() -> Param {
    Param::custom("bulkDataPoints", tl!("Data Point Selection"), |ui, fields, _| {
        // Each data point is a boolean dialog field. Keep bulk edits in the draft until OK.
        let has = |on| fields.iter().any(|(key, _)| fields.bool(key) == Some(on));
        let mut target = None;
        let row = craft::ui::layout_components::Row::new().show(ui, |ui, _| {
            if Button::new(Label::from(tl!("Select All"))).enabled(has(false)).show(ui).clicked() {
                target = Some(true);
            }
            if Button::new(Label::from(tl!("Deselect All"))).enabled(has(true)).show(ui).clicked() {
                target = Some(false);
            }
        });
        if let Some(on) = target {
            let changed: Vec<_> = fields.iter().filter(|(key, _)| fields.bool(key) == Some(!on)).map(|(key, _)| key.to_owned()).collect();
            for key in changed {
                fields.set(key, on);
            }
        }
        row.output
    })
    .full_width()
}

/// The most a Length row takes when no document gives its width: the old field's top end.
const MAX_LENGTH: f64 = 1e7;

/// The top of Place Scale Marker's Length (#25870): the image width in steps of the measurement scale (Length is a
/// multiple of it), rounded down, as the reference measures it (400 on a 400 px image at 1 px = 1 pixels, 8 at 50 px =
/// 2 mm). The bottom is 0.
fn length_max(d: &Document) -> f64 {
    // Keep a whole step count when division rounds one float below it.
    let high = (f64::from(d.size.width) / d.measurement.scale.pixel_length).next_up().floor();
    // A fine scale makes the width more than `MAX_LENGTH` steps; the width is still the top.
    if high.is_finite() { high.max(0.0) } else { MAX_LENGTH }
}

fn length_top_id() -> egui::Id {
    egui::Id::unique("pc-scale-marker-length-top")
}

/// Hands the Length row the top of its range from the active document as it is now. The host calls it on every pass
/// the dialog is open, before the rows show, so a scale or width change made under the open dialog (a script, a control client) moves the
/// range with it, in step with the engine's check at placement.
pub(crate) fn publish_length_top(app: &PhotocraftApp) {
    if let Some(open) = app.session.active() {
        let high = length_max(&open.doc);
        app.ctx().data_mut(|data| data.insert_temp(length_top_id(), high));
    }
}

/// Why Place Scale Marker cannot be confirmed now (#25870): the form's Length (`held`) is outside the range, as it is
/// while a number outside it is still being typed (the form holds the number as typed until the field commits it under
/// the alert) or after a Length set from outside the row that is wider than the image. A confirm from outside the
/// dialog (`ui.dialog.confirm`) is refused with this text instead of placing a marker of a length nobody asked for. The
/// top is read from the active document now, so no pass has to run between a change and the confirm.
pub(crate) fn length_refusal(app: &PhotocraftApp, held: Option<f64>) -> Option<String> {
    let high = app.session.active().map_or(MAX_LENGTH, |open| length_max(&open.doc));
    if !held.is_some_and(|length| !(0.0..=high).contains(&length)) {
        return None;
    }
    let high = high.to_string();
    Some(crate::i18n::fmt(tl!("Length: a value between {low} and {high} is required."), &[("low", "0"), ("high", high.as_str())]))
}

fn length_alert_id() -> egui::Id {
    egui::Id::unique("pc-scale-marker-length-alert")
}

/// The most the Length field holds, either way, while text is typed into it: far past any end, so the form keeps the
/// number as typed, unrounded, and the row checks it against the range (`length_row`), not the field.
const MAX_TYPED_LENGTH: f64 = 1e300;

/// Place Scale Marker's Length row (#25870): 0 to the top `publish_length_top` left. The form holds a number as it is
/// typed, also outside the range; when the edit ends (Tab, a click elsewhere or Enter) a number outside it takes the
/// closest end and text that is no number puts the previous value back, each with the reference's alert, and the
/// dialog stays open. An arrow step or the wheel never leaves the range. Length 0 passes the row; OK then gets the
/// engine's refusal on the status line. Whether the row checks while typing was not measured: it checks when the
/// keyboard leaves it, as today.
fn length_row(ui: &mut egui::Ui, fields: &mut DialogFields, cx: &mut CustomContext, unit: &str) -> egui::Response {
    let high = ui.ctx().data(|data| data.get_temp::<f64>(length_top_id())).unwrap_or(MAX_LENGTH);
    let stored = fields.number("length").unwrap_or(0.0);
    let env = Env::of(ui);
    // Text the region's number format does not read is read as `other_number` does.
    let reader = env.units().reader(None);
    let decimal = reader.decimal_separator();
    let codec = NumberCodec::new(reader, 4).or_parse(move |text| other_number(text, decimal));
    let mut field =
        NumberField::new(tl!("Length:"), Bind::given(Some(stored))).range(-MAX_TYPED_LENGTH..=MAX_TYPED_LENGTH).step(1.0).codec(codec).cancel_rejected_submit();
    field = field.unit(unit.to_owned());
    if let Some(key) = cx.part_key("length") {
        field = field.automation_key(key);
    }
    let shown = field.show(ui);
    let landed = shown.edit.events.landed().copied().flatten();
    if let Some(next) = landed {
        fields.set("length", FieldValue::Number(next));
    }
    // Whether the keyboard is still in the field: a number outside the range is still being typed then.
    let rect = shown.edit.response.rect;
    let editing = ui.ctx().memory(|memory| memory.focused()).and_then(|id| ui.ctx().read_response(id)).is_some_and(|r| rect.intersects(r.rect));
    // The edit ended in this pass: Enter, Tab, a click elsewhere, also in the pass the text arrives. A cancel because
    // the document moved under the edit (a Length set from outside) is no entry: the set value stays as it is.
    let moved = shown.edit.events.cancel_reason().is_some_and(CancelReason::document_moved);
    let ended = (shown.edit.events.ended().is_some() && !moved) || shown.edit.submitted || shown.edit.text_lost_focus;
    // The wheel over the field steps its value; the field does not report it as a step.
    let wheel = landed.is_some() && shown.edit.response.contains_pointer() && ui.input(|input| input.is_scrolling());
    let mut past = shown.out_of_range.is_some();
    match fields.number("length") {
        Some(number) if !(0.0..=high).contains(&number) => {
            let closest = number.clamp(0.0, high);
            if shown.stepped || wheel || (landed.is_some() && !editing && !ended) {
                // A step or the wheel stops at the end, without an alert.
                fields.set("length", FieldValue::Number(closest));
            } else if ended {
                past = true;
                fields.set("length", FieldValue::Number(closest));
            }
        }
        // The form holds the typed number unrounded, so the range is checked on it; an entry inside it ends at the
        // decimals the field shows.
        Some(number) if ended && number.abs() < 1e15 && (number * 1e4).round() / 1e4 != number => {
            fields.set("length", FieldValue::Number((number * 1e4).round() / 1e4));
        }
        _ => {}
    }
    let end = |n: f64| env.units().number_ungrouped(n, 0..=4);
    let (low, high_text) = (end(0.0), end(high));
    let ends = [("low", low.as_str()), ("high", high_text.as_str())];
    let message = if past {
        Some(crate::i18n::fmt(tl!("A value between {low} and {high} is required. Closest value inserted."), &ends))
    } else if shown.emptied.is_some() || shown.edit.rejected {
        Some(crate::i18n::fmt(tl!("Invalid numeric entry. A value between {low} and {high} is required. Previous value inserted."), &ends))
    } else {
        None
    };
    // The pass that inserts a value holds OK and Enter, so the dialog stays open under the alert; so does a number
    // outside the range that is still being typed.
    let typing_past = editing && fields.number("length").is_some_and(|length| !(0.0..=high).contains(&length));
    cx.unparsed(shown.edit.unparsed || message.is_some() || typing_past);
    if let Some(message) = message {
        ui.data_mut(|data| data.insert_temp(length_alert_id(), message));
    }
    shown.edit.response
}

/// What the Length row makes of typed text the region's number format does not read, as the reference application
/// does (#25870): a number written with the other decimal mark ("2,5" where the mark is a point) or in exponent form
/// ("1e2") is that number. Other text is no number, a signed exponent ("1e+2") too: the field holds such text back
/// until it commits, so it would stay in the field unread while the form holds the number from before.
fn other_number(text: &str, decimal: char) -> Option<f64> {
    let marks = text.chars().filter(|c| matches!(c, '.' | ',')).count();
    let plain = text.chars().enumerate().all(|(at, c)| c.is_ascii_digit() || matches!(c, '.' | ',' | 'e' | 'E') || (at == 0 && c == '-'));
    let other = if decimal == ',' { '.' } else { ',' };
    let exponent = text.contains(['e', 'E']);
    // The region's own mark is the reader's to judge, except in exponent form, which the reader does not know.
    if !plain || marks > 1 || !(exponent || text.contains(other)) {
        return None;
    }
    text.replace(',', ".").parse::<f64>().ok().filter(|number| number.is_finite())
}

/// A Length set from outside the row (`ui.dialog.set`): a number below 0 takes 0, as a typed one does; a value that is
/// no number is refused and Length stays. A length wider than the image is kept, and `length_refusal` refuses the
/// confirm that would place it.
fn set_length(fields: &mut DialogFields, key: &str, value: Value) -> Result<(), String> {
    let length = value.as_f64().filter(|v| v.is_finite()).ok_or_else(|| format!("{key} must be a number from 0, got {value}"))?;
    fields.set(key, FieldValue::Number(length.max(0.0)));
    Ok(())
}

/// The alert the Length row left in this pass, once (#25870): the host opens it over the dialog.
pub(crate) fn take_length_alert(ctx: &egui::Context) -> Option<String> {
    ctx.data_mut(|data| data.remove_temp::<String>(length_alert_id()))
}

/// The dialog of `kind` over `fields`.
fn form<'a>(kind: Kind, fields: &'a mut DialogFields, scale_canvas: Option<egui::Id>, marker_unit: &str) -> ParamDialog<'a> {
    let key = kind.command();
    let dialog = match kind {
        Kind::Scale => {
            let rows = vec![
                Param::new("preset", tl!("Presets:"), ParamKind::choice(options(&[("custom", tl!("Custom"))]), Some("custom".into()))).not_remembered(),
                // The dialog opens on its first text-entry field and selects its value.
                Param::new("pixelLength", tl!("Pixel Length:"), ParamKind::number(Some(0.001), Some(MAX_PIXEL_LENGTH), 1.0, 1.0, 4)).not_remembered(),
                Param::new("logicalLength", tl!("Logical Length:"), ParamKind::number(Some(0.0001), Some(1e7), 1.0, 1.0, 4)).not_remembered(),
                Param::new("units", tl!("Logical Units:"), ParamKind::text("pixels")).not_remembered(),
            ];
            // Blank units leave OK off, so the dialog stays open with the values typed so far (#17413).
            let has_units = fields.text("units").is_some_and(|units| !units.trim().is_empty());
            let ok = fields.text("preset") == Some("default") || has_units;
            ParamDialog::command(key, tl!("Measurement Scale"), rows).ok_enabled(ok).below(move |ui, f| {
                // While the units are blank the readout keeps the last units typed; kept out of the form's undo history.
                let id = ui.make_persistent_id("last_measurement_units");
                let last_units = ui.data_mut(|data| {
                    let last = data.get_temp_mut_or_insert_with(id, || "pixels".to_owned());
                    if let Some(units) = f.text("units").filter(|units| !units.trim().is_empty())
                        && last.as_str() != units
                    {
                        units.clone_into(last);
                    }
                    last.clone()
                });
                // One line: units too long for it are cut with "…", so the dialog keeps its width (#17414). The decimal
                // mark is the one the fields above write: the system's (any mark, not only `.` or `,`) or the host's.
                let text = scale_readout(f, Env::of(ui).format().separators().0, &last_units);
                // The readout asks for the width of its text up to READOUT_CHARS characters, so a short one shows whole
                // and long units are cut with "…" instead of widening the dialog.
                let sample: String = text.chars().take(READOUT_CHARS).collect();
                Text::new(Label::from(text)).elide(Elide::End).sample(Label::from(sample)).show(ui);
                scale_ruler_note(ui, scale_canvas);
            })
        }
        Kind::DataPoints => {
            let row = Param::custom("points", tl!("Data Points"), |ui, fields, _| {
                Stack::new()
                    .fill_width()
                    .show(ui, |ui, _| {
                        Text::new(Label::from(tl!("Data Points:"))).show(ui);
                        let height = 13.0 * ui.spacing().interact_size.y;
                        Stack::new().fill_width().room_height(height).show(ui, |ui, _| {
                            Stack::new().fill_width().scroll(Scroll::vertical()).label(tl!("Data Points")).show(ui, |ui, _| {
                                for (index, (title, keys)) in point_groups().enumerate() {
                                    if index != 0 {
                                        Divider::horizontal().show(ui);
                                    }
                                    Text::new(Label::from(title)).show(ui);
                                    for &key in keys {
                                        let name = analysis_cmds::COLUMNS.iter().find(|c| c.0 == key).map_or(key, |c| c.1);
                                        let mut on = fields.bool(key).unwrap_or(false);
                                        Checkbox::new(Bind::bound(&mut on)).label(tl!(name).to_owned()).show(ui);
                                        if fields.bool(key) != Some(on) {
                                            fields.set(key, on);
                                        }
                                    }
                                }
                            })
                        });
                    })
                    .output
            })
            .full_width();
            let has_points = analysis_cmds::COLUMNS.iter().any(|(key, _)| fields.bool(key) == Some(true));
            ParamDialog::command(key, tl!("Select Data Points"), vec![row, data_point_bulk_buttons()]).ok_enabled(has_points)
        }
        Kind::ScaleMarker => {
            let fonts = options(&[("Arial", "Arial"), ("Courier", "Courier"), (MARKER_FONT, MARKER_FONT)]);
            let sizes = ["4", "6", "8", "9", "10", "11", "12", "14", "18", "24", "30", "36", "48", "60", "72"]
                .into_iter()
                .map(|size| (size.to_owned(), Label::from(format!("{size} {}", tl!("pt")))))
                .collect();
            let unit = marker_unit.to_owned();
            let rows = vec![
                Param::custom("length", tl!("Length:"), move |ui, fields, cx| length_row(ui, fields, cx, &unit)).on_set(set_length).not_remembered(),
                Param::new("font", tl!("Font:"), ParamKind::choice(fonts, Some(MARKER_FONT.into()))).not_remembered(),
                Param::new("fontSize", tl!("Font Size:"), ParamKind::choice(sizes, Some(MARKER_SIZE.into()))).not_remembered(),
                Param::new("displayText", tl!("Display Text"), ParamKind::bool(true)).not_remembered(),
                Param::new(
                    "textPosition",
                    tl!("Text Position:"),
                    ParamKind::radio(options(&[("bottom", tl!("Bottom")), ("top", tl!("Top"))]), Some("bottom".into())),
                )
                .enabled_when("displayText", true)
                .not_remembered(),
                Param::new("color", tl!("Color:"), ParamKind::radio(options(&[("black", tl!("Black")), ("white", tl!("White"))]), Some("black".into())))
                    .not_remembered(),
            ];
            ParamDialog::command(key, tl!("Measurement Scale Marker"), rows)
        }
    };
    dialog.values(Bind::bound(fields))
}

#[cfg(test)]
#[path = "data_points_labels_tests.rs"]
mod data_points_labels_tests;

#[cfg(test)]
#[path = "data_points_select_all_tests.rs"]
mod data_points_select_all_tests;

#[cfg(test)]
#[path = "scale_readout_tests.rs"]
mod scale_readout_tests;

#[cfg(test)]
#[path = "scale_marker_existing_tests.rs"]
mod scale_marker_existing_tests;

#[cfg(test)]
#[path = "scale_marker_font_tests.rs"]
mod scale_marker_font_tests;

#[cfg(test)]
#[path = "scale_dialog_open_tests.rs"]
mod scale_dialog_open_tests;

#[cfg(test)]
#[path = "scale_empty_units_tests.rs"]
mod scale_empty_units_tests;

#[cfg(test)]
#[path = "scale_marker_dialog_keys_tests.rs"]
mod scale_marker_dialog_keys_tests;

#[cfg(test)]
#[path = "scale_marker_defaults_tests.rs"]
mod scale_marker_defaults_tests;

#[cfg(test)]
#[path = "scale_marker_length_check_tests.rs"]
mod scale_marker_length_check_tests;
