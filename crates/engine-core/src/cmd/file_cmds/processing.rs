use std::cell::Cell;

use super::batch_run::{
    BatchInput, TreeNaming, batch_action, batch_inputs_tree, batch_keeps_step, batch_save_point, charge_script_step, process_document_copies, process_tree,
};
use super::open::import_opened;
use super::paths::{file_name, list_images, read_file, untitled_name};
use super::save::SaveOpts;
use super::{
    ColorMode, Document, EngineError, Layer, LayerContent, LayerId, Result, Session, Surface, Value, buffer_surface, flattened_checked, json, size_param,
    str_param,
};
use crate::actions_cmds::ActionsExt;
use photocraft_geom::Rect;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "image_processor_action_tests.rs"]
mod image_processor_action_tests;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "image_processor_empty_source_tests.rs"]
mod image_processor_empty_source_tests;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "image_processor_formats_tests.rs"]
mod image_processor_formats_tests;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "image_processor_tests.rs"]
mod image_processor_tests;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "image_processor_unique_names_tests.rs"]
mod image_processor_unique_names_tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "load_stack_name_tests.rs"]
mod load_stack_name_tests;

// ---------- Automate ----------

pub(super) fn fit_image(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let (w, h) = (d.doc.size.width as f64, d.doc.size.height as f64);
    let bw = size_param(p, "width").unwrap_or(w);
    let bh = size_param(p, "height").unwrap_or(h);
    let k = (bw / w).min(bh / h);
    if (k > 1.0 && p.get("dontEnlarge").and_then(Value::as_bool).unwrap_or(false)) || ((w * k).round() == w && (h * k).round() == h) {
        return Ok(json!({"width": w, "height": h, "changed": false}));
    }
    let (nw, nh) = ((w * k).round().max(1.0), (h * k).round().max(1.0));
    let resample = p.get("resample").and_then(Value::as_str).unwrap_or("bicubic");
    s.execute("image.imageSize", json!({"width": nw, "height": nh, "resample": resample}))?;
    Ok(json!({"width": nw, "height": nh, "changed": true}))
}

fn mode_name(m: ColorMode) -> &'static str {
    match m {
        ColorMode::Bitmap => "bitmap",
        ColorMode::Grayscale => "grayscale",
        ColorMode::Duotone => "duotone",
        ColorMode::Indexed => "indexed",
        ColorMode::Rgb => "rgb",
        ColorMode::Cmyk => "cmyk",
        ColorMode::Lab => "lab",
        ColorMode::Multichannel => "multichannel",
    }
}

pub(super) fn conditional_mode_change(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.automate.conditionalModeChange";
    let to = str_param(p, "to", cmd)?.to_ascii_lowercase();
    let to = match to.as_str() {
        "gray" | "grayscale" => "grayscale",
        "rgb" => "rgb",
        "cmyk" => "cmyk",
        "lab" => "lab",
        other => return Err(EngineError::BadParams { cmd: cmd.into(), msg: format!("unsupported target mode \"{other}\" (rgb, grayscale, cmyk, lab)") }),
    };
    let cur = mode_name(s.active().ok_or(EngineError::NoDocument)?.doc.mode);
    // One spelling per source mode, for the array and the single-string forms alike (#7042).
    let norm = |v: &str| {
        let v = v.to_ascii_lowercase();
        if v == "gray" { "grayscale".to_string() } else { v }
    };
    let from: Vec<String> = match p.get("from") {
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(norm).collect(),
        Some(Value::String(v)) => vec![norm(v)],
        _ => vec!["any".into()],
    };
    if cur == to || !(from.iter().any(|f| f == "any" || f == cur)) {
        return Ok(json!({"changed": false, "mode": cur}));
    }
    let converted = s.execute(&format!("image.mode.{to}"), json!({}))?;
    let mut reply = json!({"changed": true, "mode": to});
    // To Grayscale with one channel active keeps only that channel (#29064): say so.
    if let Some(name) = converted.get("extracted") {
        reply["extracted"] = name.clone();
    }
    Ok(reply)
}

/// One `[id, params]` / `{command, params}` / `{id, params}` step of an action.
pub(super) fn parse_steps(v: &Value) -> Result<Vec<(String, Value)>> {
    let bad = |m: &str| EngineError::BadParams { cmd: "file.automate.batch".into(), msg: m.into() };
    let arr = v.as_array().ok_or_else(|| bad("\"steps\" must be an array"))?;
    arr.iter()
        .map(|st| match st {
            Value::Array(a) if !a.is_empty() => {
                Ok((a[0].as_str().ok_or_else(|| bad("step id must be a string"))?.to_string(), a.get(1).cloned().unwrap_or(json!({}))))
            }
            Value::Object(o) => {
                let id = o.get("command").or_else(|| o.get("id")).and_then(Value::as_str).ok_or_else(|| bad("step needs \"command\""))?;
                Ok((id.to_string(), o.get("params").cloned().unwrap_or(json!({}))))
            }
            Value::String(id) => Ok((id.clone(), json!({}))),
            _ => Err(bad("each step is [id, params] or {\"command\", \"params\"}")),
        })
        .collect()
}

/// Resize and export folder inputs or copies of the current/all open documents.
/// An omitted `source` keeps the folder-input contract; document sources include unsaved
/// edits without modifying the original documents. Invalid parameters and missing documents
/// return an error, as does a folder source with no openable images. Processing failures and
/// output-name collisions appear in per-file errors.
pub(super) fn image_processor(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = IMAGE_PROCESSOR;
    if s.image_processor_raw_preview.is_some_and(|id| s.documents().iter().any(|state| state.doc.id == id)) {
        return Err(EngineError::Other("Finish the current RAW dialog before starting Image Processor.".into()));
    }
    super::batch_run::check_batch_depth(s, cmd)?;
    let raw = first_raw::options(p)?;
    let source = match p.get("source") {
        None | Some(Value::Null) => "folder",
        Some(Value::String(source)) if matches!(source.as_str(), "folder" | "current" | "open") => source.as_str(),
        _ => return Err(EngineError::BadParams { cmd: cmd.into(), msg: "source must be folder, current or open".into() }),
    };
    // Only a folder run develops RAW inputs from the chosen settings; the document sources never read them.
    if source != "folder" && raw.selected.is_some() {
        return Err(image_processor_param("rawSettings requires a folder source"));
    }
    let output = str_param(p, "output", cmd)?.to_string();
    let action = processor_action(s, p)?;
    if p.get("format").is_none() && ["jpeg", "psd", "tiff"].iter().any(|key| p.get(key).is_some()) {
        let result = image_processor_formats(s, p, source, &output, raw, action.as_ref());
        if let Some(action) = &action {
            action.hand_back(s);
        }
        return result;
    }
    let format = p.get("format").and_then(Value::as_str).unwrap_or("jpg");
    // The format becomes a filename extension, never a path supplied by a caller.
    if format.trim_start_matches('.').is_empty() || format.contains(['/', '\\']) || format.chars().any(char::is_control) {
        return Err(EngineError::BadParams { cmd: cmd.into(), msg: "format must be a filename extension".into() });
    }
    // TIFF results are `.tif` files that keep their layers, the composite on white without an
    // alpha channel (#13898), unless the call says otherwise.
    let tiff = matches!(format.trim_start_matches('.').to_ascii_lowercase().as_str(), "tif" | "tiff");
    let format = if tiff { "tif" } else { format };
    let mut params = p.clone();
    if tiff {
        for (key, default) in [("tiffLayers", true), ("tiffTransparency", false)] {
            // An absent key and a null one both mean "not given" (`tiff_bool_param` reads null as unset).
            if p.get(key).is_none_or(Value::is_null) {
                params[key] = json!(default);
            }
        }
    }
    let p = &params;
    let fit = match (size_param(p, "width"), size_param(p, "height")) {
        (None, None) => None,
        (w, h) => Some(json!({"width": w.unwrap_or(1e9), "height": h.unwrap_or(1e9), "dontEnlarge": true})),
    };
    let to_srgb = p.get("convertToSrgb").and_then(Value::as_bool).unwrap_or(false);
    let save = SaveOpts::from_params(s, p, cmd)?.or_quality(8.0);
    let folder_inputs = if source == "folder" { Some(image_processor_folder_inputs(p, &output)?) } else { None };
    let flat_format = flattens_for(format);
    let process = |scratch: &mut Session, out: &str| {
        // TIFF results are `.tif` now, so a `.tif` source in the output folder is a name collision: refuse it,
        // as the multi-format path does, rather than write the result over the source.
        if tiff
            && let Some(inputs) = &folder_inputs
            && super::paths::is_file(out)
            && inputs.iter().any(|input| super::paths::same_file(&input.path, out))
        {
            return Err(EngineError::Other(format!("output would replace a source file: {out}")));
        }
        run_processor_action(scratch, action.as_ref(), flat_format)?;
        if to_srgb && scratch.active().is_some_and(|d| d.doc.mode != ColorMode::Rgb) {
            scratch.execute("image.mode.rgb", json!({}))?;
        }
        if let Some(fp) = &fit {
            fit_image(scratch, fp)?;
        }
        Ok(false)
    };
    let r = if let Some(inputs) = &folder_inputs {
        if let Some(request) = first_raw::request(&raw, inputs)? {
            return Ok(request);
        }
        let opened = Cell::new(false);
        let result = process_image_processor_folder(FolderSource { session: s, raw: raw.selected.as_ref() }, inputs, &output, format, save, &opened, &process);
        if let Some(action) = &action {
            action.hand_back(s);
        }
        require_opened_source(&opened)?;
        result
    } else {
        let documents = if source == "current" { vec![s.active().ok_or(EngineError::NoDocument)?] } else { s.documents().iter().map(|st| &**st).collect() };
        if documents.is_empty() {
            return Err(EngineError::NoDocument);
        }
        process_document_copies(s, &documents, &output, format, save, &process)
    };
    if let Some(action) = &action {
        action.hand_back(s);
    }
    Ok(r)
}

impl Session {
    /// Reserve the actual first-RAW preview for its owning UI continuation. Scratch sessions
    /// start without this marker; it is view state, not a preference or document edit.
    pub fn hold_image_processor_raw_preview(&mut self, document: photocraft_doc::DocId) {
        self.image_processor_raw_preview = Some(document);
    }

    /// A persisted document id alone is not ownership: closing the preview releases it,
    /// even when a saved copy with the same id is opened later.
    pub fn owns_image_processor_raw_preview(&self, document: photocraft_doc::DocId) -> bool {
        self.image_processor_raw_preview == Some(document) && self.documents().iter().any(|state| state.doc.id == document)
    }

    /// Take only this continuation's live ownership before destructive UI cleanup.
    /// Always clear its marker, including when `close` already removed the document.
    pub fn release_image_processor_raw_preview(&mut self, document: photocraft_doc::DocId) -> bool {
        let owned = self.owns_image_processor_raw_preview(document);
        if self.image_processor_raw_preview == Some(document) {
            self.image_processor_raw_preview = None;
        }
        owned
    }
}

const IMAGE_PROCESSOR: &str = "file.scripts.imageProcessor";
const IMAGE_PROCESSOR_NO_FORMAT: &str = "You must save to at least one file type.";
const IMAGE_PROCESSOR_NO_SOURCE: &str = "There were no source files that could be opened by PhotoCraft.";

fn image_processor_folder_inputs(p: &Value, output: &str) -> Result<Vec<BatchInput>> {
    if p.get("input").or_else(|| p.get("files")).and_then(Value::as_str) == Some("") {
        // Treat the empty dialog field as an empty file list while retaining normal validation.
        let mut params = p.clone();
        params["input"] = json!([]);
        return batch_inputs_tree(&params, IMAGE_PROCESSOR, output);
    }
    batch_inputs_tree(p, IMAGE_PROCESSOR, output)
}

/// The runner calls `process` only after it opens an input. Export and processing failures
/// still belong in the per-file report, even when none of the opened inputs could be saved.
#[path = "image_processor_first_raw.rs"]
mod first_raw;

struct FolderSource<'a> {
    session: &'a Session,
    raw: Option<&'a first_raw::Settings>,
}

fn process_image_processor_folder(
    source: FolderSource<'_>,
    inputs: &[BatchInput],
    output: &str,
    format: &str,
    save: SaveOpts,
    opened: &Cell<bool>,
    process: &dyn Fn(&mut Session, &str) -> Result<bool>,
) -> Value {
    let process = |scratch: &mut Session, out: &str| {
        opened.set(true);
        process(scratch, out)
    };
    if let Some(selected) = source.raw {
        let prepare = |scratch: &mut Session, path: &str| first_raw::prepare(scratch, source.session, selected, path);
        super::batch_run::process_tree_prepared(source.session, inputs, output, (format, save, TreeNaming::Unique), Some(&prepare), &process)
    } else {
        process_tree(source.session, inputs, output, format, save, TreeNaming::Unique, &process)
    }
}

fn require_opened_source(opened: &Cell<bool>) -> Result<()> {
    if opened.get() { Ok(()) } else { Err(EngineError::Other(IMAGE_PROCESSOR_NO_SOURCE.into())) }
}

fn image_processor_param(message: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: IMAGE_PROCESSOR.into(), msg: message.into() }
}

struct ProcessorFormat {
    extension: &'static str,
    save: SaveOpts,
    fit: Option<Value>,
    srgb: bool,
}

fn processor_bool(options: &Value, key: &str, default: bool) -> Result<bool> {
    match options.get(key) {
        None => Ok(default),
        Some(value) => value.as_bool().ok_or_else(|| image_processor_param(format!("{key} must be true or false"))),
    }
}

fn processor_number(options: &Value, key: &str, default: f64, max: f64) -> Result<f64> {
    match options.get(key) {
        None => Ok(default),
        Some(value) => {
            value.as_f64().filter(|n| (1.0..=max).contains(n)).ok_or_else(|| image_processor_param(format!("{key} must be a number from 1 to {max}")))
        }
    }
}

fn processor_format(s: &Session, key: &str, extension: &'static str, options: &Value) -> Result<Option<ProcessorFormat>> {
    if options.is_null() || options == &Value::Bool(false) {
        return Ok(None);
    }
    if !options.is_object() {
        return Err(image_processor_param(format!("{key} must be an object or false")));
    }
    if !processor_bool(options, "enabled", true)? {
        return Ok(None);
    }
    let fit = if processor_bool(options, "resize", false)? {
        let width = processor_number(options, "width", 1.0, 30_000.0)?;
        let height = processor_number(options, "height", 1.0, 30_000.0)?;
        Some(json!({"width": width, "height": height, "dontEnlarge": true}))
    } else {
        None
    };
    let (params, srgb) = match key {
        "jpeg" => (json!({"quality": processor_number(options, "quality", 5.0, 12.0)?}), processor_bool(options, "convertToSrgb", false)?),
        "psd" => (json!({"maximizeCompatibility": processor_bool(options, "maximizeCompatibility", true)?}), false),
        _ => {
            let compression = if processor_bool(options, "lzw", false)? { "lzw" } else { "none" };
            // The composite on white, without an alpha channel, as the reference writes it (#13898).
            (json!({"tiffLayers": true, "tiffTransparency": false, "tiffCompression": compression}), false)
        }
    };
    let save = SaveOpts::from_params(s, &params, IMAGE_PROCESSOR)?;
    Ok(Some(ProcessorFormat { extension, save, fit, srgb }))
}

/// The action of Run Action, resolved on the calling session before any file is touched, with the action
/// library its steps may call.
struct ProcessorAction {
    steps: Vec<(String, Value)>,
    library: crate::actions_cmds::ActionState,
    /// The gate an action automation wrote keeps when the user plays it ([`crate::actions_cmds::kept_gate`]).
    gate: Option<fn(&str, &Value) -> Result<()>>,
    /// The recording state each working copy starts with: the enclosing session's depth, playback stack (with this
    /// action's name) and shared step budget, so an action that runs the Image Processor with itself is refused.
    recording: crate::ActionRecording,
    /// Steps charged to the playback tree so far, across every image and format of the run.
    spent: Cell<u64>,
    /// Steps charged to the enclosing script so far, across every image and format of the run.
    script_spent: Cell<u64>,
    /// The caller's automation gate, which an action automation wrote keeps for the actions it calls.
    automation_gate: Option<fn(&str, &Value) -> Result<()>>,
    /// The caller's package folder name ([`Session::package_folder_name`]), so a Package step names
    /// its folder as when the action is played (#13098).
    package_folder_name: Option<crate::PackageFolderName>,
    /// Whether the run is inside a played action, a batch or another processor: it hands its charges back.
    nested: bool,
}

impl ProcessorAction {
    /// Hands the steps the run charged back to the calling session, as Batch does, so the budget of the action or
    /// script it is inside covers the work of every image.
    fn hand_back(&self, s: &mut Session) {
        if self.nested {
            s.recording.playback_steps = self.spent.get();
        }
        s.recording.script_steps = self.script_spent.get();
    }
}

/// `"action"` (a name or an index) and `"set"`, resolved as Batch resolves them. Without `"action"` nothing runs.
/// A missing action or set, or a step naming a command that does not exist, is a parameter error. Save steps are
/// left out when played: the Image Processor writes the files itself, as Batch does for a recorded Save. A Save inside
/// a smart object's contents document is not one: it commits the contents.
fn processor_action(s: &Session, p: &Value) -> Result<Option<ProcessorAction>> {
    if p.get("action").is_none_or(Value::is_null) {
        return Ok(None);
    }
    let rebrand = |error: EngineError| match error {
        EngineError::BadParams { msg, .. } => image_processor_param(msg),
        other => other,
    };
    let index = batch_action(s.actions().playable().actions(), p).map_err(rebrand)?;
    let (_, action, _) = crate::actions_cmds::playback_plan(s, &json!({"action": index})).map_err(rebrand)?;
    let nested = s.recording.playing > 0 || s.recording.batch_depth > 0;
    let mut playback_stack = s.recording.playback_stack.clone();
    playback_stack.push(crate::actions_record::PlaybackFrame::of(index, &action));
    let recording = crate::ActionRecording {
        playing: s.recording.playing.saturating_add(1),
        playback_stack,
        script_depth: s.recording.script_depth,
        script_steps: s.recording.script_steps,
        budget_shared: nested,
        batch_depth: s.recording.batch_depth.saturating_add(1),
        ..Default::default()
    };
    let spent = Cell::new(if nested { s.recording.playback_steps } else { 0 });
    let steps: Vec<(String, Value)> = action
        .enabled_steps()
        .map(|(_, step)| (step.command.clone(), step.params.clone()))
        // A plain Save stays: inside a smart object's contents it commits them, and elsewhere it is skipped when played.
        .filter(|(id, _)| batch_keeps_step(id) && id != "file.export.quickExport" && (id == "file.save" || !batch_save_point(id)))
        .collect();
    if let Some((id, _)) = steps.iter().find(|(id, _)| !batch_save_point(id) && crate::commands::find(id).is_none()) {
        return Err(image_processor_param(format!("unknown command `{id}` in the action")));
    }
    let library = crate::actions_cmds::ActionState { list: s.actions().list.clone(), called: s.actions().called.clone(), ..Default::default() };
    let gate = crate::actions_cmds::kept_gate(s, &action);
    Ok(Some(ProcessorAction {
        steps,
        library,
        gate,
        recording,
        spent,
        script_spent: Cell::new(s.recording.script_steps),
        automation_gate: s.automation_gate,
        package_folder_name: s.package_folder_name.clone(),
        nested,
    }))
}

/// Formats that hold one layer: the action sees the flattened image, as the saved file will be.
fn flattens_for(extension: &str) -> bool {
    matches!(extension.trim_start_matches('.').to_ascii_lowercase().as_str(), "jpg" | "jpeg")
}

/// Plays the action's steps on one image's working copy, before it is resized, converted and saved. A failed step
/// fails that image, not the run.
fn run_processor_action(scratch: &mut Session, action: Option<&ProcessorAction>, flatten: bool) -> Result<()> {
    let Some(action) = action else { return Ok(()) };
    // One root layer is not a flattened image unless it is the Background: an action may select `Background` by name.
    let flat = scratch.active().is_some_and(|state| state.doc.layers.len() == 1 && state.doc.background().is_some_and(|b| b.id == state.doc.layers[0].id));
    if flatten && !flat {
        scratch.execute("layer.flattenImage", json!({}))?;
    }
    *scratch.actions_mut() =
        crate::actions_cmds::ActionState { list: action.library.list.clone(), called: action.library.called.clone(), ..Default::default() };
    // The working copy carries the enclosing session's nesting, so a step that runs the Image Processor, a batch or
    // another action sees the depth, the playback stack and the step budget it is inside. Every image charges its
    // steps (at least one) to the shared budget.
    let charged = action.spent.get().saturating_add(action.steps.len().max(1) as u64);
    if charged > crate::actions_cmds::MAX_PLAYBACK_STEPS {
        return Err(EngineError::BatchLimit(format!("invalid parameters for `{IMAGE_PROCESSOR}`: this run would exceed the action playback step limit")));
    }
    action.spent.set(charged);
    scratch.recording = action.recording.clone();
    scratch.recording.playback_steps = charged;
    scratch.recording.script_steps = action.script_spent.get();
    // An action automation wrote, called from this one, keeps the gate the caller's session holds.
    scratch.automation_gate = action.automation_gate;
    scratch.package_folder_name = action.package_folder_name.clone();
    // The steps, and the actions they call, run under the gate of the caller or, with none, the one the action keeps.
    let caller_gate = scratch.authorize;
    scratch.authorize = caller_gate.or(action.gate);
    // The Image Processor writes the files itself: a Save step of a called action is left out as well.
    scratch.recording.skip_saves = true;
    let played = (|| {
        for (id, params) in &action.steps {
            // Every step of the action is a step of the enclosing script, as in Batch: an image fails once it is spent.
            charge_script_step(scratch)?;
            // A Save in a smart object's contents document commits the contents, as in a played action; any other
            // Save is the processor's to make.
            let contents = crate::actions_cmds::saves_smart_contents(scratch, id);
            if batch_save_point(id) && !contents {
                continue;
            }
            let params = crate::actions_cmds::playback_params(scratch, id, params)?;
            if let Some(gate) = scratch.authorize {
                gate(id, &params)?;
            }
            // A step Photoshop plays as a silent no-op (Deselect with nothing selected) is one here too.
            if crate::actions_cmds::noop_step(scratch, id, &params) {
                continue;
            }
            let result = if contents { scratch.execute(crate::actions_cmds::SAVE_CONTENTS, json!({}))? } else { scratch.execute(id, params)? };
            if let Some(limit) = crate::actions_cmds::limit_stop(&result) {
                return Err(EngineError::BatchLimit(limit));
            }
            if let Some(error) = crate::actions_cmds::nested_failure(id, &result) {
                return Err(EngineError::Other(error));
            }
        }
        Ok(())
    })();
    scratch.recording.skip_saves = false;
    action.spent.set(scratch.recording.playback_steps);
    action.script_spent.set(scratch.recording.script_steps);
    scratch.authorize = caller_gate;
    played
}

enum ProcessorInputs<'a> {
    Folder(Vec<BatchInput>, Option<&'a first_raw::Settings>),
    Documents(Vec<&'a crate::DocState>),
}

fn image_processor_formats(s: &Session, p: &Value, source: &str, output: &str, raw: first_raw::Options, action: Option<&ProcessorAction>) -> Result<Value> {
    // Resolve all settings and collect inputs before a format can write any files.
    let mut formats = Vec::new();
    for (key, extension) in [("jpeg", "jpg"), ("psd", "psd"), ("tiff", "tif")] {
        if let Some(options) = p.get(key)
            && let Some(format) = processor_format(s, key, extension, options)?
        {
            formats.push(format);
        }
    }
    if formats.is_empty() {
        return Err(image_processor_param(IMAGE_PROCESSOR_NO_FORMAT));
    }
    let inputs = match source {
        "folder" => {
            let inputs = image_processor_folder_inputs(p, output)?;
            if let Some(request) = first_raw::request(&raw, &inputs)? {
                return Ok(request);
            }
            ProcessorInputs::Folder(inputs, raw.selected.as_ref())
        }
        "current" => ProcessorInputs::Documents(vec![s.active().ok_or(EngineError::NoDocument)?]),
        _ if s.documents().is_empty() => return Err(EngineError::NoDocument),
        _ => ProcessorInputs::Documents(s.documents().iter().map(|st| &**st).collect()),
    };
    run_processor_formats_with(s, &inputs, output, formats, action)
}

#[cfg(test)]
fn run_processor_formats(s: &Session, inputs: &ProcessorInputs<'_>, output: &str, formats: impl IntoIterator<Item = ProcessorFormat>) -> Result<Value> {
    run_processor_formats_with(s, inputs, output, formats, None)
}

fn run_processor_formats_with(
    s: &Session,
    inputs: &ProcessorInputs<'_>,
    output: &str,
    formats: impl IntoIterator<Item = ProcessorFormat>,
    action: Option<&ProcessorAction>,
) -> Result<Value> {
    let mut files = Vec::new();
    let mut errors = Vec::new();
    let mut notices = Vec::new();
    let mut seen_notices = std::collections::HashSet::new();
    let opened = Cell::new(false);
    for format in formats {
        // The existing runners prepare fresh scratch documents for each output.
        let process = |scratch: &mut Session, out: &str| {
            if let ProcessorInputs::Folder(inputs, _) = inputs
                && super::paths::is_file(out)
                && inputs.iter().any(|input| super::paths::same_file(&input.path, out))
            {
                return Err(EngineError::Other(format!("output would replace a source file: {out}")));
            }
            run_processor_action(scratch, action, flattens_for(format.extension))?;
            if let Some(fit) = &format.fit {
                fit_image(scratch, fit)?;
            }
            if format.srgb {
                // Convert to Profile refuses a Bitmap document (#15924), so it goes to RGB first.
                if scratch.active().is_some_and(|d| d.doc.mode == ColorMode::Bitmap) {
                    scratch.execute("image.mode.rgb", json!({}))?;
                }
                scratch.execute("edit.convertToProfile", json!({"profile": "srgb", "flatten": true}))?;
            }
            Ok(false)
        };
        let mut result = match inputs {
            ProcessorInputs::Folder(inputs, raw) => {
                process_image_processor_folder(FolderSource { session: s, raw: *raw }, inputs, output, format.extension, format.save, &opened, &process)
            }
            ProcessorInputs::Documents(documents) => process_document_copies(s, documents, output, format.extension, format.save, &process),
        };
        if let Some(Value::Array(written)) = result.get_mut("files").map(Value::take) {
            files.extend(written);
        }
        if let Some(Value::Array(opened)) = result.get_mut("notices").map(Value::take) {
            // Each format opens the same inputs again. Keep distinct diagnostics in first-seen order.
            notices.extend(opened.into_iter().filter(|notice| seen_notices.insert(notice.clone())));
        }
        if let Some(Value::Array(failed)) = result.get_mut("errors").map(Value::take) {
            errors.extend(failed.into_iter().map(|mut failure| {
                failure["format"] = json!(format.extension);
                if let Some(Value::String(message)) = failure.get_mut("error") {
                    *message = format!("{}: {message}", format.extension);
                }
                failure
            }));
        }
    }
    if matches!(inputs, ProcessorInputs::Folder(..)) {
        require_opened_source(&opened)?;
    }
    let mut result = json!({"files": files, "errors": errors});
    if !notices.is_empty() {
        result["notices"] = json!(notices);
    }
    Ok(result)
}

/// Auto-Align's `reference` for a stack of `n` files whose first file is the layer `first`: two files leave the choice
/// to Auto-Align (its default, the bottom layer, is the reference the application was measured to use, #13995); three
/// or more are not measured and keep today's reference, the first file.
pub(super) fn align_reference(first: Option<LayerId>, n: usize) -> Value {
    first.filter(|_| n > 2).map_or(Value::Null, |id| json!(id.0))
}

pub(super) fn load_files_into_stack(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.scripts.loadFilesIntoStack";
    let paths: Vec<String> = match p.get("paths").or_else(|| p.get("input")) {
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        Some(Value::String(dir)) => list_images(dir)?,
        _ => return Err(EngineError::BadParams { cmd: cmd.into(), msg: "missing \"paths\"".into() }),
    };
    if paths.is_empty() {
        return Err(EngineError::BadParams { cmd: cmd.into(), msg: "no files to load".into() });
    }
    let mut docs = Vec::new();
    for path in &paths {
        let bytes = read_file(path)?;
        docs.push((file_name(path), import_opened(s, &file_name(path), &bytes)?));
    }
    // The last file is the bottom layer and gives the stack its mode, depth, resolution and
    // profile, as the reference's Load Layers does (#13995).
    let Some((_, base)) = docs.last() else { return Err(EngineError::BadParams { cmd: cmd.into(), msg: "no files to load".into() }) };
    let w = docs.iter().map(|(_, d)| d.size.width).max().unwrap_or(1);
    let h = docs.iter().map(|(_, d)| d.size.height).max().unwrap_or(1);
    // A new unsaved "Untitled-N" document, like Photoshop's Load Layers, not one named after a file.
    let doc_name = untitled_name("Untitled", |n| s.documents().iter().any(|d| d.doc.name == n) || s.held_open_named(n));
    // A 16-bit file raises an 8-bit stack to 16 bits/channel, as the reference does (#13997); a
    // 32-bit file doesn't, and a 16- or 32-bit base keeps its depth.
    let raise = base.depth == photocraft_color::SampleType::U8 && docs.iter().any(|(_, d)| d.depth == photocraft_color::SampleType::U16);
    let depth = if raise { photocraft_color::SampleType::U16 } else { base.depth };
    let mut stack = Document::new(doc_name, photocraft_doc::Size::new(w, h), base.mode, depth);
    stack.resolution_dpi = base.resolution_dpi;
    stack.icc_profile = base.icc_profile.clone();
    // Keep the bottom source's photographic metadata with its other document settings (#26330).
    // The stack has its own layers and pixels, so PSD passthrough resources and cached composites
    // from the source do not belong to it.
    stack.metadata.exif = base.metadata.exif.clone();
    stack.metadata.xmp = base.metadata.xmp.clone();
    stack.metadata.text = base.metadata.text.clone();
    let fmt = stack.pixel_format();
    // The first file on top, the last at the bottom (layers are stored bottom first).
    let mut first = None;
    for (i, (name, d)) in docs.iter().enumerate().rev() {
        let layer = Layer::new(name.clone(), LayerContent::Raster(flattened_checked(d, fmt, cmd)?));
        if i == 0 {
            first = Some(layer.id);
        }
        stack.layers.push(layer);
    }
    let n = stack.layers.len();
    let smart = p.get("createSmartObject").and_then(Value::as_bool).unwrap_or(false);
    // "Attempt to Automatically Align Source Images": Auto-Align Layers on the loaded layers, before
    // they go into the smart object.
    let align = p.get("align").and_then(Value::as_bool).unwrap_or(false) && n > 1;
    if smart && !align {
        // "Create Smart Object after Loading Layers": the layers go inside one smart object, ready
        // for Layer › Smart Objects › Stack Mode. Like Photoshop, they sit at the top level of the
        // contents, with no wrapper group.
        let layers = std::mem::take(&mut *stack.layers);
        let smart = crate::smart_cmds::layers_to_smart(&stack, &top_layer_name(&layers), layers)?;
        stack.layers = vec![smart].into();
    }
    let i = s.add_unsaved_document(stack);
    if align {
        s.execute("select.allLayers", json!({}))?;
        // Two files: the bottom layer, now the last file, is the reference (measured, #13995). Three or more
        // files are not measured and keep today's reference, the first file (it used to be the bottom layer).
        let reference = align_reference(first, n);
        s.execute("edit.autoAlignLayers", json!({"projection": "auto", "reference": reference}))?;
        // The canvas grows to the union of the aligned layers, as the reference's does (#13999):
        // no aligned layer is cut off, and the new area is transparent. Nothing moved, no change.
        s.execute("image.revealAll", json!({}))?;
        if smart {
            s.edit("Convert to Smart Object", |doc, active| {
                let layers = std::mem::take(&mut *doc.layers);
                let smart = crate::smart_cmds::layers_to_smart(doc, &top_layer_name(&layers), layers)?;
                *active = Some(smart.id);
                doc.layers = vec![smart].into();
                Ok(())
            })?;
            if let Some(st) = s.active_mut() {
                *st.selection_mut() = st.active_layer.into_iter().collect();
            }
        }
    }
    Ok(json!({"document": i, "layers": n}))
}

/// The smart object of Load Files into Stack (Create Smart Object) is named exactly like the top
/// layer inside it, extension included, as the reference names it (#13998); its contents take
/// the same text (`<name>.pcraft`).
fn top_layer_name(layers: &[Layer]) -> String {
    layers.last().map(|l| l.name.clone()).unwrap_or_default()
}

// ---------- Scripts: flatten effects / masks ----------

fn has_live_effects(l: &Layer) -> bool {
    l.effects.enabled && l.effects.items.iter().any(|e| e.enabled())
}

/// The area [`bake`] renders for a layer whose pixels are `content`: the union of the canvas and
/// the content, so off-canvas pixels survive, and 256 px more on every side when effects are kept.
fn bake_area(canvas: Rect, content: Option<&Surface>, keep_effects: bool) -> Rect {
    let area = content.map_or(canvas, |s| s.content_bounds().union(&canvas));
    if keep_effects { area.inflate(256) } else { area }
}

/// An error when `area` is past the compositor's render limit, which would give an empty render.
fn check_bake_area(area: Rect, name: &str) -> Result<()> {
    if u64::from(area.width()) * u64::from(area.height()) > photocraft_compose::MAX_RENDER_PIXELS {
        return Err(EngineError::Other(format!(
            "\"{name}\" cannot be flattened: rendering it needs {} x {} px, over the limit of {} pixels",
            area.width(),
            area.height(),
            photocraft_compose::MAX_RENDER_PIXELS
        )));
    }
    Ok(())
}

/// Every pixel surface of `l` that [`bake`] renders: its content and, for a video layer, each frame
/// of the altered and the original stack.
fn check_bake_areas(doc: &Document, l: &Layer, keep_effects: bool) -> Result<()> {
    let canvas = doc.bounds();
    check_bake_area(bake_area(canvas, l.surface(), keep_effects), &l.name)?;
    if let Some(v) = &l.video {
        for f in v.frames.iter().chain(v.original_frames.iter().flatten()) {
            check_bake_area(bake_area(canvas, Some(f), keep_effects), &l.name)?;
        }
    }
    Ok(())
}

/// The layer of `doc` rendered alone (keeping what `keep` says) with the document's Global Light,
/// patterns and canvas, as a surface in the document's format. With `apply_mask` off the layer's
/// pixel and vector masks are left out of the render, so a caller that keeps them live on the
/// baked raster does not mask the pixels twice. An error when the render area is past the
/// compositor's limit (it would give an empty surface).
fn bake(doc: &Document, l: &Layer, keep_effects: bool, apply_mask: bool) -> Result<Surface> {
    let canvas = doc.bounds();
    let mut tmp = l.clone();
    tmp.blend = photocraft_color::BlendMode::Normal;
    tmp.visible = true;
    tmp.clipped = false;
    if !keep_effects {
        // Flatten All Masks leaves both opacities on the layer. Flatten All Layer
        // Effects renders them into the pixels, including opacity on the stroke.
        tmp.opacity = 1.0;
        tmp.effects.items.clear();
        tmp.fill_opacity = 1.0;
    }
    if !apply_mask {
        tmp.mask = None;
        tmp.vector_mask = None;
    }
    // Render over the union of the canvas and the content so off-canvas pixels survive.
    let area = bake_area(canvas, l.surface(), keep_effects);
    check_bake_area(area, &l.name)?;
    Ok(buffer_surface(&photocraft_compose::render_layer_in(doc, &tmp, area), doc.pixel_format()))
}

/// The frames of a video layer's altered and original stacks, each baked like the layer's content
/// (the layer's shared opacity and blend mode are reset afterwards, so every frame that can be
/// shown must hold them).
type BakedFrames = (Vec<Surface>, Option<Vec<Surface>>);

fn bake_frames(doc: &Document, l: &Layer, keep_effects: bool, apply_mask: bool) -> Result<Option<BakedFrames>> {
    let Some(v) = &l.video else { return Ok(None) };
    let mut frame_layer = l.clone();
    frame_layer.video = None;
    let mut bake_all = |frames: &[Surface]| -> Result<Vec<Surface>> {
        frames
            .iter()
            .map(|f| {
                frame_layer.content = LayerContent::Raster(f.clone());
                bake(doc, &frame_layer, keep_effects, apply_mask)
            })
            .collect()
    };
    let frames = bake_all(&v.frames)?;
    let original = v.original_frames.as_deref().map(&mut bake_all).transpose()?;
    Ok(Some((frames, original)))
}

fn walk_ids(doc: &Document) -> Vec<LayerId> {
    doc.walk().into_iter().map(|(_, _, l)| l.id).collect()
}

pub(super) fn flatten_all_effects(s: &mut Session) -> Result<Value> {
    let (mut n, mut skipped) = (0, 0);
    s.edit("Flatten All Layer Effects", |doc, _| {
        // Paint on a video layer's displayed content is not in its frame yet.
        crate::video_cmds::store(doc);
        let mut layers = Vec::new();
        for id in walk_ids(doc) {
            let Some(l) = doc.layer(id) else { continue };
            if !has_live_effects(l) || matches!(l.content, LayerContent::Group(_) | LayerContent::Adjustment(_)) {
                continue;
            }
            // The baked effects would widen the shape that the layers above are clipped to (#30004).
            if crate::clip_group::clipped_to(doc, id).iter().any(|&clipped| doc.layer(clipped).is_some_and(|l| l.visible)) {
                skipped += 1;
                continue;
            }
            // A knockout depends on the backdrop and on the layer's opacity, which an isolated render
            // cannot hold: resetting them would change the composite, so the layer stays as it is.
            if l.advanced.knockout != photocraft_doc::Knockout::None && (l.opacity < 1.0 || l.blend != photocraft_color::BlendMode::Normal) {
                skipped += 1;
                continue;
            }
            // Refuse before anything is replaced when a render would be past the compositor's limit.
            check_bake_areas(doc, l, true)?;
            layers.push(id);
        }
        let mut video = false;
        for id in layers {
            let Some(l) = doc.layer(id) else { continue };
            // The pixel and vector masks stay on the layer (baking must not destroy them), so the
            // pixels are baked without them and each mask then applies once to the baked raster.
            let frames = bake_frames(doc, l, true, false)?;
            // A video layer's content is the baked frame at the playhead, set by the sync below.
            let px = if frames.is_some() { None } else { Some(bake(doc, l, true, false)?) };
            let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
            if let Some(px) = px {
                l.content = LayerContent::Raster(px);
            }
            if let (Some(v), Some((frames, original))) = (&mut l.video, frames) {
                v.frames = frames;
                v.original_frames = original;
                video = true;
            }
            // The bake holds only the shown pixels; another variation would undo it.
            l.generative = None;
            l.effects = Default::default();
            // The opacity and the blend mode are in the pixels now.
            l.blend = photocraft_color::BlendMode::Normal;
            l.opacity = 1.0;
            l.fill_opacity = 1.0;
            l.fill_cache = None;
            l.psd_blocks.retain(|(k, _)| !matches!(k, b"TySh" | b"SoLd" | b"PlLd" | b"SoLE" | b"vmsk" | b"vsms" | b"vogk" | b"vscg" | b"vstk"));
            n += 1;
        }
        if video {
            // The layer shows the baked frame at the playhead (or the original, or nothing before its clip).
            crate::video_cmds::sync(doc);
        }
        Ok(())
    })?;
    Ok(json!({"flattened": n, "skipped": skipped}))
}

pub(super) fn flatten_all_masks(s: &mut Session) -> Result<Value> {
    let (mut n, mut skipped) = (0, 0);
    s.edit("Flatten All Masks", |doc, _| {
        let mut layers = Vec::new();
        for id in walk_ids(doc) {
            let Some(l) = doc.layer(id) else { continue };
            let masked = l.mask.as_ref().is_some_and(|m| m.enabled) || l.vector_mask.is_some();
            if !masked {
                continue;
            }
            if !matches!(l.content, LayerContent::Raster(_)) {
                // Masks on groups, adjustment, type, shape and smart layers have no pixels to
                // fold into; Photoshop's script leaves them too.
                skipped += 1;
                continue;
            }
            // Refuse before anything is replaced when the render would be past the compositor's limit.
            check_bake_area(bake_area(doc.bounds(), l.surface(), false), &l.name)?;
            layers.push(id);
        }
        for id in layers {
            let Some(l) = doc.layer(id) else { continue };
            let px = bake(doc, l, false, true)?;
            let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
            l.content = LayerContent::Raster(px);
            l.generative = None;
            l.mask = None;
            l.vector_mask = None;
            l.psd_blocks.retain(|(k, _)| !matches!(k, b"vmsk" | b"vsms"));
            n += 1;
        }
        Ok(())
    })?;
    Ok(json!({"flattened": n, "skipped": skipped}))
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "image_processor_open_first_tests.rs"]
mod image_processor_open_first_tests;
