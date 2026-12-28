//! The Justification dialog of the Paragraph panel's menu (#29164): the least, wanted and most word spacing, letter
//! spacing and glyph scaling of paragraphs, and their auto leading. OK writes the values to the caret's paragraph or
//! the selected ones while text is edited, as part of that edit; else to every paragraph of the selected type layers,
//! in one history state; without a type layer to the Type tool's own options, which new text takes.
//!
//! The nine grid fields open on the first paragraph's values, as in the reference application. Auto leading that
//! differs between the paragraphs or is past 500 % shows blank, and left blank it stays as it is per paragraph. Of
//! several type layers the dialog shows one, and OK gives its values to all. Preview works while text is edited: the
//! canvas shows the paragraphs with the dialog's values and the document stays as it is until OK. With only layers
//! selected, and in a Type Mask, it is greyed.

use craft::behavior::{ColumnWidth, EditEvent, NumberCodec};
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, FieldLabelRole, Props as _, Show as _, ShowContainer as _, SideLabel};
use craft::ui::dialog::{Alert, ButtonPlace, DialogId, StackDialog as _};
use craft::ui::display::{Divider, Text};
use craft::ui::form::{Field, FieldGroup};
use craft::ui::layout::{GridFit, empty_cell};
use craft::ui::layout_components::Grid;
use craft::ui::patterns::form_dialogs::{CustomContext, DialogFields, HostedParamDialog, Param, ParamDialog, ParamResult};
use craft::ui::runtime::env::{Env, Label};
use craft::ui::runtime::focus::Initial;
use craft::ui::text::{NumberField, RangeAlert};
use photocraft_doc::text::{ParagraphStyle, SpacingRange};
use photocraft_doc::{DocId, LayerId};
use serde_json::{Map, Value, json};

use super::{defaults, editing, insertion_style, values};
use crate::PhotocraftApp;
use crate::dialogs::{alerts, params};

/// The dialog's key.
const KEY: &str = "type.justification";
/// The auto leading field, and the `type.setStyle` key it sets.
const AUTO_LEADING: &str = "autoLeading";
const AUTO_LEADING_LIMITS: [f64; 2] = [0.0, 500.0];

/// One spacing of the grid, under the `type.setStyle` key it sets.
struct Spacing {
    key: &'static str,
    label: fn() -> &'static str,
    /// The fields' keys: minimum, desired, maximum.
    fields: [&'static str; 3],
    /// The fields' tooltips.
    tips: [fn() -> &'static str; 3],
    limits: (f32, f32),
    get: fn(&ParagraphStyle) -> SpacingRange,
}

const SPACINGS: [Spacing; 3] = [
    Spacing {
        key: "wordSpacing",
        label: || tl!("Word Spacing:"),
        fields: ["wordMinimum", "wordDesired", "wordMaximum"],
        tips: [
            || tl!("Narrowest space between words, in percent of the font's own space"),
            || tl!("Preferred space between words, in percent of the font's own space"),
            || tl!("Widest space between words, in percent of the font's own space"),
        ],
        limits: SpacingRange::WORD_LIMITS,
        get: |p| p.word_spacing,
    },
    Spacing {
        key: "letterSpacing",
        label: || tl!("Letter Spacing:"),
        fields: ["letterMinimum", "letterDesired", "letterMaximum"],
        tips: [
            || tl!("Least extra space between letters, in percent of the font's own space"),
            || tl!("Preferred extra space between letters, in percent of the font's own space"),
            || tl!("Most extra space between letters, in percent of the font's own space"),
        ],
        limits: SpacingRange::LETTER_LIMITS,
        get: |p| p.letter_spacing,
    },
    Spacing {
        key: "glyphScaling",
        label: || tl!("Glyph Scaling:"),
        fields: ["glyphMinimum", "glyphDesired", "glyphMaximum"],
        tips: [
            || tl!("Narrowest letters may be drawn, in percent of their own width"),
            || tl!("Preferred width of letters, in percent of their own width"),
            || tl!("Widest letters may be drawn, in percent of their own width"),
        ],
        limits: SpacingRange::GLYPH_LIMITS,
        get: |p| p.glyph_scaling,
    },
];

impl Spacing {
    /// The limits in percent.
    fn percent_limits(&self) -> [f64; 2] {
        [f64::from(self.limits.0) * 100.0, f64::from(self.limits.1) * 100.0]
    }

    /// The minimum, desired and maximum of `p` in percent, in order and inside the limits whatever a file says.
    fn percents(&self, p: &ParagraphStyle) -> [f64; 3] {
        let [lo, hi] = self.percent_limits();
        let range = (self.get)(p);
        let percent = |share: f32| if share.is_finite() { (f64::from(share) * 100.0).clamp(lo, hi) } else { lo };
        let minimum = percent(range.minimum);
        let maximum = percent(range.maximum).max(minimum);
        [minimum, percent(range.desired).clamp(minimum, maximum), maximum]
    }
}

/// The field `key`: its spacing and its column.
fn cell(key: &str) -> Option<(&'static Spacing, usize)> {
    SPACINGS.iter().find_map(|spacing| spacing.fields.iter().position(|field| *field == key).map(|column| (spacing, column)))
}

/// The range the field `key` takes now: the row's other fields narrow it.
fn range_of(fields: &DialogFields, key: &str) -> [f64; 2] {
    let Some((spacing, column)) = cell(key) else { return AUTO_LEADING_LIMITS };
    let [lo, hi] = spacing.percent_limits();
    let minimum = fields.number(spacing.fields[0]).unwrap_or(lo).clamp(lo, hi);
    let maximum = fields.number(spacing.fields[2]).unwrap_or(hi).clamp(minimum, hi);
    match column {
        0 => [lo, maximum],
        1 => [minimum, maximum],
        _ => [minimum, hi],
    }
}

/// Sets the field `key` to `value` in whole percent, held to its range. Desired follows a minimum or maximum that
/// passes it.
fn enter(fields: &mut DialogFields, key: &str, value: f64) {
    let [lo, hi] = range_of(fields, key);
    // Adding zero turns the -0 a small negative fraction rounds to into 0.
    let value = value.round().clamp(lo, hi) + 0.0;
    fields.set(key, value);
    let Some((spacing, column)) = cell(key) else { return };
    let desired = fields.number(spacing.fields[1]).unwrap_or(value);
    let followed = match column {
        0 => desired.max(value),
        2 => desired.min(value),
        _ => return,
    };
    fields.set(spacing.fields[1], followed);
}

/// The rule of a value set from outside the row (automation): a number inside the field's present range.
fn set_field(fields: &mut DialogFields, key: &str, value: Value) -> Result<(), String> {
    let [lo, hi] = range_of(fields, key);
    let number = value.as_f64().map(f64::round).filter(|v| (lo..=hi).contains(v));
    let number = number.ok_or_else(|| format!("field `{key}` takes a number from {lo} to {hi}, got {value}"))?;
    enter(fields, key, number);
    Ok(())
}

/// The number typed text stands for: the longest start of it that reads as a number or a sum, without a unit (`60px`
/// is 60, `30+20` is 50). Text with no number in it is `current`, so the field keeps its value; a lone `-` is no value.
fn read_typed(text: &str, current: Option<f64>, read: impl Fn(&str) -> Option<f64>) -> Option<f64> {
    let text: String = text.chars().filter(|c| *c != '%').take(64).collect();
    let text = text.trim();
    if text == "-" {
        return None;
    }
    let ends = text.char_indices().map(|(at, c)| at + c.len_utf8()).rev();
    ends.filter_map(|end| read(text[..end].trim_end())).find(|v| v.is_finite()).or(current)
}

/// Where the fields leave their alert for [`follow`]: whether the entry was no number, else out of range.
fn alert_id() -> egui::Id {
    egui::Id::unique("pc-justification-alert")
}

/// Where a field's gesture keeps the values from before it, which its cancel puts back.
fn before_id() -> egui::Id {
    egui::Id::unique("pc-justification-before")
}

/// Where [`follow`] keeps the alert it opened, which goes with the dialog.
fn open_alert_id() -> egui::Id {
    egui::Id::unique("pc-justification-open-alert")
}

/// The percent field `key`, named `name`. Returns where it stands.
fn percent_field(
    ui: &mut egui::Ui,
    fields: &mut DialogFields,
    cx: &mut CustomContext,
    key: &'static str,
    name: String,
    tip: &'static str,
    scrubs: bool,
) -> egui::Rect {
    let value = fields.number(key);
    let [lo, hi] = range_of(fields, key);
    let reader = Env::of(ui).units().reader(None);
    let codec = NumberCodec::new(reader.clone(), 0).parse_with(move |text| read_typed(text, value, |part| reader.read(part, value).ok()).map(f64::round));
    let mut field = NumberField::new(name, Bind::given(value))
        .id_salt(key)
        .range(lo..=hi)
        .step(1.0)
        .codec(codec)
        .commit_decimals(0)
        .unit("%")
        .bar_steps()
        .applies_on_commit()
        .invalid_entries()
        .tooltip(tip);
    if scrubs {
        field = field.scrub_by_label();
    }
    if let Some(part) = cx.part_key(key) {
        field = field.automation_key(part);
    }
    let shown = field.show(ui);
    cx.gesture(&shown.edit.events);
    // A blank field has no value to restore.
    let restored = shown.invalid_entry.clone().filter(|alert| alert.kept.is_finite());
    cx.unparsed(shown.edit.unparsed || shown.out_of_range.is_some() || restored.is_some());
    let alert = shown.out_of_range.clone().map(|alert| (false, alert)).or(restored.map(|alert| (true, alert)));
    if let Some((invalid, alert)) = alert {
        ui.ctx().data_mut(|d| d.insert_temp(alert_id(), Some((invalid, alert, Env::of(ui)))));
    }
    if shown.edit.events.iter().any(|event| matches!(event, EditEvent::Begin { .. })) {
        ui.ctx().data_mut(|d| d.insert_temp(before_id(), Some(fields.clone())));
    }
    if let Some(next) = shown.edit.value().copied().flatten().filter(|v| v.is_finite()) {
        enter(fields, key, next);
    }
    // Escape during a label drag: Desired goes back too where it followed.
    if shown.edit.events.iter().any(|event| matches!(event, EditEvent::Cancel { .. }))
        && let Some(before) = ui.ctx().data_mut(|d| d.remove_temp::<Option<DialogFields>>(before_id())).flatten()
    {
        for key in cell(key).map_or(vec![key], |(spacing, _)| spacing.fields.to_vec()) {
            match before.number(key) {
                Some(value) => fields.set(key, value),
                None => fields.set_mixed(key),
            }
        }
    }
    shown.edit.response.rect
}

/// The label column with Minimum, then Desired and Maximum.
const COLUMNS: &[ColumnWidth] = &[ColumnWidth::Content, ColumnWidth::Content, ColumnWidth::Content];

/// The grid of spacings, then under a line auto leading in the Minimum column.
fn grid(ui: &mut egui::Ui, fields: &mut DialogFields, cx: &mut CustomContext) -> egui::Response {
    let columns = [tl!("Minimum"), tl!("Desired"), tl!("Maximum")];
    // A row's label belongs to its first field, which it scrubs; the field's own name adds the column.
    let labelled = |label: &'static str| Field::new(label).side(SideLabel::new().scrub(true).role(FieldLabelRole::Describes)).id_salt(label);
    FieldGroup::new(tl!("Justification"))
        .show(ui, |ui, _| {
            let mut line = egui::Rect::NOTHING;
            let grid = Grid::new(COLUMNS).fit(GridFit::Fixed).id_salt("spacing").show(ui, |ui, _| {
                Field::new(Label::Empty).id_salt("columns").show(ui, |ui, _| Text::new(columns[0]).show(ui));
                Text::new(columns[1]).show(ui);
                Text::new(columns[2]).show(ui);
                let mut above = egui::Rect::NOTHING;
                for spacing in &SPACINGS {
                    let label = (spacing.label)();
                    let name = |column: usize| format!("{label} {}", columns[column]);
                    labelled(label).show(ui, |ui, _| percent_field(ui, fields, cx, spacing.fields[0], name(0), (spacing.tips[0])(), true));
                    for column in [1, 2] {
                        above = percent_field(ui, fields, cx, spacing.fields[column], name(column), (spacing.tips[column])(), false);
                    }
                }
                // An empty row leaves the room of the line, which runs across the columns.
                for _ in COLUMNS {
                    empty_cell(ui);
                }
                let label = tl!("Auto Leading:");
                let tip = tl!("Line spacing of text with automatic leading, in percent of the type size");
                let leading = labelled(label).show(ui, |ui, _| percent_field(ui, fields, cx, AUTO_LEADING, label.to_owned(), tip, true)).inner;
                line = egui::Rect::from_x_y_ranges(above.x_range(), above.bottom()..=leading.map_or(above.bottom(), |rect| rect.top()));
            });
            Divider::horizontal().show_at(ui, egui::Rect::from_x_y_ranges(grid.output.rect.x_range(), line.y_range()));
        })
        .output
}

fn rows() -> Vec<Param> {
    let companions = SPACINGS.iter().flat_map(|spacing| spacing.fields).skip(1).chain([AUTO_LEADING]);
    vec![Param::custom(SPACINGS[0].fields[0], Label::Empty, grid).companions(companions).on_set(set_field).full_width()]
}

pub(crate) fn owns(key: &str) -> bool {
    key == KEY
}

/// The document the dialog is about, from its captured value: the dialog closes with it.
pub(crate) fn document(captured: &Value) -> Option<DocId> {
    captured.get("document").and_then(Value::as_u64).map(DocId)
}

/// The paragraphs the dialog shows: the caret's or the selected ones while text is edited, else those of the type
/// layer the type controls describe, else the Type tool's own style.
fn shown_paragraphs(app: &PhotocraftApp) -> Vec<ParagraphStyle> {
    match defaults::target_text(app).filter(|_| app.ui.text_edit.is_none()) {
        Some(text) => text.paragraph_runs().into_iter().map(|run| run.style).collect(),
        None => values::target_paragraphs(app),
    }
}

/// The paragraphs' values in percent as they are stored, by field; auto leading only where they share one the dialog
/// can take.
fn stored_values(paragraphs: &[ParagraphStyle]) -> Map<String, Value> {
    let default = ParagraphStyle::default();
    let first = paragraphs.first().unwrap_or(&default);
    let mut stored = Map::new();
    for spacing in &SPACINGS {
        for (field, percent) in spacing.fields.into_iter().zip(spacing.percents(first)) {
            stored.insert(field.to_owned(), json!(percent));
        }
    }
    let [lo, hi] = AUTO_LEADING_LIMITS;
    let leading = f64::from(first.auto_leading) * 100.0;
    if (lo..=hi).contains(&leading) && paragraphs.iter().all(|p| p.auto_leading == first.auto_leading) {
        stored.insert(AUTO_LEADING.to_owned(), json!(leading));
    }
    stored
}

/// The dialog's values for `stored`: whole percents, and a blank auto leading where `stored` has none.
fn fields_of(stored: &Map<String, Value>) -> DialogFields {
    let mut fields = DialogFields::new();
    for (key, value) in stored {
        fields.set(key.as_str(), value.as_f64().unwrap_or_default().round());
    }
    if !stored.contains_key(AUTO_LEADING) {
        fields.set_mixed(AUTO_LEADING);
    }
    fields
}

/// The `type.setStyle` keys of the dialog's values: every spacing, and auto leading unless it is blank. A row left as
/// it opened keeps the fractions of a percent `stored` has.
fn props(fields: &DialogFields, stored: &Value) -> Map<String, Value> {
    let exact = |key: &str| stored.get(key).and_then(Value::as_f64);
    let untouched = |key: &str| exact(key).map(f64::round) == fields.number(key);
    let mut props = Map::new();
    for spacing in &SPACINGS {
        let kept = spacing.fields.iter().all(|key| untouched(key));
        let value = |column: usize| if kept { exact(spacing.fields[column]) } else { fields.number(spacing.fields[column]) };
        if let (Some(minimum), Some(desired), Some(maximum)) = (value(0), value(1), value(2)) {
            props.insert(spacing.key.to_owned(), json!({"minimum": minimum, "desired": desired, "maximum": maximum}));
        }
    }
    let leading = if untouched(AUTO_LEADING) { exact(AUTO_LEADING) } else { fields.number(AUTO_LEADING) };
    if let Some(leading) = leading {
        props.insert(AUTO_LEADING.to_owned(), json!(leading));
    }
    props
}

/// The paragraphs the dialog edits, as `type.setStyle` addresses them; null without a type layer. A bare caret stands
/// for its own paragraph: with no range the command would take the whole text.
fn target(app: &PhotocraftApp) -> Value {
    match &app.ui.text_edit {
        Some(ed) => json!({"layer": ed.layer, "range": [ed.caret.min(ed.anchor), ed.caret.max(ed.anchor)], "coalesce": ed.session}),
        None => defaults::formatting_params(app).unwrap_or(Value::Null),
    }
}

/// Opens the dialog on the targeted paragraphs.
pub(crate) fn open(app: &mut PhotocraftApp) -> Result<DialogId, String> {
    // An edit of another document (switched to this frame, not yet committed) is not this document's target.
    if app.ui.text_edit.as_ref().is_some_and(|ed| editing::edit_home(app, ed) != app.session.active_index()) {
        return Err(tl!("The text being edited is in another document").into());
    }
    // A Type Mask draws its glyphs from the document itself, so it has no preview.
    let editing = app.ui.text_edit.as_ref().is_some_and(|ed| !ed.mask);
    let stored = stored_values(&shown_paragraphs(app));
    let fields = fields_of(&stored);
    let captured = json!({"document": app.session.active().map(|st| st.doc.id.0), "target": target(app), "stored": stored});
    let rows = rows();
    Ok(params::open_param_unsaved(app, KEY, fields, captured, move |fields: &mut DialogFields| {
        ParamDialog::new(KEY, tl!("Justification"), rows.clone()).values(Bind::bound(fields)).previews(editing).shaped(move |dialog| {
            // No field has the focus on opening, as in the reference application: the first Tab goes to the first.
            let dialog = dialog.button_place(ButtonPlace::Side).initial_focus(Initial::Keep);
            if editing {
                return dialog;
            }
            dialog.footer(|ui, _| {
                Checkbox::new(Bind::given(false))
                    .label(tl!("Preview"))
                    .enabled(false)
                    .tooltip(tl!("Available while the text of a type layer is edited"))
                    .show(ui);
            })
        })
    }))
}

/// OK: gives the paragraphs the dialog opened on its values.
pub(crate) fn run(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    let captured = params::captured(app, &result.key);
    if !still_there(app, &captured) {
        alerts::report_error(app, changed());
        return;
    }
    let props = props(&result.fields, captured.get("stored").unwrap_or(&Value::Null));
    let Some(Value::Object(mut target)) = captured.get("target").cloned() else {
        defaults::apply_defaults(app, &Value::Object(props));
        return;
    };
    // A font chosen at the caret and not yet typed outlives the change.
    let kept = insertion_style::pending(app).cloned();
    // Like the other type controls: a pending transform of the text goes in first.
    crate::type_transform::finish(app);
    target.extend(props.clone());
    let outcome = app.run("type.setStyle", Value::Object(target));
    // While text is edited, this is part of the edit's one history state.
    super::name_edit_history(app);
    if let Some(kept) = kept {
        insertion_style::rebase(app, kept, &Value::Object(props));
    }
    alerts::report(app, outcome);
}

/// Why OK is refused once [`still_there`] is false.
fn changed() -> &'static str {
    tl!("The text or selection the dialog was opened on has changed")
}

/// The `ParamFamily::check` of the dialog: `ui.dialog.confirm` refuses an OK that would change nothing, and the dialog
/// stays open with the reason.
pub(crate) fn check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    let captured = params::captured(app, &result.key);
    if !still_there(app, &captured) {
        return Err(Label::from(changed()));
    }
    // `type.setStyle` refuses the whole batch when one of its layers is locked.
    if let Some(name) = locked_layer(app, &captured) {
        return Err(Label::from(format!("{} \"{name}\"", tl!("Could not complete your request because the layer is locked:"))));
    }
    // The command is judged when it runs, which is after the dialog has closed: ask its judges now, so a refusal keeps
    // the dialog and its values. A control request or an action has the authorizer on the session; injected input gets
    // it, and the command hook, only in `app.run`.
    if let Some((command, params)) = set_style(&captured, &result.fields) {
        if app.automation_input
            && let Some(authorize) = app.services.automation_command.as_ref()
        {
            authorize(&command, &params).map_err(|error| Label::from(error.to_string()))?;
        }
        if let Some(gate) = app.session.authorize.or(if app.automation_input { app.services.automation_authorize } else { None }) {
            gate(&command, &params).map_err(|error| Label::from(error.to_string()))?;
        }
    }
    Ok(())
}

/// The name of a type layer the dialog's target addresses that is under Lock All (its own or its group's), which
/// `type.setStyle` refuses to change. A target without a type layer sets the Type tool's options and has none.
fn locked_layer(app: &PhotocraftApp, captured: &Value) -> Option<String> {
    let target = captured.get("target")?;
    let ids: Vec<u64> = match target.get("layers").and_then(Value::as_array) {
        Some(layers) => layers.iter().filter_map(Value::as_u64).collect(),
        None => target.get("layer").and_then(Value::as_u64).into_iter().collect(),
    };
    let doc = &app.session.active()?.doc;
    ids.into_iter().map(LayerId).find(|id| doc.effective_locks(*id).all).and_then(|id| doc.layer(id)).map(|layer| layer.name.clone())
}

/// The command OK of dialog `id` runs, if it is this dialog: what automation's OK is judged as. With no type layer to
/// address, OK sets the Type tool's own options and runs no command.
pub(crate) fn command(app: &PhotocraftApp, id: DialogId) -> Option<(String, Value)> {
    let dialog = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).filter(|dialog| dialog.key() == Some(KEY))?;
    set_style(&params::captured(app, KEY), dialog.fields())
}

/// The `type.setStyle` the dialog's OK runs, from its captured target and the values `fields` give; none without a type
/// layer to address.
fn set_style(captured: &Value, fields: &DialogFields) -> Option<(String, Value)> {
    let Some(Value::Object(mut target)) = captured.get("target").cloned() else { return None };
    target.extend(props(fields, captured.get("stored").unwrap_or(&Value::Null)));
    Some(("type.setStyle".to_owned(), Value::Object(target)))
}

/// Whether the text the dialog was opened on is still the one worked on. Automation can show another document, end the
/// edit, move its caret or select other layers while the dialog is open.
fn still_there(app: &PhotocraftApp, captured: &Value) -> bool {
    document(captured) == app.session.active().map(|st| st.doc.id) && captured.get("target") == Some(&target(app))
}

/// After a pass of the dialogs: opens the alert a field left, and keeps the canvas on the open dialog's values while
/// its Preview is on. The preview ends with the dialog.
pub(crate) fn follow(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if let Some((invalid, mut alert, env)) = ctx.data_mut(|d| d.remove_temp::<Option<(bool, RangeAlert, Env)>>(alert_id())).flatten() {
        alert.whole = true;
        alert.decimals = 0..=0;
        let title = tl!("Justification");
        let id = alerts::show(app, if invalid { Alert::invalid_entry(title, &alert, &env) } else { Alert::range(title, &alert, &env) });
        ctx.data_mut(|d| d.insert_temp(open_alert_id(), Some(id)));
    }
    // A press on Cancel leaves the field, which reports its entry: the alert goes with the cancelled dialog.
    if !app.framework.dialogs.get::<HostedParamDialog>().is_some_and(|dialog| dialog.key() == Some(KEY))
        && let Some(id) = ctx.data_mut(|d| d.remove_temp::<Option<DialogId>>(open_alert_id())).flatten()
        && app.framework.dialogs.open_dialogs().iter().any(|open| open.id == id)
    {
        let _ = crate::dialogs::cancel(app, ctx, id);
    }
    let previewing = app
        .framework
        .dialogs
        .get::<HostedParamDialog>()
        .filter(|dialog| dialog.key() == Some(KEY) && dialog.is_previewing() && !dialog.is_comparing())
        .map(|dialog| dialog.fields().clone());
    let captured = params::captured(app, KEY);
    let Some(fields) = previewing.filter(|_| still_there(app, &captured) && !app.home_screen_up()) else {
        crate::type_font_preview::clear_paragraphs(app);
        return;
    };
    let target = captured.get("target").and_then(|target| {
        let at = |i: usize| target.get("range")?.get(i)?.as_u64().and_then(|v| usize::try_from(v).ok());
        Some((photocraft_doc::LayerId(target.get("layer")?.as_u64()?), [at(0)?, at(1)?]))
    });
    match target {
        Some((layer, range)) => {
            let props = props(&fields, captured.get("stored").unwrap_or(&Value::Null));
            crate::type_font_preview::set_paragraphs(app, layer, range, Value::Object(props));
        }
        None => crate::type_font_preview::clear_paragraphs(app),
    }
}

#[cfg(test)]
#[path = "justification_dialog_tests.rs"]
mod justification_dialog_tests;
