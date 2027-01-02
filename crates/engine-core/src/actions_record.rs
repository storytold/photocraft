//! Document-independent recording (#219).
//!
//! The journal is what Actions record, so an entry must mean the same thing on another document.
//! The UI names the layer it clicked by id (`"layer": 7`); ids are per document, so a step kept
//! that way replays only on the document it came from. Before an entry is journaled:
//!
//! - a `layer` that was the active (and only selected) layer when the command ran is dropped:
//!   the step acts on the active layer, as Photoshop's "current layer" does;
//! - any other `layer` id becomes the layer's name when the name is unique in the document, and
//!   `layer.select` always does (selecting is choosing a layer by name, as Photoshop records
//!   it); an ambiguous name keeps the id, which still replays on the recording document;
//! - each id in the `layers` of an Artboard edit becomes the name, with its `occurrence`
//!   when several artboards share it;
//! - a mask drop's destination (`layer.layerMask.moveTo`'s `to`) becomes the layer's name, with
//!   `toOccurrence` when several layers share it;
//! - a Calculations source or mask in the active document drops its tab index; its layer id becomes
//!   `{"active": true}` for the active layer, otherwise the layer's name where that is unique;
//! - the Type tool's keystrokes fold into the `type.create` that made the layer. On an existing
//!   layer, each replacement stays separate so replay keeps style runs between edited spans.
//!
//! Ids are still accepted everywhere; only what the journal keeps changes.

use std::sync::Arc;

use photocraft_doc::{DocId, Document, LayerContent, LayerId};
use serde_json::{Value, json};

use crate::Session;
use crate::color_cmds::ColorExt;

/// One action on [`ActionRecording::playback_stack`]: its name, and its row (index in the playable
/// list and set) where known, so an action calling another of the same name (another set's, or
/// another row of its own set) is not taken for a loop (#26172).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaybackFrame {
    /// The action's name (the playback's history label comes from the outermost one).
    pub name: String,
    /// The index in [`ActionState::playable`](crate::actions_cmds::ActionState::playable) and the set.
    pub row: Option<(usize, Option<String>)>,
}

impl PlaybackFrame {
    /// The frame of the action at `index` of the playable list.
    pub fn of(index: usize, action: &craft::automation::actions::Action) -> Self {
        Self { name: action.name.clone(), row: Some((index, action.set.clone())) }
    }

    /// Whether `self` and `other` are the same action: the same row of the same name, or the same
    /// name where either row is unknown.
    pub fn same(&self, other: &PlaybackFrame) -> bool {
        self.name == other.name && (self.row.is_none() || other.row.is_none() || self.row == other.row)
    }
}

impl From<&str> for PlaybackFrame {
    fn from(name: &str) -> Self {
        Self { name: name.to_owned(), row: None }
    }
}

impl From<String> for PlaybackFrame {
    fn from(name: String) -> Self {
        Self { name, row: None }
    }
}

impl PartialEq<&str> for PlaybackFrame {
    fn eq(&self, other: &&str) -> bool {
        self.name == *other
    }
}

/// Action recording and playback state ([`Session::recording`]): what the pipeline reads to
/// journal steps into a recording, and the depth and step counters that bound playback, batches
/// and scripts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ActionRecording {
    /// Journal length when recording started, and the action index being recorded into.
    pub target: Option<(usize, usize)>,
    /// Journal length at `actions.record`. `target`'s start moves past it each time the recording takes what it has so
    /// far into the action.
    pub began: usize,
    /// Painting-tool strokes are recorded only when the user enables them for this session.
    pub record_tools: bool,
    /// Bumped by each `actions.record`, so a background job knows whether the recording it was
    /// started in is still the one running when its result lands.
    pub take: u64,
    /// Nesting depth of `actions.play`, bounded by the playback stack limit.
    pub playing: u8,
    /// Active actions, for cycle detection in engine and desktop playback.
    pub playback_stack: Vec<PlaybackFrame>,
    /// Number of steps executed by the current top-level playback tree.
    pub playback_steps: u64,
    /// Set for a batch nested in a played action or another batch: the playback counter it carries
    /// is shared by every input, so a played action inside it does not restart the count.
    pub budget_shared: bool,
    /// How many batches (`file.automate.batch`, and droplets through it) are running inside one
    /// another: each runs its steps in a scratch session that carries this on, plus one.
    pub batch_depth: u8,
    /// How many scripts (`file.scripts.browse`) are running inside one another.
    pub script_depth: u8,
    /// Steps run by the current top-level script and everything it calls.
    pub script_steps: u64,
    /// Set while the Image Processor plays an action: it writes the files itself, so a Save step of any action
    /// played inside is skipped.
    pub skip_saves: bool,
    /// The journal entries of each script file run through File › Scripts › Browse… while recording (#13849), from
    /// where it began to where it ended (`None` while it runs): never steps of the recorded action, which records the
    /// run as one Browse… step naming the file. A flush the file's commands cause (an `actions.play`, or `actions.move`
    /// of a recorded step) so commits only what was recorded before it. Emptied when a recording starts or stops.
    pub script_files: Vec<(usize, Option<usize>)>,
}

/// The active document as it was before a command ran, captured by the dispatcher.
#[derive(Clone, Default)]
pub(crate) struct Before {
    doc: Option<Arc<Document>>,
    active_layer: Option<LayerId>,
    /// Every selected layer: a `layer` that is one of several stays explicit, because without it
    /// a layer command acts on the whole selection ([`crate::layer_multi_cmds::targets`]).
    selected: Vec<LayerId>,
}

impl Before {
    pub(crate) fn capture(s: &Session) -> Self {
        match s.active() {
            Some(st) => Self { doc: Some(st.doc.clone()), active_layer: st.active_layer, selected: st.selected_layers().to_vec() },
            None => Self::default(),
        }
    }

    /// Whether the command left the active document as it was: the same document, unedited.
    pub(crate) fn kept(&self, s: &Session) -> bool {
        matches!((&self.doc, s.active()), (Some(doc), Some(st)) if Arc::ptr_eq(doc, &st.doc))
    }
}

/// Commands whose explicit `layer` names source content rather than a default target.
pub(crate) fn needs_source_layer(id: &str) -> bool {
    matches!(id, "layer.new.frame" | "select.loadSelection" | "type.createSelection" | "edit.checkSpelling" | "layer.vectorMask.moveTo")
}

/// `params` with its `layer` id made portable (see the module doc).
pub(crate) fn portable(s: &Session, id: &str, mut params: Value, before: &Before) -> Value {
    if id == "document.activate"
        && let (Some(from), Some(to)) = (before.doc.as_ref().map(|doc| doc.id), s.active().map(|state| state.doc.id))
        && let Some(offset) = s.document_offset_between(from, to)
    {
        return serde_json::json!({"offset": offset});
    }
    // The Liquify and RAW Develop workspaces capture their target when they open, "pixels" included. A step on
    // plain pixels records no target, so replay follows what the Channels or Layers panel targets then.
    if matches!(id, "filter.liquify" | crate::lens_cmds::RAW)
        && params.get("target").is_some_and(|t| t.as_str() == Some("pixels"))
        && let Some(object) = params.as_object_mut()
    {
        object.remove("target");
    }
    crate::mode_cmds::forget_bitmap_dialog_seed(id, &mut params);
    // A drop with an artboard active records the board's id, which (like a point on it) means nothing in another document, so
    // the step places as one without a board does.
    if matches!(id, "file.placeEmbedded" | "file.placeLinked")
        && let Some(object) = params.as_object_mut()
        && object.remove("artboard").is_some_and(|board| !board.is_null())
    {
        object.remove("center");
    }
    let Some(doc) = before.doc.as_deref() else { return params };
    // The tab menu always names the document by its position; on the active document the step follows whichever is
    // active at replay (#27779).
    if id == crate::file_cmds::SET_CONTENT_CREDENTIALS
        && let Some(index) = params.get("document").and_then(Value::as_u64)
        && s.documents().iter().position(|st| st.doc.id == doc.id).is_some_and(|active| active as u64 == index)
        && let Some(object) = params.as_object_mut()
    {
        object.remove("document");
    }
    if id == crate::perspective_crop_cmds::CMD
        && s.recording.target.is_some()
        && params.get("center").is_none_or(Value::is_null)
        && params.get(crate::atn_cmds::CROP_SOURCE).is_none()
        && let Some(object) = params.as_object_mut()
    {
        let sized = ["width", "height"].into_iter().all(|key| object.get(key).is_some_and(|value| !value.is_null()));
        // Free-size and one-sided crops derive their proportions from the source document's
        // optical centre, so replay must retain it even when one side was specified. Fully sized
        // crops do not need it for replay, but ATN requires it.
        let key = if sized { crate::atn_cmds::CROP_EXPORT_CENTER } else { "center" };
        object.insert(key.into(), json!(crate::perspective_crop_cmds::document_center(doc)));
    }
    if id == "type.create" && s.recording.target.is_some() && params.get("box").is_none() && doc.size.width > 0 && doc.size.height > 0 {
        let x = params.get("x").and_then(Value::as_f64).unwrap_or(0.0);
        let y = params.get("y").and_then(Value::as_f64).unwrap_or(0.0);
        let x_percent = x / f64::from(doc.size.width) * 100.0;
        let y_percent = y / f64::from(doc.size.height) * 100.0;
        if x_percent.is_finite()
            && y_percent.is_finite()
            && let Some(object) = params.as_object_mut()
        {
            object.remove("x");
            object.remove("y");
            object.insert("xPercent".into(), serde_json::json!(x_percent));
            object.insert("yPercent".into(), serde_json::json!(y_percent));
        }
    }
    if matches!(id, "layer.layerMask.moveTo" | "layer.vectorMask.moveTo") {
        portable_mask_destination(doc, &mut params);
    }
    if id == "image.calculations" {
        portable_calculations_sources(s, before, doc, &mut params);
    }
    if id == "layer.renameLayer" {
        portable_rename_layers(doc, &before.selected, &mut params);
    }
    if id == "layer.artboard.set" {
        portable_artboards(doc, &mut params);
    }
    let Some(target) = params.get("layer").and_then(Value::as_u64).map(LayerId) else { return params };
    let Some(obj) = params.as_object_mut() else { return params };
    let only_selected = before.selected.len() <= 1;
    if id != "layer.select" && !needs_source_layer(id) && before.active_layer == Some(target) && only_selected {
        obj.remove("layer");
        return params;
    }
    if let Some(layer) = doc.layer(target)
        && !(id == "select.loadSelection" && (layer.name.is_empty() || layer.name == "merged"))
        && doc.walk().iter().filter(|(_, _, l)| l.name == layer.name).count() == 1
    {
        obj.insert("layer".into(), Value::String(layer.name.clone()));
    }
    params
}

/// The two sources and the mask of a Calculations step, nested or as flat keys: one in the document the step ran
/// on (`target`) follows the document it replays on, its active layer follows the active layer there (the
/// reference application records no layer for it), and any other layer goes by its name where that is unique.
/// The lookup runs after the command, whose New Document result is appended and so moves no index.
fn portable_calculations_sources(s: &Session, before: &Before, target: &Document, params: &mut Value) {
    let Some(params) = params.as_object_mut() else { return };
    for key in ["source1", "source2", "mask"] {
        if let Some(source) = params.get_mut(key).and_then(Value::as_object_mut) {
            portable_source(s, before, target, source, "document", "layer");
        } else {
            portable_source(s, before, target, params, &format!("{key}Document"), &format!("{key}Layer"));
        }
    }
}

fn portable_source(s: &Session, before: &Before, target: &Document, source: &mut serde_json::Map<String, Value>, document_key: &str, layer_key: &str) {
    let index = source.get(document_key).and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok());
    let (doc, own) = match index {
        None => (target, true),
        Some(i) => match s.documents().get(i) {
            Some(state) if state.doc.id == target.id => {
                source.remove(document_key);
                (target, true)
            }
            Some(state) => (&*state.doc, false),
            None => return,
        },
    };
    let Some(layer) = source.get(layer_key).and_then(Value::as_u64).and_then(|id| doc.layer(LayerId(id))) else { return };
    if own && before.active_layer == Some(layer.id) {
        source.insert(layer_key.into(), json!({"active": true}));
    } else if !layer.name.is_empty() && doc.walk().iter().filter(|(_, _, l)| l.name == layer.name).count() == 1 {
        source.insert(layer_key.into(), json!({"name": layer.name}));
    }
}

/// Record the selection when the ordered list represents the whole selection. Otherwise keep the
/// explicit targets and their order, using the names before the rename changed them.
fn portable_rename_layers(doc: &Document, selected: &[LayerId], params: &mut Value) {
    let Some(layers @ Value::Array(_)) = params.get_mut("layers") else { return };
    let Some(list) = layers.as_array() else { return };
    let top_down = crate::layer_multi_cmds::layers_top_down(doc, selected);
    if !top_down.is_empty() && list.len() == top_down.len() && list.iter().zip(top_down).all(|(value, id)| value.as_u64() == Some(id.0)) {
        *layers = json!("selected");
        return;
    }

    let names = crate::layer_multi_cmds::rename_name_index(doc);
    let portable = list
        .iter()
        .map(|value| {
            let Some(id) = value.as_u64().map(LayerId) else { return value.clone() };
            let Some(layer) = doc.layer(id) else { return value.clone() };
            let Some(matching) = names.get(layer.name.as_str()) else { return value.clone() };
            if matching.len() == 1 {
                return json!(layer.name);
            }
            matching.iter().position(|&found| found == id).map_or_else(|| value.clone(), |occurrence| json!({"name": layer.name, "occurrence": occurrence}))
        })
        .collect();
    *layers = Value::Array(portable);
}

/// The boards an Artboard edit lists become their names, so the step finds them on another document. A name
/// several boards share gets its `occurrence` among the boards of that name, in document order: an id could
/// be another board there. All of them stay listed: a size or background goes to these boards.
fn portable_artboards(doc: &Document, params: &mut Value) {
    let Some(list) = params.get_mut("layers").and_then(Value::as_array_mut) else { return };
    let layers = doc.walk();
    for value in list {
        let Some(layer) = value.as_u64().and_then(|id| doc.layer(LayerId(id))) else { continue };
        let same: Vec<LayerId> = layers.iter().filter(|(_, _, l)| l.artboard().is_some() && l.name == layer.name).map(|(_, _, l)| l.id).collect();
        match same.iter().position(|id| *id == layer.id) {
            Some(_) if same.len() == 1 => *value = json!(layer.name),
            Some(occurrence) => *value = json!({"name": layer.name, "occurrence": occurrence}),
            None => {}
        }
    }
}

/// A mask drop's `to` id becomes the layer's name, and `toOccurrence` which of several layers of
/// that name it is, in document order. Moving a mask leaves the stack as it is, so the count means
/// the same layer when the step replays. It is taken from the document before the step: dropping
/// on the Background renames it "Layer 0".
fn portable_mask_destination(doc: &Document, params: &mut Value) {
    let Some(to) = params.get("to").and_then(Value::as_u64).map(LayerId) else { return };
    let Some(layer) = doc.layer(to) else { return };
    let matches: Vec<_> = doc.walk().into_iter().filter(|(_, _, l)| l.name == layer.name).map(|(_, _, l)| l.id).collect();
    let Some(occurrence) = matches.iter().position(|id| *id == to) else { return };
    let Some(fields) = params.as_object_mut() else { return };
    fields.insert("to".into(), Value::String(layer.name.clone()));
    if matches.len() > 1 {
        fields.insert("toOccurrence".into(), occurrence.into());
    }
}

/// The text layer a journaled `type.create` made or `type.edit` changed, so the keystrokes that
/// follow fold into that entry only when they type into the same layer (the Type tool selects
/// a clicked layer without a command, so the journal alone cannot tell).
pub(crate) fn typed_layer(s: &Session, id: &str, params: &Value) -> Option<(DocId, LayerId)> {
    let doc_id = s.active()?.doc.id;
    match id {
        "type.create" => s.active()?.active_layer.map(|layer| (doc_id, layer)),
        "type.edit" => crate::commands::layer_param(s, params).ok().map(|layer| (doc_id, layer)),
        _ => None,
    }
}

/// What the journal keeps of a Type-tool keystroke.
pub(crate) enum Keystroke {
    /// Not a keystroke: the entry is journaled as it is.
    None,
    /// Folded into the entry before it.
    Folded,
}

/// Fold a Type-tool keystroke into its creation step only. A whole-text step on an existing
/// layer can collapse distinct style runs between separate edited spans on replay (#4514).
/// `previous` is the layer the last entry typed into.
pub(crate) fn fold_keystroke(s: &mut Session, id: &str, params: &Value, previous: Option<(DocId, LayerId)>) -> Keystroke {
    if id != "type.edit" {
        return Keystroke::None;
    }
    let Some(obj) = params.as_object() else { return Keystroke::None };
    if obj.get("coalesce").and_then(Value::as_str).is_none() {
        return Keystroke::None;
    }
    if !obj.contains_key("replace") || !obj.keys().all(|k| matches!(k.as_str(), "layer" | "replace" | "coalesce")) {
        return Keystroke::None;
    }
    let Ok(target) = crate::commands::layer_param(s, params) else { return Keystroke::None };
    // The text as it is now, after this keystroke: the step sets it whole.
    let Some(text) = s.active().and_then(|st| st.doc.layer(target)).and_then(|l| match &l.content {
        LayerContent::Text(t) => Some(t.text.clone()),
        _ => None,
    }) else {
        return Keystroke::None;
    };
    if previous != s.active().map(|st| (st.doc.id, target)) {
        return Keystroke::None;
    }
    // A new recording starts at a journal boundary. Its first edit cannot change an entry
    // before that boundary, or actions.stop would miss the edit altogether.
    if s.recording.target.is_some_and(|(start, _)| s.journal.len() <= start) {
        return Keystroke::None;
    }
    let Some((last, lp)) = s.journal.last_mut() else { return Keystroke::None };
    if last != "type.create" || obj.contains_key("layer") {
        return Keystroke::None;
    }
    let Some(lo) = lp.as_object_mut() else { return Keystroke::None };
    lo.insert("text".into(), Value::String(text));
    let at = s.journal.len().saturating_sub(1);
    if let Some(st) = s.active_mut() {
        st.type_steps.folded_into(at);
    }
    Keystroke::Folded
}

/// Replay commands and named action calls, excluding edits to the action definitions and the
/// already-expanded Again wrapper.
pub fn replayable(id: &str) -> bool {
    // Again and Again on a Copy journal their concrete steps (`edit.transform`, after
    // `layer.duplicate` for the copy) and record those: the wrappers look up the last transform in
    // the journal, so they fail where no transform ran yet, e.g. an action played in a new session.
    // A Conditional is recorded with its predicate, not the branch it happened to play (or none),
    // so playback evaluates the condition again on the current document (#7198, #7238).
    matches!(id, "actions.play" | "actions.conditional")
        || (!id.starts_with("actions.")
            // Browse executes its steps through Session::execute, so those concrete
            // commands are already journaled. Recording the wrapper as well replays
            // every script edit twice (#3057).
            && !matches!(id, "edit.transform.again" | "edit.transform.againCopy" | "file.scripts.browse")
            && (shell_view_command(id) || shell_save_command(id) || crate::commands::find(id).is_some_and(|c| c.journal)))
}

/// A call that keeps nothing: the Customize Toolbar dialog's preset previews (`edit.toolbar` with
/// `apply: false`, #23793) and File Info's template operations (`file.fileInfo` with `template`:
/// list, apply and export) are not steps of the action being recorded. An export that writes a
/// template file is not a document edit either: replaying it would write that path again without
/// asking. Only the accepted File Info edit is a step. Saving to a path still writes a file, so
/// that call is recorded. Neither is a Filter Gallery catalogue query, which would also become the
/// filter Last Filter repeats (#30204).
pub fn keeps_nothing(id: &str, params: &Value) -> bool {
    if crate::gallery_cmds::is_catalogue_query(id, params) {
        return true;
    }
    match id {
        "edit.toolbar" => {
            let writes = params.get("savePreset").and_then(|operation| operation.get("path")).and_then(Value::as_str).is_some();
            params.get("apply").and_then(Value::as_bool) == Some(false) && !writes
        }
        "file.fileInfo" => params.get("template").is_some() || params.as_object().is_none_or(serde_json::Map::is_empty),
        _ => false,
    }
}

/// File › Save, Save As and Save a Copy, and File › Export › Export As, recorded by the desktop
/// shell once the file has a path (#2032, #4373, #7207). The shell replays them; batch and
/// droplets write to their destination folder instead.
pub fn shell_save_command(id: &str) -> bool {
    matches!(id, "file.save" | "file.saveAs" | "file.saveACopy" | "file.export.exportAs")
}

/// View-only menu commands recorded by the desktop shell. Headless playback reports
/// them as unsupported instead of silently dropping them; Batch and droplets skip them.
pub fn shell_view_command(id: &str) -> bool {
    matches!(id, "view.fitOnScreen" | "view.actualPixels" | "view.zoomIn" | "view.zoomOut")
}

/// The point-based painting tools committed by the canvas; fills and gradients remain commands.
pub(crate) fn tool_stroke(id: &str) -> bool {
    matches!(
        id,
        "paint.stroke"
            | "paint.pencil"
            | "paint.mixerBrush"
            | "paint.colorReplacement"
            | "paint.blur"
            | "paint.sharpen"
            | "paint.smudge"
            | "paint.dodge"
            | "paint.burn"
            | "paint.sponge"
            | "paint.cloneStamp"
            | "paint.healingBrush"
            | "paint.historyBrush"
            | "paint.artHistoryBrush"
            | "paint.patternStamp"
            | "paint.backgroundEraser"
            | "paint.spotHealing"
            | "paint.remove"
    )
}

/// The retained parameters, without PDF passwords in import steps or nested automation.
/// Execution has already used its parameters; the journal, recorded actions, saved scripts
/// and history logs must not retain their passwords. Keep explicit PDF selection when removing
/// the password would otherwise change the import path.
pub(crate) fn without_secrets(id: &str, mut params: Value) -> Value {
    enum Import {
        Open,
        Embedded,
        Linked,
    }
    impl Import {
        fn scrub(self, params: &mut Value) {
            let Some(password) = params.as_object_mut().and_then(|object| object.remove("password")) else { return };
            if password.is_null() {
                return;
            }
            match self {
                Self::Open
                    if crate::file_cmds::pdf_option_keys(params).next().is_none()
                        && crate::file_cmds::raw_layout_param(params).is_ok_and(|layout| layout.is_none()) =>
                {
                    // A password alone selected page 1, not File Handling's default page range.
                    params["page"] = json!(1);
                }
                Self::Embedded if crate::file_cmds::pdf_option_keys(params).all(|key| key == "page") => {
                    // Page-only placement uses File Handling's resolution and page box instead
                    // of Import PDF. Keep Import PDF selected without retaining even a blank password.
                    params["resolution"] = json!(photocraft_io::pdf_import::PdfOpenOptions::default().resolution);
                }
                _ => {}
            }
        }
    }
    enum Container {
        Import(Import),
        Action { called_actions: bool },
        Browse,
        ScriptEvents,
        Steps { pairs_only: bool },
        CalledActions,
    }
    impl Container {
        fn command(id: &str) -> Option<Self> {
            match id {
                "file.openAs" => Some(Self::Import(Import::Open)),
                "file.placeEmbedded" => Some(Self::Import(Import::Embedded)),
                "file.placeLinked" => Some(Self::Import(Import::Linked)),
                "file.automate.batch" => Some(Self::Action { called_actions: true }),
                "file.automate.createDroplet" => Some(Self::Action { called_actions: false }),
                "file.scripts.browse" => Some(Self::Browse),
                "file.scripts.scriptEventsManager" => Some(Self::ScriptEvents),
                _ => None,
            }
        }
    }
    let Some(container) = Container::command(id) else { return params };
    if let Container::Import(import) = container {
        import.scrub(&mut params);
        return params;
    }
    // Work on borrowed values: neither cloning nor recursive traversal is safe for deeply
    // nested automation. Only visit containers and step forms their respective parsers read.
    let mut pending = vec![(container, &mut params)];
    while let Some((container, value)) = pending.pop() {
        match container {
            Container::Import(import) => import.scrub(value),
            Container::Action { called_actions } => {
                let Some(object) = value.as_object_mut() else { continue };
                let has_steps = object.contains_key("steps");
                for (key, value) in object {
                    match key.as_str() {
                        "steps" => pending.push((Container::Steps { pairs_only: false }, value)),
                        "action" if !has_steps && value.is_array() => pending.push((Container::Steps { pairs_only: false }, value)),
                        "calledActions" if called_actions => pending.push((Container::CalledActions, value)),
                        _ => {}
                    }
                }
            }
            Container::Browse => {
                let Some(object) = value.as_object_mut() else { continue };
                // Browse reads path, then inline text, then steps. A nested Browse in a
                // droplet or event binding has not run yet, so retain its parsed commands,
                // not the text (which can contain passwords). File runs keep their path.
                if let Some(script) = object.remove("script")
                    && object.get("path").and_then(Value::as_str).is_none()
                    && let Some(text) = script.as_str()
                {
                    // Even malformed text takes precedence over steps. Do not activate
                    // an unused fallback when dropping text that could not be parsed.
                    object.remove("steps");
                    if let Ok(steps) = crate::automate_cmds::parse_script(text) {
                        let steps = steps.into_iter().map(|(id, params)| Value::Array(vec![Value::String(id), params])).collect();
                        object.insert("steps".into(), Value::Array(steps));
                    }
                }
                if let Some(steps) = object.get_mut("steps") {
                    pending.push((Container::Steps { pairs_only: false }, steps));
                }
            }
            Container::ScriptEvents => {
                if let Some(steps) = value.get_mut("add").and_then(|add| add.get_mut("steps")) {
                    pending.push((Container::Steps { pairs_only: false }, steps));
                }
            }
            Container::CalledActions => {
                let Some(actions) = value.as_array_mut() else { continue };
                for action in actions {
                    if let Some(steps) = action.get_mut("steps") {
                        // ActionStep deserializes as a (String, Value), unlike Batch's
                        // parser, which also accepts object steps and trailing pair fields.
                        pending.push((Container::Steps { pairs_only: true }, steps));
                    }
                }
            }
            Container::Steps { pairs_only } => {
                let Some(steps) = value.as_array_mut() else { continue };
                for step in steps {
                    match step {
                        Value::Array(pair) if !pairs_only || pair.len() == 2 => {
                            let Some((id, rest)) = pair.split_first_mut() else { continue };
                            if let Some(container) = id.as_str().and_then(Container::command)
                                && let Some(params) = rest.first_mut()
                            {
                                pending.push((container, params));
                            }
                        }
                        Value::Object(object) if !pairs_only => {
                            let container = object.get("command").or_else(|| object.get("id")).and_then(Value::as_str).and_then(Container::command);
                            if let Some(container) = container
                                && let Some(params) = object.get_mut("params")
                            {
                                pending.push((container, params));
                            }
                        }
                        // Bare ids and omitted parameters cannot contain a password.
                        _ => {}
                    }
                }
            }
        }
    }
    params
}

/// Video Frames to Layers' params without `askOverLimit`, for every journal entry of the command (#26747).
pub(crate) fn without_ask_over_limit(id: &str, mut p: Value) -> Value {
    if id == "file.import.videoFramesToLayers"
        && let Some(object) = p.as_object_mut()
    {
        object.remove("askOverLimit");
    }
    p
}

/// Visibility gestures name a layer for replay, since document-local ids change on another image.
/// A Make Selection step keeps the feather it ran with.
/// 32-bit Preview Options keeps a document's value for each one left out, so its step takes all
/// three as the document has them now, after the command (#27409). The Variables dialog's `coalesce`
/// key is left out: it names one open dialog ([`crate::variables_cmds::DIALOG_KEY`]). Video Frames to Layers keeps
/// no `askOverLimit`: a played step has no one to answer, so it imports up to the frame limit (#26747).
pub(crate) fn recorded_params(s: &Session, id: &str, mut p: Value) -> Value {
    // Playback reads a step without a feather as 0, so one that used the remembered feather names it (#29272).
    if s.recording.target.is_some() && id == "path.toSelection" && p.get("remember") != Some(&Value::Bool(false)) {
        // `null` params mean none, as `{}` does.
        if p.is_null() {
            p = json!({});
        }
        let Some(object) = p.as_object_mut() else { return p };
        object.entry("feather").or_insert_with(|| json!(crate::vector_cmds::make_selection_values(s).0));
    }
    p = without_ask_over_limit(id, p);
    if p.get("coalesce").and_then(Value::as_str).is_some_and(|key| key.starts_with(crate::variables_cmds::DIALOG_KEY))
        && let Some(object) = p.as_object_mut()
    {
        object.remove("coalesce");
    }
    if s.recording.target.is_some()
        && id == "view.thirtyTwoBitPreviewOptions"
        && let Some(h) = s.active().and_then(|st| s.color().hdr.get(&st.doc.id))
    {
        return json!({
            "method": if h.highlight_compression { "highlightCompression" } else { "exposureGamma" },
            "exposure": h.exposure,
            "gamma": h.gamma,
        });
    }
    // Eyedropper clicks are places on this image. The step keeps the colours they picked, as a Lab box, so that it selects by
    // them on another one (#26964). A localized selection needs the places.
    if s.recording.target.is_some()
        && id == "select.colorRange"
        && ["points", "subtractPoints"].iter().any(|key| p.get(*key).and_then(Value::as_array).is_some_and(|points| !points.is_empty()))
        && p.get("select").is_none_or(|select| select == "sampledColors")
        && p.get("localized").is_none_or(|localized| *localized == Value::Bool(false))
        && let Ok(samples) = crate::selection_cmds::ColorRangeSamples::new(s, &p)
        && let Some(object) = p.as_object_mut()
    {
        for key in ["color", "colors", "points", "subtractPoints", "order"] {
            object.remove(key);
        }
        let [lo, hi] = samples.recorded_box();
        object.insert("labMinimum".into(), json!(lo));
        object.insert("labMaximum".into(), json!(hi));
    }
    // A vector paste's view centre belongs to the canvas where it was confirmed. Replay uses the
    // destination's selection or canvas centre, as when the action is saved and loaded again.
    if s.recording.target.is_some()
        && id == "edit.paste"
        && p.get("as").is_some()
        && let Some(object) = p.as_object_mut()
    {
        object.remove("viewportCenter");
    }
    if s.recording.target.is_some() {
        crate::channel_cmds::note_slot_numbering(id, &mut p);
    }
    if s.recording.target.is_none() || id != "layer.setProps" || p.get("visible").is_none() {
        return p;
    }
    let Some(st) = s.active() else { return p };
    let Some(layer) = p.get("layer").and_then(Value::as_u64).map(LayerId).or(st.active_layer).and_then(|id| st.doc.layer(id)) else { return p };
    let ordinal = st.doc.walk().into_iter().filter(|(_, _, l)| l.name == layer.name).position(|(_, _, l)| l.id == layer.id).unwrap_or(0);
    if let Some(object) = p.as_object_mut() {
        object.remove("layer");
        object.remove("coalesce");
        object.insert("_actionLayer".into(), json!({"name": layer.name, "ordinal": ordinal}));
    }
    p
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod secrets_tests;
