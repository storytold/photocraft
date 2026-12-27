//! Tool Presets panel menu › Convert All to Brush Presets… asks first (#19840): a question, a short explanation, a link
//! to the tutorials, the Remove Tool Presets After Conversion box and OK / Cancel (Enter / Escape).
//!
//! - OK runs `tool.presets.convertAll` with the box as `remove`. With no tool preset that can become a brush preset it
//!   shows an info alert instead and changes nothing; the menu entry stays enabled.
//! - After a conversion the Brushes panel comes to the front (#19841).
//! - Cancel and Escape change nothing.
//! - The box opens off, then as it was at the last OK, until the app quits (not saved across runs: not measured).
//!
//! `tool.presets.convertAll` over the control channel and MCP runs at once, without the dialog.

use craft::behavior::IconId;
use craft::ui::buttons::Link;
use craft::ui::contract::{Bind, Show as _, clicked};
use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StandardPrompt};
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamDialog, ParamKind, ParamResult};
use photocraft_engine::presets::PresetsExt;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::{alerts, params};

/// The key of the dialog.
pub const KEY: &str = "toolPresets.convertAll";

/// The Remove Tool Presets After Conversion box: the command's `remove`.
pub const REMOVE: &str = "remove";

/// The link row's action: open the tutorials.
const LEARN_MORE: &str = "learnMore";

/// The command OK runs.
const COMMAND: &str = "tool.presets.convertAll";

/// Whether the hosted dialog with `key` is this one.
pub(crate) fn owns(key: &str) -> bool {
    key == KEY
}

/// Where the box's state of the last OK is kept while the app runs.
fn remove_memory() -> egui::Id {
    egui::Id::unique("pc-convert-tool-presets-remove")
}

/// The box's state the next opening starts with: off until an OK confirmed it on.
pub(crate) fn remembered_remove(ctx: &egui::Context) -> bool {
    ctx.data(|data| data.get_temp::<bool>(remove_memory())).unwrap_or(false)
}

/// Opens the question.
pub(crate) fn open(app: &mut PhotocraftApp) -> DialogId {
    let mut fields = DialogFields::new();
    fields.set(REMOVE, FieldValue::Bool(remembered_remove(app.ctx())));
    params::open_param_unsaved(app, KEY, fields, Value::Null, |fields: &mut DialogFields| {
        let rows = vec![
            Param::content_line("question", tl!("Make brush presets from the tool presets that can become one?")),
            Param::content_line(
                "explanation",
                tl!("A brush preset keeps everything such a tool preset keeps, and also shows a stroke preview and can be sorted into groups."),
            ),
            Param::custom(LEARN_MORE, tl!("PhotoCraft tutorials"), |ui, _fields, cx| {
                let shown = Link::new(tl!("PhotoCraft tutorials")).show(ui);
                if clicked(&shown.response) {
                    cx.request_action(LEARN_MORE);
                }
                shown.response
            })
            .full_width(),
            Param::new(REMOVE, tl!("Remove Tool Presets After Conversion"), ParamKind::bool(false)),
        ];
        ParamDialog::command(KEY, tl!("Convert Tool Presets"), rows).values(Bind::bound(fields)).alt_resets(false)
    })
}

/// The link row: opens the tutorials in the browser.
pub(crate) fn footer(app: &mut PhotocraftApp, ctx: &egui::Context, _id: DialogId, action: &str) {
    if action == LEARN_MORE {
        crate::links::open(app, ctx, crate::links::TUTORIALS);
    }
}

/// Tags the alert OK shows when no tool preset can become a brush preset.
pub(crate) struct NothingToConvert;

/// Takes the answer of that alert, which only closes it.
pub(crate) fn answer(_app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    answer.take_tag::<NothingToConvert>().is_some()
}

/// OK: converts, removing the converted tool presets when the box is ticked; with nothing to convert, the alert.
pub(crate) fn run_ok(app: &mut PhotocraftApp, ctx: &egui::Context, result: ParamResult) {
    let remove = result.fields.bool(REMOVE).unwrap_or(false);
    ctx.data_mut(|data| data.insert_temp(remove_memory(), remove));
    let any = app.session.presets().tool_presets.iter().any(|t| photocraft_engine::presets::tools::converts_to_brush_preset(&t.tool));
    if !any {
        let alert = StandardPrompt::custom(tl!(photocraft_engine::presets::tools::NOTHING_TO_CONVERT).to_owned())
            .title(tl!("PhotoCraft").to_owned())
            .icon(IconId::new("info"))
            .button(PromptChoice::Proceed, tl!("OK").to_owned())
            .tag(NothingToConvert);
        if alerts::open_prompt(app, alert).is_err() {
            alerts::report_error(app, tl!(photocraft_engine::presets::tools::NOTHING_TO_CONVERT));
        }
        return;
    }
    let Some(reply) = crate::panels::preset_panels::run(app, COMMAND, json!({ "remove": remove })) else { return };
    // The new brush presets show in the Brushes panel (#19841).
    if let Err(error) = crate::panels::panel_docking::show_panel(app, "brushes", Some(true)) {
        alerts::report_error(app, error);
    }
    // A removed tool preset is no longer selected.
    let id = crate::panels::preset_browser::TOOL_PRESETS.id;
    if let Some(selected) = app.ui.presets_ui.selected.get(id)
        && reply["removed"].as_array().is_some_and(|gone| gone.iter().any(|name| name.as_str() == Some(selected)))
    {
        app.ui.presets_ui.selected.remove(id);
    }
}
