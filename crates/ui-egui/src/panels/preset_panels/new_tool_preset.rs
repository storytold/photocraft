//! The Tool Presets panel's New button (#17816): a name dialog instead of an immediate preset.
//!
//! The dialog has a Name field, filled with `<tool name> <n>` (`<tool name> <brush tip> <size> <n>` for the brush tools, no size for a sampled tip; `n` is
//! the first free number), and, for the tools that stroke with a brush, Include Color, initially ticked. The Brush
//! dialog remembers the last successfully saved choice for this app session. OK runs `tool.presets.new` with the
//! chosen name; Cancel adds nothing. The Brush tool first asks whether to make a brush preset instead: Yes opens the
//! New Brush dialog, No goes on to this one, Cancel stops. A ticked "Don't show again" is kept on No and from then on
//! the question is skipped as if answered No.
//!
//! `tool.presets.new` over the control channel and MCP still adds the preset at once, without a dialog or a question.

use craft::ui::contract::Bind;
use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StackDialog as _, StandardPrompt};
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::Label;
use photocraft_engine::paint::brush::TipShape;
use photocraft_engine::presets::PresetsExt;
use serde_json::{Value, json};

use super::{run, tool_presets};
use crate::PhotocraftApp;
use crate::dialogs::{alerts, params};
use crate::state::Tool;

// Temporary egui data belongs to the app context and is never serialized.
// A fixed salt under the null id: the same key on every call, so the stored value is found again.
fn include_color_id() -> egui::Id {
    egui::Id::NULL.with("new_tool_preset.include_color")
}

fn include_color(app: &PhotocraftApp) -> bool {
    app.ctx().data(|data| data.get_temp::<bool>(include_color_id())).unwrap_or(true)
}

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

/// The name the dialog starts with, including a saved brush's tip and diameter when present.
/// The number is the first free one under the dialog's case-insensitive name comparison.
pub fn suggested_name(taken: &[String], tool: &str, tip: Option<(&str, f32)>) -> String {
    let (base, size) = match tip {
        Some((tip, size)) => (format!("{tool} {tip}"), format!(" {size}")),
        None => (tool.to_string(), String::new()),
    };
    // Trim the base before the size and number so a long tip name cannot hide either.
    let limit = photocraft_engine::brush_preset_cmds::MAX_NAME;
    let named = |n: usize| {
        let suffix = format!("{size} {n}");
        let room = limit.saturating_sub(suffix.chars().count());
        let kept: String = base.chars().take(room).collect();
        format!("{}{suffix}", kept.trim_end())
    };
    (1..).map(named).find(|name| !is_taken(taken.iter().map(String::as_str), name)).unwrap_or_else(|| base.chars().take(limit).collect())
}

/// Whether the engine's `tool.presets.new` stores the current brush in a preset of `tool`: the brush tools except Pattern
/// Stamp, Remove and Adjustment Brush, whose presets keep no brush.
fn keeps_brush(tool: Tool) -> bool {
    brush_tool(tool) && !matches!(tool, Tool::PatternStamp | Tool::Remove | Tool::AdjustmentBrush)
}

/// From this hardness on, a computed round tip is named Hard; below it, Soft. The reference names 80 % Hard and 0 % Soft
/// and was not measured between them (#25427).
const HARD_FROM: f32 = 0.5;

/// The current tip's name and whether the size follows it: a computed tip is named from its settings (Hard or Soft
/// from the hardness, Elliptical below full roundness, else Round) and takes the size; a sampled tip goes by the
/// selected brush preset's name and takes no size.
fn tip_name(app: &PhotocraftApp) -> (&str, bool) {
    let tools = &app.session.tools;
    let brush = &tools.brush;
    if !matches!(&*brush.tip, TipShape::Round) {
        let preset = tools.current_preset.as_deref().and_then(|name| tools.presets.iter().find(|p| p.name.eq_ignore_ascii_case(name)));
        return (preset.map_or(tl!("Sampled Brush"), |p| p.name.as_str()), false);
    }
    let name = match (brush.hardness >= HARD_FROM, brush.roundness < 1.0) {
        (true, false) => tl!("Hard Round"),
        (true, true) => tl!("Hard Elliptical"),
        (false, false) => tl!("Soft Round"),
        (false, true) => tl!("Soft Elliptical"),
    };
    (name, true)
}

/// The name the dialog suggests for a new preset of `tool` now.
pub(crate) fn default_name(app: &PhotocraftApp, tool: Tool) -> String {
    let taken: Vec<String> = app.session.presets().tool_presets.iter().map(|p| p.name.clone()).collect();
    if !keeps_brush(tool) {
        return suggested_name(&taken, tool.label(), None);
    }
    match tip_name(app) {
        (tip, true) => suggested_name(&taken, tool.label(), Some((tip, app.session.tools.brush.size))),
        // A sampled tip's name stands without the size.
        (tip, false) => suggested_name(&taken, &format!("{} {tip}", tool.label()), None),
    }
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
    open_or_report(app, tool)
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
            // The question is only asked for the Brush tool, whatever tool is active by the time it is answered.
            let _ = open_or_report(app, Tool::Brush);
        }
        _ => {}
    }
    true
}

/// Opens the dialog for a new preset of `tool`, or says why it cannot be opened for that tool: another one is open.
pub(crate) fn open(app: &mut PhotocraftApp, tool: Tool) -> Result<DialogId, String> {
    // One dialog at a time: a second open (the control channel can ask again) returns the first, whose captured tool a
    // replacement's cancel would otherwise clear. It is the first only when it is for the same tool.
    let dialogs = &app.framework.dialogs;
    if let Some(open) = dialogs.stack().ids().find(|id| dialogs.get_by_id::<HostedParamDialog>(*id).is_some_and(|d| d.key().is_some_and(owns))) {
        return if params::captured(app, KEY)["tool"].as_str() == Some(tool.id()) {
            Ok(open)
        } else {
            Err(tl!("The New Tool Preset dialog is already open for another tool. Close it first.").to_string())
        };
    }
    let suggested = default_name(app, tool);
    let names: Vec<String> = app.session.presets().tool_presets.iter().map(|p| p.name.clone()).collect();
    let with_color = brush_tool(tool);
    let initial_color = tool != Tool::Brush || include_color(app);
    Ok(params::open_param_unsaved(app, KEY, DialogFields::new(), json!({"tool": tool.id()}), move |fields: &mut DialogFields| {
        // Before the first pass opens the values the name is the suggestion.
        let typed = if fields.contains("name") { name(fields).to_string() } else { suggested.clone() };
        let why = problem(&names, &typed);
        let mut rows = vec![Param::new("name", tl!("Name:"), ParamKind::text(suggested.clone())).max_chars(photocraft_engine::brush_preset_cmds::MAX_NAME)];
        if with_color {
            rows.push(Param::new("includeColor", tl!("Include Color"), ParamKind::bool(initial_color)));
        }
        let mut dialog = ParamDialog::command(KEY, tl!("New Tool Preset"), rows).values(Bind::bound(fields)).ok_enabled(why.is_none());
        if let Some(why) = why {
            dialog = dialog.ok_reason(Label::from(why));
        }
        dialog
    }))
}

/// [`open`], with a refusal shown in the status line.
fn open_or_report(app: &mut PhotocraftApp, tool: Tool) -> Option<DialogId> {
    match open(app, tool) {
        Ok(id) => Some(id),
        Err(why) => {
            alerts::report_error(app, why);
            None
        }
    }
}

fn name(f: &DialogFields) -> &str {
    f.text("name").unwrap_or("").trim()
}

/// Why OK is greyed out, if it is: no name, or no room for one more preset.
fn problem(names: &[String], typed: &str) -> Option<&'static str> {
    let typed = typed.trim();
    if typed.is_empty() {
        Some(tl!("Enter a name for the tool preset"))
    } else if names.len() >= photocraft_engine::presets::tools::MAX_PRESETS {
        Some(tl!("The tool preset list is full. Delete some presets first."))
    } else {
        None
    }
}

/// Whether one of `names` is `name` but for its case, also outside ASCII.
fn is_taken<'a>(mut names: impl Iterator<Item = &'a str>, name: &str) -> bool {
    let lower = name.to_lowercase();
    names.any(|n| n.to_lowercase() == lower)
}

/// Whether another tool preset has the name the engine would store for `typed`: it cuts a long one, and numbers it when
/// the cut name is taken.
fn stored_name_taken(app: &PhotocraftApp, typed: &str) -> bool {
    let cut: String = typed.chars().take(photocraft_engine::presets::tools::MAX_TOOL_PRESET_NAME).collect();
    is_taken(app.session.presets().tool_presets.iter().map(|p| p.name.as_str()), cut.trim_end())
}

/// Judges OK before the dialog closes: a name another tool preset has, whatever its case, is refused with an alert. A
/// name too long for the engine is compared as it would be stored, cut.
pub(crate) fn check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    let names: Vec<String> = app.session.presets().tool_presets.iter().map(|p| p.name.clone()).collect();
    let typed = name(&result.fields);
    if let Some(why) = problem(&names, typed) {
        return Err(Label::from(why));
    }
    if stored_name_taken(app, typed) {
        return Err(super::super::preset_browser::refuse_taken_tool_preset_name(app, None));
    }
    Ok(())
}

/// OK: add the preset of the tool the dialog was opened for, under the typed name, and select it.
pub(crate) fn run_ok(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    let f = &result.fields;
    let Some(tool) = params::captured(app, KEY)["tool"].as_str().and_then(Tool::from_id) else { return };
    // A command can have taken the name since `check` let the dialog close.
    if stored_name_taken(app, name(f)) {
        super::super::preset_browser::refuse_taken_tool_preset_name(app, None);
        return;
    }
    let mut p = tool_presets::new_params(app, tool);
    p["name"] = json!(name(f));
    let color = brush_tool(tool).then(|| f.bool("includeColor").unwrap_or(false));
    if let Some(color) = color {
        p["includeColor"] = Value::Bool(color);
    }
    if let Some(reply) = run(app, "tool.presets.new", p) {
        if let Some(color) = color.filter(|_| tool == Tool::Brush) {
            app.ctx().data_mut(|data| data.insert_temp(include_color_id(), color));
        }
        let added = reply.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
        app.ui.presets_ui.selected.insert(super::super::preset_browser::TOOL_PRESETS.id.into(), added);
    }
}

#[cfg(test)]
#[path = "new_tool_preset_include_color_tests.rs"]
mod include_color_tests;

#[cfg(test)]
#[path = "new_tool_preset_default_name_tests.rs"]
mod default_name_tests;
