//! Window › Tool Presets: a tool plus its options under a name.
//!
//! The engine doesn't know the shell's options-bar fields, so a preset's `options` are opaque
//! JSON that the frontend writes and reads back (the desktop shell stores its `ToolOptions` under
//! `"toolOptions"`). Two keys the engine understands itself: `"brush"` (brush settings, applied
//! to the session brush like `tools.setBrush`) and `"foreground"` (Include Color).
//!
//! The Crop tool's options-bar presets (New / Delete Crop Preset…) are tool presets of the
//! `"crop"` tool, as in Photoshop, so they also show in the Tool Presets panel.

use crate::preset_store::PresetStoreExt;
use crate::presets::PresetsExt;
use crate::presets::presets_changed;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::LazyLock;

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

/// The order of tools measured for Sort by Tool in the reference application, which is not the
/// toolbar's, spelled as [`norm`] spells the shell's tool ids.
const MEASURED: &[&str] = &[
    "healing",
    "rectmarquee",
    "magneticlasso",
    "crop",
    "paintbucket",
    "pen",
    "type",
    "verticaltype",
    "rectangle",
    "ellipseshape",
    "polygon",
    "line",
    "customshape",
    "gradient",
    "brush",
    "backgrounderaser",
];

/// Where Sort by Tool puts `tool`: the measured tools first, in their order, then the rest in
/// toolbar order ([`DEFAULT_TOOLBAR`](crate::prefs::DEFAULT_TOOLBAR)), then a tool the toolbar
/// doesn't have.
fn rank(tool: &str) -> usize {
    static RANKS: LazyLock<HashMap<String, usize>> = LazyLock::new(|| {
        let mut ranks: HashMap<String, usize> = MEASURED.iter().enumerate().map(|(at, t)| (t.to_string(), at)).collect();
        let rest = crate::prefs::DEFAULT_TOOLBAR.iter().flat_map(|group| group.iter()).map(|t| norm(t)).filter(|t| !MEASURED.contains(&t.as_str()));
        for (at, t) in rest.enumerate() {
            ranks.entry(t).or_insert(MEASURED.len() + at);
        }
        ranks
    });
    RANKS.get(&norm(tool)).copied().unwrap_or(usize::MAX)
}

/// Where Sort by Tool puts a preset: by tool ([`rank`]), then by name.
fn sort_key(p: &ToolPreset) -> (usize, String, String) {
    (rank(&p.tool), p.name.to_lowercase(), p.name.clone())
}

/// Sorts `presets` by tool, then by name, as Sort by Tool does.
pub(crate) fn sort(presets: &mut [ToolPreset]) {
    presets.sort_by_cached_key(sort_key);
}

/// Add `preset` to `presets`: at its sorted place while Sort by Tool is on (`sorted`), else at the end.
pub(crate) fn insert(presets: &mut Vec<ToolPreset>, preset: ToolPreset, sorted: bool) {
    let at = if sorted {
        let key = sort_key(&preset);
        presets.partition_point(|p| sort_key(p) <= key)
    } else {
        presets.len()
    };
    presets.insert(at, preset);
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
    Ok(json!({"presets": items, "sortByTool": s.presets().tool_presets_sorted}))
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
    let st = &mut **s.presets_mut();
    insert(&mut st.tool_presets, ToolPreset { name: name.clone(), tool: tool.clone(), options }, st.tool_presets_sorted);
    presets_changed(s);
    Ok(json!({"name": name, "tool": tool}))
}

/// Whether a stored `foreground` is `[r, g, b]` or `[r, g, b, a]` numbers, the only form
/// choosing a preset accepts.
fn is_stored_color(value: &Value) -> bool {
    value.as_array().is_some_and(|channels| matches!(channels.len(), 3 | 4) && channels.iter().all(Value::is_number))
}

fn select(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "tool.presets.select";
    let name = preset_key(p, CMD)?;
    let defer_brush = match p.get("deferBrush") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(on)) => *on,
        Some(_) => return Err(bad(CMD, "`deferBrush` must be true or false")),
    };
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
            if !is_stored_color(value) {
                return Err(bad(CMD, "`foreground` must be [r, g, b] or [r, g, b, a] numbers"));
            }
            crate::commands::color_param(CMD, &t.options, "foreground", s.tools.foreground)?
        }
    };
    // The desktop shell can hand over the destination tool's typed brush and apply the
    // preset brush after switching tools. Headless callers have no shell, so a deferred
    // request without that handoff still applies the brush here.
    let mut apply_brush = true;
    if defer_brush && let Some(patch) = t.options.get("brush").filter(|b| b.is_object()) {
        let staged = s.take_tool_preset_brush_base(name);
        if staged.is_some() || p.get("brushBase").is_some() {
            apply_brush = false;
            let base = match staged {
                Some(base) => base,
                None => match p.get("brushBase") {
                    Some(value) => serde_json::from_value::<photocraft_paint::BrushSettings>(value.clone())
                        .map_err(|e| bad(CMD, format!("invalid destination brush: {e}")))?,
                    None => (*s.tools.brush).clone(),
                },
            };
            let mut brush = brush_over(&base, patch).map_err(|e| bad(CMD, format!("tool preset \"{}\": {e}", t.name)))?;
            crate::brush_defs::validate_brush(&brush, CMD).map_err(|e| naming(e, &t.name))?;
            s.load_brush_tips(&mut brush).map_err(|e| bad(CMD, format!("tool preset \"{}\": {e}", t.name)))?;
        }
    }
    if let Some(b) = t.options.get("brush").filter(|b| b.is_object()).filter(|_| apply_brush) {
        super::call(s, "tools.setBrush", json!({"brush": b}))?;
        // A tool preset stores brush settings, not a library-preset selection. Do not let a later
        // unnamed Update Brush save these settings over the previously selected library preset.
        s.tools.current_preset = None;
        s.tools.current_preset_occurrence = 0;
        s.tools.pending_preset_entry = None;
        s.tools.brush_changed();
    }
    if t.options.get("foreground").is_some() {
        // The preset's colour is a new pick: the model a former foreground was picked in goes with it.
        s.tools.model_roles[0] = None;
    }
    s.tools.foreground = foreground;
    Ok(json!({"name": t.name, "tool": t.tool, "options": t.options}))
}

/// `brushBase` is a transient desktop preflight input, not part of the recorded preset choice.
pub(crate) fn journal_params(_: &Session, id: &str, params: &mut Value) {
    if id == "tool.presets.select"
        && let Some(object) = params.as_object_mut()
    {
        object.remove("brushBase");
    }
}

impl Session {
    /// Stage the desktop's typed destination brush for the immediately following deferred select.
    pub fn stage_tool_preset_brush_base(&mut self, preset: &str, base: photocraft_paint::BrushSettings) -> bool {
        if self.staged_tool_preset_brush_base.is_some() {
            return false;
        }
        self.staged_tool_preset_brush_base = Some((preset.to_owned(), base));
        true
    }

    /// Clear an unused staged brush if selection fails before consuming the handoff.
    pub fn clear_staged_tool_preset_brush_base(&mut self, preset: &str) {
        if self.staged_tool_preset_brush_base.as_ref().is_some_and(|(name, _)| name == preset) {
            self.staged_tool_preset_brush_base = None;
        }
    }

    fn take_tool_preset_brush_base(&mut self, preset: &str) -> Option<photocraft_paint::BrushSettings> {
        match self.staged_tool_preset_brush_base.take() {
            Some((name, base)) if name == preset => Some(base),
            Some(staged) => {
                self.staged_tool_preset_brush_base = Some(staged);
                None
            }
            None => None,
        }
    }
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
        let st = &mut **s.presets_mut();
        let Some(preset) = st.tool_presets.get_mut(at) else { return Err(bad(CMD, "the tool preset no longer exists")) };
        preset.name = name.clone();
        if st.tool_presets_sorted {
            sort(&mut st.tool_presets);
        }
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
    let st = &mut **s.presets_mut();
    st.tool_presets = groups.pop().map(|g| g.items).unwrap_or_default();
    let r = r?;
    if st.tool_presets_sorted {
        sort(&mut st.tool_presets);
    }
    presets_changed(s);
    Ok(r)
}

/// The tools whose presets Convert All turns into brush presets: the ones measured in the
/// reference application (#19841). Presets of other brush tools, Healing Brush and Background
/// Eraser among them, are not converted.
const CONVERTIBLE: &[&str] = &["brush", "pencil", "eraser", "mixerbrush", "clonestamp", "historybrush", "blur", "dodge"];

/// The brush group Convert All fills; a further run takes `… 2`, `… 3` (the first free number).
pub const CONVERTED_GROUP: &str = "Converted Tool Presets";

fn convertible(t: &ToolPreset) -> bool {
    CONVERTIBLE.contains(&norm(&t.tool).as_str())
}

fn any_convertible(s: &Session) -> std::result::Result<(), String> {
    if s.presets().tool_presets.iter().any(convertible) { Ok(()) } else { Err("there is no tool preset of a brush tool".into()) }
}

/// Deep-merge `patch` into `base` (objects merge key by key; anything else replaces). Mirrors
/// `merge` in engine-paint's `brush_cmds.rs`, which `tool.presets.select` applies through.
fn merge(base: &mut Value, patch: &Value) {
    match (base, patch) {
        // A different variant of an externally tagged enum (`{"tile":…}` → `{"procedural":…}`)
        // replaces the old one instead of merging into a two-variant object.
        (Value::Object(b), Value::Object(p)) if b.len() == 1 && p.len() == 1 && b.keys().next() != p.keys().next() => {
            *b = p.clone();
        }
        (Value::Object(b), Value::Object(p)) => {
            for (k, v) in p {
                match b.get_mut(k) {
                    Some(bv) if bv.is_object() && v.is_object() => merge(bv, v),
                    _ => {
                        b.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        (b, p) => *b = p.clone(),
    }
}

/// `patch` laid over `base` as `tool.presets.select` lays it (through `tools.setBrush`, whose
/// `merge_brush` in engine-paint's `brush_cmds.rs` this mirrors): a legacy `pose.overrideTilt`
/// sets the axes the patch leaves out, and a new size without its own `dualBrush.size` resizes an
/// enabled Dual Brush in proportion.
fn brush_over(base: &photocraft_paint::BrushSettings, patch: &Value) -> std::result::Result<photocraft_paint::BrushSettings, String> {
    // Bitmaps the patch doesn't touch (sampled tips, pattern tiles: up to megabytes of base64) skip
    // the JSON round trip, as in `merge_brush`.
    let touches = |path: &[&str]| {
        let mut v = patch;
        for k in path {
            match v.get(k) {
                Some(x) => v = x,
                // A non-object on the way replaces the whole section.
                None => return !v.is_object(),
            }
        }
        true
    };
    let mut light = base.clone();
    let tip = (!touches(&["tip"])).then(|| std::mem::take(&mut light.tip));
    let dual_tip = (!touches(&["dualBrush", "tip"])).then(|| std::mem::take(&mut light.dual_brush.tip));
    let pattern = (!touches(&["texture", "pattern"])).then(|| std::mem::take(&mut light.texture.pattern));
    let mut v = serde_json::to_value(&light).map_err(|e| e.to_string())?;
    merge(&mut v, patch);
    if let Some(pose_patch) = patch.get("pose").and_then(Value::as_object)
        && let Some(legacy) = pose_patch.get("overrideTilt")
        && let Some(pose) = v.get_mut("pose").and_then(Value::as_object_mut)
    {
        for axis in ["overrideTiltX", "overrideTiltY"] {
            if !pose_patch.contains_key(axis) {
                pose.insert(axis.to_string(), legacy.clone());
            }
        }
    }
    let mut out: photocraft_paint::BrushSettings = serde_json::from_value(v).map_err(|e| e.to_string())?;
    if let Some(t) = tip {
        out.tip = t;
    }
    if let Some(t) = dual_tip {
        out.dual_brush.tip = t;
    }
    if let Some(p) = pattern {
        out.texture.pattern = p;
    }
    let dual_size_set = patch.get("dualBrush").is_some_and(|d| !d.is_object() || d.get("size").is_some());
    if patch.get("size").is_some() && !dual_size_set {
        let new_size = out.size;
        out.size = base.size;
        out.resize_with_dual_brush(new_size);
    }
    Ok(out)
}

/// `e` with the tool preset's name in front of a bad-parameters message, so a refused Convert All
/// says which preset is at fault.
fn naming(e: crate::EngineError, preset: &str) -> crate::EngineError {
    match e {
        crate::EngineError::BadParams { cmd, msg } => crate::EngineError::BadParams { cmd, msg: format!("tool preset \"{preset}\": {msg}") },
        other => other,
    }
}

/// `base`, or `base 2`, `base 3`… the first `taken` does not claim and that fits a brush preset
/// name: an overlong numbered name has its base cut short to make room for the number.
fn fitting_name(base: &str, taken: impl Fn(&str) -> bool) -> String {
    let name = super::unique_name_by(base, &taken);
    if name.chars().count() <= crate::brush_preset_cmds::MAX_NAME {
        return name;
    }
    let cut = |i: usize| {
        let suffix = format!(" {i}");
        let room = crate::brush_preset_cmds::MAX_NAME.saturating_sub(suffix.chars().count());
        format!("{}{suffix}", base.chars().take(room).collect::<String>())
    };
    (2..).map(cut).find(|n| !taken(n)).unwrap_or(name)
}

/// The brush preset a tool preset converts to: its stored brush over the current one (what
/// choosing the preset gives the tool) and, when it includes colour, that colour. Size and tool
/// settings are captured only when the stored brush sets them, so picking the converted preset
/// keeps the tool's values for the rest, as choosing the tool preset does.
fn converted(s: &Session, t: &ToolPreset, name: String, group: &str, cmd: &str) -> Result<photocraft_paint::BrushPreset> {
    let mut brush = (*s.tools.brush).clone();
    let patch = t.options.get("brush").filter(|b| b.is_object());
    if let Some(patch) = patch {
        brush = brush_over(&brush, patch).map_err(|e| bad(cmd, format!("tool preset \"{}\": {e}", t.name)))?;
    }
    crate::brush_defs::validate_brush(&brush, cmd).map_err(|e| naming(e, &t.name))?;
    if patch.is_some() {
        // The painting tools' Opacity takes 1-100 %, as `tools.setBrush` floors it.
        brush.opacity = brush.opacity.max(0.01);
    }
    let color = match t.options.get("foreground") {
        None => false,
        Some(value) if is_stored_color(value) => {
            brush.color = crate::commands::color_param(cmd, &t.options, "foreground", s.tools.foreground).map_err(|e| naming(e, &t.name))?;
            true
        }
        Some(_) => return Err(bad(cmd, format!("tool preset \"{}\": `foreground` must be [r, g, b] or [r, g, b, a] numbers", t.name))),
    };
    let sets = |keys: &[&str]| patch.is_some_and(|p| keys.iter().any(|k| p.get(k).is_some()));
    let captures =
        photocraft_paint::PresetCaptures { size: sets(&["size"]), tool_settings: sets(&["mode", "opacity", "flow", "pressureSize", "pressureOpacity"]), color };
    Ok(photocraft_paint::BrushPreset { name, brush, builtin: false, group: group.to_string(), folder: Vec::new(), captures })
}

/// Convert All to Brush Presets: one brush preset per brush-tool preset, in the Tool Presets
/// order and with their names, appended in a new group at the end of the brush list. The tool
/// presets stay. Brush preset names stay unique across the library (agents and the preset store
/// address brush presets by name), so a name already taken gets ` 2`, ` 3`…
fn convert_all(s: &mut Session, _: &Value) -> Result<Value> {
    const CMD: &str = "tool.presets.convertAll";
    let sources: Vec<ToolPreset> = s.presets().tool_presets.iter().filter(|t| convertible(t)).cloned().collect();
    let group = super::unique_name_by(CONVERTED_GROUP, |g| s.tools.presets.iter().any(|p| p.group == g));
    let mut taken: std::collections::HashSet<String> = s.tools.presets.iter().map(|p| p.name.to_lowercase()).collect();
    let mut made = Vec::with_capacity(sources.len());
    for t in &sources {
        // Brush preset commands require a nonempty name. Use the tool name as when creating a preset without a name.
        let base = if t.name.is_empty() { t.tool.trim() } else { &t.name };
        let name = fitting_name(base, |n| taken.contains(&n.to_lowercase()));
        taken.insert(name.to_lowercase());
        made.push(converted(s, t, name, &group, CMD)?);
    }
    let names: Vec<String> = made.iter().map(|p| p.name.clone()).collect();
    std::sync::Arc::make_mut(&mut *s.tools.presets).extend(made);
    s.brush_presets_changed();
    Ok(json!({"group": group, "converted": names, "count": names.len()}))
}

fn reset(s: &mut Session, _: &Value) -> Result<Value> {
    let st = &mut **s.presets_mut();
    st.tool_presets = builtin();
    if st.tool_presets_sorted {
        sort(&mut st.tool_presets);
    }
    presets_changed(s);
    Ok(json!({"presets": s.presets().tool_presets.len()}))
}

/// Sort by Tool: on, it sorts the list by tool, then by name, and later presets go to their sorted
/// place; off, the list keeps its current order and later presets go to the end.
fn sort_by_tool(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "tool.presets.sortByTool";
    let on = match p.get("on") {
        None | Some(Value::Null) => !s.presets().tool_presets_sorted,
        Some(Value::Bool(on)) => *on,
        Some(_) => return Err(bad(CMD, "`on` must be true or false")),
    };
    let st = &mut **s.presets_mut();
    st.tool_presets_sorted = on;
    if on {
        sort(&mut st.tool_presets);
    }
    presets_changed(s);
    Ok(json!({"on": on}))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "tool.presets.list",
            label: "Tool Presets",
            menu: &[],
            shortcut: None,
            params: r##"{"tool":name? (Current Tool Only)} → {presets:[{name,tool}],sortByTool}"##,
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
            params: r##"{"preset":name,"deferBrush":bool=false} → {name,tool,options} (applies "brush" and "foreground"; the shell switches tool and options. In recorded Actions, deferBrush lets a following brush step apply the preset brush after the tool switch.)"##,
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
        CommandSpec {
            id: "tool.presets.sortByTool",
            label: "Sort by Tool",
            menu: &[],
            shortcut: None,
            params: r##"{"on":bool? (default: toggle)} → {on} (on sorts by tool, then by name, and later presets go to their sorted place; off keeps the current order; saved with the presets)"##,
            enabled: always,
            run: sort_by_tool,
            journal: true,
        },
        CommandSpec {
            id: "tool.presets.convertAll",
            label: "Convert All to Brush Presets",
            menu: &[],
            shortcut: None,
            params: r##"{} → {group,converted:[names],count} (one brush preset per Brush, Pencil, Eraser, Mixer Brush, Clone Stamp, History Brush, Blur and Dodge tool preset, in list order, into a new group "Converted Tool Presets", then "… 2", "… 3"; a taken brush preset name gets " 2", " 3"…; the tool presets stay)"##,
            enabled: any_convertible,
            run: convert_all,
            journal: true,
        },
    ]
}

#[cfg(test)]
#[path = "background_eraser_tool_preset_brush_tests.rs"]
mod background_eraser_tool_preset_brush_tests;

#[cfg(test)]
#[path = "tool_presets_sort_by_tool_tests.rs"]
mod tool_presets_sort_by_tool_tests;

#[cfg(test)]
#[path = "tool_presets_default_set_tests.rs"]
mod tool_presets_default_set_tests;

#[cfg(test)]
#[path = "tool_presets_convert_all_group_tests.rs"]
mod tool_presets_convert_all_group_tests;
