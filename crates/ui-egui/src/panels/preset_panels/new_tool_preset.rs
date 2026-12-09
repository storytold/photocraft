//! The Tool Presets panel's New button (#17816): a name dialog instead of an immediate preset.
//!
//! The dialog has a Name field, filled with `<tool name> <n>` (`<tool name> <brush tip> <n>` for the brush tools; `n` is
//! the first free number), and, for the tools that stroke with a brush, Include Color, ticked. OK runs `tool.presets.new`
//! with that name; Cancel adds nothing. The Brush tool first asks whether to make a brush preset instead: Yes opens the
//! New Brush dialog, No goes on to this one, Cancel stops. A ticked "Don't show again" is kept on No and from then on
//! the question is skipped as if answered No.
//!
//! `tool.presets.new` over the control channel and MCP still adds the preset at once, without a dialog or a question.

use craft::ui::contract::Bind;
use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StackDialog as _, StandardPrompt};
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::Label;
use photocraft_engine::presets::PresetsExt;
use serde_json::{Value, json};

use super::{run, tool_presets};
use crate::PhotocraftApp;
use crate::dialogs::{alerts, params};
use crate::state::Tool;

/// The key of the dialog.
pub const KEY: &str = "toolPresets.new";

/// The "Don't show again" of the brush preset question, under `Preferences::dialogs`.
pub(crate) const PREF: &str = "toolPresets.new.brushPreset";

/// The tag of the brush preset question.
pub(crate) struct BrushPresetFirst;

/// Whether the hosted dialog with `key` is this one.
pub(crate) fn owns(key: &str) -> bool {
    key == KEY
}

/// Whether `tool` strokes with a brush: its presets can carry a colour, and its default name carries the tip's.
fn brush_tool(tool: Tool) -> bool {
    tool.is_brushlike()
}

/// The name the dialog starts with: `<tool name> <tip> <n>` when `tip` is given, else `<tool name> <n>`, with the first
/// `n` from 1 that no name in `taken` has (names compare without regard to case, as the presets do).
pub fn suggested_name(taken: &[String], tool: &str, tip: Option<&str>) -> String {
    let base = match tip {
        Some(tip) => format!("{tool} {tip}"),
        None => tool.to_string(),
    };
    // The name stays within the presets' limit: the tip's name gives way to the number, and the number is picked on
    // the name as shortened.
    let limit = photocraft_engine::brush_preset_cmds::MAX_NAME;
    let named = |n: usize| {
        let number = format!(" {n}");
        let room = limit.saturating_sub(number.chars().count());
        let kept: String = base.chars().take(room).collect();
        format!("{}{number}", kept.trim_end())
    };
    (1..).map(named).find(|name| !taken.iter().any(|t| t.eq_ignore_ascii_case(name))).unwrap_or_else(|| base.chars().take(limit).collect())
}

/// The name of the brush tip a new preset of `tool` is named after: the current brush preset's, when it still exists.
fn tip_name(app: &PhotocraftApp, tool: Tool) -> Option<String> {
    if !brush_tool(tool) {
        return None;
    }
    let current = app.session.tools.current_preset.as_deref()?;
    app.session.tools.presets.iter().find(|p| p.name.eq_ignore_ascii_case(current)).map(|p| p.name.clone())
}

/// The name the dialog suggests for a new preset of `tool` now.
pub(crate) fn default_name(app: &PhotocraftApp, tool: Tool) -> String {
    let taken: Vec<String> = app.session.presets().tool_presets.iter().map(|p| p.name.clone()).collect();
    suggested_name(&taken, tool.label(), tip_name(app, tool).as_deref())
}

/// The New button: the Brush tool is asked about a brush preset first (unless that was dismissed), every tool then gets
/// the dialog. `None` while the question is open, which holds the dialog back until it is answered.
pub(crate) fn ask(app: &mut PhotocraftApp) -> Option<DialogId> {
    let tool = app.ui.tool;
    if tool == Tool::Brush && !alerts::dismissed(app, PREF) {
        let prompt = StandardPrompt::custom(tl!("Make a brush preset instead?").to_owned())
            .title(tl!("New Tool Preset").to_owned())
            .paragraph(tl!("A brush preset keeps the brush tip and its settings and is listed in the Brushes panel.").to_owned())
            .paragraph(tl!("A tool preset keeps the tool together with its options.").to_owned())
            .button(PromptChoice::Proceed, tl!("Yes").to_owned())
            .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
            .button(PromptChoice::Alternate, tl!("No").to_owned())
            .dont_show_again()
            .tag(BrushPresetFirst);
        // One question at a time: with another one open, say why nothing happened.
        if alerts::open_prompt(app, prompt).is_err() {
            alerts::report_error(app, tl!("Answer the open question first, then add the tool preset again."));
        }
        return None;
    }
    Some(open(app, tool))
}

/// The `PROMPTS` entry of the brush preset question: Yes opens the New Brush dialog, No the New Tool Preset one (and
/// keeps a ticked "Don't show again"), Cancel nothing. `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    if answer.take_tag::<BrushPresetFirst>().is_none() {
        return false;
    }
    match answer.choice {
        PromptChoice::Proceed => {
            let _ = crate::brush_preset_dialog::open(app, None);
        }
        PromptChoice::Alternate => {
            if answer.skip {
                alerts::remember_skip(app, PREF);
            }
            let tool = app.ui.tool;
            let _ = open(app, tool);
        }
        _ => {}
    }
    true
}

/// Opens the dialog for a new preset of `tool`.
pub(crate) fn open(app: &mut PhotocraftApp, tool: Tool) -> DialogId {
    // One dialog at a time: a second open (the control channel can ask again) returns the first, whose captured tool a
    // replacement's cancel would otherwise clear.
    let dialogs = &app.framework.dialogs;
    if let Some(open) = dialogs.stack().ids().find(|id| dialogs.get_by_id::<HostedParamDialog>(*id).is_some_and(|d| d.key().is_some_and(owns))) {
        return open;
    }
    let suggested = default_name(app, tool);
    let with_color = brush_tool(tool);
    params::open_param_unsaved(app, KEY, DialogFields::new(), json!({"tool": tool.id()}), move |fields: &mut DialogFields| {
        // Before the first pass opens the values the name is the suggestion.
        let typed = if fields.contains("name") { name(fields).to_string() } else { suggested.clone() };
        let blank = typed.is_empty();
        let mut rows = vec![Param::new("name", tl!("Name:"), ParamKind::text(suggested.clone()))];
        if with_color {
            rows.push(Param::new("includeColor", tl!("Include Color"), ParamKind::bool(true)));
        }
        let mut dialog = ParamDialog::command(KEY, tl!("New Tool Preset"), rows).values(Bind::bound(fields)).ok_enabled(!blank);
        if blank {
            dialog = dialog.ok_reason(Label::from(tl!("Enter a name for the tool preset")));
        }
        dialog
    })
}

fn name(f: &DialogFields) -> &str {
    f.text("name").unwrap_or("").trim()
}

/// OK: add the preset of the tool the dialog was opened for, under the typed name, and select it.
pub(crate) fn run_ok(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    let f = &result.fields;
    if name(f).is_empty() {
        return alerts::report_error(app, tl!("Enter a name for the tool preset"));
    }
    let Some(tool) = params::captured(app, KEY)["tool"].as_str().and_then(Tool::from_id) else { return };
    let mut p = tool_presets::new_params(app, tool);
    p["name"] = json!(name(f));
    if brush_tool(tool) {
        p["includeColor"] = Value::Bool(f.bool("includeColor").unwrap_or(false));
    }
    if let Some(reply) = run(app, "tool.presets.new", p) {
        let added = reply.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
        app.ui.presets_ui.selected.insert(super::super::preset_browser::TOOL_PRESETS.id.into(), added);
    }
}
