//! Headless backend: a `photocraft_engine::Session` plus file I/O. Synchronous
//! and UI-free; the MCP server and the CLI both drive it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use photocraft_engine::color_cmds::ColorExt as _;
use photocraft_engine::jobs::{JobEvent, JobId, JobOutcome, Started};
use photocraft_engine::{Session, command_specs, file_cmds};
use photocraft_format::PcraftWriter;
use photocraft_io::ExportOptions;
use serde_json::{Value, json};

use crate::workspace::{ExportSequence, authorize_engine_command, authorize_engine_step};
use crate::{AuthorizedWorkspace, AutomationError, files};

const RENDER_VIDEO: &str = "file.export.renderVideo";

fn untrusted(filesystem: Filesystem) -> Headless {
    let mut session = Session::new();
    session.authorize = Some(authorize_engine_step);
    Headless { session, writers: HashMap::new(), sources: HashMap::new(), filesystem, renderer: None, pending_diagnostics: Vec::new(), waited: HashMap::new() }
}

enum Filesystem {
    Denied,
    TrustedLocal,
    Workspace(AuthorizedWorkspace),
}

/// The folders a session may open from and save to (`agent_folders`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionFolders {
    /// Read roots in lookup order; empty is none.
    pub read: Vec<PathBuf>,
    /// The write root, if any.
    pub write: Option<PathBuf>,
    /// A trusted local session: any path the user can reach, no folder limits.
    pub any_path: bool,
}

/// A headless editing session.
pub struct Headless {
    pub session: Session,
    /// Incremental `.pcraft` writers per document id.
    writers: HashMap<u64, PcraftWriter>,
    /// The file each opened document was read from, per document id, so opening that file
    /// again returns the open document instead of a second copy (#19193).
    sources: HashMap<u64, PathBuf>,
    filesystem: Filesystem,
    /// Jobs a caller waits on ([`Headless::command_begin`]), with their outcome once they end.
    /// Kept here because `jobs.list` holds only the last few jobs that ended.
    waited: HashMap<JobId, Option<JobEvent>>,
    renderer: Option<Box<dyn photocraft_io::BandRenderer>>,
    /// Export warnings kept when a write fails or [`Headless::save_all`] does not get to it, and preview fallback
    /// warnings: the next [`Headless::drain_diagnostics`] still reports them, whatever the renderer does with
    /// [`photocraft_io::BandRenderer::push_diagnostic`].
    pending_diagnostics: Vec<String>,
}

/// A waited job's state, from [`Headless::job_poll`].
#[derive(Debug)]
pub enum JobPoll {
    /// Still running: progress 0..1 and the job's message.
    Running(f32, String),
    /// Ended: the command's result, or why it failed or was cancelled.
    Ended(Result<Value, AutomationError>),
}

/// What admission decided: run the command, or Render Video already ran.
enum Admitted {
    Run(Value),
    Done(Value),
}

/// A save taken up to its write ([`Headless::stage_save`]).
struct StagedSave {
    /// The document's index, and the document as it is saved.
    index: usize,
    doc: std::sync::Arc<photocraft_doc::Document>,
    target: PathBuf,
    target_text: String,
    format: Option<String>,
    file: StagedFile,
}

/// The file of a [`StagedSave`].
enum StagedFile {
    /// A trusted local session writes the file itself.
    Local(files::Staged),
    /// Encoded for the session's write authority.
    Encoded { bytes: Vec<u8>, warnings: Vec<String> },
}

/// Why [`Headless::save_all`] stopped.
#[derive(Debug)]
pub struct SaveAllError {
    /// The position of the target the error is about.
    pub at: usize,
    pub error: AutomationError,
    /// What [`Headless::save`] returns for each target written before a write failed, in the order of the targets.
    /// Empty when no target was written.
    pub written: Vec<Value>,
}

impl Default for Headless {
    fn default() -> Self {
        untrusted(Filesystem::Denied)
    }
}

impl Headless {
    /// Create an automation session with no filesystem authority.
    pub fn new() -> Self {
        Self::default()
    }

    /// Create a session for an explicit local CLI invocation. The CLI caller,
    /// not a remote automation client, supplies these host paths. Nested
    /// `actions.play` steps are not re-checked: this caller is already trusted.
    pub fn trusted_local() -> Self {
        Self {
            session: Session::new(),
            writers: HashMap::new(),
            sources: HashMap::new(),
            filesystem: Filesystem::TrustedLocal,
            renderer: None,
            pending_diagnostics: Vec::new(),
            waited: HashMap::new(),
        }
    }

    /// Create an automation session with capability-scoped file access.
    /// Each step of `actions.play` is checked with [`authorize_engine_step`].
    pub fn with_workspace(workspace: AuthorizedWorkspace) -> Self {
        untrusted(Filesystem::Workspace(workspace))
    }

    /// The folders this session may open from and save to.
    pub fn folders(&self) -> SessionFolders {
        match &self.filesystem {
            Filesystem::Denied => SessionFolders::default(),
            Filesystem::TrustedLocal => SessionFolders { any_path: true, ..SessionFolders::default() },
            Filesystem::Workspace(w) => SessionFolders { read: w.read_folders(), write: w.write_folder(), any_path: false },
        }
    }

    /// Configure a custom [`photocraft_io::BandRenderer`] for flat exports and previews.
    pub fn with_renderer(mut self, renderer: Box<dyn photocraft_io::BandRenderer>) -> Self {
        self.renderer = Some(renderer);
        self
    }

    /// Set or clear the active [`photocraft_io::BandRenderer`].
    pub fn set_renderer(&mut self, renderer: Option<Box<dyn photocraft_io::BandRenderer>>) {
        self.renderer = renderer;
    }

    /// Take the active renderer out of this session.
    pub fn take_renderer(&mut self) -> Option<Box<dyn photocraft_io::BandRenderer>> {
        self.renderer.take()
    }

    /// Mutable reference to the active renderer if any.
    pub fn renderer_mut(&mut self) -> Option<&mut dyn photocraft_io::BandRenderer> {
        self.renderer.as_mut().map(|b| &mut **b as &mut dyn photocraft_io::BandRenderer)
    }

    /// Drain diagnostics from the active renderer if any, and the export warnings kept for a write that failed
    /// or that [`Self::save_all`] did not get to. Each is returned once.
    pub fn drain_diagnostics(&mut self) -> Vec<String> {
        let mut drained = std::mem::take(&mut self.pending_diagnostics);
        if let Some(renderer) = self.renderer.as_mut() {
            drained.extend(renderer.drain_diagnostics());
        }
        drained
    }

    #[cfg(all(feature = "gpu", not(target_arch = "wasm32")))]
    /// Enable the native GPU renderer backend with lazy device initialization.
    pub fn enable_gpu(&mut self) {
        self.renderer = Some(Box::new(crate::gpu::GpuRenderer::lazy()));
    }

    #[cfg(all(feature = "gpu", not(target_arch = "wasm32")))]
    /// Builder method to enable the native GPU renderer backend.
    pub fn with_gpu(mut self) -> Self {
        self.enable_gpu();
        self
    }

    /// Apply background jobs that finished since the last request, so every request (save,
    /// export, inspect, preview, `session.list`, commands) sees their result. Cheap when no job
    /// runs. The JSON-lines server and the MCP server call it before each request.
    pub fn sync_jobs(&mut self) {
        for event in self.session.poll_jobs() {
            if let Some(slot) = self.waited.get_mut(&event.id) {
                *slot = Some(event);
            }
        }
    }

    pub(crate) fn doc_index(&self, index: Option<usize>) -> Result<usize, AutomationError> {
        use photocraft_engine::error::AutomationErrorCode;
        let missing = |message| AutomationError::Engine(photocraft_engine::EngineError::Automation { code: AutomationErrorCode::NoDocument, message });
        match index {
            Some(i) if i < self.session.documents().len() => Ok(i),
            Some(i) => Err(missing(format!("no document at index {i}"))),
            None => self.session.active_index().ok_or_else(|| missing("no document open".into())),
        }
    }

    /// Run `body` with document `index` active (the active one when `None`), then make the
    /// previously active document active again, on success and on error alike: an `index`
    /// targets one call and must not retarget the next automation command (#7025).
    fn on_doc<T>(&mut self, index: Option<usize>, body: impl FnOnce(&mut Self) -> Result<T, AutomationError>) -> Result<T, AutomationError> {
        let i = self.doc_index(index)?;
        let previously_active = self.session.active_index();
        // A call on another document is a visit, not a use of it.
        let used = (previously_active != Some(i)).then(|| self.session.use_order());
        if previously_active != Some(i) && !self.session.set_active(i) {
            return Err(AutomationError::BadRequest(format!("no document at index {i}")));
        }
        let result = body(self);
        if let Some(active) = previously_active.filter(|&active| self.session.active_index() != Some(active)) {
            self.session.set_active(active);
        }
        if let Some(used) = used {
            self.session.restore_use_order(used);
        }
        result
    }

    /// Open a file and make it the active document.
    pub fn open(&mut self, path: &Path) -> Result<Value, AutomationError> {
        self.open_with_approval(path, false)
    }

    /// Open a file with optional high-memory approval and make it the active document.
    pub fn open_with_approval(&mut self, path: &Path, approve_high_memory: bool) -> Result<Value, AutomationError> {
        let opts = photocraft_io::ImportOptions {
            psd_high_memory_approved: approve_high_memory,
            // As File › Open and Revert read it, so a Revert keeps the shape the file opened in (#25913).
            ignore_rotation: self.session.prefs().file_handling.ignore_rotation_metadata,
            ..Default::default()
        };
        self.open_with_options(path, &opts)
    }

    /// Open a file with custom import options and make it the active document.
    pub fn open_with_options(&mut self, path: &Path, opts: &photocraft_io::ImportOptions) -> Result<Value, AutomationError> {
        let requested = path.to_str().ok_or_else(|| AutomationError::BadRequest("automation paths must be valid UTF-8".into()))?;
        // A template opens as a new untitled document every time; any other file that is
        // already open is that document, unsaved edits included.
        let template = file_cmds::template_name(&self.session, requested).is_some();
        let source = if template { None } else { self.source_of(requested) };
        if let Some(index) = source.as_ref().and_then(|source| self.open_index_of(source)) {
            self.session.set_active(index);
            let d = &self.session.documents()[index];
            return Ok(json!({
                "index": index,
                "name": d.doc.name,
                "width": d.doc.size.width,
                "height": d.doc.size.height,
                "layers": d.doc.layer_count(),
                "warnings": [],
                "alreadyOpen": true,
            }));
        }
        let name = path.file_name().and_then(|name| name.to_str()).unwrap_or(requested);
        let raw_defaults = &self.session.prefs().raw_defaults;
        let keep_raw_source = raw_defaults.may_apply_opening_preset();
        let mut opts = opts.clone();
        if opts.camera_matching.is_none() {
            opts.camera_matching = raw_defaults.camera_matching();
        }
        let (mut o, save_path, raw_source, document_fonts) = match &self.filesystem {
            Filesystem::Denied => {
                return Err(AutomationError::PathNotAuthorized("automation filesystem access is not granted: read authority is absent".into()));
            }
            Filesystem::TrustedLocal => {
                let fonts = photocraft_engine::document_fonts::activate(path);
                let (opened, source) = files::open_with_raw_source(path, &opts, keep_raw_source)?;
                (opened, Some(requested.to_string()), source, fonts)
            }
            Filesystem::Workspace(workspace) => {
                let (bytes, save_path) = workspace.read_with_save_path(requested)?;
                let fonts = workspace.activate_document_fonts(requested);
                (files::open_bytes_with_options(name, &bytes, &opts)?, save_path, keep_raw_source.then_some(bytes), fonts)
            }
        };
        // Preferences › Raw Defaults › Resolution, as the app's File › Open applies it.
        file_cmds::raw_defaults(&self.session, &o.warnings, &mut o.document);
        // A missing preset still needs a diagnostic when there was no reason to retain the source.
        let bytes = raw_source.as_deref().unwrap_or_default();
        file_cmds::apply_raw_opening_preset(&self.session, name, bytes, &mut o.document, &mut o.warnings)?;
        let path = match file_cmds::template_name(&self.session, requested) {
            Some(untitled) => {
                o.document.name = untitled;
                None
            }
            None => save_path,
        };
        let index = self.session.add_document(o.document, path.filter(|_| !o.source_read_only));
        if let Some(st) = self.session.active_mut() {
            st.source_read_only = o.source_read_only;
        }
        let d = &self.session.documents()[index];
        if let Some(source) = source {
            self.sources.insert(d.doc.id.0, source);
        }
        let mut warnings = o.warnings;
        warnings.extend(document_fonts.warnings);
        warnings.extend(photocraft_engine::type_extra_cmds::missing_font_warnings(&d.doc));
        Ok(json!({
            "index": index,
            "name": d.doc.name,
            "width": d.doc.size.width,
            "height": d.doc.size.height,
            "layers": d.doc.layer_count(),
            "warnings": warnings,
            "documentFonts": document_fonts.families,
        }))
    }

    /// Where on disk the file `requested` names is, spelled one way for every spelling of it.
    fn source_of(&self, requested: &str) -> Option<PathBuf> {
        let location = match &self.filesystem {
            Filesystem::Denied => return None,
            Filesystem::TrustedLocal => PathBuf::from(requested),
            Filesystem::Workspace(workspace) => workspace.location(requested)?,
        };
        Some(std::fs::canonicalize(&location).unwrap_or(location))
    }

    /// [`Self::source_of`] for a file just written to `requested`: located by the write authority.
    fn saved_source_of(&self, requested: &str) -> Option<PathBuf> {
        let location = match &self.filesystem {
            Filesystem::Denied => return None,
            Filesystem::TrustedLocal => PathBuf::from(requested),
            Filesystem::Workspace(workspace) => workspace.write_location(requested)?,
        };
        Some(std::fs::canonicalize(&location).unwrap_or(location))
    }

    fn replaces_source(&self, requested: &str, source: &Path) -> bool {
        if let Filesystem::Workspace(workspace) = &self.filesystem {
            return workspace.replaces_file(requested, source);
        }
        self.saved_source_of(requested).is_some_and(|target| target == source)
    }

    /// `requested` was just written from document `saver`, a copy or not, and is the file `written`. Any other open
    /// document that was that file loses its path and reads as unsaved, as in the desktop app, so its next save
    /// without a path is refused instead of writing over the new file (#27260). Returns a warning naming each one.
    fn detach_others_from_file(&mut self, requested: &str, written: Option<&Path>, saver: u64) -> Vec<String> {
        let on_disk = |path: &str| match &self.filesystem {
            Filesystem::Denied => None,
            Filesystem::TrustedLocal => Some(PathBuf::from(path)),
            Filesystem::Workspace(workspace) => workspace.write_location(path),
        };
        let target = on_disk(requested);
        let others: Vec<_> = self
            .session
            .documents()
            .iter()
            .enumerate()
            .filter(|(_, d)| {
                d.doc.id.0 != saver
                    && ((written.is_some() && self.sources.get(&d.doc.id.0).map(PathBuf::as_path) == written)
                        // The path as well: `file.open` records no source, and a link the write replaced names the new
                        // file, not the one the document was read from.
                        || d.path.as_deref().and_then(on_disk).zip(target.as_ref()).is_some_and(|(path, target)| file_cmds::same_file(path, target)))
            })
            .map(|(index, d)| (index, d.doc.id))
            .collect();
        let mut warnings = Vec::new();
        for (index, id) in others {
            // A source that was not replaced (the file behind a replaced link) stays: a lossy export must not overwrite it.
            if self.sources.get(&id.0).map(PathBuf::as_path) == written {
                self.sources.remove(&id.0);
            }
            // Not through `on_doc`: switching documents would end the saver's Find and Replace round.
            if let Some(d) = self.session.document_mut(id) {
                d.path = None;
                // No revision ever equals this, so the document reads as unsaved until it is saved again.
                d.saved_revision = u64::MAX;
                warnings.push(format!(
                    "document {index} ('{}') no longer has a file and is marked unsaved: this save replaced it; pass `path` to save that document",
                    d.doc.name
                ));
            }
        }
        warnings
    }

    /// The index of the open document read from `source`, if one is open.
    fn open_index_of(&self, source: &Path) -> Option<usize> {
        self.session.documents().iter().position(|d| self.sources.get(&d.doc.id.0).is_some_and(|s| s == source))
    }

    /// Place a file into a document as a Smart Object layer: the capability-scoped counterpart
    /// of `file.placeEmbedded`, which reads an ambient path and is therefore refused in
    /// automation (#2810). `path` resolves beneath the read root the way `open` resolves one,
    /// and `params` carries the command's own options (`scale`, `fit`, `center`,
    /// `approveHighMemory`).
    pub fn place(&mut self, index: Option<usize>, path: &str, params: &Value) -> Result<Value, AutomationError> {
        self.on_doc(index, |this| {
            let mut opts = params.as_object().cloned().unwrap_or_default();
            opts.insert("path".into(), json!(path));
            // Where ambient paths are allowed the command reads the file itself, as everywhere else.
            if matches!(&this.filesystem, Filesystem::TrustedLocal) {
                return this.command_run("file.placeEmbedded", Value::Object(opts));
            }
            let bytes = match &this.filesystem {
                Filesystem::Workspace(workspace) => workspace.read(path)?,
                _ => {
                    return Err(AutomationError::PathNotAuthorized("automation filesystem access is not granted: read authority is absent".into()));
                }
            };
            let name = Path::new(path).file_name().and_then(|name| name.to_str()).unwrap_or(path);
            this.sync_jobs();
            // The bytes are already in memory and the path resolved beneath the root capability, so
            // placing them needs no filesystem check of its own (`place_bytes` is the command body).
            Ok(file_cmds::place_bytes(&mut this.session, name, bytes, None, &Value::Object(opts))?)
        })
    }

    /// Replace a smart object's contents with a file from the read root: the capability-scoped
    /// `layer.smartObjects.replaceContents`, which takes an ambient `path` and is refused in
    /// automation (#8061). `params` is the command's own (`layer`, `fit`).
    pub fn replace_smart_object(&mut self, index: Option<usize>, path: &str, params: &Value) -> Result<Value, AutomationError> {
        self.on_doc(index, |this| {
            let mut opts = params.as_object().cloned().unwrap_or_default();
            opts.insert("path".into(), json!(path));
            if matches!(&this.filesystem, Filesystem::TrustedLocal) {
                return this.command_run("layer.smartObjects.replaceContents", Value::Object(opts));
            }
            // A bad `fit` is refused before the file is read, as the command itself does.
            photocraft_engine::smart_cmds::Fit::from_params("layer.smartObjects.replaceContents", params)?;
            let bytes = match &this.filesystem {
                Filesystem::Workspace(workspace) => workspace.read(path)?,
                _ => {
                    return Err(AutomationError::PathNotAuthorized("automation filesystem access is not granted: read authority is absent".into()));
                }
            };
            let name = Path::new(path).file_name().and_then(|name| name.to_str()).unwrap_or(path);
            this.sync_jobs();
            Ok(photocraft_engine::smart_cmds::replace_contents_from_bytes(&mut this.session, &Value::Object(opts), name, bytes)?)
        })
    }

    /// Export each exported layer of a document as its own file beneath the write root: the
    /// capability-scoped `file.export.layersToFiles`, which takes an ambient `dir` and is
    /// therefore refused in automation (#3216). The bytes come from the command's own core, so
    /// both paths write the same files. The write capability refuses to overwrite a file that
    /// already exists, where the ambient command would, and it creates the directory before the
    /// export runs, so a refused export can leave an empty directory behind — never a file.
    pub fn export_layers(&mut self, index: Option<usize>, dir: &str, params: &Value) -> Result<Value, AutomationError> {
        self.on_doc(index, |this| {
            if matches!(&this.filesystem, Filesystem::TrustedLocal) {
                let mut opts = params.as_object().cloned().unwrap_or_default();
                opts.insert("dir".into(), json!(dir));
                return this.command_run("file.export.layersToFiles", Value::Object(opts));
            }
            this.sync_jobs();
            let workspace = match &this.filesystem {
                Filesystem::Workspace(workspace) => workspace,
                _ => return Err(AutomationError::PathNotAuthorized("automation filesystem access is not granted: write authority is absent".into())),
            };
            let mut outputs = workspace.export_sequence(dir)?;
            let report = file_cmds::export_layers_report_with(&this.session, params, |name, bytes| {
                outputs.write(name, bytes).map_err(|e| photocraft_engine::EngineError::Other(e.to_string()))
            });
            let (written, skipped, warnings) = match report {
                Ok(report) => (Ok(report.files), report.skipped, report.warnings),
                Err(error) => (Err(error), Vec::new(), Vec::new()),
            };
            let mut result = exported(dir, written, &mut outputs)?;
            result["skipped"] = json!(skipped);
            if !warnings.is_empty() {
                result["warnings"] = json!(warnings);
            }
            Ok(result)
        })
    }

    /// Export each data set of a document as its own file (a layered PSD unless `format` names another) beneath the write root: the
    /// capability-scoped `file.export.dataSetsAsFiles` (#3216). As in the command, the whole
    /// batch is planned first and colliding names are refused before any file is written; the
    /// directory itself is created before that, so a refused batch can leave it empty behind.
    pub fn export_data_sets(&mut self, index: Option<usize>, dir: &str, params: &Value) -> Result<Value, AutomationError> {
        self.on_doc(index, |this| {
            if matches!(&this.filesystem, Filesystem::TrustedLocal) {
                let mut opts = params.as_object().cloned().unwrap_or_default();
                opts.insert("dir".into(), json!(dir));
                return this.command_run("file.export.dataSetsAsFiles", Value::Object(opts));
            }
            this.sync_jobs();
            let workspace = match &this.filesystem {
                Filesystem::Workspace(workspace) => workspace,
                _ => return Err(AutomationError::PathNotAuthorized("automation filesystem access is not granted: write authority is absent".into())),
            };
            let mut outputs = workspace.export_sequence(dir)?;
            let report = photocraft_engine::export_data_sets_report_with(&this.session, params, |name, bytes| {
                outputs.write(name, bytes).map_err(|e| photocraft_engine::EngineError::Other(e.to_string()))
            });
            // The sets a missing replacement image left out or stopped at, as the command says (#13767).
            let (written, report) = match report {
                Ok(report) => (Ok(report.files.clone()), Some(report)),
                Err(error) => (Err(error), None),
            };
            let mut result = exported(dir, written, &mut outputs)?;
            if let Some(report) = report {
                let full = report.json(Vec::new());
                for key in ["warnings", "skipped", "stopped"] {
                    if let Some(value) = full.get(key) {
                        result[key] = value.clone();
                    }
                }
            }
            Ok(result)
        })
    }

    /// Import a data set CSV from the read root: the capability-scoped
    /// `file.import.variableDataSets`, which takes an ambient `path` and is therefore refused
    /// in automation (#3216). The file is read beneath the root the way `open` reads one and
    /// handed to the command's own parser over the text it already has.
    pub fn import_data_sets(&mut self, index: Option<usize>, path: &str, params: &Value) -> Result<Value, AutomationError> {
        self.on_doc(index, |this| {
            if matches!(&this.filesystem, Filesystem::TrustedLocal) {
                let mut opts = params.as_object().cloned().unwrap_or_default();
                opts.insert("path".into(), json!(path));
                return this.command_run("file.import.variableDataSets", Value::Object(opts));
            }
            let text = match &this.filesystem {
                Filesystem::Workspace(workspace) => {
                    let bytes = workspace.read(path)?;
                    photocraft_engine::decode_data_sets(&bytes, params)?
                }
                _ => return Err(AutomationError::PathNotAuthorized("automation filesystem access is not granted: read authority is absent".into())),
            };
            this.sync_jobs();
            Ok(photocraft_engine::import_data_sets_text(&mut this.session, &text, params)?)
        })
    }

    /// The PDF/X options `params` ask for the document at `index`. A profile named by its file is
    /// read with this session's read authority, as an opened image is: its bytes go into the PDF.
    pub(crate) fn pdf_options(&self, index: Option<usize>, params: &file_cmds::PdfParams) -> Result<photocraft_io::PdfOptions, AutomationError> {
        let bad = |e: String| AutomationError::BadRequest(e);
        let file = params.profile.as_deref().filter(|spec| file_cmds::names_a_profile_file(spec));
        let request = match (file, &self.filesystem) {
            (Some(spec), Filesystem::Workspace(workspace)) => {
                let icc = workspace.read(spec)?;
                let named = file_cmds::PdfParams { profile: None, ..params.clone() };
                let request = file_cmds::PdfRequest::resolve_automated(self.session.color(), &named).map_err(|e| bad(e.to_string()))?;
                request.map(|request| request.with_output(&icc)).transpose().map_err(|e| bad(e.to_string()))?
            }
            (Some(_), Filesystem::Denied) => {
                return Err(AutomationError::PathNotAuthorized("automation filesystem access is not granted: read authority is absent".into()));
            }
            (_, Filesystem::TrustedLocal) => file_cmds::PdfRequest::resolve(self.session.color(), params).map_err(|e| bad(e.to_string()))?,
            (None, _) => file_cmds::PdfRequest::resolve_automated(self.session.color(), params).map_err(|e| bad(e.to_string()))?,
        };
        let doc = &self.session.documents()[self.doc_index(index)?].doc;
        Ok(request.map(|request| request.options_for(doc)).transpose().map_err(|e| bad(e.to_string()))?.unwrap_or_default())
    }

    /// Save (`.pcraft` or any export format by extension). With no path,
    /// saves to the document's own path.
    pub fn save(&mut self, index: Option<usize>, path: Option<&Path>, format: Option<&str>, opts: &ExportOptions) -> Result<Value, AutomationError> {
        let staged = self.stage_save(index, path, format, opts)?;
        self.commit_save(staged)
    }

    /// [`Self::save`] to each of `targets` (a path, and a format that overrides its extension), in their order.
    /// Every target is taken up to its write before the first is written: a target that the document, its format
    /// or its options refuse, or that does not encode, leaves all of them as they were (#27731). Among several
    /// targets of a trusted local session so does a read-only file, which a save never replaces. Each file is
    /// therefore the document as it is now, not as an earlier target's save leaves it (a save names the document
    /// after its file), and every encoded file is in memory until the first is written. A `.pcraft` directory bundle
    /// is the exception: it is encoded when it is written.
    ///
    /// A write that fails, or that the session's write authority refuses, leaves the targets before it written:
    /// the error holds their results. When every target is written, the session ends as after a save to each in
    /// turn. The caller keeps the targets apart: each is checked as the session is before the first write, so a
    /// file that is named twice is written twice.
    pub fn save_all(&mut self, index: Option<usize>, targets: &[(&Path, Option<&str>)], opts: &ExportOptions) -> Result<Vec<Value>, Box<SaveAllError>> {
        let mut staged = Vec::with_capacity(targets.len());
        for (at, (path, format)) in targets.iter().enumerate() {
            // A single target is left to its write, which refuses it in the same way.
            let several_local = targets.len() > 1 && matches!(&self.filesystem, Filesystem::TrustedLocal);
            let read_only = if several_local { files::refuse_read_only(path) } else { Ok(()) };
            match read_only.and_then(|()| self.stage_save(index, Some(path), *format, opts)) {
                Ok(save) => staged.push(save),
                Err(error) => {
                    self.keep_warnings_of(staged);
                    return Err(Box::new(SaveAllError { at, error, written: Vec::new() }));
                }
            }
        }
        let mut written = Vec::with_capacity(staged.len());
        let mut staged = staged.into_iter();
        while let Some(save) = staged.next() {
            match self.commit_save(save) {
                Ok(result) => written.push(result),
                Err(error) => {
                    self.keep_warnings_of(staged);
                    return Err(Box::new(SaveAllError { at: written.len(), error, written }));
                }
            }
        }
        Ok(written)
    }

    /// Staged saves that are not written after all: what their encoding reported stays for the caller, as it does
    /// after a failed write.
    fn keep_warnings_of(&mut self, unwritten: impl IntoIterator<Item = StagedSave>) {
        for save in unwritten {
            let warnings = match save.file {
                StagedFile::Local(file) => file.unwritten(),
                StagedFile::Encoded { warnings, .. } => warnings,
            };
            for warning in files::kept_after_failed_write(warnings) {
                if !self.pending_diagnostics.contains(&warning) {
                    self.pending_diagnostics.push(warning);
                }
            }
        }
    }

    /// [`Self::save`] up to its write: the target is known, neither the document nor the format or the options
    /// refuse the save, and the file is encoded, except a `.pcraft` directory bundle of a trusted local session
    /// ([`files::Staged`]). The session's write authority is asked at the write.
    fn stage_save(&mut self, index: Option<usize>, path: Option<&Path>, format: Option<&str>, opts: &ExportOptions) -> Result<StagedSave, AutomationError> {
        let i = self.doc_index(index)?;
        // The file keeps the Layer Mask Display Options the document shows, also inherited ones.
        self.session.own_mask_overlay(i);
        let (stored_path, doc) = {
            let state = &self.session.documents()[i];
            (state.path.clone(), state.doc.clone())
        };
        let target: PathBuf = match (path, stored_path.as_deref()) {
            (Some(p), _) => p.to_path_buf(),
            // Like the desktop's File › Save: without a new path, only a layered file is written
            // back, in its own format; a flattened or converted copy never replaces it (#416).
            (None, Some(p)) => {
                let own = file_cmds::extension(p);
                let written = format.map(|f| f.trim_start_matches('.').to_ascii_lowercase()).or_else(|| own.clone());
                if !file_cmds::holds_at(&doc, p) || written != own {
                    let lost = file_cmds::losses_at(&doc, p);
                    let why = if lost.is_empty() { String::new() } else { format!(" (it can't keep: {})", lost.join("; ")) };
                    return Err(AutomationError::BadRequest(format!(
                        "pass `path`: without one, only a PSD, PSB, .pcraft or OpenRaster file that holds the whole document is written back, in its own format, so `{p}` was left unchanged{why}"
                    )));
                }
                PathBuf::from(p)
            }
            (None, None) => {
                return Err(AutomationError::BadRequest("document has no path; pass `path`".into()));
            }
        };
        let target_text = target.to_str().ok_or_else(|| AutomationError::BadRequest("automation paths must be valid UTF-8".into()))?;
        let effective =
            format.map(|f| f.trim_start_matches('.').to_ascii_lowercase()).or_else(|| target.extension().map(|ext| ext.to_string_lossy().to_ascii_lowercase()));
        if file_cmds::mockup_export_loses_editability(&doc, effective.as_deref())
            && (stored_path.as_deref() == Some(target_text) || self.sources.get(&doc.id.0).is_some_and(|source| self.replaces_source(target_text, source)))
        {
            return Err(AutomationError::BadRequest("Export the mockup to a different file to preserve the editable original.".into()));
        }
        // Headless edits and saves often run back to back, before the idle pool drains.
        // Free unused filter buffers before allocating the encoder's working set (#1637).
        photocraft_raster::scratch::release();
        let file = match &self.filesystem {
            Filesystem::Denied => {
                return Err(AutomationError::PathNotAuthorized("automation filesystem access is not granted: write authority is absent".into()));
            }
            Filesystem::TrustedLocal => {
                let writer = self.writers.entry(doc.id.0).or_default();
                let renderer = self.renderer.as_mut().map(|b| &mut **b as &mut dyn photocraft_io::BandRenderer);
                StagedFile::Local(files::stage(&doc, &target, format, opts, Some(writer), renderer)?)
            }
            Filesystem::Workspace(_) => {
                // Only the target is granted: a linked smart object's stored path is document
                // data, so PSD export writes that layer as pixels instead of embedding the file.
                let opts = ExportOptions { read_linked_files: false, ..opts.clone() };
                let (bytes, warnings) = files::save_bytes_with_renderer(
                    &doc,
                    target_text,
                    format,
                    &opts,
                    self.renderer.as_mut().map(|b| &mut **b as &mut dyn photocraft_io::BandRenderer),
                )?;
                StagedFile::Encoded { bytes, warnings }
            }
        };
        let target_text = target_text.to_owned();
        Ok(StagedSave { index: i, doc, target, target_text, format: format.map(str::to_owned), file })
    }

    /// Writes a staged save and records it in the session, as [`Self::save`] ends.
    fn commit_save(&mut self, staged: StagedSave) -> Result<Value, AutomationError> {
        let StagedSave { index: i, doc, target, target_text, format, file } = staged;
        let (target_text, format) = (target_text.as_str(), format.as_deref());
        let mut warnings = match file {
            StagedFile::Local(file) => {
                let writer = self.writers.entry(doc.id.0).or_default();
                // Export warnings of a failed write stay in `pending_diagnostics`, whatever the
                // renderer does with `push_diagnostic`.
                file.write(
                    &target,
                    Some(writer),
                    self.renderer.as_mut().map(|b| &mut **b as &mut dyn photocraft_io::BandRenderer),
                    &mut self.pending_diagnostics,
                )?
            }
            StagedFile::Encoded { bytes, warnings } => {
                if let Err(error) = self.write_render(&target, &bytes) {
                    // Keep the export diagnostics for the caller, as the local save path does:
                    // they are reported with the write error and by the next drain, even when the
                    // renderer's `push_diagnostic` is the default no-op.
                    self.pending_diagnostics.extend(files::kept_after_failed_write(warnings));
                    return Err(error);
                }
                warnings
            }
        };
        warnings.extend(photocraft_engine::type_extra_cmds::missing_font_warnings(&doc));
        // Copy or not, another document that was that file no longer is: opening it reads what was written.
        let written = self.saved_source_of(target_text);
        warnings.extend(self.detach_others_from_file(target_text, written.as_deref(), doc.id.0));
        // A layered document save (PSD, PSB, OpenRaster or .pcraft) that holds the whole document is a
        // full write, not a flattened copy: record the current revision as saved so the session
        // stops reporting `dirty`, and make the file the document's path. A flat export (PNG,
        // JPEG, …), or an OpenRaster file that drops part of it, is a copy and leaves both alone
        // (#1547, #3806).
        let ext =
            format.map(|f| f.trim_start_matches('.').to_ascii_lowercase()).or_else(|| target.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()));
        if ext.as_deref().is_some_and(|e| file_cmds::holds(&doc, e)) {
            // Saving by index must not retarget the next automation command.
            self.on_doc(Some(i), |this| {
                this.session.saved_to(target.to_string_lossy().into_owned());
                // The document is now the file it was written to, not the one it was read from:
                // opening the original again reads it afresh, and opening the new file returns
                // this document (#19193).
                // The write target names it, not the read roots (a write-only root has none).
                this.sources.remove(&doc.id.0);
                if let Some(source) = written {
                    this.sources.insert(doc.id.0, source);
                }
                // History Options › Automatically Create New Snapshot When Saving (#2966).
                photocraft_engine::history_options_cmds::snapshot_on_save(&mut this.session);
                Ok(())
            })?;
        } else {
            // A copy over the document's own file (a flat export, or a file that drops part of the document) leaves the
            // document as unsaved as it was, but Revert goes back to the canvas that was written. Its own file is the
            // one it has now: among several targets, an earlier one may have become it.
            let stored_path = self.session.documents()[i].path.as_deref();
            let own = stored_path == Some(target_text)
                || (matches!(&self.filesystem, Filesystem::TrustedLocal) && stored_path.is_some_and(|own| file_cmds::same_file(target_text, own)))
                || self.sources.get(&doc.id.0).is_some_and(|source| self.replaces_source(target_text, source));
            if own {
                let written = doc.canvas_state;
                self.on_doc(Some(i), |this| {
                    if let Some(state) = this.session.active_mut() {
                        state.own_file_rewritten(written);
                    }
                    Ok(())
                })?;
            }
        }
        Ok(json!({ "path": target.to_string_lossy(), "warnings": warnings }))
    }

    /// Write rendered bytes through the configured write authority.
    pub fn write_render(&self, path: &Path, bytes: &[u8]) -> Result<(), AutomationError> {
        let requested = path.to_str().ok_or_else(|| AutomationError::BadRequest("automation paths must be valid UTF-8".into()))?;
        match &self.filesystem {
            Filesystem::Denied => Err(AutomationError::PathNotAuthorized("automation filesystem access is not granted: write authority is absent".into())),
            Filesystem::TrustedLocal => photocraft_format::atomic_write(path, bytes).map_err(|error| AutomationError::Io(error.to_string())),
            Filesystem::Workspace(workspace) => workspace.write(requested, bytes),
        }
    }

    pub fn inspect(&self, index: Option<usize>) -> Result<Value, AutomationError> {
        let i = self.doc_index(index)?;
        Ok(photocraft_engine::inspect::document(&self.session.documents()[i]))
    }

    pub fn render_png(&mut self, index: Option<usize>, max_side: u32) -> Result<Vec<u8>, AutomationError> {
        let i = self.doc_index(index)?;
        let doc = &self.session.documents()[i].doc;
        if !matches!(&self.filesystem, Filesystem::TrustedLocal) {
            crate::budgets::check_preview(doc.size.width, doc.size.height, max_side)?;
        }
        let (png, warnings) = files::render_png_with_warnings(doc, max_side, self.renderer.as_mut().map(|b| &mut **b as &mut dyn photocraft_io::BandRenderer))?;
        // Kept here so `drain_diagnostics` returns them whatever the renderer does with
        // `push_diagnostic`.
        self.pending_diagnostics.extend(warnings);
        if !matches!(&self.filesystem, Filesystem::TrustedLocal) {
            crate::budgets::check_png(png.len())?;
        }
        Ok(png)
    }

    pub fn session_list(&self) -> Value {
        photocraft_engine::inspect::session(&self.session)
    }

    pub fn select(&mut self, index: usize) -> Result<Value, AutomationError> {
        let index = self.doc_index(Some(index))?;
        self.session.set_active(index);
        Ok(self.session_list())
    }

    pub fn close(&mut self, index: Option<usize>) -> Result<Value, AutomationError> {
        let i = self.doc_index(index)?;
        if let Some(d) = self.session.close(i) {
            let id = d.doc.id;
            self.writers.remove(&id.0);
            self.sources.remove(&id.0);
            // Release this document's GPU caches now instead of keeping them until another
            // document renders or the server exits.
            if let Some(r) = self.renderer.as_mut() {
                r.forget_document(id);
            }
        }
        // The closed document's buffers went to the scratch pool: hand them back to the OS.
        photocraft_raster::scratch::release();
        Ok(self.session_list())
    }

    pub fn command_list(&self) -> Value {
        Value::Array(command_specs().iter().map(|c| photocraft_engine::commands::list_entry(&self.session, c, self.session.disabled_reason(c.id))).collect())
    }

    pub fn command_run(&mut self, id: &str, params: Value) -> Result<Value, AutomationError> {
        self.command_start(id, params, true)
    }

    /// Run a command; with `wait` false, a job-capable command (filters, Content-Aware Fill,
    /// Photomerge, …) runs in the background and this returns `{"job": id}` at once (poll with
    /// `jobs.list`, stop with `jobs.cancel`). Other commands finish before returning either way.
    pub fn command_start(&mut self, id: &str, params: Value, wait: bool) -> Result<Value, AutomationError> {
        let params = match self.admit(id, params)? {
            Admitted::Run(params) => params,
            Admitted::Done(value) => return Ok(value),
        };
        // Commands such as `file.close`, `file.closeAll` and `file.closeOthers` remove
        // documents directly through the session, so release their GPU caches here too.
        let before = self.document_ids();
        let result = if wait {
            self.session.execute(id, params).map_err(AutomationError::from)
        } else {
            self.session.start(id, params).map_err(AutomationError::from).map(|started| match started {
                Started::Done(v) => v,
                Started::Job(job) => json!({"job": job.0, "pending": true}),
            })
        };
        self.forget_removed_documents(&before);
        result
    }

    /// Start a command for a caller that waits without holding the session: a job-capable
    /// command runs in the background and returns its job, to follow with [`Self::job_poll`]
    /// and stop with [`Self::job_abandon`]. Other commands finish here.
    pub fn command_begin(&mut self, id: &str, params: Value) -> Result<Started, AutomationError> {
        let params = match self.admit(id, params)? {
            Admitted::Run(params) => params,
            Admitted::Done(value) => return Ok(Started::Done(value)),
        };
        let before = self.document_ids();
        let started = self.session.start(id, params);
        self.forget_removed_documents(&before);
        let started = started?;
        if let Started::Job(job) = started {
            self.waited.insert(job, None);
        }
        Ok(started)
    }

    /// Where a job from [`Self::command_begin`] is. Once it has ended this returns its result
    /// and forgets the job. Never blocks.
    pub fn job_poll(&mut self, job: JobId) -> JobPoll {
        // A finished job stays in the running list until it is applied.
        self.sync_jobs();
        if let Some(info) = self.session.job(job) {
            return JobPoll::Running(info.progress, info.message);
        }
        let outcome = self.waited.remove(&job).flatten();
        JobPoll::Ended(match outcome {
            Some(event) => match event.outcome {
                JobOutcome::Done(value) => Ok(value),
                JobOutcome::Failed(error) => Err(event.error.map(AutomationError::from).unwrap_or(AutomationError::Other(error))),
                JobOutcome::Cancelled => Err(photocraft_engine::EngineError::Cancelled.into()),
            },
            // Ended without this session seeing it end (not expected): `wait_job` reads the
            // recent-jobs list and does not block for a job that is no longer running.
            None => self.session.wait_job(job).map_err(Into::into),
        })
    }

    /// Stop waiting on `job`: cancel it if it is still running (the document stays unchanged)
    /// and forget it. Returns how the job really ended: `Cancelled` only when this call cancelled
    /// it. A job that ended first (another request applied it) keeps its result, and one that
    /// cannot be cancelled (printing) is reported as still running.
    pub fn job_abandon(&mut self, job: JobId) -> Result<Value, AutomationError> {
        if self.session.cancel_job(job) {
            self.waited.remove(&job);
            return Err(photocraft_engine::EngineError::Cancelled.into());
        }
        match self.job_poll(job) {
            JobPoll::Ended(result) => result,
            JobPoll::Running(..) => {
                self.waited.remove(&job);
                Err(AutomationError::Other(format!("job {} cannot be cancelled and is still running; check jobs.list for its outcome", job.0)))
            }
        }
    }

    /// Default the params, authorize an untrusted command and apply finished jobs. Render Video
    /// runs here for an untrusted session, with its own write capability.
    fn admit(&mut self, id: &str, params: Value) -> Result<Admitted, AutomationError> {
        let params = if params.is_null() { json!({}) } else { params };
        if !matches!(&self.filesystem, Filesystem::TrustedLocal) {
            if id == RENDER_VIDEO {
                return self.render_video(params, |_, _| true).map(Admitted::Done);
            }
            photocraft_engine::registry::spec(id)?;
            authorize_engine_command(id, &params)?;
        }
        // Background jobs that finished since the last request (or batch step) are applied first.
        self.sync_jobs();
        Ok(Admitted::Run(params))
    }

    fn document_ids(&self) -> Vec<photocraft_doc::DocId> {
        self.session.documents().iter().map(|st| st.doc.id).collect()
    }

    /// Release the writer and GPU caches of every document a command removed.
    fn forget_removed_documents(&mut self, before: &[photocraft_doc::DocId]) {
        let after: std::collections::HashSet<_> = self.document_ids().into_iter().collect();
        let removed: Vec<_> = before.iter().copied().filter(|id| !after.contains(id)).collect();
        for id in removed {
            self.writers.remove(&id.0);
            self.sources.remove(&id.0);
            if let Some(r) = self.renderer.as_mut() {
                r.forget_document(id);
            }
        }
    }
}

impl Headless {
    /// A direct automation Render Video uses only the launch-time write capability. Nested
    /// engine actions still reject this filesystem command until they can carry capabilities.
    pub(crate) fn render_video(&mut self, params: Value, progress: impl FnMut(usize, usize) -> bool) -> Result<Value, AutomationError> {
        self.sync_jobs();
        let Filesystem::Workspace(workspace) = &self.filesystem else {
            return Err(AutomationError::PathNotAuthorized("automation filesystem access is not granted: write authority is absent".into()));
        };
        // As a trusted session: a command listed as disabled doesn't run (#26991). This is the
        // reason `command.list` reports: the precondition and a job still running on the document.
        if let Some(why) = self.session.disabled_reason_with(RENDER_VIDEO, &params) {
            return Err(photocraft_engine::EngineError::Disabled(RENDER_VIDEO.into(), why).into());
        }
        let dir = params.get("dir").and_then(Value::as_str).ok_or_else(|| AutomationError::BadRequest("renderVideo needs `dir`".into()))?;
        let mut outputs = workspace.export_sequence(dir)?;
        let result = photocraft_engine::render_video_with(
            &self.session,
            &params,
            |name, bytes| outputs.write(name, bytes).map_err(|e| photocraft_engine::EngineError::Other(e.to_string())),
            progress,
        );
        match result {
            Ok(value) => {
                outputs.commit();
                Ok(value)
            }
            Err(error) => {
                outputs.cleanup()?;
                Err(error.into())
            }
        }
    }
}

/// Common tail of the two capability-scoped exports: the sequence keeps what it wrote, or drops
/// every file it created, so a half-finished export never looks like a finished one.
fn exported(dir: &str, written: photocraft_engine::Result<Vec<String>>, outputs: &mut ExportSequence) -> Result<Value, AutomationError> {
    match written {
        Ok(names) => {
            outputs.commit();
            let files: Vec<String> = names.iter().map(|name| format!("{dir}/{name}")).collect();
            let count = files.len();
            Ok(json!({"files": files, "count": count}))
        }
        Err(error) => {
            outputs.cleanup()?;
            Err(error.into())
        }
    }
}

#[cfg(test)]
mod waited_error_tests {
    use super::*;

    #[test]
    fn waited_job_keeps_typed_failure() {
        let mut headless = Headless::trusted_local();
        let id = JobId(123);
        let error = photocraft_engine::EngineError::PsdHardBudget { name: "large.psd".into(), required: 9000, limit: 4000, free_memory: None };
        headless.waited.insert(
            id,
            Some(JobEvent {
                id,
                command: "file.open".into(),
                label: "Open".into(),
                document: None,
                outcome: JobOutcome::Failed(error.to_string()),
                error: Some(error),
            }),
        );
        assert!(matches!(
            headless.job_poll(id),
            JobPoll::Ended(Err(AutomationError::Engine(photocraft_engine::EngineError::PsdHardBudget { required: 9000, limit: 4000, .. })))
        ));
    }
}
