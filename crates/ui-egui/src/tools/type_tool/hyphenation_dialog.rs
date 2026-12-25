//! The Hyphenation dialog of the Paragraph panel's menu (#29152): whether paragraphs hyphenate, and the six limits line
//! breaking follows while they do. It opens on the targeted paragraphs' own values and OK writes them back: to the
//! caret's paragraph or the selected ones while text is edited, as part of that edit; else to every paragraph of the
//! selected type layers, in one history state; without a type layer to the Type tool's own options, which new text
//! takes.
//!
//! A value the paragraphs do not share shows as mixed, and OK leaves it alone unless it was changed; so does a value
//! the field shows differently from how it is stored (no limit of hyphens in a row shows as 2). Preview works
//! while text is edited: the canvas shows the paragraphs with the dialog's values and the document stays as it is until
//! OK. With only layers selected it is greyed, as in the reference application.

use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Props as _, Show as _};
use craft::ui::dialog::{ButtonPlace, DialogId, StackDialog as _};
use craft::ui::menu::PanelRow;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::commands::{CommandRef, CommandSet as _, CommandState};
use craft::ui::runtime::env::UnitKind;
use photocraft_doc::DocId;
use photocraft_doc::text::ParagraphStyle;
use serde_json::{Map, Value, json};

use super::{defaults, editing, values};
use crate::PhotocraftApp;
use crate::dialogs::{alerts, params};

/// The dialog's key.
const KEY: &str = "type.hyphenation";
/// The two check boxes, by the `type.setStyle` keys they set.
const HYPHENATE: &str = "hyphenate";
const CAPITALIZED: &str = "hyphenateCapitalized";

/// One number of the dialog, under the `type.setStyle` key it sets.
struct Limit {
    key: &'static str,
    label: fn() -> &'static str,
    tip: fn() -> &'static str,
    range: [f64; 2],
    unit: UnitKind,
    /// How much of the stored value one shown unit is: the zone shows picas and is stored in points.
    scale: f64,
    /// How much more than the shown number is stored: a word hyphenates when it has more letters than the stored length.
    more: f64,
    get: fn(&ParagraphStyle) -> f64,
}

const LIMITS: [Limit; 5] = [
    Limit {
        key: "hyphenateWordSize",
        label: || tl!("Words Longer Than:"),
        tip: || tl!("Words up to this length are never split"),
        range: [2.0, 25.0],
        unit: UnitKind::Letters,
        scale: 1.0,
        more: 1.0,
        get: |p| f64::from(p.hyphenate_word_size),
    },
    Limit {
        key: "hyphenateAfterFirst",
        label: || tl!("After First:"),
        tip: || tl!("Fewest letters of a word kept in front of its hyphen"),
        range: [1.0, 15.0],
        unit: UnitKind::Letters,
        scale: 1.0,
        more: 0.0,
        get: |p| f64::from(p.hyphenate_after_first),
    },
    Limit {
        key: "hyphenateBeforeLast",
        label: || tl!("Before Last:"),
        tip: || tl!("Fewest letters of a word carried to the next line"),
        range: [1.0, 15.0],
        unit: UnitKind::Letters,
        scale: 1.0,
        more: 0.0,
        get: |p| f64::from(p.hyphenate_before_last),
    },
    Limit {
        key: "hyphenateLimit",
        label: || tl!("Hyphen Limit:"),
        tip: || tl!("Most lines in a row that may end with a hyphen"),
        range: [2.0, 25.0],
        unit: UnitKind::Hyphens,
        scale: 1.0,
        more: 0.0,
        get: |p| f64::from(p.hyphenate_limit),
    },
    Limit {
        key: "hyphenationZone",
        label: || tl!("Hyphenation Zone:"),
        tip: || tl!("Space a line may leave empty at its end before a word is split to fill it"),
        range: [0.0, 720.0],
        unit: UnitKind::Picas,
        scale: 12.0,
        more: 0.0,
        get: |p| f64::from(p.hyphenation_zone),
    },
];

impl Limit {
    /// `shown` as the field takes it: a whole number inside the range. The field keeps typed numbers so; a script's
    /// value reaches the dialog without it.
    fn whole(&self, shown: f64) -> f64 {
        shown.round().clamp(self.range[0], self.range[1])
    }

    /// The number the field shows for the stored value `value`. No hyphen limit shows the smallest one.
    fn shown_of(&self, value: f64) -> f64 {
        self.whole((value - self.more) / self.scale)
    }

    /// The number the field shows for the value of `p`.
    fn shown(&self, p: &ParagraphStyle) -> f64 {
        self.shown_of((self.get)(p))
    }

    /// The value to store for the number `shown`.
    fn stored(&self, shown: f64) -> f64 {
        self.whole(shown) * self.scale + self.more
    }
}

pub(crate) fn owns(key: &str) -> bool {
    key == KEY
}

/// The document the dialog is about, from its captured value: the dialog closes with it.
pub(crate) fn document(captured: &Value) -> Option<DocId> {
    captured.get("document").and_then(Value::as_u64).map(DocId)
}

/// The value all of `paragraphs` share.
fn shared<T: PartialEq>(paragraphs: &[ParagraphStyle], get: impl Fn(&ParagraphStyle) -> T) -> Option<T> {
    let first = get(paragraphs.first()?);
    paragraphs.iter().all(|p| get(p) == first).then_some(first)
}

/// The dialog's values for `paragraphs`; one they do not share is mixed.
fn fields_of(paragraphs: &[ParagraphStyle]) -> DialogFields {
    let mut fields = DialogFields::new();
    let mut put = |key: &str, value: Option<FieldValue>| match value {
        Some(value) => fields.set(key, value),
        None => fields.set_mixed(key),
    };
    put(HYPHENATE, shared(paragraphs, |p| p.hyphenate).map(FieldValue::Bool));
    for limit in &LIMITS {
        // Mixed is decided on the stored values: two that show alike (no limit, and 2) still differ.
        put(limit.key, shared(paragraphs, |p| (limit.get)(p)).map(|value| FieldValue::Number(limit.shown_of(value))));
    }
    put(CAPITALIZED, shared(paragraphs, |p| p.hyphenate_capitalized).map(FieldValue::Bool));
    fields
}

/// The values the dialog opened with, as it shows them (a mixed one is left out), to tell what was edited.
fn opened_values(fields: &DialogFields) -> Value {
    let mut opened = Map::new();
    for key in [HYPHENATE, CAPITALIZED] {
        if let Some(on) = fields.bool(key) {
            opened.insert(key.to_owned(), json!(on));
        }
    }
    for limit in &LIMITS {
        if let Some(shown) = fields.number(limit.key) {
            opened.insert(limit.key.to_owned(), json!(shown));
        }
    }
    Value::Object(opened)
}

/// The `type.setStyle` keys for what was edited since the dialog opened on `opened`: a value still mixed or left as it
/// was is not among them, so a stored value the field shows differently (no limit as 2, a zone of a fraction of a
/// pica) stays as it is.
fn props(fields: &DialogFields, opened: &Value) -> Map<String, Value> {
    let mut props = Map::new();
    for key in [HYPHENATE, CAPITALIZED] {
        if let Some(on) = fields.bool(key).filter(|on| opened.get(key).and_then(Value::as_bool) != Some(*on)) {
            props.insert(key.to_owned(), json!(on));
        }
    }
    for limit in &LIMITS {
        let edited = |shown: &f64| opened.get(limit.key).and_then(Value::as_f64) != Some(limit.whole(*shown));
        if let Some(shown) = fields.number(limit.key).filter(edited) {
            props.insert(limit.key.to_owned(), json!(limit.stored(shown)));
        }
    }
    props
}

/// The rows. The Hyphenation box heads the group and greys it while off. A mixed box cannot head it, as a heading box
/// that is not checked greys its rows: it then stands above them, and they are greyed once it is switched off.
fn rows(fields: &DialogFields, mixed_head: bool) -> Vec<Param> {
    let head =
        if mixed_head { Param::new(HYPHENATE, tl!("Hyphenation"), ParamKind::bool(false)) } else { Param::section_check(HYPHENATE, tl!("Hyphenation"), false) };
    let mut rows = vec![head.tooltip(tl!("Let long words break at the end of a line"))];
    let defaults = ParagraphStyle::default();
    rows.extend(LIMITS.iter().map(|limit| {
        let [lo, hi] = limit.range;
        let row = Param::new(limit.key, (limit.label)(), ParamKind::number(Some(lo), Some(hi), limit.shown(&defaults), 1.0, 0))
            .unit(limit.unit)
            .whole_only()
            .scrub_by_label()
            .tooltip((limit.tip)());
        // The range alert names the unit only where another one could be typed.
        if limit.unit == UnitKind::Picas { row } else { row.alert_without_unit() }
    }));
    rows.push(
        Param::new(CAPITALIZED, tl!("Hyphenate Capitalized Words"), ParamKind::bool(defaults.hyphenate_capitalized))
            .tooltip(tl!("Also split words that start with a capital letter")),
    );
    if mixed_head && fields.bool(HYPHENATE) == Some(false) {
        rows = rows.into_iter().enumerate().map(|(at, row)| if at == 0 { row } else { row.disabled() }).collect();
    }
    rows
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
        return Err("the text being edited is in another document".into());
    }
    let editing = app.ui.text_edit.is_some();
    let fields = fields_of(&values::target_paragraphs(app));
    let mixed_head = fields.is_mixed(HYPHENATE);
    let captured = json!({"document": app.session.active().map(|st| st.doc.id.0), "target": target(app), "opened": opened_values(&fields)});
    Ok(params::open_param_unsaved(app, KEY, fields, captured, move |fields: &mut DialogFields| {
        let rows = rows(fields, mixed_head);
        ParamDialog::new(KEY, tl!("Hyphenation"), rows).values(Bind::bound(fields)).previews(editing).shaped(move |dialog| {
            let dialog = dialog.button_place(ButtonPlace::Side);
            if editing {
                return dialog;
            }
            dialog.footer(|ui, _| {
                Checkbox::new(Bind::given(false)).label(tl!("Preview")).enabled(false).tooltip(tl!("Available while text is edited")).show(ui);
            })
        })
    }))
}

/// OK: gives the paragraphs the dialog opened on the values edited in it.
pub(crate) fn run(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    let captured = params::captured(app, &result.key);
    if document(&captured) != app.session.active().map(|st| st.doc.id) {
        alerts::report_error(app, "the document the dialog was opened in is no longer the active one");
        return;
    }
    let props = props(&result.fields, captured.get("opened").unwrap_or(&Value::Null));
    let Some(Value::Object(mut target)) = captured.get("target").cloned() else {
        defaults::apply_defaults(app, &Value::Object(props));
        return;
    };
    if props.is_empty() {
        return;
    }
    target.extend(props);
    let outcome = app.run("type.setStyle", Value::Object(target));
    // While text is edited, this is part of the edit's one history state.
    super::name_edit_history(app);
    alerts::report(app, outcome);
}

/// Keeps the canvas on the open dialog's values while its Preview is on, and ends the preview with the dialog.
pub(crate) fn follow(app: &mut PhotocraftApp) {
    let previewing = app
        .framework
        .dialogs
        .get::<HostedParamDialog>()
        .filter(|dialog| dialog.key() == Some(KEY) && dialog.is_previewing() && !dialog.is_comparing())
        .map(|dialog| dialog.fields().clone());
    let captured = previewing.as_ref().map(|_| params::captured(app, KEY));
    let shown = previewing.zip(captured.as_ref()).map(|(fields, captured)| props(&fields, captured.get("opened").unwrap_or(&Value::Null)));
    let target = captured.as_ref().and_then(|captured| {
        let target = captured.get("target")?;
        let range = target.get("range")?;
        let at = |i: usize| range.get(i).and_then(Value::as_u64).and_then(|v| usize::try_from(v).ok());
        Some((photocraft_doc::LayerId(target.get("layer")?.as_u64()?), [at(0)?, at(1)?]))
    });
    match (shown, target) {
        (Some(props), Some((layer, range))) => crate::type_font_preview::set_paragraphs(app, layer, range, Value::Object(props)),
        _ => crate::type_font_preview::clear_paragraphs(app),
    }
}

/// The Paragraph panel menu's own commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft::ui::contract::CommandSet)]
#[command(prefix = "paragraphMenu")]
pub(crate) enum ParagraphMenuCommand {
    #[command(label = "Hyphenation...")]
    Hyphenation,
}

/// The rows of the Paragraph panel menu, before the dock's own rows.
pub(crate) fn panel_rows(_app: &PhotocraftApp) -> Vec<PanelRow> {
    vec![PanelRow::Command(CommandRef::from(ParagraphMenuCommand::Hyphenation))]
}

/// The states of the menu's commands: its one row is always available.
pub(crate) fn source_states(app: &PhotocraftApp, name: &'static str) -> std::sync::Arc<crate::app::framework::SourceStates> {
    crate::app::framework::derived_states(app, name, &(), || vec![(CommandRef::from(ParagraphMenuCommand::Hyphenation), CommandState::new())])
}

/// Runs a fired command of the Paragraph menu; false for another set's command.
pub(crate) fn run_fired(app: &mut PhotocraftApp, _ctx: &egui::Context, command: &CommandRef) -> bool {
    let Some(ParagraphMenuCommand::Hyphenation) = ParagraphMenuCommand::from_ref(command) else { return false };
    if let Err(e) = open(app) {
        app.ui.status = e;
        app.ui.status_error = true;
    }
    true
}

#[cfg(test)]
#[path = "hyphenation_dialog_tests.rs"]
mod hyphenation_dialog_tests;
