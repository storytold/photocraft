//! #16851: a local image-editing session, isolated from open document histories.
//!
//! Geometry and pixel edits reuse the ordinary engine commands. No AI provider, external
//! service or proprietary output is used here. Publication reuses in-memory Place Embedded.
use crate::color_cmds::ColorExt;
use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};
use photocraft_doc::{DocId, Document};
use serde_json::{Value, json};
use std::sync::Arc;

pub const ENTER: &str = "workspace.image.enter";
pub const LEAVE: &str = "workspace.image.leave";
const MAX_VERSIONS: usize = 8;

struct Source {
    id: DocId,
    closed: bool,
    captured: std::sync::Weak<Document>,
}

/// Transient session data: never serialized into the source document or its undo history.
pub(crate) struct Editor {
    active: bool,
    source: Option<Source>,
    working: Box<Session>,
    published: Option<Arc<Document>>,
    versions: Vec<Arc<Document>>,
    selected_version: usize,
    identity: Arc<()>,
    pending: Option<Publication>,
    applied: Option<Arc<()>>,
}

/// Opaque identity of one publication attempt. Holding a receipt prevents identity reuse;
/// equality compares ownership, not the unit value stored behind its allocation.
#[derive(Clone, Debug)]
pub struct PublicationReceipt(Arc<()>);
impl PartialEq for PublicationReceipt {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for PublicationReceipt {}

struct Publication {
    token: Arc<()>,
    job: Option<crate::jobs::JobId>,
}

impl Editor {
    fn document(&self) -> Option<&Arc<Document>> {
        self.working.active().map(|state| &state.doc)
    }
    fn dirty(&self) -> bool {
        match (self.document(), &self.published) {
            (Some(current), Some(published)) => !Arc::ptr_eq(current, published),
            (Some(_), None) => true,
            _ => false,
        }
    }
    fn remember(&mut self) {
        let Some(doc) = self.document().cloned() else { return };
        if let Some(index) = self.versions.iter().position(|old| Arc::ptr_eq(old, &doc)) {
            self.selected_version = index;
            return;
        }
        // Keep only a bounded set of COW thumbnails/snapshots; ordinary local undo has its
        // existing user-configured History budget independently.
        if self.versions.len() == MAX_VERSIONS {
            self.versions.remove(0);
        }
        self.versions.push(doc);
        self.selected_version = self.versions.len().saturating_sub(1);
    }
}

impl Session {
    /// The active local workspace's admission policy, also used before app-only dialog wrappers.
    pub fn image_workspace_command_refusal(&self, id: &str) -> Option<&'static str> {
        refusal(self, id)
    }
    pub fn image_workspace_active(&self) -> bool {
        self.image_workspace.as_ref().is_some_and(|editor| editor.active)
    }
    /// Only the exact still-running publication blocks retry or local editing.
    pub fn image_workspace_publishing(&self) -> bool {
        self.image_workspace.as_ref().and_then(|editor| editor.pending.as_ref()).and_then(|pending| pending.job).is_some_and(|id| self.job(id).is_some())
    }
    pub fn image_workspace_publication_receipt(&self) -> Option<PublicationReceipt> {
        self.image_workspace.as_ref().and_then(|editor| editor.pending.as_ref()).map(|pending| PublicationReceipt(Arc::clone(&pending.token)))
    }
    /// Only this exact attempt in the current editor can authorize a deferred UI continuation.
    pub fn image_workspace_publication_succeeded(&self, receipt: &PublicationReceipt) -> bool {
        self.image_workspace.as_ref().and_then(|editor| editor.applied.as_ref()).is_some_and(|token| Arc::ptr_eq(token, &receipt.0))
    }
    pub fn image_workspace_dirty(&self) -> bool {
        self.image_workspace.as_ref().is_some_and(Editor::dirty)
    }
    pub fn image_workspace_versions(&self) -> &[Arc<Document>] {
        self.image_workspace.as_ref().map_or(&[], |editor| editor.versions.as_slice())
    }
    pub fn image_workspace_selected_version(&self) -> usize {
        self.image_workspace.as_ref().map_or(0, |editor| editor.selected_version)
    }
    pub fn image_workspace_document(&self) -> Option<&Arc<Document>> {
        self.image_workspace.as_ref().and_then(Editor::document)
    }
    pub fn image_workspace_revision(&self) -> u64 {
        self.image_workspace.as_ref().and_then(|editor| editor.working.active()).map_or(0, |state| state.revision)
    }
}

fn info(s: &Session) -> Value {
    let Some(editor) = &s.image_workspace else { return json!({"active":false,"image":null,"dirty":false}) };
    let image = editor.working.active().map(|state| {
        json!({
            "width":state.doc.size.width,"height":state.doc.size.height,
            "mode":state.doc.mode,"depth":state.doc.depth,"revision":state.revision,
            "canUndo":state.history.can_undo(),"canRedo":state.history.can_redo(),
        })
    });
    json!({"active":editor.active,"dirty":editor.dirty(),"image":image,"versions":editor.versions.len(),"selectedVersion":editor.selected_version})
}

fn enter(s: &mut Session) -> Result<Value> {
    if s.image_workspace_active() {
        return Ok(info(s));
    }
    let source = s.active().map(|state| Arc::clone(&state.doc));
    let reuse = s.image_workspace.as_ref().is_some_and(|editor| match (&source, &editor.source) {
        (None, _) => true,
        (Some(doc), Some(old)) => old.id == doc.id && !old.closed && old.captured.ptr_eq(&Arc::downgrade(doc)),
        _ => false,
    });
    if reuse {
        if let Some(editor) = &mut s.image_workspace {
            editor.active = true;
        }
        return Ok(info(s));
    }
    let mut working = Session::new();
    working.edit_prefs(|prefs| *prefs = s.prefs().clone());
    working.color_mut().settings = s.color().settings.clone();
    working.tools.foreground = s.tools.foreground;
    working.tools.background = s.tools.background;
    // Capturing linked content keeps both its source-relative resolution and the caller's
    // existing render authorization; an isolated session must not widen filesystem access.
    working.authorize = s.authorize;
    let source_path = s.active().and_then(|state| state.path.clone());
    let origin = source.as_ref().map(|doc| Source { id: doc.id, closed: false, captured: Arc::downgrade(doc) });
    if let Some(source) = source {
        if let Some(reason) = crate::file_cmds::place_refusal(&source) {
            return Err(EngineError::Other(reason.into()));
        }
        let mut doc = (*source).clone();
        // Recovery keys pending writes by document ID. A draft and its source may both need a snapshot.
        doc.id = DocId::fresh();
        while s.tracked(doc.id).is_some() {
            doc.id = DocId::fresh();
        }
        doc.selection = None;
        // The normal Flatten Image command mattes onto white. Preserve the native
        // alpha channel here, including for a partially transparent single layer.
        let fmt = doc.pixel_format();
        let _authorization = crate::jobs::render_authorization_scope(working.authorize);
        let _document = crate::doc_path::scope(source_path.as_deref().map(std::path::Path::new));
        doc.scratch_health().map_err(EngineError::Other)?;
        let generation = photocraft_raster::spill::read_error_generation();
        let pixels = crate::pixels::composite_layers(&doc, fmt, None)?;
        photocraft_raster::spill::check_since(generation).map_err(EngineError::Other)?;
        doc.layers = vec![photocraft_doc::Layer::new("Image", photocraft_doc::LayerContent::Raster(pixels))].into();
        working.add_document(doc, source_path);
    }
    let mut editor = Editor {
        active: true,
        source: origin,
        published: working.active().map(|state| Arc::clone(&state.doc)),
        working: Box::new(working),
        versions: Vec::new(),
        selected_version: 0,
        identity: Arc::new(()),
        pending: None,
        applied: None,
    };
    editor.remember();
    s.image_workspace = Some(editor);
    Ok(info(s))
}

/// Closing an admitted source invalidates ownership even if a saved document later reuses its ID.
pub(crate) fn document_closing(s: &mut Session, id: DocId) {
    if let Some(source) = s.image_workspace.as_mut().and_then(|editor| editor.source.as_mut())
        && source.id == id
    {
        source.closed = true;
    }
}

fn leave(s: &mut Session) -> Result<Value> {
    if s.image_workspace_publishing() {
        return Err(EngineError::Other("The workspace result is still being applied.".into()));
    }
    let Some(editor) = s.image_workspace.as_ref().filter(|editor| editor.active) else {
        return Ok(json!({"active":false,"changed":false}));
    };
    let result = editor.document().cloned();
    let changed = result.is_some() && (editor.dirty() || s.documents().is_empty());
    if !changed {
        if let Some(editor) = &mut s.image_workspace {
            editor.active = false;
        }
        return Ok(json!({"active":false,"changed":false}));
    }
    let Some(result) = result else { return Ok(info(s)) };
    let destination =
        editor.source.as_ref().filter(|source| !source.closed).and_then(|source| s.documents().iter().position(|state| state.doc.id == source.id));
    let identity = Arc::clone(&editor.identity);
    let token = Arc::new(());
    if let Some(editor) = &mut s.image_workspace {
        editor.pending = Some(Publication { token: Arc::clone(&token), job: None });
    }
    let placed = publish(s, result, destination, identity, Arc::clone(&token));
    match placed {
        Ok(placement) => {
            if let Some(id) = placement.get("job").and_then(Value::as_u64)
                && let Some(pending) = s.image_workspace.as_mut().and_then(|editor| editor.pending.as_mut())
                && Arc::ptr_eq(&pending.token, &token)
            {
                pending.job = Some(crate::jobs::JobId(id));
            }
            let warnings = placement.get("warnings").cloned().unwrap_or_else(|| json!([]));
            Ok(json!({"active":s.image_workspace_active(),"changed":true,"placement":placement,"warnings":warnings}))
        }
        Err(error) => {
            if let Some(editor) = &mut s.image_workspace
                && editor.pending.as_ref().is_some_and(|pending| Arc::ptr_eq(&pending.token, &token))
            {
                editor.pending = None;
            }
            Err(error)
        }
    }
}

/// Called only after the canonical placement has actually applied successfully. A cancelled
/// older job cannot retire a different workspace, even if its source document ID is reused.
fn published(s: &mut Session, identity: &Arc<()>, token: &Arc<()>, result: Arc<Document>) {
    let current = s.active().map(|state| Arc::downgrade(&state.doc));
    if let Some(editor) = &mut s.image_workspace
        && Arc::ptr_eq(&editor.identity, identity)
        && editor.pending.as_ref().is_some_and(|pending| Arc::ptr_eq(&pending.token, token))
    {
        editor.active = !editor.document().is_some_and(|current| Arc::ptr_eq(current, &result));
        if let (Some(source), Some(current)) = (&mut editor.source, current) {
            source.captured = current;
        }
        editor.published = Some(result);
        editor.applied = Some(Arc::clone(token));
        editor.pending = None;
    }
}

fn discard(s: &mut Session) -> Result<Value> {
    let pending = s.image_workspace.as_ref().and_then(|editor| editor.pending.as_ref()).and_then(|pending| pending.job);
    if let Some(id) = pending.filter(|id| s.job(*id).is_some())
        && !s.cancel_job(id)
    {
        return Err(EngineError::Other("Wait for the workspace result to finish applying.".into()));
    }

    let Some(mut editor) = s.image_workspace.take() else { return Ok(json!({"active":false,"changed":false})) };
    let mut working = Session::new();
    working.authorize = s.authorize;
    working.edit_prefs(|prefs| *prefs = s.prefs().clone());
    working.color_mut().settings = s.color().settings.clone();
    working.tools.foreground = s.tools.foreground;
    working.tools.background = s.tools.background;
    if let Some(published) = editor.published.as_ref() {
        working.add_document((**published).clone(), None);
    }
    editor.pending = None;
    editor.applied = None;
    editor.working = Box::new(working);
    editor.published = editor.document().cloned();
    editor.versions.clear();
    editor.remember();
    editor.active = false;
    s.image_workspace = Some(editor);
    Ok(json!({"active":false,"changed":false}))
}

fn publish(s: &mut Session, result: Arc<Document>, destination: Option<usize>, identity: Arc<()>, token: Arc<()>) -> Result<Value> {
    if let Some(destination) = destination {
        // Encode before switching documents. The native bundle retains mode/depth/profile;
        // canonical Place owns destination conversion, target validation and one History step.
        let name = format!("image-edit-output-{}.pcraft", chrono::Utc::now().timestamp_millis());
        let output =
            photocraft_io::export(&result, "pcraft", &photocraft_io::ExportOptions::default()).map_err(|error| EngineError::Other(error.to_string()))?;
        let previous = s.active().map(|state| state.doc.id);
        s.set_active(destination);
        let placed = (|| {
            let input = crate::file_cmds::PlaceInput::new(
                s,
                &name,
                output.bytes,
                None,
                &json!({"fit":false,"smartObject":true,"frame":false,"centerOnSelection":false}),
            )?;
            crate::jobs::run_stepped(
                s,
                crate::file_cmds::PLACE_EMBEDDED,
                true,
                crate::file_cmds::PlaceSteps::new(input, s.cooperative_jobs()),
                move |session, prepared| {
                    if !session.image_workspace.as_ref().is_some_and(|editor| {
                        Arc::ptr_eq(&editor.identity, &identity) && editor.pending.as_ref().is_some_and(|pending| Arc::ptr_eq(&pending.token, &token))
                    }) {
                        return Err(EngineError::Other("The workspace result no longer belongs to this editor.".into()));
                    }
                    let reply = crate::file_cmds::apply_place(session, prepared)?;
                    published(session, &identity, &token, result);
                    Ok(reply)
                },
            )
        })();
        if placed.is_err()
            && let Some(index) = previous.and_then(|id| s.documents().iter().position(|state| state.doc.id == id))
        {
            s.set_active(index);
        }
        placed
    } else {
        let mut doc = (*result).clone();
        doc.id = DocId::fresh();
        doc.name = crate::file_cmds::untitled_name("Untitled", |n| s.documents().iter().any(|d| d.doc.name == n));
        if let Some(layer) = doc.layers.first_mut() {
            layer.name = "Background".into();
            layer.locks.transparency = true;
            layer.locks.position = true;
        }
        doc.resolution_dpi = 72.0;
        s.add_document(doc, None);
        // Publication transfers unsaved work to this tab. A deferred Close All must still ask to save it.
        if let Some(state) = s.active_mut() {
            state.saved_revision = 0;
        }
        published(s, &identity, &token, result);
        Ok(Value::Null)
    }
}

fn edit(s: &mut Session, id: &str, params: Value) -> Result<Value> {
    let settings = s.color().settings.clone();
    let editor = s.image_workspace.as_mut().filter(|editor| editor.active).ok_or_else(|| EngineError::Other("The image workspace is not open.".into()))?;
    editor.working.color_mut().settings = settings;
    editor.working.execute(id, params)?;
    editor.remember();
    Ok(info(s))
}

fn undo_available(s: &Session) -> std::result::Result<(), String> {
    available(s)?;
    s.image_workspace
        .as_ref()
        .and_then(|editor| editor.working.active())
        .filter(|state| state.history.can_undo())
        .map(|_| ())
        .ok_or_else(|| "No workspace edit to undo.".into())
}

fn redo_available(s: &Session) -> std::result::Result<(), String> {
    available(s)?;
    s.image_workspace
        .as_ref()
        .and_then(|editor| editor.working.active())
        .filter(|state| state.history.can_redo())
        .map(|_| ())
        .ok_or_else(|| "No workspace edit to redo.".into())
}

fn available(s: &Session) -> std::result::Result<(), String> {
    if s.image_workspace_publishing() {
        return Err("The workspace result is still being applied.".into());
    }
    s.image_workspace.as_ref().filter(|editor| editor.active).and_then(Editor::document).map(|_| ()).ok_or_else(|| "No image in the image workspace.".into())
}

/// Only active workspace sessions restrict document editing. Non-modal opening, preferences,
/// export/batch/script hosts remain admitted; their nested document edits still use this gate.
pub(crate) fn refusal(s: &Session, id: &str) -> Option<&'static str> {
    if !s.image_workspace_active() || id.starts_with("workspace.image.") {
        return None;
    }
    let allowed = matches!(id, "file.new" | "file.open" | "file.approveMemory" | "file.openAs" | "file.openAsSmartObject" | "file.closeAll")
        || matches!(id, "document.inspect" | "session.inspect" | "command.list" | "document.pixel")
        || id.starts_with("file.export")
        || id.starts_with("file.automate")
        || id.starts_with("file.scripts")
        || id.starts_with("file.import")
        || id.starts_with("prefs.")
        || id.starts_with("edit.preferences")
        || id.starts_with("jobs.")
        || id.starts_with("app.")
        || id.starts_with("help.")
        || id.starts_with("window.")
        || id.starts_with("edit.purge.")
        || id.starts_with("edit.presets.")
        || matches!(
            id,
            "edit.colorSettings"
                | "edit.keyboardShortcuts"
                | "edit.menus"
                | "edit.toolbar"
                | "edit.purge"
                | "edit.customizeSaveFormats"
                | "edit.search"
                | "edit.pdfPresets"
                | "edit.remoteConnections"
        );
    (!allowed).then_some("Document editing is unavailable while the image workspace is open.")
}

fn empty_params(p: &Value) -> Result<()> {
    if p.is_null() || p.as_object().is_some_and(|object| object.is_empty()) {
        Ok(())
    } else {
        Err(EngineError::Other("This workspace command takes an empty parameter object.".into()))
    }
}

fn optional_choice<'a>(p: &'a Value, field: &str, default: &'a str) -> Result<&'a str> {
    if !p.is_object() && !p.is_null() {
        return Err(EngineError::Other("Workspace options must be an object.".into()));
    }
    match p.get(field) {
        None => Ok(default),
        Some(value) => value.as_str().ok_or_else(|| EngineError::Other(format!("{field} must be text."))),
    }
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!("workspace.image.enter", "Open Image Workspace", [], None, "{}", super::always, |s, p| {
            empty_params(p)?;
            enter(s)
        }),
        cmd!("workspace.image.leave", "Return to Document", [], None, "{}", super::always, |s, p| {
            empty_params(p)?;
            leave(s)
        }),
        cmd!("workspace.image.discard", "Discard Workspace Edits", [], None, "{}", super::always, |s, p| {
            empty_params(p)?;
            discard(s)
        }),
        CommandSpec {
            id: "workspace.image.info",
            label: "Image Workspace State",
            menu: &[],
            shortcut: None,
            params: "{}",
            enabled: super::always,
            run: |s, p| {
                empty_params(p)?;
                Ok(info(s))
            },
            journal: false,
        },
        cmd!("workspace.image.crop", "Crop Workspace Image", [], None, r#"{"x":px,"y":px,"width":px,"height":px,"angle":degrees=0}"#, available, |s, p| {
            let fields = p.as_object().ok_or_else(|| EngineError::Other("Crop options must be an object.".into()))?;
            let mut params = json!({"deleteCroppedPixels":true});
            for key in ["x", "y", "width", "height", "angle"] {
                if let Some(value) = fields.get(key) {
                    if !value.is_number() {
                        return Err(EngineError::Other(format!("{key} must be a number.")));
                    }
                    params[key] = value.clone();
                }
            }
            edit(s, "image.crop", params)
        }),
        cmd!("workspace.image.rotate", "Turn Workspace Image", [], None, r#"{"direction":"left|right"="right"}"#, available, |s, p| {
            let id = match optional_choice(p, "direction", "right")? {
                "left" => "image.imageRotation.90ccw",
                "right" => "image.imageRotation.90cw",
                _ => return Err(EngineError::Other("Choose left or right.".into())),
            };
            edit(s, id, json!({}))
        }),
        cmd!("workspace.image.flip", "Flip Workspace Image", [], None, r#"{"axis":"horizontal|vertical"="horizontal"}"#, available, |s, p| {
            let id = match optional_choice(p, "axis", "horizontal")? {
                "horizontal" => "image.imageRotation.flipCanvasHorizontal",
                "vertical" => "image.imageRotation.flipCanvasVertical",
                _ => return Err(EngineError::Other("Choose horizontal or vertical.".into())),
            };
            edit(s, id, json!({}))
        }),
        cmd!("workspace.image.version", "Select Workspace Version", [], None, r#"{"index":nonnegative integer}"#, available, |s, p| {
            let index = p
                .get("index")
                .and_then(Value::as_u64)
                .and_then(|value| usize::try_from(value).ok())
                .ok_or_else(|| EngineError::Other("Choose a valid workspace version.".into()))?;
            let editor = s.image_workspace.as_mut().ok_or_else(|| EngineError::Other("No image in the image workspace.".into()))?;
            let selected = editor.versions.get(index).cloned().ok_or_else(|| EngineError::Other("No such workspace version.".into()))?;
            if index != editor.selected_version {
                editor.working.edit("Select Workspace Version", |doc, active| {
                    *doc = (*selected).clone();
                    *active = doc.layers.last().map(|layer| layer.id);
                    Ok(())
                })?;
                // Restore the snapshot identity as well as its contents, so dirty
                // checks and subsequent undo/redo recognize an existing version.
                *editor.working.active_mut().ok_or(EngineError::NoDocument)?.doc_mut() = selected;
                editor.selected_version = index;
            }
            Ok(info(s))
        }),
        cmd!("workspace.image.download", "Download Workspace PNG", [], None, r#"{"path":str}"#, available, |s, p| {
            let path = crate::file_cmds::str_param(p, "path", "workspace.image.download")?;
            if !std::path::Path::new(path).extension().and_then(|ext| ext.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case("png")) {
                return Err(EngineError::Other("Choose a PNG filename.".into()));
            }
            let params = json!({"path":path});
            if let Some(authorize) = s.authorize {
                authorize("file.saveACopy", &params)?;
            }
            let doc = s.image_workspace_document().cloned().ok_or_else(|| EngineError::Other("No image in the image workspace.".into()))?;
            // Save a Copy materializes inherited mask-overlay metadata. Perform that write in
            // an export-only session so Download cannot dirty or replace the local snapshot.
            let mut export = Session::new();
            export.authorize = s.authorize;
            export.edit_prefs(|prefs| *prefs = s.prefs().clone());
            export.color_mut().settings = s.color().settings.clone();
            export.add_document((*doc).clone(), None);
            export.execute("file.saveACopy", params)
        }),
        cmd!("workspace.image.undo", "Undo Workspace Edit", [], None, "{}", undo_available, |s, p| {
            empty_params(p)?;
            edit(s, "edit.undo", json!({}))
        }),
        cmd!("workspace.image.redo", "Redo Workspace Edit", [], None, "{}", redo_available, |s, p| {
            empty_params(p)?;
            edit(s, "edit.redo", json!({}))
        }),
    ]
}

#[cfg(test)]
#[path = "ai_editor_cmds/tests.rs"]
mod tests;
