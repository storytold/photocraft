//! Window › Tool Presets: a tool plus its options under a name.
//!
//! The engine doesn't know the shell's options-bar fields, so a preset's `options` are opaque
//! JSON that the frontend writes and reads back (the desktop shell stores its `ToolOptions` under
//! `"toolOptions"`). Two keys the engine understands itself: `"brush"` (brush settings, applied
//! to the session brush like `tools.setBrush`) and `"foreground"` (Include Color).
//!
//! The Crop tool's options-bar presets (New / Delete Crop Preset…) are tool presets of the
//! `"crop"` tool, as in Photoshop, so they also show in the Tool Presets panel.

use crate::presets::PresetsExt;
use crate::presets::presets_changed;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Group, Named, always, bad, edit_groups, req_str, str_param};
use crate::commands::CommandSpec;
use crate::{Result, Session};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub struct ToolPreset {
    pub name: String,
    /// Tool name as the shell spells it (`"brush"`, `"eraser"`, `"gradient"`, …), case-insensitive.
    pub tool: String,
    #[serde(default)]
    #[plain_data(assume = "JSON values: plain data")]
    pub options: Value,
}

impl Named for ToolPreset {
    fn name(&self) -> &str {
        &self.name
    }
    fn set_name(&mut self, n: String) {
        self.name = n;
    }
}

/// The most tool presets kept (saving more is refused; a larger preferences file loads the first).
pub const MAX_PRESETS: usize = 1000;

/// A preset name: trimmed, 1–[`MAX_NAME`](crate::brush_preset_cmds::MAX_NAME) characters.
pub(crate) fn checked_name(name: &str, cmd: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(bad(cmd, "the preset name is empty"));
    }
    if name.chars().count() > crate::brush_preset_cmds::MAX_NAME {
        return Err(bad(cmd, format!("preset names are at most {} characters", crate::brush_preset_cmds::MAX_NAME)));
    }
    Ok(name.to_string())
}

/// Read saved tool presets entry by entry, skipping malformed or duplicate names without discarding the others.
/// An exactly empty name created by inline rename survives reload, once; whitespace-only names still do not.
pub(crate) fn load(value: Value) -> Vec<ToolPreset> {
    let Some(entries) = value.as_array() else { return Vec::new() };
    let mut presets: Vec<ToolPreset> = Vec::new();
    for entry in entries {
        if presets.len() >= MAX_PRESETS {
            break;
        }
        let Ok(mut preset) = serde_json::from_value::<ToolPreset>(entry.clone()) else { continue };
        let name = if preset.name.is_empty() {
            String::new()
        } else {
            let Ok(name) = checked_name(&preset.name, "") else { continue };
            name
        };
        if preset.tool.trim().is_empty() || presets.iter().any(|p| p.name == name) {
            continue;
        }
        if !preset.options.is_object() {
            preset.options = json!({});
        }
        preset.name = name;
        presets.push(preset);
    }
    presets
}

fn norm(t: &str) -> String {
    t.to_ascii_lowercase().replace([' ', '_', '-'], "").trim_end_matches("tool").to_string()
}

/// The starting presets (our own names and values), for the tools the reference application's
/// default set covers, in its order. The Brush, Eraser and Clone Stamp have none (#17812). The
/// Crop preset stores no ratio, so the Crop options bar's saved-preset list stays empty.
pub fn builtin() -> Vec<ToolPreset> {
    let brush = |size: f32, hardness: f32| json!({"brush": {"size": size, "hardness": hardness}});
    let options = |o: Value| json!({ "toolOptions": o });
    let preset = |name: &str, tool: &str, options: Value| ToolPreset { name: name.into(), tool: tool.into(), options };
    vec![
        preset("Healing 30 px", "healing", brush(30.0, 1.0)),
        preset("Square Selection", "rectMarquee", options(json!({"marquee_style": "fixedRatio", "marquee_width": 1.0, "marquee_height": 1.0}))),
        preset("Selection 1920 x 1080 px", "rectMarquee", options(json!({"marquee_style": "fixedSize", "marquee_width": 1920.0, "marquee_height": 1080.0}))),
        preset("Magnetic Lasso Feathered 2 px", "magneticLasso", options(json!({"feather": 2.0}))),
        preset("Crop Keeping Pixels", "crop", options(json!({"crop": {"deletePixels": false}}))),
        preset("Fill Exact Color", "paintBucket", options(json!({"tolerance": 0.0, "anti_alias": false}))),
        preset("Fill All Matching Pixels", "paintBucket", options(json!({"contiguous": false}))),
        preset("Pen Shape Layer", "pen", options(json!({"vector_mode": "shape"}))),
        preset("Body Text 12 pt", "type", options(json!({"type_size": 12.0}))),
        preset("Heading 36 pt", "type", options(json!({"type_size": 36.0}))),
        preset("Vertical Text 24 pt", "verticalType", options(json!({"type_size": 24.0}))),
        preset("Rounded Rectangle 16 px", "rectangle", options(json!({"corner_radius": 16.0}))),
        preset("Ellipse Work Path", "ellipseShape", options(json!({"shape_mode": "path"}))),
        preset("Hexagon", "polygon", options(json!({"polygon_sides": 6}))),
        preset("Octagon", "polygon", options(json!({"polygon_sides": 8}))),
        preset("Arrow 3 px", "line", options(json!({"line_weight": 3.0, "arrow_end": true}))),
        preset("Line 8 px", "line", options(json!({"line_weight": 8.0}))),
        preset("Custom Shape Work Path", "customShape", options(json!({"shape_mode": "path"}))),
        preset("Radial Gradient", "gradient", options(json!({"gradient_style": "radial"}))),
        preset("Reflected Gradient", "gradient", options(json!({"gradient_style": "reflected"}))),
        preset("Background Eraser Once 40 px", "backgroundEraser", {
            let mut o = brush(40.0, 1.0);
            o["toolOptions"] = json!({"bg_sampling": "once"});
            o
        }),
    ]
}

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    let filter = str_param(p, "tool").map(norm);
    let items: Vec<Value> = s
        .presets()
        .tool_presets
        .iter()
        .filter(|t| filter.as_ref().is_none_or(|f| norm(&t.tool) == *f))
        .map(|t| json!({"name": t.name, "tool": t.tool}))
        .collect();
    Ok(json!({"presets": items}))
}

fn new_preset(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "tool.presets.new";
    let tool = req_str(p, "tool", CMD)?.to_string();
    let mut options = p.get("options").cloned().unwrap_or_else(|| json!({}));
    if !options.is_object() {
        return Err(bad(CMD, "`options` must be an object"));
    }
    // Brush-based tools carry the current brush unless the caller sent one.
    let brushy = [
        "brush",
        "pencil",
        "eraser",
        "clonestamp",
        "healing",
        "spothealing",
        "historybrush",
        "arthistorybrush",
        "blur",
        "sharpen",
        "smudge",
        "dodge",
        "burn",
        "sponge",
        "mixerbrush",
        "colorreplacement",
        "backgrounderaser",
    ];
    if options.get("brush").is_none() && brushy.contains(&norm(&tool).as_str()) {
        options["brush"] = serde_json::to_value(&*s.tools.brush).unwrap_or(Value::Null);
    }
    if p.get("includeColor").and_then(Value::as_bool).unwrap_or(false) {
        let f = s.tools.foreground;
        options["foreground"] = json!(f);
    }
    if s.presets().tool_presets.len() >= MAX_PRESETS {
        return Err(bad(CMD, format!("at most {MAX_PRESETS} tool presets can be saved; delete some first")));
    }
    let base = match p.get("name") {
        None | Some(Value::Null) => tool.clone(),
        Some(Value::String(n)) if n.trim().is_empty() => tool.clone(),
        Some(Value::String(n)) => checked_name(n, CMD)?,
        Some(_) => return Err(bad(CMD, "`name` must be a string")),
    };
    let groups = [Group::new("", s.presets().tool_presets.clone())];
    let name = super::unique_name(&groups, &base);
    s.presets_mut().tool_presets.push(ToolPreset { name: name.clone(), tool: tool.clone(), options });
    presets_changed(s);
    Ok(json!({"name": name, "tool": tool}))
}

fn select(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "tool.presets.select";
    let name = preset_key(p, CMD)?;
    let t = s
        .presets()
        .tool_presets
        .iter()
        .find(|t| t.name == name)
        .cloned()
        .ok_or_else(|| bad(CMD, format!("no tool preset \"{name}\" (see tool.presets.list)")))?;
    // Validate before applying the brush too: an invalid colour must leave the preset unapplied.
    let foreground = match t.options.get("foreground") {
        None => s.tools.foreground,
        Some(value) => {
            let valid = value.as_array().is_some_and(|channels| matches!(channels.len(), 3 | 4) && channels.iter().all(Value::is_number));
            if !valid {
                return Err(bad(CMD, "`foreground` must be [r, g, b] or [r, g, b, a] numbers"));
            }
            crate::commands::color_param(CMD, &t.options, "foreground", s.tools.foreground)?
        }
    };
    if let Some(b) = t.options.get("brush").filter(|b| b.is_object()) {
        super::call(s, "tools.setBrush", json!({"brush": b}))?;
    }
    s.tools.foreground = foreground;
    Ok(json!({"name": t.name, "tool": t.tool, "options": t.options}))
}

/// Empty is a real tool-preset identity. Whitespace-only keys must not alias it; non-empty keys keep their existing parsing.
fn preset_key<'a>(p: &'a Value, cmd: &str) -> Result<&'a str> {
    match p.get("preset").and_then(Value::as_str) {
        Some("") => Ok(""),
        _ => req_str(p, "preset", cmd),
    }
}

fn rename_index(presets: &[ToolPreset], from: &str, to: &str, cmd: &str) -> Result<usize> {
    let at = presets.iter().position(|preset| preset.name == from).ok_or_else(|| bad(cmd, format!("no preset \"{from}\"")))?;
    if presets.iter().enumerate().any(|(other, preset)| other != at && preset.name == to) {
        return Err(bad(cmd, format!("a preset named \"{to}\" already exists")));
    }
    Ok(at)
}

fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "tool.presets.edit";
    let action = req_str(p, "action", CMD)?.to_string();
    if !matches!(action.as_str(), "rename" | "delete") {
        return Err(bad(CMD, "tool presets support rename and delete"));
    }
    if action == "rename" {
        let from = preset_key(p, CMD)?;
        let allow_empty = p.get("allowEmptyName").and_then(Value::as_bool) == Some(true);
        let name = match p.get("name").and_then(Value::as_str) {
            Some("") if allow_empty => String::new(),
            _ => checked_name(req_str(p, "name", CMD)?, CMD)?,
        };
        // Tool presets have only the unnamed store: preserve the shared edit path's refusal of a named group.
        if str_param(p, "group").is_some() {
            return Err(bad(CMD, format!("no preset \"{from}\"")));
        }
        let at = rename_index(&s.presets().tool_presets, from, &name, CMD)?;
        let Some(preset) = s.presets_mut().tool_presets.get_mut(at) else { return Err(bad(CMD, "the tool preset no longer exists")) };
        preset.name = name.clone();
        presets_changed(s);
        return Ok(json!({"name": name}));
    }
    // The shared scalar-name parser rejects empty names. Its array delete already addresses exact names, including empty.
    let exact_empty = (p.get("preset").and_then(Value::as_str) == Some("")).then(|| {
        let mut params = p.clone();
        params["preset"] = json!([""]);
        params
    });
    let mut groups = vec![Group::new("", std::mem::take(&mut s.presets_mut().tool_presets))];
    let r = edit_groups(&mut groups, &action, exact_empty.as_ref().unwrap_or(p), CMD);
    s.presets_mut().tool_presets = groups.pop().map(|g| g.items).unwrap_or_default();
    let r = r?;
    presets_changed(s);
    Ok(r)
}

fn reset(s: &mut Session, _: &Value) -> Result<Value> {
    s.presets_mut().tool_presets = builtin();
    presets_changed(s);
    Ok(json!({"presets": s.presets().tool_presets.len()}))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "tool.presets.list",
            label: "Tool Presets",
            menu: &[],
            shortcut: None,
            params: r##"{"tool":name? (Current Tool Only)} → {presets:[{name,tool}]}"##,
            enabled: always,
            run: list,
            journal: false,
        },
        CommandSpec {
            id: "tool.presets.new",
            label: "New Tool Preset…",
            menu: &[],
            shortcut: None,
            params: r##"{"name":str?=tool (at most 255 characters; a taken name gets " 2", " 3"…),"tool":name ("crop" for Crop presets),"options":{…}? (opaque; "brush" defaults to the current brush for painting tools),"includeColor":bool=false}"##,
            enabled: always,
            run: new_preset,
            journal: true,
        },
        CommandSpec {
            id: "tool.presets.select",
            label: "Select Tool Preset",
            menu: &[],
            shortcut: None,
            params: r##"{"preset":name} → {name,tool,options} (applies "brush" and "foreground"; the shell switches tool and options)"##,
            enabled: always,
            run: select,
            journal: true,
        },
        CommandSpec {
            id: "tool.presets.edit",
            label: "Edit Tool Presets",
            menu: &[],
            shortcut: None,
            params: r##"{"action":"rename|delete","preset":name|[names] (exact empty name is addressable),"name":str (rename),"allowEmptyName":bool=false (rename only; accepts an exactly empty inline name)}"##,
            enabled: always,
            run: edit,
            journal: true,
        },
        CommandSpec {
            id: "tool.presets.reset",
            label: "Reset Tool Presets",
            menu: &[],
            shortcut: None,
            params: "{}",
            enabled: always,
            run: reset,
            journal: true,
        },
    ]
}

#[cfg(test)]
#[path = "background_eraser_tool_preset_brush_tests.rs"]
mod background_eraser_tool_preset_brush_tests;

#[cfg(test)]
#[path = "tool_presets_default_set_tests.rs"]
mod tool_presets_default_set_tests;
