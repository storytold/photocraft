//! Image › Variables and Data Sets, and the File menu's data-set import/export — Photoshop's
//! data-driven graphics. Define variables that bind a layer's visibility, text or pixels to named
//! data slots, then apply a data set (a row of values) to render a variation. Everything is
//! headless and scriptable, so an agent can bind a template once and batch-render many files over
//! the CLI/MCP (`file.export.dataSetsAsFiles`).

use std::collections::HashSet;
use std::sync::Arc;

use photocraft_algo::resample::{Resample, resize_surface, translate_surface};
use photocraft_doc::text::{ParagraphRun, TextRun};
use photocraft_doc::variables::Value as VarValue;
use photocraft_doc::{
    Adjustment, DataSet, DataValue, Document, Fill, Layer, LayerContent, LayerId, PixelAlign, PixelMethod, SmartSource, VarKind, VariableDef, Variables,
};
use photocraft_geom::{Affine, Rect};
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document".into())
}

fn has_data_sets(s: &Session) -> std::result::Result<(), String> {
    let st = s.active().ok_or_else(|| "no document".to_string())?;
    if st.doc.variables.data_sets.is_empty() {
        return Err("no data sets in document".into());
    }
    Ok(())
}

/// File > Import > Variable Data Sets needs variables to fill: without any, every header column
/// is an unknown name and the import makes empty data sets (#13920).
fn has_variables(s: &Session) -> std::result::Result<(), String> {
    let st = s.active().ok_or_else(|| "no document".to_string())?;
    if st.doc.variables.defs.is_empty() {
        return Err("no variables in document".into());
    }
    Ok(())
}

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

// --------------------------------------------------------------------------- parse helpers

fn parse_kind(v: &Value) -> Option<VarKind> {
    match v.get("type").and_then(Value::as_str)? {
        "visibility" => Some(VarKind::Visibility),
        "textReplacement" | "text" => Some(VarKind::TextReplacement),
        "pixelReplacement" | "pixel" => {
            let method = match v.get("method").and_then(Value::as_str) {
                Some("fill") => PixelMethod::Fill,
                Some("asIs") => PixelMethod::AsIs,
                Some("conform") => PixelMethod::Conform,
                _ => PixelMethod::Fit,
            };
            let align = match v.get("align").and_then(Value::as_str) {
                Some("topLeft") => PixelAlign::TopLeft,
                Some("topCenter") => PixelAlign::TopCenter,
                Some("topRight") => PixelAlign::TopRight,
                Some("centerLeft") => PixelAlign::CenterLeft,
                Some("centerRight") => PixelAlign::CenterRight,
                Some("bottomLeft") => PixelAlign::BottomLeft,
                Some("bottomCenter") => PixelAlign::BottomCenter,
                Some("bottomRight") => PixelAlign::BottomRight,
                _ => PixelAlign::Center,
            };
            let clip = v.get("clip").and_then(Value::as_bool).unwrap_or(false);
            Some(VarKind::PixelReplacement { method, align, clip })
        }
        _ => None,
    }
}

fn kind_json(k: &VarKind) -> Value {
    match k {
        VarKind::Visibility => json!({"type": "visibility"}),
        VarKind::TextReplacement => json!({"type": "textReplacement"}),
        VarKind::PixelReplacement { method, align, clip } => {
            let a = format!("{align:?}");
            let align = a[..1].to_lowercase() + &a[1..];
            json!({
                "type": "pixelReplacement",
                "method": method,
                "align": align,
                "clip": clip,
            })
        }
    }
}

/// `a` with `b`'s fields added (both are JSON objects).
fn merged(mut a: Value, b: Value) -> Value {
    if let (Some(ao), Value::Object(bo)) = (a.as_object_mut(), b) {
        ao.extend(bo);
    }
    a
}

fn value_json(v: &VarValue) -> Value {
    match v {
        VarValue::Visibility(b) => json!({"kind": "visibility", "value": b}),
        VarValue::Text(t) => json!({"kind": "text", "value": t}),
        VarValue::Pixels(p) => json!({"kind": "pixels", "value": p}),
    }
}

fn parse_value(v: &Value) -> Option<VarValue> {
    let var = v.get("variable").and_then(Value::as_str)?.to_string();
    let _ = var; // the caller keeps the name
    match v.get("kind").and_then(Value::as_str) {
        Some("visibility") => Some(VarValue::Visibility(v.get("value").and_then(Value::as_bool)?)),
        Some("text") => Some(VarValue::Text(v.get("value").and_then(Value::as_str)?.to_string())),
        Some("pixels") => Some(VarValue::Pixels(v.get("value").and_then(Value::as_str)?.to_string())),
        _ => None,
    }
}

/// The start of the `coalesce` key of one open Variables dialog, which joins its Apply clicks and OK into one history
/// state. It belongs to that dialog, so a recorded step does not keep it: each playback would join the one before.
pub const DIALOG_KEY: &str = "variables-dialog:";

/// Mutate the document's variables without a history step: which data set is active is a note on the
/// step that applied it, not an edit of its own.
fn set_vars(s: &mut Session, f: impl FnOnce(&mut Variables)) -> Result<()> {
    let st = s.active_mut().ok_or(EngineError::NoDocument)?;
    let mut doc = (*st.doc).clone();
    f(&mut doc.variables);
    *st.doc_mut() = Arc::new(doc);
    st.revision += 1;
    st.record_unknown_damage();
    st.last_damage = Some(photocraft_geom::Rect::EMPTY);
    st.record_damage();
    Ok(())
}

/// The refusal of a variable name that starts with, or holds, a character [`checked_name`] does not allow (#26717).
pub const INVALID_NAME: &str =
    "A variable name must start with a letter, an underscore or a colon, and may contain only letters, digits, periods, hyphens, underscores and colons.";
/// The refusal of an empty variable name (#26717).
pub const EMPTY_NAME: &str = "Enter a name for the variable.";
/// The most characters a variable name keeps; a longer one is cut (#26717).
pub const MAX_NAME_CHARS: usize = 255;

/// The refusal of a variable name that a variable of another type already has (#26717).
pub fn different_type(name: &str) -> String {
    format!("Another variable of a different type is already called \u{201c}{name}\u{201d}.")
}

/// `name` as it is stored, or the refusal of it (#26717): it must start with a letter (any
/// script), an underscore or a colon, and hold only letters, digits, period, hyphen, underscore
/// and colon. A valid name longer than [`MAX_NAME_CHARS`] characters is cut to them.
pub fn checked_name(name: &str) -> std::result::Result<String, &'static str> {
    let mut chars = name.chars();
    let Some(first) = chars.next() else { return Err(EMPTY_NAME) };
    let starts = first.is_alphabetic() || matches!(first, '_' | ':');
    if !starts || !chars.all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ':')) {
        return Err(INVALID_NAME);
    }
    Ok(name.chars().take(MAX_NAME_CHARS).collect())
}

/// Edit the variables or data sets as one history state, also when nothing changed, as OK in the
/// reference application's dialog does (#26723).
fn edit_vars(s: &mut Session, f: impl FnOnce(&mut Variables)) -> Result<()> {
    s.edit("Edit Variables", |doc, _| {
        f(&mut doc.variables);
        Ok(())
    })
}

/// The layers a variable is bound to that the document holds, read by a layer delete before it removes anything,
/// for [`drop_unbound`].
pub(crate) fn bound_layers(doc: &Document) -> HashSet<LayerId> {
    doc.variables.defs.iter().map(|d| d.layer).filter(|&id| doc.layer(id).is_some()).collect()
}

/// Drops the variables of the layers in `bound` (from [`bound_layers`]) that the edit removed, and the data set values
/// that named them, as deleting a layer does in the reference application (#26707). A variable whose layer was
/// already missing before the edit is not the delete's to drop. The layer deletes call this inside their own edit,
/// so Undo brings both back.
pub(crate) fn drop_unbound(doc: &mut Document, bound: &HashSet<LayerId>) {
    let removed: HashSet<LayerId> = bound.iter().copied().filter(|&id| doc.layer(id).is_none()).collect();
    drop_variables_of(doc, &removed);
}

/// Drops the variables bound to the layers in `layers`, and the data set values that named them. The layer deletes
/// (through [`drop_unbound`]) and the conversions that delete a layer's variables in the reference application
/// (Background from Layer, Convert to Smart Object) call this inside their own edit, so Undo brings both back.
pub(crate) fn drop_variables_of(doc: &mut Document, layers: &HashSet<LayerId>) {
    if layers.is_empty() {
        return;
    }
    let (gone, kept): (Vec<VariableDef>, Vec<VariableDef>) = std::mem::take(&mut doc.variables.defs).into_iter().partition(|d| layers.contains(&d.layer));
    doc.variables.defs = kept;
    if gone.is_empty() {
        return;
    }
    drop_values_of(&mut doc.variables, gone.into_iter().map(|d| d.name).collect());
}

/// Removes from every data set the values of the variables named in `gone`, but a name a variable in `vars.defs` still
/// has keeps its values.
fn drop_values_of(vars: &mut Variables, mut gone: HashSet<String>) {
    for d in &vars.defs {
        gone.remove(&d.name);
    }
    if gone.is_empty() {
        return;
    }
    for set in &mut vars.data_sets {
        set.values.retain(|v| !gone.contains(&v.variable));
    }
}

/// The Background layer and the types a layer kind has no checkbox for take no such variable; a layer holds one variable
/// per type (#26715). The kinds this was not measured for (gradient and pattern fills, adjustments other than Levels,
/// artboards, frames, video layers) still take every type; a filter layer every type but text, which it can't hold.
fn check_type(doc: &Document, layer: &Layer, kind: &VarKind, defs: &[VariableDef]) -> std::result::Result<(), VariableRefusal> {
    let var_type = match kind {
        VarKind::Visibility => VARIABLE_TYPES[0],
        VarKind::PixelReplacement { .. } => VARIABLE_TYPES[1],
        VarKind::TextReplacement => VARIABLE_TYPES[2],
    }
    .to_owned();
    let layer_name = layer.name.clone();
    if doc.is_background(layer.id) {
        return Err(VariableRefusal::Background { layer: layer_name, var_type });
    }
    let unmeasured = layer.frame.is_some() || layer.video.is_some();
    let (pixels, text) = match &layer.content {
        _ if unmeasured => (true, true),
        LayerContent::Raster(_) | LayerContent::Fill(Fill::Solid(_)) | LayerContent::Shape(_) => (true, false),
        LayerContent::Text(_) => (false, true),
        LayerContent::Adjustment(Adjustment::Levels { .. }) | LayerContent::Smart(_) => (false, false),
        LayerContent::Group(g) if g.artboard.is_none() && g.frame_stroke.is_none() => (false, false),
        LayerContent::Filter(_) => (true, false),
        _ => (true, true),
    };
    let offered = match kind {
        VarKind::Visibility => true,
        VarKind::PixelReplacement { .. } => pixels,
        VarKind::TextReplacement => text,
    };
    if !offered {
        return Err(VariableRefusal::Kind { kind: layer.content.kind_name().to_owned(), layer: layer_name, var_type });
    }
    if defs.iter().any(|d| d.layer == layer.id && std::mem::discriminant(&d.kind) == std::mem::discriminant(kind)) {
        return Err(VariableRefusal::Duplicate { layer: layer_name, var_type });
    }
    Ok(())
}

/// Why [`check_type`] refused a variable. The engine's error is [`Self::text`], English, for scripts and automation;
/// the app reads the parts back with [`variable_refusal_parts`] and shows the sentence in the interface language, the
/// layer's name as it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VariableRefusal {
    /// The Background layer takes no variable.
    Background { layer: String, var_type: String },
    /// The layer's kind (`kind`, as [`LayerContent::kind_name`] names it) has no such variable.
    Kind { kind: String, layer: String, var_type: String },
    /// The layer has a variable of this type already.
    Duplicate { layer: String, var_type: String },
}

/// The names of the three variable types in a refusal, as the dialog lists them.
pub const VARIABLE_TYPES: [&str; 3] = ["Visibility", "Pixel Replacement", "Text Replacement"];

/// The start of the error of a refused variable in a Define request: the wrapper of [`EngineError::BadParams`].
const DEFINE_REFUSAL_WRAPPER: &str = "invalid parameters for `image.variables.define`: ";

impl VariableRefusal {
    /// The refusal as the engine words it.
    pub fn text(&self) -> String {
        match self {
            Self::Background { layer, var_type } => format!("the Background layer `{layer}` can't have a {var_type} variable"),
            Self::Kind { kind, layer, var_type } => format!("the {kind} layer `{layer}` can't have a {var_type} variable"),
            Self::Duplicate { layer, var_type } => format!("the layer `{layer}` already has a {var_type} variable"),
        }
    }

    /// The refusal `sentence` is, when it is one of [`Self::text`]'s. The layer's name may hold any text, so the fixed
    /// words are read from both ends of the sentence and the type is one of the three the engine names.
    fn from_text(sentence: &str) -> Option<Self> {
        for var_type in VARIABLE_TYPES {
            let var_type = var_type.to_owned();
            if let Some(head) = sentence.strip_suffix(format!("` already has a {var_type} variable").as_str()) {
                return Some(Self::Duplicate { layer: head.strip_prefix("the layer `")?.to_owned(), var_type });
            }
            if let Some(head) = sentence.strip_suffix(format!("` can't have a {var_type} variable").as_str()) {
                let (kind, layer) = head.strip_prefix("the ")?.split_once(" layer `")?;
                let layer = layer.to_owned();
                return Some(if kind == "Background" { Self::Background { layer, var_type } } else { Self::Kind { kind: kind.to_owned(), layer, var_type } });
            }
        }
        None
    }
}

/// Splits `error` into what comes before a refused variable's sentence and the refusal, when it is the error of a
/// Define request ([`VariableRefusal::text`] after the command's wrapper) alone or at the end of a longer message after a
/// `: ` (a failed action step, a batch's first failure). What comes before leaves out the wrapper. `None` for any
/// other text.
pub fn variable_refusal_parts(error: &str) -> Option<(&str, VariableRefusal)> {
    let (before, sentence) = error.split_once(DEFINE_REFUSAL_WRAPPER).map_or(("", error), |(before, rest)| (before, rest));
    (before.is_empty() || before.ends_with(": ")).then_some(())?;
    Some((before, VariableRefusal::from_text(sentence)?))
}

/// Stores a value whose variable name matches no variable in `defs` under that name as Define keeps it, cut to
/// [`MAX_NAME_CHARS`] characters, when a variable has the cut name: a client that sends one long name to Define and to
/// the data sets gets values that match (#26717). A value for a name no variable has, or whose cut name the data set
/// already holds a value for, stays as sent.
fn stored_value_names(defs: &[VariableDef], sets: &mut [DataSet]) {
    let defined = |name: &str| defs.iter().any(|d| d.name == name);
    for set in sets {
        let mut held: HashSet<String> = set.values.iter().map(|v| v.variable.clone()).collect();
        for value in &mut set.values {
            if defined(&value.variable) {
                continue;
            }
            let Ok(cut) = checked_name(&value.variable) else { continue };
            if cut != value.variable && defined(&cut) && !held.contains(&cut) {
                held.insert(cut.clone());
                value.variable = cut;
            }
        }
    }
}

// --------------------------------------------------------------------------- commands

/// What a Define request stores, judged from the request and the document alone.
struct Definition {
    defs: Vec<VariableDef>,
    /// The data sets when the request has `dataSets`.
    sets: Option<Vec<DataSet>>,
    /// The names of the variables the document holds for a deleted layer.
    stale: HashSet<String>,
}

/// Every refusal of Define that reads the request and the document only, in the order the command gives them, and
/// what it stores otherwise. [`define_refusal`] runs it ahead of a floating selection's drop, the command on the
/// document itself, so both refuse the same requests.
fn check_definition(doc: &Document, p: &Value) -> Result<Definition> {
    const CMD: &str = "image.variables.define";
    let defs_in = p.get("defs").and_then(Value::as_array).ok_or_else(|| bad(CMD, "need `defs`"))?;
    let mut defs = Vec::with_capacity(defs_in.len());
    for d in defs_in {
        let name = d.get("name").and_then(Value::as_str).ok_or_else(|| bad(CMD, "a def needs `name`"))?;
        let layer = LayerId(d.get("layer").and_then(Value::as_u64).ok_or_else(|| bad(CMD, "a def needs `layer`"))?);
        let Some(bound) = doc.layer(layer) else {
            // A variable the document still holds for a deleted layer (an older file) comes back from a client, renamed
            // or not: it goes instead of failing the whole define (#26707). A layer no variable was bound to stays an error.
            if doc.variables.defs.iter().any(|e| e.layer == layer) {
                continue;
            }
            return Err(EngineError::NoLayer(layer));
        };
        let kind = parse_kind(d).ok_or_else(|| bad(CMD, "a def needs a valid `type`"))?;
        // A variable the document already holds on this layer with this type stays as it is, also where the rules
        // would refuse it now (an older file, a type layer that was rasterized): a client that sends the list back
        // can still save the rest. Only what the request adds beyond those is checked (#26715).
        let same = |e: &&VariableDef| e.layer == layer && std::mem::discriminant(&e.kind) == std::mem::discriminant(&kind);
        if defs.iter().filter(same).count() >= doc.variables.defs.iter().filter(same).count() {
            check_type(doc, bound, &kind, &defs).map_err(|e| bad(CMD, e.text()))?;
        }
        let name = checked_name(name).map_err(|why| bad(CMD, why))?;
        if let Some(other) = defs.iter().find(|e: &&VariableDef| e.name == name) {
            if std::mem::discriminant(&other.kind) != std::mem::discriminant(&kind) {
                return Err(bad(CMD, different_type(&name)));
            }
            return Err(bad(CMD, format!("duplicate variable `{name}`")));
        }
        defs.push(VariableDef { name, layer, kind });
    }
    // The values of a variable held for a deleted layer go with it, so a later variable of that name does not take
    // them up (#26707).
    let stale = doc.variables.defs.iter().filter(|d| doc.layer(d.layer).is_none()).map(|d| d.name.clone()).collect();
    let mut sets = p.get("dataSets").map(|_| parse_data_sets(p, CMD)).transpose()?;
    if let Some(sets) = &mut sets {
        stored_value_names(&defs, sets);
    }
    Ok(Definition { defs, sets, stale })
}

/// Define's refusals that read only the request and the document (a variable a layer kind does not take, a duplicate,
/// a malformed request), given before a floating selection drops (`Session::admit`): a refused Define leaves the piece
/// floating, with no drop and no History step (#26715). Without a piece, the command's own check refuses it.
pub(crate) fn admit_define(s: &Session, id: &str, p: &Value) -> Result<()> {
    match s.active() {
        Some(st) if id == "image.variables.define" && crate::float_cmds::drops_for(s, id) => check_definition(&st.doc, p).map(|_| ()),
        _ => Ok(()),
    }
}

fn define(s: &mut Session, p: &Value) -> Result<Value> {
    let Definition { defs, sets, stale } = check_definition(&s.active().ok_or(EngineError::NoDocument)?.doc, p)?;
    // The dialog edits both pages at once: its OK is one command, so one history state.
    edit_vars(s, |v| {
        v.defs = defs;
        if let Some(sets) = sets {
            v.data_sets = sets;
        }
        drop_values_of(v, stale);
    })?;
    list(s)
}

fn parse_data_sets(p: &Value, cmd: &str) -> Result<Vec<DataSet>> {
    let rows = p.get("dataSets").and_then(Value::as_array).ok_or_else(|| bad(cmd, "need `dataSets`"))?;
    let mut sets = Vec::with_capacity(rows.len());
    for r in rows {
        let name = r.get("name").and_then(Value::as_str).ok_or_else(|| bad(cmd, "a data set needs `name`"))?;
        let mut values = Vec::new();
        let given = match r.get("values") {
            None | Some(Value::Null) => &[][..],
            Some(given) => given.as_array().ok_or_else(|| bad(cmd, "`values` of a data set must be an array"))?,
        };
        for v in given {
            let variable = v.get("variable").and_then(Value::as_str).ok_or_else(|| bad(cmd, "a value needs `variable`"))?;
            let value = parse_value(v).ok_or_else(|| bad(cmd, "a value needs `kind` and `value`"))?;
            values.push(DataValue { variable: variable.to_string(), value });
        }
        sets.push(DataSet { name: name.to_string(), values });
    }
    Ok(sets)
}

fn data_sets(s: &mut Session, p: &Value) -> Result<Value> {
    let mut sets = parse_data_sets(p, "image.variables.dataSets")?;
    let append = p.get("append").and_then(Value::as_bool).unwrap_or(false);
    edit_vars(s, |v| {
        stored_value_names(&v.defs, &mut sets);
        if append {
            v.data_sets.extend(sets);
        } else {
            v.data_sets = sets;
        }
    })?;
    list(s)
}

/// The values of a data set that take effect: the first entry for each variable, as `DataSet::get` and the
/// Data Sets table read it. A later entry for the same variable is kept in the document but never applied,
/// previewed, exported or checked, so it cannot override an edit or fail an apply the user can't see.
fn effective_values(set: &DataSet) -> impl Iterator<Item = &DataValue> {
    let mut seen = HashSet::new();
    set.values.iter().filter(move |dv| seen.insert(dv.variable.as_str()))
}

/// Apply one data set's values to the document (visibility, text, pixels). A history step.
fn apply_to_doc(doc: &mut Document, vars: &Variables, set: &DataSet, ctx: &crate::jobs::JobCtx) -> Result<()> {
    for dv in effective_values(set) {
        let Some(def) = vars.def(&dv.variable) else { continue };
        match (&def.kind, &dv.value) {
            (VarKind::Visibility, VarValue::Visibility(show)) => {
                if let Some(l) = doc.layer_mut(def.layer) {
                    l.visible = *show;
                }
            }
            (VarKind::TextReplacement, VarValue::Text(text)) => {
                if text.is_empty() {
                    continue; // Keep the current layer. Whitespace alone still replaces its text.
                }
                let (dpi, format) = (doc.resolution_dpi, doc.pixel_format());
                if let Some(l) = doc.layer_mut(def.layer)
                    && let LayerContent::Text(t) = &mut l.content
                {
                    // As in Photoshop, the new text takes the style of the first character it
                    // replaces (and its paragraph's settings): clearing the runs fell back to the
                    // summary style and lost weight, italic, tracking, caps… (#2742).
                    let style = t.char_runs().into_iter().next().map(|r| r.style).unwrap_or_default();
                    let para = t.paragraph_runs().into_iter().next().map(|r| r.style).unwrap_or_default();
                    t.text = text.clone();
                    t.runs = vec![TextRun { len: t.text.len(), style }];
                    t.paragraphs = vec![ParagraphRun { len: t.text.len(), style: para }];
                    t.sync_summary();
                    // The compositor draws a type layer from its cache: clearing it left the
                    // layer blank until some other edit re-rendered it (#990).
                    crate::type_cmds::refresh_at(dpi, format, t);
                }
            }
            (VarKind::PixelReplacement { method, align, clip }, VarValue::Pixels(path)) => {
                replace_pixels(doc, def.layer, path, *method, *align, *clip, ctx)?;
            }
            _ => {} // value type doesn't match the variable kind: skip
        }
    }
    Ok(())
}

/// Replace a pixel layer's or a smart object's content with an image file, scaled (method) and
/// aligned.
fn replace_pixels(doc: &mut Document, layer: LayerId, path: &str, method: PixelMethod, align: PixelAlign, clip: bool, ctx: &crate::jobs::JobCtx) -> Result<()> {
    let target_layer = doc.layer(layer);
    // These layers can have a variable, but changing their rendered pixels would leave
    // the fill or shape that generates them unchanged.
    if let Some(l) = target_layer
        && matches!(l.content, LayerContent::Fill(_) | LayerContent::Shape(_))
    {
        return Err(EngineError::Other(format!("Pixel Replacement is not supported for the fill or shape layer “{}”.", l.name)));
    }
    let target = target_layer.and_then(|l| l.surface()).map(|s| s.content_bounds()).filter(|r| !r.is_empty()).unwrap_or_else(|| doc.bounds());
    if target.is_empty() {
        return Ok(());
    }
    let fmt = doc.pixel_format();
    // The path is stored in the document's data sets.
    let file = crate::doc_path::resolve(path).map_err(|why| crate::doc_path::refusal("the image", path, why))?;
    let bytes = std::fs::read(&file).map_err(|e| match e.kind() {
        // The reference application's alert; the error also names the file (#14500).
        std::io::ErrorKind::NotFound => EngineError::Other(format!("{DATA_SET_FILE_MISSING} ({path})")),
        _ => EngineError::Other(format!("read `{path}`: {e}")),
    })?;
    let src = crate::file_cmds::import_placed(path, &bytes)?;
    let img = crate::file_cmds::flattened(&src, fmt);
    let (iw, ih) = (src.size.width.max(1) as f64, src.size.height.max(1) as f64);
    let (tw, th) = (target.width() as f64, target.height() as f64);
    let (sx, sy) = match method {
        PixelMethod::Fit => {
            let k = (tw / iw).min(th / ih);
            (k, k)
        }
        PixelMethod::Fill => {
            let k = (tw / iw).max(th / ih);
            (k, k)
        }
        PixelMethod::Conform => (tw / iw, th / ih),
        PixelMethod::AsIs => (1.0, 1.0),
    };
    let (sw, sh) = (iw * sx, ih * sy);
    // Aligned placement within the target rect.
    let fx = match align {
        PixelAlign::TopLeft | PixelAlign::CenterLeft | PixelAlign::BottomLeft => 0.0,
        PixelAlign::TopRight | PixelAlign::CenterRight | PixelAlign::BottomRight => 1.0,
        _ => 0.5,
    };
    let fy = match align {
        PixelAlign::TopLeft | PixelAlign::TopCenter | PixelAlign::TopRight => 0.0,
        PixelAlign::BottomLeft | PixelAlign::BottomCenter | PixelAlign::BottomRight => 1.0,
        _ => 0.5,
    };
    let dx = (target.x0 as f64 + (tw - sw) * fx).round() as i32;
    let dy = (target.y0 as f64 + (th - sh) * fy).round() as i32;
    // The resized copy is needed for a pixel layer, and for a smart object only when clipping may
    // cut it: an unclipped smart object embeds the file and its transform without resampling.
    let raster = matches!(doc.layer(layer).map(|l| &l.content), Some(LayerContent::Raster(_)));
    let placed = (raster || clip).then(|| {
        let scaled = if (sx - 1.0).abs() > 1e-9 || (sy - 1.0).abs() > 1e-9 { resize_surface(&img, sx, sy, Resample::Bicubic) } else { img };
        translate_surface(&scaled, dx, dy)
    });
    let clipped = placed.as_ref().filter(|_| clip).map(|p| photocraft_algo::resample::crop_surface(p, target));
    match doc.layer(layer).map(|l| &l.content) {
        Some(LayerContent::Raster(_)) => {
            if let Some(l) = doc.layer_mut(layer)
                && let LayerContent::Raster(sfc) = &mut l.content
                && let Some(done) = clipped.or(placed)
            {
                *sfc = done;
            }
        }
        // A smart object was left as it was, silently (#18043). It gets the image as its contents,
        // landing where the pixels would on a pixel layer: the file itself, scaled and moved into
        // place, so it keeps its full resolution; when clipping cuts the image, the clipped pixels.
        Some(LayerContent::Smart(_)) => {
            let name = std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned());
            // The file is kept only when the whole image lands inside the bounds: rendered from the
            // file, its edges blur by a pixel even where its resized copy is transparent.
            let image = Rect::new(dx, dy, dx.saturating_add(sw.ceil() as i32), dy.saturating_add(sh.ceil() as i32));
            match clipped.filter(|_| !target.contains_rect(&image)) {
                None => {
                    let source = SmartSource::Embedded { file_name: name, bytes: Arc::new(bytes) };
                    crate::smart_cmds::replace_placed_contents(doc, layer, source, Affine { m: [sx, 0.0, 0.0, sy, f64::from(dx), f64::from(dy)] }, ctx)?;
                }
                Some(cut) => {
                    // The clipped pixels in a document of their own bounds, placed back where they
                    // were. Clipping that left nothing visible gives empty contents the size of the
                    // layer's bounds, as the pixel layer is left empty.
                    let stem = name.rsplit_once('.').map_or(name.as_str(), |(stem, _)| stem).to_string();
                    let visible = cut.content_bounds();
                    let bounds = if visible.is_empty() { target } else { visible };
                    let mut contents = Document::new(format!("{stem}.pcraft"), bounds.size(), doc.mode, doc.depth);
                    contents.resolution_dpi = doc.resolution_dpi;
                    contents.icc_profile = doc.icc_profile.clone();
                    if !visible.is_empty() {
                        let pixels = translate_surface(&photocraft_algo::resample::crop_surface(&cut, visible), -visible.x0, -visible.y0);
                        contents.layers.push(Layer::new(stem, LayerContent::Raster(pixels)));
                    }
                    let bytes = crate::smart_cmds::encode_source(&contents)?;
                    let source = SmartSource::Embedded { file_name: contents.name, bytes: Arc::new(bytes) };
                    crate::smart_cmds::replace_placed_contents(doc, layer, source, Affine::translate(f64::from(bounds.x0), f64::from(bounds.y0)), ctx)?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

/// Pixel Replacement reads image files, so an untrusted session's gate judges each path a data
/// set would read: whether it is applied or exported, the path is document data.
fn authorize_pixel_paths(s: &Session, set: &DataSet) -> Result<()> {
    if let Some(auth) = s.authorize {
        for dv in effective_values(set) {
            if let VarValue::Pixels(path) = &dv.value {
                auth("image.applyDataSet", &json!({"path": path}))?;
            }
        }
    }
    Ok(())
}

fn apply_data_set(s: &mut Session, p: &Value) -> Result<Value> {
    let (set, idx) = resolve_set(s, p, "image.applyDataSet")?;
    let vars = s.active().ok_or(EngineError::NoDocument)?.doc.variables.clone();
    authorize_pixel_paths(s, &set)?;
    // One history state named exactly "Apply Data Set", whatever the set is called (#14498).
    let label = "Apply Data Set";
    if replaces_locked_text(&s.active().ok_or(EngineError::NoDocument)?.doc, &vars, &set) {
        // As in the reference application, nothing of the set is applied, but the attempt is
        // still a history state (one that changes nothing), and the alert names no layer (#14499).
        s.edit(label, |_, _| Ok(()))?;
        return Err(EngineError::Other(DATA_SET_LAYER_LOCKED.into()));
    }
    let ctx = s.inline_edit_ctx();
    match s.edit(label, |doc, _| apply_to_doc(doc, &vars, &set, &ctx)) {
        // A missing replacement file applies nothing of the set (the edit is dropped whole), but
        // the attempt is still a history state that changes nothing, as for a locked layer (#14500).
        Err(EngineError::Other(m)) if m.starts_with(DATA_SET_FILE_MISSING) => {
            s.edit(label, |_, _| Ok(()))?;
            return Err(EngineError::Other(m));
        }
        r => r?,
    }
    set_vars(s, |v| v.active = Some(idx))?;
    Ok(json!({"applied": set.name, "index": idx}))
}

/// The document as `image.applyDataSet {"index": index}` would leave it, built without touching the
/// session: the Apply Data Set dialog's Preview (#14496). It reads replacement images as the
/// command does (the same path gate, relative to the document) and fails as a whole, so a set
/// that can't be applied never gives a partly applied preview.
pub fn data_set_preview(s: &Session, index: usize) -> Result<Document> {
    let (set, _) = resolve_set(s, &json!({"index": index}), "image.applyDataSet")?;
    authorize_pixel_paths(s, &set)?;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let _authorization = crate::jobs::render_authorization_scope(s.authorize);
    let _document = crate::doc_path::scope(st.link_path().map(std::path::Path::new));
    // The command refuses a set that replaces locked text and applies none of it (#14499).
    if replaces_locked_text(&st.doc, &st.doc.variables, &set) {
        return Err(EngineError::Other(DATA_SET_LAYER_LOCKED.into()));
    }
    let mut doc = (*st.doc).clone();
    apply_to_doc(&mut doc, &st.doc.variables, &set, &s.inline_edit_ctx())?;
    Ok(doc)
}

/// The reference application's alert when Apply Data Set would replace the text of a layer
/// under Lock All.
pub const DATA_SET_LAYER_LOCKED: &str = "Could not apply data set because the layer is locked.";

/// The reference application's alert when a Pixel Replacement value names a file that does not
/// exist. The command's error starts with it and names the file in parentheses.
pub const DATA_SET_FILE_MISSING: &str = "Could not apply data set because the replacement file was not found.";

/// Whether `set` has a Text value for a type layer with its own Lock All. Visibility and Pixel
/// Replacement values still apply to locked layers, as in the reference application; partial
/// locks and a locked group were not measured and keep applying (#14499).
fn replaces_locked_text(doc: &Document, vars: &Variables, set: &DataSet) -> bool {
    effective_values(set).any(|dv| {
        matches!(dv.value, VarValue::Text(_))
            && vars.def(&dv.variable).is_some_and(|def| {
                matches!(def.kind, VarKind::TextReplacement) && doc.layer(def.layer).is_some_and(|l| l.locks.all && matches!(l.content, LayerContent::Text(_)))
            })
    })
}

/// Resolve a data set from `{name}` or `{index}`.
fn resolve_set(s: &Session, p: &Value, cmd: &str) -> Result<(DataSet, usize)> {
    let vars = &s.active().ok_or(EngineError::NoDocument)?.doc.variables;
    if let Some(name) = p.get("name").and_then(Value::as_str) {
        let i = vars.data_set_index(name).ok_or_else(|| bad(cmd, format!("no data set `{name}`")))?;
        Ok((vars.data_sets[i].clone(), i))
    } else if let Some(i) = p.get("index").and_then(Value::as_u64) {
        let i = i as usize;
        vars.data_sets.get(i).map(|d| (d.clone(), i)).ok_or_else(|| bad(cmd, format!("no data set at index {i}")))
    } else {
        Err(bad(cmd, "need `name` or `index`"))
    }
}

/// Import data sets from a CSV or tab-separated file: the header row holds variable names, each
/// later row is a data set. A value is a boolean (true/false) for a Visibility variable, a path for
/// a Pixel Replacement variable, else text. Sets are named "Data Set N" (N = the set's place in the
/// document's list after the import), or after their first column with `useFirstColumnForNames`.
fn import_data_sets(s: &mut Session, p: &Value) -> Result<Value> {
    let path = p.get("path").and_then(Value::as_str).ok_or_else(|| bad("file.import.variableDataSets", "need `path`"))?;
    let bytes = std::fs::read(path).map_err(|e| EngineError::Other(format!("read `{path}`: {e}")))?;
    let text = decode_data_sets(&bytes, p)?;
    import_data_sets_text(s, &text, p)
}

/// A boolean parameter that is `default` when absent; any other type is an error (#13927).
fn bool_param(p: &Value, key: &str, default: bool) -> Result<bool> {
    match p.get(key) {
        None => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(bad("file.import.variableDataSets", format!("`{key}` must be a boolean"))),
    }
}

/// The `encoding` ids `file.import.variableDataSets` takes, in the order of the Import Data Set
/// dialog's Encoding menu (#13935).
pub const DATA_SET_ENCODINGS: [&str; 6] = ["auto", "latin1", "macRoman", "utf8", "utf16", "cjk"];

/// Decode a data set file's bytes with the command's `encoding` param (default `auto`). The
/// engine, the menu's picked file and automation all decode through this, so the same bytes and
/// encoding give the same text, or the same refusal, on every path (#13935).
///
/// `auto` keeps reading valid UTF-8 (with or without a byte order mark) as UTF-8, as before, and
/// reads anything else as ISO Latin 1, as the reference application reads a Latin-1 file. A file
/// that starts with a little-endian UTF-16 byte order mark is read as UTF-16.
pub fn decode_data_sets(bytes: &[u8], p: &Value) -> Result<String> {
    const CMD: &str = "file.import.variableDataSets";
    let encoding = match p.get("encoding") {
        None => "auto",
        Some(Value::String(e)) => e.as_str(),
        Some(_) => return Err(bad(CMD, "`encoding` must be a string")),
    };
    let utf8 = |bytes: &[u8]| std::str::from_utf8(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes)).map(str::to_owned);
    let latin1 = |bytes: &[u8]| bytes.iter().map(|&b| char::from(b)).collect::<String>();
    let utf16 = |bytes: &[u8]| {
        let bytes = bytes.strip_prefix(b"\xFF\xFE").unwrap_or(bytes);
        let (pairs, rest) = bytes.as_chunks::<2>();
        if !rest.is_empty() {
            return Err(bad(CMD, "the data set file is not valid UTF-16: it has an odd number of bytes"));
        }
        char::decode_utf16(pairs.iter().map(|&pair| u16::from_le_bytes(pair)))
            .collect::<std::result::Result<String, _>>()
            .map_err(|e| bad(CMD, format!("the data set file is not valid UTF-16: {e}")))
    };
    match encoding {
        // A little-endian UTF-16 byte order mark is never valid UTF-8, and read as Latin 1 it
        // would give a header that names no variable, so `auto` reads such a file as UTF-16.
        "auto" if bytes.starts_with(b"\xFF\xFE") => utf16(bytes),
        "auto" => Ok(utf8(bytes).unwrap_or_else(|_| latin1(bytes))),
        "latin1" => Ok(latin1(bytes)),
        "macRoman" => encoding_rs::MACINTOSH
            .decode_without_bom_handling_and_without_replacement(bytes)
            .map(|text| text.into_owned())
            .ok_or_else(|| bad(CMD, "the data set file is not valid Mac OS Roman")),
        "utf8" => utf8(bytes).map_err(|e| bad(CMD, format!("the data set file is not valid UTF-8: {e}"))),
        "utf16" => utf16(bytes),
        "cjk" => Err(bad(CMD, "the Native (CJK) data set encoding is not supported yet")),
        other => Err(bad(CMD, format!("unknown `encoding` `{other}`; expected one of {}", DATA_SET_ENCODINGS.join(", ")))),
    }
}

/// The body of `file.import.variableDataSets` over CSV text already read: automation reads the
/// file beneath its read root and hands the text over (#3216).
///
/// The delimiter is the `delimiter` parameter; without it a tab in the header line means
/// tab-separated and anything else comma-separated (#13932). `replace` (default true) swaps the
/// document's data sets for the file's, false appends them (#13927). `useFirstColumnForNames`
/// (default false) names each set after its first column, which still feeds its variable; a name
/// the document already has, or an earlier row of the file used, falls back to the next free
/// "Data Set N" (#13928).
pub fn import_data_sets_text(s: &mut Session, text: &str, p: &Value) -> Result<Value> {
    let replace = bool_param(p, "replace", true)?;
    let vars = s.active().ok_or(EngineError::NoDocument)?.doc.variables.clone();
    let sets = read_data_sets(&vars, text, p)?;
    let n = sets.len();
    // Appending nothing changes nothing, so it adds no history state.
    if replace || n > 0 {
        s.edit("Import Data Sets", |doc, _| {
            if replace {
                doc.variables.data_sets = sets;
            } else {
                doc.variables.data_sets.extend(sets);
            }
            Ok(())
        })?;
    }
    Ok(json!({"imported": n}))
}

/// What is wrong with `text` as a data file for the active document, if anything: the check
/// [`import_data_sets_text`] makes, without importing. The menu uses it to word its alert (#13923).
pub fn data_sets_problem(s: &Session, text: &str, p: &Value) -> Option<ImportProblem> {
    let vars = &s.active()?.doc.variables;
    match read_data_sets(vars, text, p) {
        Err(ReadError::Problem(problem)) => Some(problem),
        _ => None,
    }
}

/// A failed read of a data file: a file that does not fit, or a bad parameter.
enum ReadError {
    Problem(ImportProblem),
    Engine(EngineError),
}

impl From<ReadError> for EngineError {
    fn from(e: ReadError) -> Self {
        match e {
            ReadError::Problem(p) => EngineError::Other(format!("{DATA_SET_PARSE_FAILED} {p}")),
            ReadError::Engine(e) => e,
        }
    }
}

impl From<ImportProblem> for ReadError {
    fn from(p: ImportProblem) -> Self {
        Self::Problem(p)
    }
}

impl From<EngineError> for ReadError {
    fn from(e: EngineError) -> Self {
        Self::Engine(e)
    }
}

/// Whether a first header cell that is no variable labels the column of set names, as `DataSet`
/// (any case, spaces ignored) or nothing does.
fn labels_name_column(cell: &str) -> bool {
    let squeezed: String = cell.chars().filter(|c| !c.is_whitespace()).collect();
    squeezed.is_empty() || squeezed.eq_ignore_ascii_case("dataset")
}

/// The data sets `text` holds, checked against `vars` as a whole before anything is built on
/// them: a file that does not fit is refused and nothing of it is used (#13923).
fn read_data_sets(vars: &Variables, text: &str, p: &Value) -> std::result::Result<Vec<DataSet>, ReadError> {
    let replace = bool_param(p, "replace", true)?;
    let first_column_names = bool_param(p, "useFirstColumnForNames", false)?;
    // Excel's "CSV UTF-8" starts with a byte order mark that is not part of the first header cell.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut records = csv_records(text);
    let Some(header_line) = records.by_ref().find(|r| !r.trim().is_empty()) else {
        return Err(ImportProblem::EmptyFile.into());
    };
    let delim = p
        .get("delimiter")
        .and_then(Value::as_str)
        .and_then(|d| d.bytes().next())
        .unwrap_or(if header_line.split('"').step_by(2).any(|outside| outside.contains('\t')) { b'\t' } else { b',' });
    // A line of only whitespace is blank, but one that holds a delimiter is a row of empty values (a
    // tab is whitespace too), which the row checks refuse.
    let records = records.filter(|r| !r.trim().is_empty() || r.as_bytes().contains(&delim));
    let header = split_csv(header_line, delim);
    // A first column that is no variable only holds the sets' names when its header labels it as
    // such (`DataSet`, or nothing), as before; one that is a variable feeds it. Every other name
    // in the first line is a variable, one column each.
    let first_is_variable = header.first().is_some_and(|h| vars.def(h).is_some());
    let name_only = !first_is_variable && header.first().is_some_and(|h| labels_name_column(h));
    let start = usize::from(name_only);
    let named = header.get(start..).unwrap_or(&[]);
    if named.len() > vars.defs.len() {
        return Err(ImportProblem::TooManyNames.into());
    }
    if named.len() < vars.defs.len() {
        return Err(ImportProblem::TooFewNames.into());
    }
    for name in named {
        // Names match case-sensitively.
        if vars.def(name).is_none() {
            return Err(ImportProblem::UnknownName(name.clone()).into());
        }
    }
    // Each variable has exactly one column: a name written twice leaves another variable without one.
    let mut seen = std::collections::HashSet::new();
    if let Some(name) = named.iter().find(|name| !seen.insert(name.as_str())) {
        return Err(ImportProblem::DuplicateName(name.clone()).into());
    }
    let kept: &[DataSet] = if replace { &[] } else { &vars.data_sets };
    let mut occupied: HashSet<String> = kept.iter().map(|d| d.name.clone()).collect();
    let mut next_number = kept.len() + 1;
    let mut sets = Vec::new();
    for (row, record) in records.enumerate() {
        let cells = split_csv(record, delim);
        let place = row + 1;
        if cells.len() > header.len() {
            return Err(ImportProblem::ExtraValues(place).into());
        }
        if cells.len() < header.len() || cells.iter().skip(start).any(String::is_empty) {
            return Err(ImportProblem::MissingValue(place).into());
        }
        // "Data Set N" counts places in the list after the import, so appended sets continue it;
        // when that number is in use (an explicit name can take it) the next free one is used.
        // Occupied names never become free during an import, so `next_number` only moves forward.
        let mut numbered = |pos: usize, occupied: &mut HashSet<String>| {
            let mut n = next_number.max(pos);
            loop {
                let candidate = format!("Data Set {n}");
                n += 1;
                if occupied.insert(candidate.clone()) {
                    next_number = n;
                    return candidate;
                }
            }
        };
        let pos = kept.len() + sets.len() + 1;
        let name = if first_column_names && let Some(first) = cells.first().filter(|c| !c.trim().is_empty()) {
            if occupied.insert(first.clone()) { first.clone() } else { numbered(pos, &mut occupied) }
        } else {
            numbered(pos, &mut occupied)
        };
        let mut values = Vec::new();
        for (var, cell) in named.iter().zip(cells.iter().skip(start)) {
            let Some(def) = vars.def(var) else { continue };
            let value = match def.kind {
                VarKind::Visibility => VarValue::Visibility(cell.trim().eq_ignore_ascii_case("true")),
                VarKind::PixelReplacement { .. } => VarValue::Pixels(cell.clone()),
                VarKind::TextReplacement => VarValue::Text(cell.clone()),
            };
            values.push(DataValue { variable: var.clone(), value });
        }
        sets.push(DataSet { name, values });
    }
    Ok(sets)
}

/// What every refusal of a data file starts with; the rest says what is wrong (#13923). The UI
/// shows the whole message as an alert.
pub const DATA_SET_PARSE_FAILED: &str = "Could not parse the file contents as a data set.";

/// Why a data file does not fit the document's variables.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportProblem {
    /// The file has no line with text, so there is no first line of names.
    EmptyFile,
    /// The first line has more names than the document has variables.
    TooManyNames,
    /// The first line has fewer names than the document has variables.
    TooFewNames,
    /// A name in the first line is not a variable of the document.
    UnknownName(String),
    /// A variable's name appears more than once in the first line, so another variable has no column.
    DuplicateName(String),
    /// A data set (a data row, counted from 1, the first line not counted) lacks a value or has an empty one.
    MissingValue(usize),
    /// A data set (data row) has more values than the first line has names.
    ExtraValues(usize),
}

impl ImportProblem {
    /// The English message with `{name}` / `{set}` placeholders, and what fills them, so the UI
    /// can translate the template and fill it in.
    pub fn template(&self) -> (&'static str, Vec<(&'static str, String)>) {
        match self {
            Self::EmptyFile => ("The file is empty: it has no first line of variable names.", vec![]),
            Self::TooManyNames => ("There were too many variable names in the first line of the text file.", vec![]),
            Self::TooFewNames => ("There were not enough variable names in the first line of the text file.", vec![]),
            Self::UnknownName(name) => ("The name '{name}' is not a variable in the current document.", vec![("name", name.clone())]),
            Self::DuplicateName(name) => ("'{name}' appears more than once in the first line.", vec![("name", name.clone())]),
            Self::MissingValue(set) => ("Data set {set} was incomplete.", vec![("set", set.to_string())]),
            Self::ExtraValues(set) => ("Too many values were listed for data set {set}.", vec![("set", set.to_string())]),
        }
    }
}

impl std::fmt::Display for ImportProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (mut text, args) = {
            let (t, a) = self.template();
            (t.to_owned(), a)
        };
        for (key, value) in args {
            text = text.replace(&format!("{{{key}}}"), &value);
        }
        f.write_str(&text)
    }
}

/// Split logical CSV records without changing line endings inside quoted fields.
fn csv_records(text: &str) -> impl Iterator<Item = &str> {
    let mut chars = text.char_indices();
    let mut start = 0;
    std::iter::from_fn(move || {
        let mut quoted = false;
        for (end, c) in chars.by_ref() {
            if c == '"' {
                // An escaped quote pair toggles twice, leaving the surrounding state intact.
                quoted = !quoted;
            } else if c == '\n' && !quoted {
                let record = text.get(start..end)?;
                start = end.saturating_add(1);
                return Some(record.strip_suffix('\r').unwrap_or(record));
            }
        }
        let record = text.get(start..)?;
        start = text.len();
        (!record.is_empty()).then_some(record)
    })
}

/// Minimal CSV field splitter with double-quote support. An unquoted field loses the spaces around
/// it, so a header `Title , Badge` names the variables `Title` and `Badge` (#13930); a quoted one
/// loses the spaces outside its quotes and keeps those inside.
fn split_csv(line: &str, delim: u8) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_q = false;
    let mut quoted = false;
    let mut held = 0usize;
    let field = |cur: &mut String, quoted: bool| {
        let text = std::mem::take(cur);
        if quoted { text } else { text.trim_matches(' ').to_string() }
    };
    let delim = char::from(delim);
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if in_q {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    cur.push('"');
                    let _ = chars.next();
                } else {
                    in_q = false;
                }
            } else {
                cur.push(c);
            }
        } else if c == '"' {
            if !quoted && cur.chars().all(|ch| ch == ' ') {
                // Spaces before the opening quote are not part of the value.
                cur.clear();
            }
            cur.extend(std::iter::repeat_n(' ', held));
            held = 0;
            in_q = true;
            quoted = true;
        } else if c == delim {
            // The separator first: with a space as the delimiter, a space after a closing quote
            // still ends the field.
            out.push(field(&mut cur, quoted));
            quoted = false;
            held = 0;
        } else if quoted && c == ' ' {
            // Spaces after a closing quote are held: kept if more text follows, dropped at the
            // separator or the end of the line.
            held = held.saturating_add(1);
        } else if c == ' ' && cur.is_empty() {
            // Spaces in front of a field are not part of it, whether it is quoted, plain or
            // partly quoted.
        } else {
            cur.extend(std::iter::repeat_n(' ', held));
            held = 0;
            cur.push(c);
        }
    }
    out.push(field(&mut cur, quoted));
    out
}

/// Apply each data set to a copy of the document and export it, as a layered PSD by default.
/// Returns the files and encoder warnings, with optional skip/stop results for missing images. From
/// the desktop app ([`Session::start`]) the files are made and written on a worker, with progress
/// ("Exporting Data Set 2 of 40: Spring") and Cancel between data sets (#13768); the files written
/// before a cancel stay, and none is left half written (each is written whole, then moved into
/// place). Each one is a whole-document export, seconds each on a large one, and the window froze
/// for all of them.
fn export_as_files(s: &mut Session, p: &Value) -> Result<Value> {
    let dir = p.get("dir").and_then(Value::as_str).ok_or_else(|| bad("file.export.dataSetsAsFiles", "need `dir`"))?.to_string();
    // Planned here, before the job starts: a batch with colliding names or a refused image path
    // fails at once and writes nothing.
    let export = DataSetExport::plan(s, p)?;
    let label = "Export Data Sets as Files";
    // The document is held while the sets are written, as the reference does with its Progress window: the export
    // works from the document as it was planned, so an edit meanwhile would not reach the files. Holding it is also
    // what shows the app's progress window, with the set being written and Cancel (Esc).
    crate::jobs::run(
        s,
        label,
        true,
        move |ctx| {
            ctx.progress(0.0, label);
            let n = export.total();
            // The directory appears only once the batch has been planned, as it always did, so a
            // batch rejected for colliding names still leaves no directory behind.
            let mut made_dir = false;
            let report = export.run(
                |i, name| {
                    ctx.check()?;
                    ctx.progress(i as f32 / n.max(1) as f32, &format!("Exporting Data Set {} of {n}: {name}", i + 1));
                    Ok(())
                },
                |name, bytes| {
                    if !made_dir {
                        std::fs::create_dir_all(&dir).map_err(|e| EngineError::Other(format!("mkdir `{dir}`: {e}")))?;
                        made_dir = true;
                    }
                    crate::file_cmds::write_file(&format!("{dir}/{name}"), bytes)
                },
            )?;
            let files: Vec<String> = report.files.iter().map(|name| format!("{dir}/{name}")).collect();
            Ok(report.json(files))
        },
        |_, v| Ok(v),
    )
}

/// What a data-set export with a `missingImage` mode does when a set's Pixel Replacement image
/// does not exist (#13767).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MissingImage {
    /// The export ends with the missing-file error; the files written before it stay (the default).
    Error,
    /// The set is left out, listed in `skipped`, and the export goes on.
    Skip,
    /// The export ends without an error at that set; the result names it in `stopped`.
    Stop,
}

/// The data set a `missingImage: "stop"` export stopped at: its name, its 0-based position in the
/// batch (the `start` that resumes after it is `index + 1`), how many sets come after it and the
/// missing-file error it would have ended with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoppedDataSet {
    pub name: String,
    pub index: usize,
    pub remaining: usize,
    pub error: String,
}

/// What a data-set export did: the filenames written, in order, the sets left out for a missing
/// replacement image (`missingImage: "skip"`) and the set a `"stop"` export stopped at.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DataSetsExportReport {
    pub files: Vec<String>,
    pub skipped: Vec<String>,
    pub warnings: Vec<String>,
    pub stopped: Option<StoppedDataSet>,
}

impl DataSetsExportReport {
    /// The command's result, with `files` as the caller names them (joined to its folder).
    pub fn json(&self, files: Vec<String>) -> Value {
        let count = files.len();
        let mut out = json!({"files": files, "count": count, "warnings": self.warnings});
        // Listed only when a set was left out, so an export without a missing image reads as before.
        if !self.skipped.is_empty() {
            out["skipped"] = json!(self.skipped);
        }
        if let Some(stop) = &self.stopped {
            out["stopped"] = json!({"name": stop.name, "index": stop.index, "remaining": stop.remaining, "error": stop.error});
        }
        out
    }
}

/// The bodies of `file.export.dataSetsAsFiles`, streamed to `write` as a single-component
/// filename plus its bytes: one layered PSD per data set by default (`extension` only changes the
/// case of `.psd`), or one file in another `format`. The whole batch is planned first,
/// so colliding names are rejected before any file is written, and automation writes exactly
/// these bytes beneath its write root (#3216) — the two paths cannot drift. Returns the
/// filenames written, in order.
pub fn export_data_sets_with(s: &Session, p: &Value, write: impl FnMut(&str, &[u8]) -> Result<()>) -> Result<Vec<String>> {
    export_data_sets_report_with(s, p, write).map(|report| report.files)
}

/// [`export_data_sets_with`] that also says which sets a missing replacement image left out or
/// stopped at (`missingImage`, #13767). `start` resumes a batch at that 0-based position: the
/// sets before it are not written, and `{index}` keeps counting from the first set.
/// The Data Sets as Files `compatibility` flags (#13763), shaped as Batch's: an object of `windows`, `macintosh` and
/// `unix` booleans. Only Unix changes the names (spaces become hyphens); Windows and Mac OS are accepted and change
/// nothing measured. Returns whether Unix is on.
fn unix_compatible(p: &Value) -> Result<bool> {
    let Some(value) = p.get("compatibility").filter(|v| !v.is_null()) else { return Ok(false) };
    let flags = value.as_object().ok_or_else(|| bad("file.export.dataSetsAsFiles", "`compatibility` must be an object"))?;
    if flags.iter().any(|(key, value)| !["windows", "macintosh", "unix"].contains(&key.as_str()) || !value.is_boolean()) {
        return Err(bad("file.export.dataSetsAsFiles", "`compatibility` accepts only windows, macintosh and unix booleans"));
    }
    Ok(flags.get("unix").and_then(Value::as_bool).unwrap_or(false))
}

pub fn export_data_sets_report_with(s: &Session, p: &Value, write: impl FnMut(&str, &[u8]) -> Result<()>) -> Result<DataSetsExportReport> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let export = DataSetExport::plan(s, p)?;
    // Callers outside `Session::execute` (headless workspace exports) carry the session's gate
    // and the document's path into `encode` and `apply_to_doc`: a PSD embeds no file a linked
    // smart object names, and stored relative paths resolve as they do through the command.
    let _authorization = crate::jobs::render_authorization_scope(s.authorize);
    let _document = crate::doc_path::scope(st.link_path().map(std::path::Path::new));
    export.run(|_, _| Ok(()), write)
}

/// A planned `file.export.dataSetsAsFiles`: the data sets to export from a snapshot of the
/// document, each with its file name, checked and named before anything is written. Runs on any
/// thread ([`DataSetExport::run`]).
struct DataSetExport {
    original: Arc<Document>,
    vars: Variables,
    sets: Vec<DataSet>,
    names: Vec<String>,
    format: String,
    save: crate::file_cmds::SaveOpts,
    missing: MissingImage,
    /// The 0-based position the batch resumes at (`start`).
    start: usize,
    /// The session's inline edit context, taken when planned so the export can run off the session.
    ctx: crate::jobs::JobCtx,
}

impl DataSetExport {
    fn plan(s: &Session, p: &Value) -> Result<Self> {
        let missing = match p.get("missingImage") {
            None | Some(Value::Null) => MissingImage::Error,
            Some(v) => match v.as_str() {
                Some("error") => MissingImage::Error,
                Some("skip") => MissingImage::Skip,
                Some("stop") => MissingImage::Stop,
                _ => return Err(bad("file.export.dataSetsAsFiles", "`missingImage` must be \"error\", \"skip\" or \"stop\"")),
            },
        };
        let start = match p.get("start") {
            None | Some(Value::Null) => 0,
            Some(v) => {
                v.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad("file.export.dataSetsAsFiles", "`start` must be a whole number from 0"))?
            }
        };
        let unix = unix_compatible(p)?;
        let st = s.active().ok_or(EngineError::NoDocument)?;
        let original = st.doc.clone();
        let vars = original.variables.clone();
        let wanted = match p.get("dataSets") {
            None | Some(Value::Null) => None,
            Some(value) => {
                let invalid = || bad("file.export.dataSetsAsFiles", "`dataSets` must be a list of names");
                let available: HashSet<_> = vars.data_sets.iter().map(|d| d.name.as_str()).collect();
                let mut selected = HashSet::new();
                for entry in value.as_array().ok_or_else(invalid)? {
                    let name = entry.as_str().ok_or_else(invalid)?;
                    // Prefer an exact match when the full name was stored. Otherwise try
                    // the 255-character form of a truncated name (#34840).
                    let stored = available.get(name).or_else(|| {
                        let (end, _) = name.char_indices().nth(255)?;
                        available.get(name.get(..end)?)
                    });
                    selected.insert(*stored.ok_or_else(|| bad("file.export.dataSetsAsFiles", format!("no data set `{name}`")))?);
                }
                Some(selected)
            }
        };
        // Each chosen set keeps its place among the document's data sets, whatever its name repeats (CodeRabbit on #16239).
        let chosen: Vec<(usize, &DataSet)> =
            vars.data_sets.iter().enumerate().filter(|(_, d)| wanted.as_ref().is_none_or(|w| w.contains(d.name.as_str()))).collect();
        let positions: Vec<usize> = chosen.iter().map(|(i, _)| *i).collect();
        let sets: Vec<DataSet> = chosen.into_iter().map(|(_, d)| d.clone()).collect();
        if sets.is_empty() {
            return Err(bad("file.export.dataSetsAsFiles", "no data sets to export"));
        }
        if start >= sets.len() {
            return Err(bad("file.export.dataSetsAsFiles", format!("`start` {start} is past the last of {} data sets", sets.len())));
        }
        // Judge every image path before anything is written, as Apply Data Set does.
        for set in &sets {
            authorize_pixel_paths(s, set)?;
        }
        // The dialog writes only PSD (#13754); the command's `format` keeps every other format for
        // agents and scripts. Omitted or null means a layered PSD. Checked after the image paths so a
        // refused path keeps its error. A value that is not a string is an error, never silently
        // ignored. The format becomes each file's extension, so it is a bare name (`png`, `.jpg`), as
        // in Export Layers to Files: a separator or `..` in it would place files outside `dir`.
        let format: String = match p.get("format") {
            None | Some(Value::Null) => "psd".into(),
            Some(Value::String(f)) => crate::file_cmds::bare_format(f)
                .ok_or_else(|| bad("file.export.dataSetsAsFiles", format!("`format` is a format name such as `psd` or `png`, not `{f}`")))?,
            Some(other) => return Err(bad("file.export.dataSetsAsFiles", format!("`format` is a format name, not {other}"))),
        };
        let is_psd = format == "psd";
        // A PSD's extension is `.psd` (default) or `.PSD`: only the case changes (#13754). Another
        // format names its files after the format; `extension` is PSD-only.
        let extension = match p.get("extension") {
            None | Some(Value::Null) => format.as_str(),
            Some(other) if !is_psd => {
                return Err(bad("file.export.dataSetsAsFiles", format!("`extension` applies to PSD only, not to format `{format}` (got {other})")));
            }
            Some(Value::String(e)) if matches!(e.as_str(), ".psd" | "psd") => "psd",
            Some(Value::String(e)) if matches!(e.as_str(), ".PSD" | "PSD") => "PSD",
            Some(other) => return Err(bad("file.export.dataSetsAsFiles", format!("`extension` is `.psd` or `.PSD`, not {other}"))),
        };
        // Every format is written through the shared save path as Save As writes it: the document's
        // own encoding (a JPEG at its quality, a WebP lossy or lossless as it was opened), with the
        // File Handling preferences that apply to PSD/PSB (image previews, Maximize Compatibility)
        // and .pcraft (full-size composite). Ask When Saving has no dialog here, so it saves them,
        // as Save As does. The command takes no other save params.
        let file_handling = &s.prefs().file_handling;
        let save = crate::file_cmds::SaveOpts {
            image_previews: file_handling.image_previews != crate::prefs::Ask::Never,
            psd_maximize_compatibility: file_handling.maximize_psd_compatibility != crate::prefs::Ask::Never,
            psd_disable_compression: file_handling.disable_psd_compression,
            pcraft_full_composite: file_handling.pcraft_full_composite,
            ..Default::default()
        };
        // Filename template: `{name}` (the data-set name, with only the characters illegal in file names replaced), `{index}`
        // (1-based, three digits), `{number}`, `{paddedNumber}`, `{document}`. Default `{name}`.
        let template = p.get("naming").and_then(Value::as_str).unwrap_or("{name}");
        // A document name is not a path: a separator in it, or a stem of `.` / `..` before a `/` in
        // the template, must not leave `dir`.
        let doc_stem: String = original
            .name
            .rsplit_once('.')
            .map_or(original.name.as_str(), |(a, _)| a)
            .chars()
            .map(|c| if c.is_control() || "/\\<>:\"|?*".contains(c) { '_' } else { c })
            .collect();
        let doc_stem = if matches!(doc_stem.as_str(), "" | "." | "..") { "_".to_string() } else { doc_stem };
        // Plan the whole batch before writing: sanitised names or a constant template may collide.
        // Match the case-insensitive comparison used by the other batch exporters.
        let mut claimed = std::collections::HashMap::new();
        let mut names = Vec::new();
        // As in Photoshop (#13758): a data set name keeps its spaces and other legal characters, and only the nine
        // characters Windows refuses are mapped, one for one. Typed text in `naming` maps the same ones, except the
        // separators `/` and `\`, which make folders there. `{number}` is the set's place among the document's data
        // sets, `{paddedNumber}` the same padded to the digits of their count.
        let file_char = |c: char| match c {
            '/' | '\\' | '|' => '_',
            ':' | '*' | '?' => '-',
            '"' => '\'',
            '<' => '(',
            '>' => ')',
            c if c.is_control() => '_',
            c => c,
        };
        let typed: String = template.chars().map(|c| if c == '/' || c == '\\' { c } else { file_char(c) }).collect();
        let width = vars.data_sets.len().to_string().len();
        for (n, set) in sets.iter().enumerate() {
            let safe: String = set.name.chars().map(file_char).collect();
            // A name of only dots and spaces (`.`, `..`, `...`) would name the folder itself, or resolve to its parent before
            // a `/` in the template (Windows trims them).
            let safe = if safe.chars().all(|c| c == '.' || c == ' ') { "_".to_string() } else { safe };
            let number = positions.get(n).copied().unwrap_or(n) + 1;
            // One pass over the template: a token inside an inserted value is not expanded again.
            let index = format!("{:03}", n + 1);
            let number_text = number.to_string();
            let padded = format!("{number:0width$}");
            let stem = expand_tokens(
                &typed,
                &[
                    ("{name}", safe.as_str()),
                    ("{index}", index.as_str()),
                    ("{number}", number_text.as_str()),
                    ("{paddedNumber}", padded.as_str()),
                    ("{document}", doc_stem.as_str()),
                ],
            );
            // Unix compatibility writes every space of the name as a hyphen (#13763).
            let stem = if unix { stem.replace(' ', "-") } else { stem };
            // Each folder the template makes is checked too: `{document}/{name}` of `nul.psd` would
            // otherwise write into the `nul` device.
            let name: String = format!("{stem}.{extension}")
                .split_inclusive(['/', '\\'])
                .map(|part| {
                    let sep = ["/", "\\"].into_iter().find(|s| part.ends_with(s)).unwrap_or("");
                    crate::file_cmds::portable_device_name(part.strip_suffix(sep).unwrap_or(part).to_string()) + sep
                })
                .collect();
            if let Some(first) = claimed.insert(collision_key(&name), &set.name) {
                return Err(bad(
                    "file.export.dataSetsAsFiles",
                    format!(
                        "data sets `{first}` and `{}` resolve to the same output `{name}`; include {{index}} in `naming` to use distinct filenames",
                        set.name
                    ),
                ));
            }
            names.push(name);
        }
        Ok(Self { original, vars, sets, names, format, save, missing, start, ctx: s.inline_edit_ctx() })
    }

    /// How many data sets the batch plans in all, including those before `start`.
    fn total(&self) -> usize {
        self.sets.len()
    }

    /// Exports each data set from `start` in turn: `before_each` gets its 0-based place in the batch
    /// (the same position as `{index}`, so a resumed run continues from `start`) and
    /// its name first (a job checks for a cancel and reports progress there), then `write` its file
    /// name and bytes.
    fn run(&self, mut before_each: impl FnMut(usize, &str) -> Result<()>, mut write: impl FnMut(&str, &[u8]) -> Result<()>) -> Result<DataSetsExportReport> {
        let prefix = format!("{}: ", self.format);
        let mut report = DataSetsExportReport::default();
        for (n, (set, name)) in self.sets.iter().zip(&self.names).enumerate().skip(self.start) {
            before_each(n, &set.name)?;
            let mut doc = (*self.original).clone();
            match apply_to_doc(&mut doc, &self.vars, set, &self.ctx) {
                Ok(()) => {}
                // Only a replacement file that does not exist: one that can't be read or decoded is
                // still an error in every mode.
                Err(EngineError::Other(m)) if self.missing != MissingImage::Error && m.starts_with(DATA_SET_FILE_MISSING) => {
                    if self.missing == MissingImage::Skip {
                        report.skipped.push(set.name.clone());
                        continue;
                    }
                    report.stopped = Some(StoppedDataSet { name: set.name.clone(), index: n, remaining: self.sets.len() - n - 1, error: m });
                    break;
                }
                Err(e) => return Err(e),
            }
            // The shared encoder: linked-file resolution against the document, the encoder's
            // warnings and the allocation checkpoint apply as in Save As. `encode` names its format
            // (`psd: …`); the data set's name replaces it. Other errors (memory) keep their kind.
            let (bytes, warnings) = crate::file_cmds::encode(&doc, &self.format, self.save.clone()).map_err(|e| match e {
                EngineError::Other(m) => EngineError::Other(format!("export `{}`: {}", set.name, m.strip_prefix(prefix.as_str()).unwrap_or(&m))),
                other => other,
            })?;
            write(name, &bytes)?;
            report.files.push(name.clone());
            report.warnings.extend(warnings.into_iter().map(|w| format!("{}: {w}", set.name)));
        }
        Ok(report)
    }
}

/// What two planned outputs must differ by: the path compared case-insensitively, with the trailing dots and spaces of
/// each folder segment dropped as Windows does, so `A./out.png` and `A/out.png` are the same file (CodeRabbit on #16239).
fn collision_key(name: &str) -> String {
    name.split(['/', '\\']).map(|segment| segment.trim_end_matches(['.', ' '])).collect::<Vec<_>>().join("/").to_lowercase()
}

/// `template` with each token replaced by its value in one pass: what a value contains is appended as it is, so a data
/// set named `{number}` stays literal.
fn expand_tokens(template: &str, tokens: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    'next: while let Some(c) = rest.chars().next() {
        for (token, value) in tokens {
            if let Some(after) = rest.strip_prefix(token) {
                out.push_str(value);
                rest = after;
                continue 'next;
            }
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

fn list(s: &mut Session) -> Result<Value> {
    let v = &s.active().ok_or(EngineError::NoDocument)?.doc.variables;
    Ok(json!({
        "defs": v.defs.iter().map(|d| {
            merged(json!({"name": d.name, "layer": d.layer.0}), kind_json(&d.kind))
        }).collect::<Vec<_>>(),
        "dataSets": v.data_sets.iter().map(|ds| json!({
            "name": ds.name,
            "values": ds.values.iter().map(|dv| {
                merged(json!({"variable": dv.variable}), value_json(&dv.value))
            }).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "active": v.active,
    }))
}

macro_rules! spec {
    ($id:expr, $label:expr, $menu:expr, $params:expr, $run:expr) => {
        CommandSpec { id: $id, label: $label, menu: $menu, shortcut: None, params: $params, enabled: has_doc, journal: true, run: $run }
    };
    ($id:expr, $label:expr, $menu:expr, $params:expr, $enabled:expr, $run:expr) => {
        CommandSpec { id: $id, label: $label, menu: $menu, shortcut: None, params: $params, enabled: $enabled, journal: true, run: $run }
    };
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "image.variables.define",
            "Define…",
            &["Image", "Variables"],
            "{defs:[{name, layer:id, type:visibility|textReplacement|pixelReplacement, method?:fit|fill|asIs|conform, align?, clip?}], dataSets?:[{name, values:[{variable, kind:visibility|text|pixels, value}]}]} → {defs,dataSets,active}: replaces the variables, and the data sets when given, as one history step. The Background layer takes no variable, another layer one of each type. Refused are text on pixel, solid color fill, shape, group, Levels, smart object and filter layers, and pixels on type, group, Levels and smart object layers; other kinds, artboards, frames and video layers take every type. A variable the document already holds on its layer with its type is kept",
            |s, p| define(s, p)
        ),
        spec!(
            "image.variables.dataSets",
            "Data Sets…",
            &["Image", "Variables"],
            "{dataSets:[{name, values:[{variable, kind:visibility|text|pixels, value}]}], append?} → {defs,dataSets,active}: one history step",
            |s, p| data_sets(s, p)
        ),
        spec!(
            "image.applyDataSet",
            "Apply Data Set…",
            &["Image"],
            "{name|index} → {applied, index}: sets layer visibility/text/pixels from the data set (one history step)",
            has_data_sets,
            |s, p| apply_data_set(s, p)
        ),
        spec!(
            "file.import.variableDataSets",
            "Variable Data Sets…",
            &["File", "Import"],
            "{path, delimiter?, encoding?:auto|latin1|macRoman|utf8|utf16|cjk=auto, replace?:true, useFirstColumnForNames?:false} → {imported}: auto reads valid UTF-8 as UTF-8, a file with a UTF-16 little-endian byte order mark as UTF-16 and anything else as ISO Latin 1; utf8 and utf16 (little-endian) skip a byte order mark and refuse invalid text; cjk is not supported yet. CSV or tab-separated header = variable names, each row a data set; delimiter defaults to a tab if the header has one, else a comma; replace false appends after the existing sets; sets are named \"Data Set N\" by position, or after the first column when useFirstColumnForNames (a name already in use falls back to \"Data Set N\")",
            has_variables,
            |s, p| import_data_sets(s, p)
        ),
        spec!(
            "file.export.dataSetsAsFiles",
            "Data Sets as Files…",
            &["File", "Export"],
            "{dir, format?:psd|png|jpg|tif|webp|psb|… (a bare format name), extension?:\".psd\"|\".PSD\" (PSD only), dataSets?[names] (each must match before writing, exact name first then the first 255 characters), missingImage?:error|skip|stop, start?:n, naming?:\"{name}|{index}|{number}|{paddedNumber}|{document}\", compatibility?:{windows?:bool,macintosh?:bool,unix?:bool} (unix writes spaces in file names as hyphens)} → {files,count,warnings,skipped?,stopped?:{name,index,remaining,error}}: apply each data set and write it as a layered PSD (default) or in another `format`, as Save As writes that format; colliding filenames are rejected before writing (include {index} to disambiguate). Missing replacements error by default, or can be skipped or stop the batch; start resumes from its 0-based index without renumbering files",
            has_data_sets,
            |s, p| export_as_files(s, p)
        ),
        CommandSpec {
            id: "variables.list",
            label: "List Variables",
            menu: &[],
            shortcut: None,
            journal: false,
            params: "{} → {defs,dataSets,active}",
            enabled: has_doc,
            run: |s, _| list(s),
        },
    ]
}

#[cfg(test)]
mod edit_history_tests;
#[cfg(test)]
mod empty_text_value_tests;
#[cfg(test)]
mod export_file_name_chars_tests;
#[cfg(test)]
mod import_history_tests;
#[cfg(test)]
mod import_visibility_tests;
#[cfg(test)]
mod name_rules_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "variables_cmds/import_trim_tests.rs"]
mod import_trim_tests;

#[cfg(test)]
mod import_enabled_tests;

#[cfg(test)]
mod import_validation_tests;

#[cfg(test)]
mod import_tab_tests;

#[cfg(test)]
mod import_first_column_tests;

#[cfg(test)]
mod import_append_tests;

#[cfg(test)]
mod import_encoding_tests;

#[cfg(test)]
mod locked_text_layer_tests;

#[cfg(test)]
mod missing_file_tests;

#[cfg(test)]
mod layer_kind_rules_tests;

#[cfg(test)]
mod apply_history_name_tests;

#[cfg(test)]
mod smart_object_pixels_tests;

#[cfg(test)]
mod delete_layer_tests;
