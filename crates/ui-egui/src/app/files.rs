use craft::behavior::PixelSize;
use craft::ui::patterns::form_dialogs::DocumentOptions;
use photocraft_engine::color_cmds::ColorExt;

use super::{
    DocId, ExportSettings, FormatChoices, PhotocraftApp, SAVE_OPTIONS_OPEN, SaveKind, Value, file_open, jobs_ui, json, notices, open_prompt, other_files,
    plain_raster, preset_files_ui, saved_revision_after_write,
};
use crate::{dds_options_ui, jpeg_options_ui, pdf_options_ui, targa_options_ui, tiff_options_ui};

/// Why a Save that names no file is refused on a held document ([`PhotocraftApp::detach_others_from_file`]).
pub(crate) const FILE_IN_QUESTION: &str =
    "another document may just have been saved over this document's file; try again once both files can be read, or save it under a new name";

/// Why automation got no working space from its profile file.
enum ProfileRead {
    /// The automation read capability is absent or denied access.
    Denied,
    /// The path could not be resolved or its file could not be read.
    Failed,
}

impl PhotocraftApp {
    /// Record `path` as the most-recently-opened file (File › Open Recent): de-duplicated, newest
    /// first, capped at Preferences › File Handling › Recent File List Contains. The list lives in
    /// the preferences (`fileHandling.recentFiles`), so it survives a restart; `ui.recent_files`
    /// mirrors it for the menus and the Home screen. The time goes with it
    /// (`fileHandling.recentOpened`), for the Home screen's Recent column. Save calls this too
    /// (#4400), so the time is that of the last open or save, which keeps the column in the
    /// list's order.
    pub fn push_recent(&mut self, path: &str) {
        let cap = self.recent_cap();
        let opened = chrono::Utc::now().timestamp();
        let mut r = self.session.prefs().file_handling.recent_files.clone();
        r.retain(|p| p != path);
        r.insert(0, path.to_string());
        let evicted: Vec<String> = if r.len() > cap { r[cap..].to_vec() } else { Vec::new() };
        r.truncate(cap);
        *self.ui.recent_files = r.clone();
        self.session.prefs.edit(|p| {
            let times = &mut p.file_handling.recent_opened;
            times.retain(|listed, _| r.contains(listed));
            if r.iter().any(|p| p == path) {
                times.insert(path.to_string(), opened);
            }
            p.file_handling.recent_files = r;
        });
        let mut cache = self.thumbnail_cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        cache.invalidate(path);
        for evicted_path in evicted {
            cache.invalidate(&evicted_path);
        }
    }

    /// File › Open Recent › Clear Recent File List.
    pub fn clear_recent(&mut self) {
        self.ui.recent_files.clear();
        self.session.prefs.edit(|p| {
            p.file_handling.recent_files.clear();
            p.file_handling.recent_opened.clear();
        });
        self.thumbnail_cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
    }

    /// Keep the recent files' pictures in `dir`, so the next start does not decode every photo on Home again.
    pub fn keep_recent_thumbnails(&mut self, dir: std::path::PathBuf) {
        self.thumbnail_cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner).keep_in(dir, &self.ui.recent_files);
    }

    /// Take one file off the recent list (the Home screen's × or Remove from Recent, #2691). The
    /// file stays on disk, and opening it again lists it again.
    pub fn remove_recent(&mut self, path: &str) {
        self.ui.recent_files.retain(|p| p != path);
        self.session.prefs.edit(|p| {
            p.file_handling.recent_files.retain(|r| r != path);
            p.file_handling.recent_opened.remove(path);
        });
        self.thumbnail_cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner).invalidate(path);
    }

    /// How many recent files to remember ("Recent File List Contains", 0–100).
    pub fn recent_cap(&self) -> usize {
        self.session.prefs().file_handling.recent_file_count.min(100) as usize
    }

    /// Mirror the stored recent-file list into the UI state (after loading the preferences, or
    /// when the Preferences dialog or an agent changes the list or its length), and forget the
    /// times of paths no longer on it, so clearing the list there clears them too. Cheap enough to
    /// run every frame: comparisons of at most 100 paths, no allocation unless something changed.
    pub fn sync_recent(&mut self) {
        let cap = self.recent_cap();
        let handling = &self.session.prefs().file_handling;
        let stored = &handling.recent_files;
        let want = stored.get(..cap.min(stored.len())).unwrap_or_default();
        if self.ui.recent_files.as_slice() != want {
            let mut cache = self.thumbnail_cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            for dropped in self.ui.recent_files.iter().filter(|path| !want.contains(path)) {
                cache.invalidate(dropped);
            }
            *self.ui.recent_files = want.to_vec();
        }
        if handling.recent_opened.keys().any(|path| !stored.contains(path)) {
            self.session.prefs.remember(|p| {
                let handling = &mut p.file_handling;
                let listed = &handling.recent_files;
                handling.recent_opened.retain(|path, _| listed.contains(path));
            });
        }
    }

    /// Open a file's bytes as a new document named `name`; returns the import warnings (also
    /// shown to the user). Files from disk go through [`open_file`](Self::open_file), which also
    /// remembers the path. Brush and gradient files go to the preset libraries instead.
    pub fn open_bytes(&mut self, name: &str, bytes: &[u8]) -> Result<Vec<String>, String> {
        self.open_bytes_from(name, bytes, None)
    }

    /// [`Self::open_bytes`] for a file read from `path` (File › Save writes back there; it goes
    /// to Open Recent), when known.
    pub(crate) fn open_bytes_from(&mut self, name: &str, bytes: &[u8], path: Option<&str>) -> Result<Vec<String>, String> {
        self.open_bytes_placed(name, bytes, path, None, None)
    }

    /// [`Self::open_bytes_from`] for a file dropped on a tab slot (`slot`) or opened as one of a
    /// set (`order`): both survive the inline decode, a memory prompt and the final placement.
    pub(crate) fn open_bytes_placed(
        &mut self,
        name: &str,
        bytes: &[u8],
        path: Option<&str>,
        slot: Option<usize>,
        order: Option<crate::jobs_ui::OpenOrder>,
    ) -> Result<Vec<String>, String> {
        self.open_bytes_placed_with(name, bytes, path, slot, order, Vec::new())
    }

    /// [`Self::open_bytes_placed`] with `extra` warnings from before the decode, shown and
    /// returned with the import's own.
    pub(crate) fn open_bytes_placed_with(
        &mut self,
        name: &str,
        bytes: &[u8],
        path: Option<&str>,
        slot: Option<usize>,
        order: Option<crate::jobs_ui::OpenOrder>,
        extra: Vec<String>,
    ) -> Result<Vec<String>, String> {
        if let Some(r) = preset_files_ui::open(self, name, bytes) {
            return r.map(|()| Vec::new());
        }
        // Decoded on a worker: a tab with progress appears now, the document when it's ready
        // (warnings are shown then).
        if self.background_jobs {
            jobs_ui::start_open(self, name, path.map(str::to_string), jobs_ui::bytes(bytes), slot, order)?;
            return Ok(extra);
        }
        let import = self.services.import.as_ref().ok_or("no importer configured")?;
        let opts = photocraft_io::ImportOptions {
            svg_scale: self.session.svg_open_scale.unwrap_or(1.0),
            keep_raw: self.session.prefs().raw_defaults.open_in_camera_raw,
            ..photocraft_engine::jobs::import_options(self.session.prefs())
        };
        // A PSD and a magic-detected TIFF both go through the typed IO path: only it carries
        // `PsdApprovalRequired` (and, for a PSD, the structured damaged flag), so a layered
        // TIFF's high-memory decision can raise its prompt instead of becoming a terminal
        // string. Every other format keeps the shell's import service. `detect` gets no name:
        // given one it falls back to the extension, and a `.tif` name alone is no TIFF.
        let typed_open = photocraft_io::is_psd(bytes) || photocraft_formats::detect("", bytes) == Some(photocraft_formats::Format::Tiff);
        let (mut doc, warnings, damaged) = if typed_open {
            // Read PSD damage as structured information in the same decode, not by
            // retrying an error or matching the text of a compatibility warning. A TIFF never
            // sets it: its layered import has no damaged-content confirmation.
            let (r, damaged) = match photocraft_io::import_for_open(name, bytes, &opts) {
                Ok(result) => result,
                Err(photocraft_io::IoError::PsdApprovalRequired { .. }) => {
                    jobs_ui::start_open(self, name, path.map(str::to_string), jobs_ui::bytes(bytes), slot, order)?;
                    // The job decodes the bytes alone, so these are shown now.
                    notices::io_warnings(self, name, &extra);
                    return Ok(extra);
                }
                Err(error) => return Err(error.to_string()),
            };
            (r.document, r.warnings, damaged)
        } else {
            let (doc, warnings) = import(name, bytes, &opts)?;
            (doc, warnings, false)
        };
        // Decode under the source name; only a successfully opened template becomes untitled.
        let opened_name = self.open_name(name);
        if opened_name != name {
            doc.name = opened_name.clone();
        }
        let name = &opened_name;
        // Preferences › Raw Defaults › Resolution, as the engine's open applies it.
        photocraft_engine::file_cmds::raw_defaults(&self.session, &warnings, &mut doc);
        // Edit › Color Settings policies apply on open; Ask When Opening holds the file back
        // until its prompt is answered, and later files wait behind it (`open_prompt`).
        // Missing fonts are read from the document itself: it may not be open yet (#4559).
        let mut warnings = file_open::with_missing_fonts_of(&doc, warnings);
        warnings.extend(extra);
        // A developed raw has no embedded profile to ask about.
        let developed = warnings.iter().any(|w| w.contains(photocraft_io::raw::DEVELOPED_NOTE));
        let question = self.session.color().open_question(&doc).filter(|_| !developed);
        open_prompt::arrive(
            self,
            open_prompt::Held {
                doc,
                read_only: photocraft_io::affinity::is_affinity(bytes) || photocraft_io::is_tx_texture(name, bytes),
                damage_pending: damaged,
                name: name.to_string(),
                path: path.map(str::to_string),
                warnings: warnings.clone(),
                // Even an inline open can wait behind a prompt while the file or opening preferences change.
                bytes: developed.then(|| std::sync::Arc::new(bytes.to_vec())),
                // Decoded from `bytes`: nothing says the file at `path` is what they were read from.
                file: None,
                slot,
                order,
                question,
                policy_applied: false,
                smart_object: false,
                smart_origins: Vec::new(),
            },
        );
        Ok(warnings)
    }

    /// Open bytes supplied by an authenticated automation client without
    /// invoking user-configured script-event paths outside the granted root.
    /// Returns the import warnings (also shown to the user). Brush and gradient
    /// files go to the preset libraries, as for interactive opens.
    pub fn open_automation_bytes(&mut self, name: &str, bytes: &[u8]) -> Result<Vec<String>, String> {
        self.open_automation_bytes_with_approval(name, bytes, false)
    }

    /// [`Self::open_automation_bytes`] with the caller's high-memory approval for the imported bytes.
    pub fn open_automation_bytes_with_approval(&mut self, name: &str, bytes: &[u8], approved: bool) -> Result<Vec<String>, String> {
        self.open_automation_bytes_typed(name, bytes, approved).map(|(warnings, _)| warnings).map_err(|error| error.to_string())
    }

    /// The import's warnings, and what was done with a document's color profile ([`Self::automation_open_policy`]).
    pub(crate) fn open_automation_bytes_typed(&mut self, name: &str, bytes: &[u8], approved: bool) -> photocraft_engine::Result<(Vec<String>, Option<Value>)> {
        let events_enabled = self.session.prefs().script_events.enabled;
        if events_enabled {
            self.session.edit_prefs(|prefs| prefs.script_events.enabled = false);
        }
        let result = match preset_files_ui::open(self, name, bytes) {
            Some(r) => r.map(|()| (Vec::new(), None)).map_err(photocraft_engine::EngineError::Other),
            None => self.import_automation_document(name, bytes, approved).map(|(warnings, profile)| (warnings, Some(profile))),
        };
        if events_enabled {
            self.session.edit_prefs(|prefs| prefs.script_events.enabled = true);
        }
        result
    }

    /// The document half of [`open_automation_bytes`](Self::open_automation_bytes): no script events, and the Color
    /// Settings policy without a question ([`Self::automation_open_policy`]).
    fn import_automation_document(&mut self, name: &str, bytes: &[u8], approved: bool) -> photocraft_engine::Result<(Vec<String>, Value)> {
        use photocraft_engine::EngineError;

        self.sync_document_snap();
        self.sync_document_show();
        let mut opts = photocraft_engine::jobs::import_options(self.session.prefs());
        opts.psd_high_memory_approved = approved;
        let (mut doc, mut warnings) = if let Some(import) = self.services.automation_import {
            import(name, bytes, &opts)?
        } else {
            let import = self.services.import.as_ref().ok_or_else(|| EngineError::Other("no importer configured".into()))?;
            import(name, bytes, &opts).map_err(EngineError::Other)?
        };
        photocraft_engine::file_cmds::raw_defaults(&self.session, &warnings, &mut doc);
        photocraft_engine::file_cmds::apply_raw_opening_preset(&self.session, name, bytes, &mut doc, &mut warnings)?;
        let profile = self.automation_open_policy(&mut doc, &mut warnings);
        // The caller records the path it read from.
        self.session.add_document(doc, None);
        if let Some(st) = self.session.active_mut() {
            st.source_read_only = photocraft_io::affinity::is_affinity(bytes) || photocraft_io::is_tx_texture(name, bytes);
        }
        self.sync_views();
        self.ui.status = crate::i18n::fmt(tl!("Opened {name}"), &[("name", name)]);
        self.ui.status_error = false;
        notices::io_warnings(self, &crate::i18n::fmt(tl!("Opened {name}"), &[("name", name)]), &warnings);
        Ok((warnings, profile))
    }

    /// Applies the Color Settings policy without a question and reports what was done (#30909). Automation keeps
    /// untagged documents untagged, skips conversions that would change the document's mode, and only reads working-space
    /// files through its read capability when the policy needs them.
    pub(crate) fn automation_open_policy(&mut self, doc: &mut photocraft_doc::Document, warnings: &mut Vec<String>) -> Value {
        use photocraft_engine::color_cmds::{Policy, embedded_profile, opens_linear};

        let Some(embedded) = embedded_profile(doc) else {
            return json!({"action": if doc.icc_profile.is_none() { "untagged" } else { "kept" }});
        };
        let color = self.session.color();
        let policy = color.settings.policy(doc.mode);
        let working = if let Some(path) = color.working_space_spec(doc.mode).filter(|_| color.working_reads_file(None, doc.mode)) {
            let kept = json!({"action": "kept", "embedded": embedded.description, "policy": policy.id()});
            // Preserve only converts input-only profiles, and the known 32-bit linear spaces always stay linear.
            if (policy == Policy::Preserve && embedded.can_be_destination()) || opens_linear(doc, &embedded) {
                return kept;
            }
            let path = path.to_owned();
            match self.automation_read_profile(&path) {
                // The bytes just read: opening the path again could reach another file by now.
                Ok(bytes) => {
                    let working = self.session.color().working_from_file(doc.mode, &bytes);
                    if working.is_none() {
                        let unusable = tl!("The profile file of the working space in Color Settings can't be used: the default working space was used instead");
                        warnings.push(unusable.to_string());
                    }
                    working
                }
                Err(ProfileRead::Denied) => {
                    warnings.push(tl!("The color policy was not applied: access to the working-space profile file in Color Settings was denied").to_string());
                    return kept;
                }
                Err(ProfileRead::Failed) => {
                    warnings.push(tl!("The color policy was not applied: the profile file of the working space in Color Settings can't be read").to_string());
                    return kept;
                }
            }
        } else {
            Some(color.working(doc.mode))
        };
        let mut report = self.session.color().open_policy_with(doc, working);
        if let Some(report) = report.as_object_mut() {
            report.remove("ask");
            if report.remove("conversionSkipped").is_some() {
                let skipped = tl!("The color policy was not applied: converting to the working space would change the document's color mode");
                warnings.push(skipped.to_string());
            }
            if report.remove("failed").is_some() {
                warnings.push(tl!("The document could not be converted to the working space: it keeps its profile").to_string());
            }
        }
        report
    }

    /// The profile file at `path`, which counts from the app's working folder as Color Settings takes it, when the
    /// automation read folders hold it.
    fn automation_read_profile(&mut self, path: &str) -> Result<Vec<u8>, ProfileRead> {
        use photocraft_engine::{EngineError, error::AutomationErrorCode};
        let read = self.services.automation_read.as_mut().ok_or(ProfileRead::Denied)?;
        let absolute = std::path::absolute(path).map_err(|_| ProfileRead::Failed)?;
        let absolute = absolute.to_str().ok_or(ProfileRead::Failed)?;
        read(absolute).map(|file| file.bytes).map_err(|error| match error {
            EngineError::Automation { code: AutomationErrorCode::PathNotAuthorized, .. } => ProfileRead::Denied,
            _ => ProfileRead::Failed,
        })
    }

    /// Save the active document to `path`, or to a path chosen in the save dialog (which
    /// continues on a later frame, see `file_dialog`). Returns `{"path", "warnings"}` (the export
    /// warnings are also shown to the user).
    pub fn save_as(&mut self, path: Option<String>) -> Result<Value, String> {
        self.save_as_with(path, FormatChoices::default())
    }

    /// [`Self::save_as`] with the format choices already made, which skip their prompts:
    /// `file.save` and `file.saveAs` with `tgaBits` (no Targa Options), `ddsCompression` or
    /// `ddsMipmaps` (no DDS Options), or `quality` or `jpegFormat` (no JPEG Options).
    pub fn save_as_with(&mut self, path: Option<String>, choices: FormatChoices) -> Result<Value, String> {
        self.save_dialog_flow(path, choices, false, false)
    }

    /// [`Self::save_as_with`]. `plain_save` marks File › Save that had to ask for a file name
    /// (a flat file): confirming the document's own file is recorded as a `file.save` step,
    /// which writes whichever file the action is played on, not as a Save As to a fixed path.
    /// With Content Credentials on, replay refuses that step ([`replay_save_file`]).
    /// `from_save` marks any dialog File › Save opened, including a layered file that can't hold
    /// the document (`plain_save` false there): it keeps every type, not Edit › Customize Save
    /// Dialog File Formats' list.
    pub(crate) fn save_dialog_flow(&mut self, path: Option<String>, choices: FormatChoices, plain_save: bool, from_save: bool) -> Result<Value, String> {
        if self.smart_svg.modal_open() {
            return Err("Answer Edit SVG Contents before starting a save".into());
        }
        if self.save_options_open() {
            return Err(SAVE_OPTIONS_OPEN.into());
        }
        // Edit Contents documents save back into their smart object.
        if path.is_none() && self.session.is_enabled("layer.smartObjects.saveContents") {
            crate::vector_ui::save_draft(self)?;
            let reply = self.run("layer.smartObjects.saveContents", serde_json::json!({}))?;
            // Contents with a file of their own are still unsaved there (#27790): go on to save that too.
            if !self.session.active().is_some_and(|st| st.path.is_some() && st.is_dirty()) {
                let warnings = reply.get("warnings").cloned().unwrap_or_else(|| serde_json::json!([]));
                return Ok(serde_json::json!({"path": "smart object", "warnings": warnings}));
            }
        }
        if let Some(path) = path {
            return self.save_to(path, choices);
        }
        let st = self.session.active().ok_or("no document")?;
        // PDN imports default to our native format, which preserves Paint.NET's blend modes;
        // Krita imports to OpenRaster, which Krita opens with its layers.
        // Other files keep their format only when it can retain their layers. A plain raster
        // (including an unlocked transparent PNG) can keep its flat format; editable contents,
        // masks and layer appearance settings need a layered format even with just one layer.
        // A shape being drawn becomes a layer once the file is chosen (#33131).
        let adds_layer = crate::vector_ui::draft_adds_layer(self);
        // No flat file stores a Content Credentials setting that is on (#16838).
        let flat = !adds_layer && !st.doc.content_credentials && plain_raster(&st.doc).is_some();
        let source_name = st.path.as_deref().or(st.source_filename.as_deref());
        let ext = source_name.and_then(|p| std::path::Path::new(p).extension()).map(|e| e.to_string_lossy().to_ascii_lowercase());
        // An OpenRaster file only when it holds the whole document (#3806): else PSD is offered.
        let holds_ora = !adds_layer && source_name.is_some_and(|p| photocraft_engine::file_cmds::holds_at(&st.doc, p));
        // PSD, PSB and layered TIFF have no block for some layers, or for Content Credentials that
        // are on: .pcraft is offered then.
        let holds_psd = photocraft_engine::file_cmds::holds(&st.doc, "psd");
        // A JPEG whose lone layer has transparency it can't keep is offered as a PNG, as
        // Photoshop's Save does once pixels are deleted (#2223).
        let transparent_jpeg = !adds_layer
            && !st.doc.content_credentials
            && ext.as_deref().and_then(photocraft_formats::from_extension) == Some(photocraft_formats::Format::Jpeg)
            && plain_raster(&st.doc).is_some_and(|l| !crate::opaque_layer(&st.doc, l));
        let writable = ext.is_some_and(|e| {
            e == photocraft_format::EXTENSION
                || (matches!(e.as_str(), "psd" | "psb") && holds_psd)
                || (matches!(e.as_str(), "tif" | "tiff") && holds_psd && photocraft_io::tiff_layers::keeps_layers(&st.doc))
                || (e == "ora" && holds_ora)
                || (flat && photocraft_formats::from_extension(&e).is_some_and(|f| f.capabilities().write == photocraft_formats::Availability::Available))
        });
        let suggested = match source_name {
            Some(p) if st.path.is_some() && mockup_export_loses_editability(&st.doc, p) => {
                std::path::Path::new(p).with_extension("pcraft").to_string_lossy().into_owned()
            }
            Some(p) if transparent_jpeg => std::path::Path::new(p).with_extension("png").to_string_lossy().into_owned(),
            Some(p) if writable => p.to_string(),
            p => {
                let source = p.unwrap_or(&st.doc.name);
                let ext = match photocraft_engine::file_cmds::extension(source).as_deref() {
                    Some("pdn") => "pcraft",
                    _ if !holds_psd => "pcraft",
                    Some("kra" | "krz") => "ora",
                    _ => "psd",
                };
                std::path::Path::new(source).with_extension(ext).to_string_lossy().into_owned()
            }
        };
        let doc = st.doc.id;
        let title = (!plain_save).then(|| tl!("Save As").to_string());
        self.pick_save_as(&suggested, !(plain_save || from_save), title, move |app, path| {
            // The dialog's ICC Profile box, for a document with a profile (#26063).
            if let Some(r) = crate::save_as_icc_ui::intercept(app, doc, &path, choices.clone(), plain_save) {
                return r;
            }
            app.save_dialog_picked(doc, path, choices, plain_save)
        })
    }

    /// The save dialog answered `path` for document `doc` (see [`Self::save_dialog_flow`]), with
    /// its ICC Profile choice in `choices`.
    pub(crate) fn save_dialog_picked(&mut self, doc: DocId, path: String, choices: FormatChoices, plain_save: bool) -> Result<Value, String> {
        self.with_document(doc, |app| {
            let own = app.session.active().and_then(|st| st.path.clone());
            // Confirming the document's own file: ask first if another app changed it (#6596).
            if plain_save
                && own.as_deref() == Some(path.as_str())
                && let Some(r) = crate::disk_change_prompt::intercept(app, doc, &path, true, choices.clone())
            {
                return r;
            }
            let from = app.session.journal.len();
            let r = app.save_picked(path.clone(), choices)?;
            if plain_save && own.as_deref() == Some(path.as_str()) {
                app.journal_as_plain_save(&path, from);
            }
            Ok(r)
        })
    }

    /// [`Self::save_to`] for a path picked in the save dialog: a PDF asks for its standard first,
    /// unless `choices` name one. A path a script names is never asked about.
    pub(crate) fn save_picked(&mut self, path: String, choices: FormatChoices) -> Result<Value, String> {
        if choices.pdf.is_none() && pdf_options_ui::is_pdf_path(&path) {
            let waiting = pdf_options_ui::Parked { spot_plates: choices.pdf_spot_plates, copy_of: None, without_profile: choices.embed_profile == Some(false) };
            pdf_options_ui::park(self, path.clone(), "file.saveAs", waiting)?;
            self.park_embed_profile(choices.embed_profile);
            return Ok(serde_json::json!({"path": path, "warnings": []}));
        }
        self.save_to(path, choices)
    }

    /// `settings` for writing `doc` to `path` with the PDF/X choice in `choices`: its output
    /// profile is read and fitted to the document. Another format never reads the choice. An
    /// `automated` save reads no profile file: its bytes would go into the PDF.
    pub(crate) fn with_pdf_choice(
        &self,
        choices: &FormatChoices,
        doc: &photocraft_engine::doc::Document,
        path: &str,
        mut settings: ExportSettings,
        automated: bool,
    ) -> Result<ExportSettings, String> {
        use photocraft_engine::file_cmds::PdfRequest;
        let resolve = if automated { PdfRequest::resolve_automated } else { PdfRequest::resolve };
        if let Some(pdf) = choices.pdf.as_ref().filter(|_| pdf_options_ui::is_pdf_path(path))
            && let Some(request) = resolve(self.session.color(), pdf).map_err(|e| e.to_string())?
        {
            settings.pdf = request.options_for(doc).map_err(|e| e.to_string())?;
            crate::services::check_pdf_x_profile(choices.embed_profile, &settings, doc.mode)?;
        }
        Ok(settings)
    }

    /// [`Self::save_as_with`] once the path is known.
    pub(crate) fn save_to(&mut self, path: String, choices: FormatChoices) -> Result<Value, String> {
        if self.smart_svg.modal_open() {
            return Err("Answer Edit SVG Contents before starting a save".into());
        }
        // The file holds the path being drawn too (#33131).
        crate::vector_ui::save_draft(self)?;
        // An RGB Targa asks for its bits per pixel, a DDS texture for its compression, and a JPEG
        // for its quality and format, unless the caller chose them; the save continues from the
        // prompt (still a copy when it would be one without the prompt), which records the step
        // once answered.
        if choices.tga_bits.is_none() && targa_options_ui::wants_prompt(self, &path) {
            let copy = self.saves_copy(&path, None)?;
            targa_options_ui::park(self, path.clone(), copy, "file.saveAs")?;
            self.park_embed_profile(choices.embed_profile);
            return Ok(serde_json::json!({"path": path, "warnings": []}));
        }
        if choices.dds.is_none() && dds_options_ui::wants_prompt(&path) {
            let copy = self.saves_copy(&path, None)?;
            dds_options_ui::park(self, path.clone(), copy, "file.saveAs")?;
            self.park_embed_profile(choices.embed_profile);
            return Ok(serde_json::json!({"path": path, "warnings": []}));
        }
        if choices.jpeg.is_none() && jpeg_options_ui::wants_prompt(self, &path) {
            let copy = self.saves_copy(&path, None)?;
            jpeg_options_ui::park(self, path.clone(), copy, "file.saveAs")?;
            self.park_embed_profile(choices.embed_profile);
            return Ok(serde_json::json!({"path": path, "warnings": []}));
        }
        // A TIFF asks for TIFF Options (compression, pyramid, transparency, layers); the save
        // continues from the prompt, which records the step once answered.
        if choices.tiff.is_none() && tiff_options_ui::wants_prompt(self, &path) {
            let copy = self.saves_copy(&path, None)?;
            tiff_options_ui::park(self, path.clone(), copy, "file.saveAs")?;
            self.park_embed_profile(choices.embed_profile);
            return Ok(serde_json::json!({"path": path, "warnings": []}));
        }
        let tiff_layers = choices.tiff.and_then(|t| t.layers);
        self.save_as_step(path, tiff_layers, choices)
    }

    /// File › Save back to the document's own file, recorded as a `file.save` step with the
    /// Targa, DDS or JPEG answer in `choices` (a replayed or scripted Save of a flat file brings
    /// its own).
    pub(crate) fn save_in_place(&mut self, path: String, choices: FormatChoices) -> Result<Value, String> {
        if self.save_options_open() {
            return Err(SAVE_OPTIONS_OPEN.into());
        }
        if let Some(pdf) = &choices.pdf {
            pdf.check_own_file(&path)?;
        }
        // The file holds the path being drawn too (#33131).
        crate::vector_ui::save_draft(self)?;
        let r = self.write_save(path, None, &self.with_own_merged_image(choices.clone()))?;
        // JPEG Options are recorded only where they change something
        // ([`jpeg_options_ui::plain_save_step`]); the Targa and DDS answers as given.
        let mut step = jpeg_options_ui::plain_save_step(choices.jpeg);
        FormatChoices { jpeg: None, ..choices }.record(&mut step);
        photocraft_engine::actions_cmds::note_automation_step(&mut self.session, "file.save", &step);
        self.session.journal.push(("file.save".into(), step));
        Ok(r)
    }

    /// File › Save over the flat file the document came from, which still holds it
    /// ([`crate::saves_flat_in_place`]): a JPEG asks JPEG Options first, as Photoshop does
    /// (#2223), a TIFF its TIFF Options, and an RGB Targa or a DDS texture its Targa or DDS
    /// Options, unless `choices` answer them; the answer writes the file and is recorded as a
    /// plain `file.save` (#3531). Anything else is written straight back.
    pub(crate) fn save_flat_in_place(&mut self, path: String, choices: FormatChoices) -> Result<Value, String> {
        if self.save_options_open() {
            return Err(SAVE_OPTIONS_OPEN.into());
        }
        if choices.tga_bits.is_none() && targa_options_ui::wants_prompt(self, &path) {
            let copy = self.saves_copy(&path, None)?;
            targa_options_ui::park(self, path.clone(), copy, "file.save")?;
            self.park_embed_profile(choices.embed_profile);
            return Ok(serde_json::json!({"path": path, "warnings": []}));
        }
        if choices.dds.is_none() && dds_options_ui::wants_prompt(&path) {
            let copy = self.saves_copy(&path, None)?;
            dds_options_ui::park(self, path.clone(), copy, "file.save")?;
            self.park_embed_profile(choices.embed_profile);
            return Ok(serde_json::json!({"path": path, "warnings": []}));
        }
        if choices.jpeg.is_none() && jpeg_options_ui::wants_prompt(self, &path) {
            let copy = self.saves_copy(&path, None)?;
            jpeg_options_ui::park(self, path.clone(), copy, "file.save")?;
            self.park_embed_profile(choices.embed_profile);
            return Ok(serde_json::json!({"path": path, "warnings": []}));
        }
        // A TIFF asks TIFF Options over its own file too, as Save As does.
        if choices.tiff.is_none() && tiff_options_ui::wants_prompt(self, &path) {
            let copy = self.saves_copy(&path, None)?;
            tiff_options_ui::park(self, path.clone(), copy, "file.save")?;
            self.park_embed_profile(choices.embed_profile);
            return Ok(serde_json::json!({"path": path, "warnings": []}));
        }
        self.save_in_place(path, choices)
    }

    /// Writes the Save As and journals it as a `file.saveAs` step with its path (and TIFF,
    /// Targa, DDS or JPEG answer), so an action being recorded keeps it (#2032).
    fn save_as_step(&mut self, path: String, tiff_layers: Option<bool>, choices: FormatChoices) -> Result<Value, String> {
        let mut step = self.save_as_record(&path);
        let r = self.write_save(path, tiff_layers, &choices)?;
        if let Some(layers) = tiff_layers {
            step["tiffLayers"] = layers.into();
        }
        choices.record(&mut step);
        photocraft_engine::actions_cmds::note_automation_step(&mut self.session, "file.saveAs", &step);
        self.session.journal.push(("file.saveAs".into(), step));
        Ok(r)
    }

    /// The `file.saveAs` step that records a Save As of the active document to `path`, taken
    /// before the save renames the document. With the document's own name kept (the name Save
    /// As suggests), only the folder and the extension are recorded, so the action saves each
    /// document it is played on under that document's name, as in Photoshop (#5305); a name
    /// typed in is recorded as it is.
    pub(crate) fn save_as_record(&self, path: &str) -> Value {
        let file = std::path::Path::new(path);
        let kept = self.own_file_stem().is_some_and(|own| file.file_stem().is_some_and(|s| s.to_string_lossy() == own));
        match (kept, file.extension()) {
            (true, Some(ext)) => {
                let folder = file.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
                serde_json::json!({"folder": folder, "extension": ext.to_string_lossy()})
            }
            _ => serde_json::json!({"path": path}),
        }
    }

    /// `step` (a save answered in a format prompt, recorded with its `path`) as
    /// [`Self::save_as_record`] records it when it is a Save As of the active document.
    pub(crate) fn record_answered_save_as(&self, record: &str, step: &mut Value) {
        if record != "file.saveAs" {
            return;
        }
        let Some(path) = step.get("path").and_then(Value::as_str).map(str::to_owned) else { return };
        if let (Some(s), Value::Object(r)) = (step.as_object_mut(), self.save_as_record(&path)) {
            s.remove("path");
            s.extend(r);
        }
    }

    /// The name Save As suggests for the active document, without its extension: its file's,
    /// or its own for a document never saved ("Untitled" for one with no name).
    fn own_file_stem(&self) -> Option<String> {
        let st = self.session.active()?;
        let source = st.path.as_deref().or(st.source_filename.as_deref()).unwrap_or(&st.doc.name);
        let stem = std::path::Path::new(source).file_stem().map(|s| s.to_string_lossy().into_owned()).filter(|s| !s.is_empty());
        Some(stem.unwrap_or_else(|| "Untitled".into()))
    }

    /// The file a recorded `file.saveAs` step writes: its `path`, or for a step recorded with
    /// the document's own name, that folder and extension with the active document's name.
    fn recorded_save_path(&self, params: &Value) -> Result<String, String> {
        if let Some(path) = params.get("path").and_then(Value::as_str).filter(|p| !p.is_empty()) {
            return Ok(path.to_string());
        }
        let (Some(folder), Some(ext)) =
            (params.get("folder").and_then(Value::as_str), params.get("extension").and_then(Value::as_str).filter(|e| !e.is_empty()))
        else {
            return Err("Save As needs a `path`, or a `folder` and an `extension`".into());
        };
        let stem = self.own_file_stem().ok_or("no document")?;
        let name = format!("{stem}.{ext}");
        Ok(if folder.is_empty() { name } else { std::path::Path::new(folder).join(name).to_string_lossy().into_owned() })
    }

    /// Re-label the Save As just journaled for `path` as File › Save (see [`Self::save_dialog_flow`]),
    /// keeping its Targa, DDS, JPEG or TIFF answer so playback writes the file the same way. A save
    /// parked behind Targa, DDS, JPEG or TIFF Options hasn't been journaled yet: it is recorded as
    /// File › Save once answered. Only a step journaled at index `from` or later (by this save)
    /// is re-labeled.
    pub(crate) fn journal_as_plain_save(&mut self, path: &str, from: usize) {
        if let Some(parked) = self.parked_save.as_mut().filter(|p| p.path.as_str() == path && p.record == "file.saveAs") {
            parked.record = "file.save";
            return;
        }
        // Only the path goes: a script's format answer stays, so a replay writes the file it is
        // played on the same way. Any other answer (TIFF layers) keeps the Save As.
        // A Save As that kept the document's own name was recorded as its folder (#5305); the
        // document now has that file, so it resolves back to `path`.
        let journal = &self.session.journal;
        let recorded = journal.last().filter(|last| last.0 == "file.saveAs" && journal.len() > from).and_then(|last| self.recorded_save_path(&last.1).ok());
        if recorded.is_some_and(|r| std::path::Path::new(&r) == std::path::Path::new(path))
            && let Some(last) = self.session.journal.last_mut()
            && let Some(step) = last.1.as_object()
            && step.keys().all(|k| {
                matches!(
                    k.as_str(),
                    "path"
                        | "folder"
                        | "extension"
                        | "tgaBits"
                        | "ddsCompression"
                        | "ddsMipmaps"
                        | "quality"
                        | "jpegFormat"
                        | "tiffCompression"
                        | "tiffTransparency"
                        | "tiffPyramid"
                        | "embedProfile"
                        | "pdfStandard"
                        | "pdfOutputProfile"
                        | "pdfBleedMm"
                        | "pdfConvert"
                )
            })
        {
            let mut step = step.clone();
            for k in ["path", "folder", "extension"] {
                step.remove(k);
            }
            *last = ("file.save".into(), Value::Object(step));
        }
    }

    /// Replays a recorded `file.save` / `file.saveAs` / `file.saveACopy` / `file.export.exportAs`
    /// step: no dialog or prompt, and the recorded TIFF, Targa, DDS or JPEG answer (if any) stands
    /// in for its prompt.
    pub(crate) fn replay_save(&mut self, id: &str, params: &Value) -> Result<Value, String> {
        if self.save_options_open() {
            return Err(SAVE_OPTIONS_OPEN.into());
        }
        // Export As has its own settings, its TGA bits included (#7207). It is no save and leaves the drawing alone.
        if id == crate::export_dialog::COMMAND {
            return crate::export_dialog::replay(self, params);
        }
        // Every save below puts the path being drawn into the document for the file to hold (#33131), after the
        // refusals that drawing can't change.
        let mut choices = FormatChoices::from_step(params, id)?;
        if id == "file.save" {
            // The file the action is played on: one that holds the whole document, or a flat
            // file a recorded Save confirmed in the dialog while the document is still a plain
            // raster, so it is never flattened over (#3531, #3806), and only while that file held
            // just this one image (#5733). A flat file's recorded Targa, DDS or JPEG answer writes
            // the same way, without asking (#2223).
            if self.session.active().is_some_and(|st| st.file_in_question) {
                return Err(FILE_IN_QUESTION.into());
            }
            // A shape being drawn becomes a layer, which a flat file can't keep: refused before it goes in.
            let adds_layer = crate::vector_ui::draft_adds_layer(self);
            if self.session.active().is_some_and(|st| replay_save_file(st).is_none() || (adds_layer && own_file_holding(st).is_none())) {
                return Err(REPLAY_SAVE_OWN_FILE.into());
            }
            crate::vector_ui::save_draft(self)?;
            // Asked again with the path in: a flat file can't keep a shape being drawn.
            let st = self.session.active().ok_or("no document")?;
            let path = replay_save_file(st).ok_or(REPLAY_SAVE_OWN_FILE)?;
            return self.save_in_place(path, choices);
        }
        if id == "file.saveACopy" {
            // A folder step says when its TIFF keeps the layers, as for the command; without that it is flat.
            if params.get("path").and_then(Value::as_str).is_none_or(str::is_empty) {
                choices.tiff.get_or_insert_default().layers.get_or_insert(false);
            }
            // A step recorded with the document's own name has a `folder` and an `extension` (#17197).
            let path = self.recorded_save_path(params).map_err(|_| "Save a Copy needs a `path`, or a `folder` and an `extension`")?;
            // A copy: the document keeps its own file and unsaved state, as when recorded (#4373).
            crate::type_tool::commit_before_reading(self);
            let st = self.session.active().ok_or("no document")?;
            // As the command: a copy that would replace the document's own file needs an explicit `overwrite`.
            if st.path.as_deref().is_some_and(|own| photocraft_engine::file_cmds::same_file(&path, own))
                && params.get("overwrite").and_then(Value::as_bool) != Some(true)
            {
                return Err("Save a Copy: the path is the document's own file, so the copy would replace it; choose another folder, or set `overwrite`".into());
            }
            crate::vector_ui::save_draft(self)?;
            // The copy keeps the Layer Mask Display Options the document shows, also inherited ones, as the command's does.
            self.own_mask_overlay();
            let mut doc = self.session.active().ok_or("no document")?.doc.clone();
            if params.get("layers").and_then(Value::as_bool) == Some(false) {
                photocraft_engine::file_cmds::flatten_copy(std::sync::Arc::make_mut(&mut doc)).map_err(|e| e.to_string())?;
            }
            // A step with Alpha Channels off (`file.saveACopy`'s `alphaChannels: false`) leaves the alpha channels
            // and the Quick Mask out of the copy, as the command does (#19865).
            if params.get("alphaChannels").and_then(Value::as_bool) == Some(false) {
                let mut copy = (*doc).clone();
                let tiff_layers = choices.apply(self.save_settings()).tiff_layers;
                photocraft_io::tiff_layers::drop_alpha_channels_for_copy(&mut copy, &path, tiff_layers);
                return crate::view_cmds::write_copy(self, &copy, &path, choices);
            }
            return crate::view_cmds::write_copy(self, &doc, &path, choices);
        }
        let path = self.recorded_save_path(params)?;
        crate::vector_ui::save_draft(self)?;
        self.save_as_step(path, params.get("tiffLayers").and_then(Value::as_bool), choices)
    }

    /// A plain Save's `choices`: a PSD keeps the merged image its file has or lacks,
    /// whatever the preference, unless they answer that (#28449).
    fn with_own_merged_image(&self, choices: FormatChoices) -> FormatChoices {
        let own = self.session.active().and_then(|st| st.doc.file_encoding.psd_merged_image);
        FormatChoices { maximize_compatibility: choices.maximize_compatibility.or(own), ..choices }
    }

    /// Document `doc` was written to `path` by a save with (`merged`) or without the real merged
    /// image, which its later plain Saves keep. Called before [`Self::saved`] or
    /// [`Self::saved_automation`]. Only a save of the document's own file counts: a copy, or a scripted
    /// save that loses something, only when it replaced that file. A user's save over that file that the
    /// writer can't confirm, such as a download in the browser, leaves the choice; one under a new name
    /// decides it, as the document goes by that name from then on. `path` and `location` are as
    /// [`Self::saved_automation`] takes them: which file a scripted save replaced is told by its
    /// `location`, never by a request path that is relative to the write root.
    ///
    /// `merged` is whether the document that was exported, the snapshot the writer got, holds the real
    /// merged image: [`Self::written_merged_image`]. The live document is never asked, as it may have
    /// changed since (a command during a Save a Copy picker or a background save).
    pub(crate) fn note_merged_image(&mut self, doc: DocId, path: &str, location: Option<&str>, merged: bool, copy: bool, automation: bool) {
        use photocraft_engine::file_cmds::{holds_at, same_file};
        // `None`: a scripted save whose file has no recordable location.
        let file = if automation { location } else { Some(path) };
        let confirmed = automation || !self.services.write_unconfirmed;
        let Some(st) = self.session.documents().iter().find(|st| st.doc.id == doc) else { return };
        let replaced = file.is_some_and(|file| st.path.as_deref().is_some_and(|own| same_file(own, file)));
        let becomes_own = !replaced && !copy && (!automation || holds_at(&st.doc, path));
        if becomes_own || replaced && confirmed {
            // A path being drawn on the document stays the Pen's (#33131), also when a background save ends while another
            // document is active.
            let _ = self.with_document(doc, |app| {
                crate::vector_ui::keeping_draft(app, |app| {
                    if let Some(st) = app.session.active_mut() {
                        st.note_merged_image(path, merged);
                    }
                });
                Ok(())
            });
        }
    }

    /// Whether a PSD exported from `doc` with `settings` holds the real merged image: the settings ask
    /// for it, or `doc` can't be written without it.
    pub(crate) fn written_merged_image(settings: &ExportSettings, doc: &photocraft_engine::doc::Document) -> bool {
        settings.psd_maximize_compatibility || photocraft_io::psd_always_has_merged_image(doc)
    }

    /// Whether exporting `doc` to `path` with `settings` uses CCITT Group 4 TIFF compression in a
    /// way that discards layers, extra channels, or transparency.
    pub(crate) fn written_g4_drops_data(settings: &ExportSettings, doc: &photocraft_engine::doc::Document, path: &str) -> bool {
        is_tiff_path(path) && settings.tiff_ccitt_g4 && doc_has_g4_dropped_data(doc)
    }

    /// After a lossy CCITT Group 4 copy succeeds, if it replaced `doc`'s own backing file on disk,
    /// invalidate `saved_revision` so the document is marked unsaved: the file on disk no longer
    /// holds the layers, extra channels, or transparency that remain in memory. Saving a G4 copy to
    /// a different path leaves the document's bound file and clean/dirty state untouched.
    pub(crate) fn note_lossy_g4_overwrite(&mut self, doc: DocId, path: &str, location: Option<&str>, g4_drops_data: bool, automation: bool) {
        if !g4_drops_data {
            return;
        }
        let confirmed = automation || !self.services.write_unconfirmed;
        if !confirmed {
            return;
        }
        let file = if automation { location } else { Some(path) };
        let Some(st) = self.session.document_mut(doc) else { return };
        let replaces_own = file.is_some_and(|file| st.path.as_deref().is_some_and(|own| photocraft_engine::file_cmds::same_file(own, file)));
        if replaces_own {
            // No revision ever equals `u64::MAX`, so the document reads as unsaved until saved again.
            st.saved_revision = u64::MAX;
        }
    }

    /// What a save writes by default under the preferences: File Handling › Image Previews
    /// decides whether a PSD/PSB gets its thumbnail, and Maximize PSD and PSB File Compatibility
    /// whether it gets its real merged image (a plain Save keeps what the file has:
    /// [`Self::with_own_merged_image`]). Ask When Saving has no dialog here yet, so it saves
    /// both, as Photoshop's checkboxes start on. Save Full-Size Composite in .pcraft Files decides
    /// whether a `.pcraft` save also writes `composite/full.png`. A JPEG or WebP is written the way the active
    /// document's file was (its JPEG quality, a WebP lossy at its quality or lossless), as
    /// Photoshop's Save and Save As options start there.
    pub(crate) fn save_settings(&self) -> ExportSettings {
        let file_handling = &self.session.prefs().file_handling;
        let previews = file_handling.image_previews != photocraft_engine::prefs::Ask::Never;
        let maximize = file_handling.maximize_psd_compatibility != photocraft_engine::prefs::Ask::Never;
        let mut settings = ExportSettings {
            image_previews: previews,
            psd_maximize_compatibility: maximize,
            psd_disable_compression: file_handling.disable_psd_compression,
            pcraft_full_composite: file_handling.pcraft_full_composite,
            // Save and Save As say when a document's Content Credentials could not be attached (#16838); Save a Copy
            // turns this off (`ParkedSave::settings`, `write_copy`).
            document_save: true,
            ..ExportSettings::default()
        };
        if let Some(st) = self.session.active() {
            let e = &st.doc.file_encoding;
            settings.jpeg_quality = e.jpeg_quality.map(|q| q.clamp(1, 100));
            settings.webp_lossless = e.webp_lossless.unwrap_or(settings.webp_lossless);
            settings.webp_quality = e.webp_quality.map(|q| q.min(100));
            settings.document_path = st.link_path().map(std::path::PathBuf::from);
            settings.pcraft_cache = self.session.pcraft_cache(st.doc.id).cloned();
        }
        settings
    }

    /// Before a save: the active document holds the Layer Mask Display Options it shows from now on, so its file keeps
    /// them. A path being drawn stays the Pen's.
    pub(crate) fn own_mask_overlay(&mut self) {
        let Some(index) = self.session.active_index() else { return };
        crate::vector_ui::keeping_draft(self, |app| app.session.own_mask_overlay(index));
    }

    /// Whether saving the active document to `path` writes a copy. `tiff_layers` is the TIFF
    /// Options answer: `Some(false)` discards the layers and saves a copy. Content Credentials that
    /// are on make a copy too, but [`Self::write_document`] decides that when it writes: a save
    /// waiting on its format options keeps this answer, and the setting can change meanwhile (#27779).
    pub(crate) fn saves_copy(&self, path: &str, tiff_layers: Option<bool>) -> Result<bool, String> {
        // A flat file that can't hold the document (its layers, or the layered file it lives in)
        // is written as a copy, as in Photoshop: the document keeps its file, so Save still
        // writes the layered original and the edits stay unsaved (#2550).
        // An OpenRaster file that can't hold everything (adjustment layers, styles…) is a copy too,
        // so the editable document isn't marked saved after losing them (#3806).
        let st = self.session.active().ok_or("no document")?;
        let tiff = |p: &str| matches!(photocraft_engine::file_cmds::extension(p).as_deref(), Some("tif" | "tiff"));
        // A TIFF holds the layers, except those of a Lab or Multichannel document, which it saves flat.
        // It has no block for what a PSD has none for.
        let holds_layers = |ext: &str| photocraft_engine::file_cmds::holds_layers(&st.doc, ext);
        let holds = photocraft_engine::file_cmds::extension(path).is_some_and(|ext| holds_layers(&ext))
            || (tiff(path) && photocraft_io::tiff_layers::keeps_layers(&st.doc) && holds_layers("psd"));
        let lives_layered = st.path.as_deref().is_some_and(|p| photocraft_engine::file_cmds::saves_in_place(p) || tiff(p));
        let lossy_ora = photocraft_engine::file_cmds::extension(path).as_deref() == Some("ora") && !holds;
        Ok(tiff_layers == Some(false) || lossy_ora || (!holds && (plain_raster(&st.doc).is_none() || lives_layered)))
    }

    /// Writes the active document to a known path. `tiff_layers` is the TIFF Options answer:
    /// `Some(false)` discards the layers and saves a copy. `choices` are the Targa bits per pixel
    /// (`None`: 32 with an alpha channel or transparency, else 24), the DDS options and the JPEG
    /// Options.
    fn write_save(&mut self, path: String, tiff_layers: Option<bool>, choices: &FormatChoices) -> Result<Value, String> {
        let g4_drops_data = self.session.active().is_some_and(|st| g4_loses_document_data(&st.doc, &path, choices));
        let copy = self.saves_copy(&path, tiff_layers)? || g4_drops_data;
        let settings = choices.apply(ExportSettings { tiff_layers: tiff_layers.unwrap_or(ExportSettings::default().tiff_layers), ..self.save_settings() });
        let settings = self.with_pdf_choice(choices, &self.session.active().ok_or("no document")?.doc, &path, settings, false)?;
        match self.write_document(path.clone(), &settings, copy)? {
            Some((path, warnings)) => Ok(serde_json::json!({"path": path, "warnings": warnings})),
            None => Ok(serde_json::json!({"path": path, "warnings": [], "pending": true, "job": self.jobs.last_started.map(|j| j.0)})),
        }
    }

    pub(crate) fn check_mockup_export(&self, doc: &photocraft_engine::doc::Document, path: &str, automation: bool) -> Result<(), String> {
        if mockup_export_loses_editability(doc, path)
            && let Some(source) = self.session.documents().iter().find(|state| state.doc.id == doc.id).and_then(|state| state.path.as_deref())
        {
            let replaces_source = source == path
                || if automation {
                    self.services.automation_replaces_file.as_ref().is_some_and(|replaces| replaces(path, source))
                } else {
                    photocraft_engine::file_cmds::same_destination(path, source)
                };
            if replaces_source {
                return Err(tl!("Export the mockup to a different file to preserve the editable original.").to_string());
            }
        }
        Ok(())
    }

    /// Encodes the active document with `settings` and writes it to `path`, which becomes the
    /// document's path unless saving a copy. A copy leaves the original's path and unsaved
    /// changes intact. Returns the path and the export warnings (also shown to the user), or
    /// `None` when the save went to a background job (#2017), which finishes it in
    /// [`jobs_ui::tick`].
    pub(crate) fn write_document(&mut self, path: String, settings: &ExportSettings, copy: bool) -> Result<Option<(String, Vec<String>)>, String> {
        // The file holds the committed text and its name, not the layer's provisional "Layer N"
        // (#12047).
        crate::type_tool::commit_before_reading(self);
        let state = self.session.active().ok_or("no document")?;
        // Asked at the write, not only when a format prompt parked the save: the setting may have
        // changed since (#16838).
        let copy = copy
            || mockup_export_loses_editability(&state.doc, &path)
            || loses_content_credentials(&state.doc, &path)
            || Self::written_g4_drops_data(settings, &state.doc, &path);
        self.check_mockup_export(&state.doc, &path, false)?;
        if let Some(doc) = self.session.active().map(|st| st.doc.id) {
            if copy {
                crate::dialogs::save_all::writes_copy(self, doc);
            }
            crate::discard_ui::writes(self, doc, copy);
        }
        if self.background_jobs
            && let Some(save) = self.services.save_file.clone()
        {
            // `start_save` checks the memory itself: other callers reach it directly.
            return jobs_ui::start_save(self, path, None, settings.clone(), copy, save, false);
        }
        if let Some(message) = jobs_ui::save_running_to(self, &path, None, false) {
            return Err(message);
        }
        // The file keeps the Layer Mask Display Options the document shows, also inherited ones.
        self.own_mask_overlay();
        let st = self.session.active().ok_or("no document")?;
        ensure_memory_to_save(&st.doc, &path, settings)?;
        let (doc, written, previous) = (st.doc.id, st.revision, st.saved_revision);
        let merged = Self::written_merged_image(settings, &st.doc);
        let g4_drops_data = Self::written_g4_drops_data(settings, &st.doc, &path);
        let export = self.services.export.as_ref().ok_or("no exporter configured")?;
        let (bytes, warnings) = export(&st.doc, &path, settings)?;
        let write = self.services.write.as_mut().ok_or("no writer configured")?;
        write(&path, &bytes)?;
        let revision = saved_revision_after_write(!self.services.write_unconfirmed, written, previous);
        self.note_merged_image(doc, &path, None, merged, copy, false);
        self.note_lossy_g4_overwrite(doc, &path, None, g4_drops_data, false);
        self.saved(doc, revision, &path, &warnings, copy);
        Ok(Some((path, warnings)))
    }

    /// After `saver` was written to `path`, any other open document bound to that file no longer
    /// matches it: it loses the file and is marked unsaved, so it can't stay "saved" while its file
    /// holds something else, closing it asks first, and its own Save asks for a name instead of
    /// writing over the new file (#6597). Paths are compared as files, so another letter case on a
    /// case-insensitive volume or a hard link counts. A notice names the documents affected.
    ///
    /// A file that is slow to answer is not waited for (#32920): its document is held, unsaved and with no
    /// file to write back to ([`photocraft_engine::DocState::file_in_question`]), until [`Self::poll_other_files`] hears.
    pub(crate) fn detach_others_from_file(&mut self, path: &str, saver: DocId) {
        self.drop_rebound_other_files();
        let bound: Vec<(DocId, String)> =
            self.session.documents().iter().filter(|st| st.doc.id != saver).filter_map(|st| Some((st.doc.id, st.path.clone()?))).collect();
        self.other_files.written(path, saver, bound);
        let answered = self.other_files.wait(path, &self.ctx);
        self.other_files.hold(|doc| {
            let st = self.session.document_mut(doc)?;
            st.file_in_question = true;
            Some(())
        });
        self.apply_other_files(answered);
    }

    /// A step of several saves waits for `doc` to hear whether it still has its file: says so, and looks again shortly.
    /// Esc stops the wait, which `true` tells; the document stays held until its file answers.
    pub(crate) fn wait_for_held(&mut self, doc: DocId) -> bool {
        if crate::window_keys::take_escape(&self.ctx) {
            self.ui.status = tl!("Stopped waiting for the file to answer").into();
            self.ui.status_error = false;
            return true;
        }
        if let Some(st) = self.session.documents().iter().find(|st| st.doc.id == doc) {
            self.ui.status = crate::i18n::fmt(tl!("Waiting for the file of {name} to answer (Esc stops waiting)"), &[("name", &st.doc.name)]);
            self.ui.status_error = false;
            self.other_files.said.clone_from(&self.ui.status);
        }
        self.ctx.request_repaint_after(std::time::Duration::from_millis(100));
        false
    }

    /// Applies the answers that came after their save had stopped waiting.
    pub(crate) fn poll_other_files(&mut self) {
        if self.other_files.is_idle() {
            return;
        }
        self.drop_rebound_other_files();
        let answered = self.other_files.poll(&self.ctx);
        self.apply_other_files(answered);
    }

    /// A held document that was closed, or saved since, has nothing left to hear.
    fn drop_rebound_other_files(&mut self) {
        let docs = self.session.documents();
        self.other_files.retain(|doc| docs.iter().any(|st| st.doc.id == doc && st.file_in_question));
    }

    fn apply_other_files(&mut self, answered: Vec<other_files::Answered>) {
        // The documents detached, under the file written over them.
        let mut over: Vec<(String, Vec<String>)> = Vec::new();
        for answer in answered {
            // Another file, and never held: nothing to change.
            if answer.written_over.is_none() && !answer.held {
                continue;
            }
            let Some(st) = self.session.document_mut(answer.doc) else { continue };
            st.file_in_question = false;
            let Some(path) = answer.written_over else { continue };
            st.path = None;
            // No revision ever equals this, so the document reads as unsaved until saved again.
            st.saved_revision = u64::MAX;
            let name = st.doc.name.clone();
            match over.iter_mut().find(|(written, _)| *written == path) {
                Some((_, detached)) => detached.push(name),
                None => over.push((path, vec![name])),
            }
        }
        for (path, detached) in over {
            let name = file_open::display_name(&path);
            let template = "{name} was saved over from another tab";
            let title = crate::i18n::fmt(tl!(template), &[("name", name.as_str())]);
            let template = "\"{doc}\" no longer has a file and is marked unsaved: save it under a new name to keep it";
            let lines = detached.iter().map(|doc| crate::i18n::fmt(tl!(template), &[("doc", doc.as_str())])).collect();
            notices::post(self, title, lines, craft::theme::variant::Tone::Neutral, None);
        }
    }

    /// Record a written save of document `doc` as it was at `revision`: its name, path and saved
    /// state (unless a copy), the status, script events and the warnings.
    pub(crate) fn saved(&mut self, doc: DocId, revision: u64, path: &str, warnings: &[String], copy: bool) {
        self.saved_inner(doc, revision, path, warnings, copy, SaveKind::User);
    }

    /// [`Self::saved`] for automation saves: no user-configured hooks (docs/control-protocol.md).
    /// `path` is the request path and `location` the file it wrote, which the document records
    /// (#21863), as resolved when the save started: below the write root
    /// ([`crate::Services::automation_write_location`]), or the request path without that service.
    /// `None`: the service named no location (the file's path isn't lossless text), so the document
    /// records no file and keeps none it held: the request path could name another file to a later
    /// File › Save, so that Save asks where to save. The request path names no file then either, so
    /// the save is reported without matching it to other tabs, stamps or thumbnails.
    pub(crate) fn saved_automation(&mut self, doc: DocId, revision: u64, path: &str, location: Option<&str>, warnings: &[String], copy: bool) {
        let Some(file) = location else {
            self.ui.status = crate::i18n::fmt(tl!("Saved {name}"), &[("name", path)]);
            self.ui.status_error = false;
            let what = crate::i18n::fmt(tl!("Saved {name}"), &[("name", file_open::display_name(path).as_str())]);
            notices::io_warnings(self, &what, warnings);
            if !copy {
                let _ = self.with_document(doc, |app| {
                    let st = app.session.active_mut().ok_or("no document")?;
                    if photocraft_engine::file_cmds::holds_at(&st.doc, path) {
                        st.path = None;
                        st.file_in_question = false;
                    }
                    Ok(())
                });
                self.disk_stamps.remove(&doc);
            }
            self.sync_views();
            return;
        };
        self.saved_inner(doc, revision, file, warnings, copy, SaveKind::Automation);
    }

    fn saved_inner(&mut self, doc: DocId, revision: u64, path: &str, warnings: &[String], copy: bool, kind: SaveKind) {
        // Per-output Image Assets failures from the after-save hook, reported with this save (#11117).
        let mut asset_errors: Vec<String> = Vec::new();
        // The successful outputs and their folder, kept for the partial-failure status line.
        let mut asset_ok = 0usize;
        let mut asset_dir = String::new();
        // Automation: only a layered save becomes the document's file; a flat one is a
        // copy, as in the headless server (#2579).
        let (hooks, arm) = match kind {
            SaveKind::User => (true, true),
            SaveKind::Automation => {
                let holds = self.session.documents().iter().find(|st| st.doc.id == doc).is_some_and(|st| photocraft_engine::file_cmds::holds_at(&st.doc, path));
                (false, holds)
            }
        };
        self.ui.status = crate::i18n::fmt(tl!("Saved {name}"), &[("name", path)]);
        // Saved, so its earlier file is no question any more.
        if !copy
            && arm
            && self.other_files.holds(doc)
            && let Some(st) = self.session.document_mut(doc)
        {
            st.file_in_question = false;
        }
        // The file was written, copy or not: another tab bound to it no longer matches it.
        self.detach_others_from_file(path, doc);
        if (copy || !arm)
            && let Some(st) = self.session.document_mut(doc).filter(|st| st.revision == revision)
        {
            // Over the document's own file, Revert goes back to the canvas that was written. The live canvas is that one
            // unless an edit came since: then none is known.
            let written = st.doc.canvas_state;
            st.copied_to(path, written);
        }
        if !copy {
            // A background save may finish while another document is active (or after its
            // document was closed, when there is nothing left to record).
            let _ = self.with_document(doc, |app| {
                if arm && app.session.active().is_some() {
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        let before = app.session.active().and_then(|st| st.path.clone());
                        match kind {
                            SaveKind::Automation => app.doc_watch.saved_by_automation(doc, path, before.as_deref()),
                            SaveKind::User => app.doc_watch.saved_by_user(doc),
                        }
                    }
                    crate::vector_ui::keeping_draft(app, |app| app.session.saved_to(path.to_string()));
                    // The job locked the document, but record the revision that was written.
                    if let Some(st) = app.session.active_mut() {
                        st.saved_revision = revision;
                    }
                    app.remember_stamp(doc, path);
                    #[cfg(not(target_arch = "wasm32"))]
                    app.automation_document_saved(doc);
                    // History Options › Automatically Create New Snapshot When Saving (#2966).
                    photocraft_engine::history_options_cmds::snapshot_on_save(&mut app.session);
                }
                // "Save Document" script events and File › Generate › Image Assets. Their scripts may edit the document, so
                // a comparison with the opened image of it ends first.
                if hooks {
                    crate::canvas::compare_split::end_before_scripts(app, "saveDocument");
                }
                if hooks && let Some(r) = photocraft_engine::automate_cmds::document_saved(&mut app.session, doc) {
                    let files = r["files"].as_array().map_or(0, Vec::len);
                    asset_ok = files;
                    asset_dir = r["dir"].as_str().unwrap_or("").to_string();
                    let n = files.to_string();
                    let dir = r["dir"].as_str().unwrap_or("");
                    asset_errors = r["errors"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|e| format!("{}: {}", e["asset"].as_str().unwrap_or("an asset"), e["error"].as_str().unwrap_or("the export failed")))
                        .collect();
                    let template = if asset_errors.is_empty() {
                        "Saved {path}; image assets: {n} in {dir}"
                    } else {
                        "Saved {path}; image assets: {n} in {dir} ({e} failed)"
                    };
                    let e = asset_errors.len().to_string();
                    app.ui.status = crate::i18n::fmt(tl!(template), &[("path", path), ("n", &n), ("dir", dir), ("e", &e)]);
                }
                // A Save Document script may have picked a preset: it applies to the tool active now.
                app.apply_picked_preset_captures();
                Ok(())
            });
            // The file the document now lives in goes to the top of Open Recent and the Home
            // screen, as opening it does (#4400). Automation saves don't touch the user's list.
            if hooks {
                self.push_recent(path);
            }
        } else {
            self.restamp_own_file(doc, path);
        }
        self.thumbnail_cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner).invalidate(path);
        self.ui.status_error = false;
        let what = crate::i18n::fmt(tl!("Saved {name}"), &[("name", file_open::display_name(path).as_str())]);
        notices::io_warnings(self, &what, warnings);
        // #11117: a successful save whose Image Assets partially failed must say which outputs
        // did not land, and of which document: the status keeps the full saved path (same-named
        // documents only differ by their folder) and what did go out, the notice lists every failure.
        if !asset_errors.is_empty() {
            let e = asset_errors.len();
            let full = crate::i18n::fmt(tl!("Saved {name}"), &[("name", path)]);
            let title = crate::i18n::fmt(
                &crate::i18n::trn(crate::i18n::current(), e as u64, "{what}: {n} Image Assets output failed", "{what}: {n} Image Assets outputs failed"),
                &[("what", &full), ("n", &e.to_string())],
            );
            let written = crate::i18n::fmt(tl!("{ok} written to {dir}"), &[("ok", &asset_ok.to_string()), ("dir", &asset_dir)]);
            self.ui.status = format!("{title} ({written}): {}", asset_errors[0]);
            self.ui.status_error = true;
            notices::post(self, title, asset_errors, craft::theme::variant::Tone::Bad, None);
        }
        self.sync_views();
    }

    /// A Save a Copy the user approved over `doc`'s own file records `overwrite`, which its replay asks for (#7437).
    pub(crate) fn record_copy_overwrite(&self, doc: photocraft_doc::DocId, path: &str, step: &mut Value) {
        let own = self.session.documents().iter().find(|st| st.doc.id == doc).and_then(|st| st.path.as_deref());
        if own.is_some_and(|own| photocraft_engine::file_cmds::same_file(path, own))
            && let Some(step) = step.as_object_mut()
        {
            step.insert("overwrite".into(), true.into());
        }
    }

    /// A copy of `doc` was written to `path`: when that is the document's own file, the change on disk is this app's too.
    pub(crate) fn restamp_own_file(&mut self, doc: photocraft_doc::DocId, path: &str) {
        let own = self.disk_stamps.get(&doc).map(|(own, _)| own.clone()).filter(|own| photocraft_engine::file_cmds::same_file(own, path));
        if let Some(own) = own {
            self.remember_stamp(doc, &own);
            #[cfg(not(target_arch = "wasm32"))]
            self.automation_document_saved(doc);
        }
    }

    /// Note how `doc`'s own file at `path` looks now that the document read or wrote it.
    pub(crate) fn remember_stamp(&mut self, doc: photocraft_doc::DocId, path: &str) {
        self.record_disk_stamp(doc, path);
        #[cfg(not(target_arch = "wasm32"))]
        {
            // A background save's file may have been written again since its worker wrote it.
            let wrote = self.doc_watch.take_wrote();
            if let Some(wrote) = wrote {
                self.record_disk_version(doc, path, wrote);
            }
            self.doc_watch.known_as(doc, path, wrote);
        }
    }

    /// [`Self::record_disk_stamp`] of `version`, which the document read or wrote, whatever the file is now.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn record_disk_version(&mut self, doc: photocraft_doc::DocId, path: &str, version: craft::platform::watch::FileStamp) {
        if self.services.file_stamp.is_some() {
            let stamp = crate::services::FileStamp { len: version.len(), modified: version.modified() };
            self.disk_stamps.insert(doc, (path.to_string(), stamp));
        }
    }

    /// The part of [`Self::remember_stamp`] that File › Save's "changed on disk" question reads.
    pub(crate) fn record_disk_stamp(&mut self, doc: photocraft_doc::DocId, path: &str) {
        match self.services.file_stamp.as_ref().and_then(|stamp| stamp(path)) {
            Some(now) => self.disk_stamps.insert(doc, (path.to_string(), now)),
            None => self.disk_stamps.remove(&doc),
        };
    }

    /// The recorded size of the document's local file after its last open or save.
    pub(crate) fn document_file_size(&self, document: &photocraft_engine::DocState) -> Option<u64> {
        let (path, stamp) = self.disk_stamps.get(&document.doc.id)?;
        (document.path.as_deref() == Some(path.as_str())).then_some(stamp.len)
    }

    /// Another app changed `doc`'s own file at `path` since the document was opened from it or
    /// last saved to it. A file that is gone, or one never stamped, counts as unchanged.
    pub(crate) fn changed_on_disk(&self, doc: photocraft_doc::DocId, path: &str) -> bool {
        let Some((own, then)) = self.disk_stamps.get(&doc) else { return false };
        own == path && self.services.file_stamp.as_ref().and_then(|stamp| stamp(path)).is_some_and(|now| now != *then)
    }

    /// The active document's own file is not the one it was opened from or last saved to: another app changed it, or it
    /// is gone. A file never stamped counts as unchanged.
    pub(crate) fn own_file_moved_on(&self) -> bool {
        let Some((st, path)) = self.session.active().and_then(|st| Some((st, st.path.as_deref()?))) else { return false };
        let Some((own, then)) = self.disk_stamps.get(&st.doc.id) else { return false };
        own == path && self.services.file_stamp.as_ref().is_some_and(|stamp| stamp(path) != Some(*then))
    }

    /// TIFF, Targa, DDS, JPEG or PDF Options, or Save As's ICC Profile question, is waiting on an
    /// answer before a save is written.
    pub(crate) fn save_options_open(&self) -> bool {
        self.parked_save.is_some() || crate::save_as_icc_ui::pending(self)
    }

    /// Carries Save As's ICC Profile answer to the save just parked behind a format prompt, so
    /// the answered save writes and records it (#26063).
    fn park_embed_profile(&mut self, embed: Option<bool>) {
        if let Some(parked) = self.parked_save.as_mut() {
            parked.embed_profile = embed;
        }
    }

    /// Writes a save that waited on a format prompt (Targa, DDS, JPEG or TIFF Options) once answered:
    /// journals `step` as its command (`file.saveAs` for Save As, `file.saveACopy` for Save a
    /// Copy, `file.save` for a plain Save), so an action being recorded keeps it with this answer
    /// (#2032, #4373), reports a failure in the status bar, and releases a close prompt waiting on
    /// the save.
    pub(crate) fn write_answered_save(&mut self, ctx: &egui::Context, doc: DocId, path: String, settings: &ExportSettings, copy: bool, step: (&str, Value)) {
        let (record, mut step) = step;
        let written = self.with_document(doc, |app| {
            // Before the save renames the document: a Save As that keeps its own name records
            // only the folder (#5305).
            app.record_answered_save_as(record, &mut step);
            if record == "file.saveACopy" {
                app.record_copy_overwrite(doc, &path, &mut step);
            }
            app.write_document(path, settings, copy)
        });
        if written.is_ok() {
            photocraft_engine::actions_cmds::note_automation_step(&mut self.session, record, &step);
            self.session.journal.push((record.into(), step));
        }
        match written {
            Err(e) => {
                crate::dialogs::save_all::failed(self, doc, &e);
                self.ui.status = crate::i18n::fmt(tl!("Save failed: {error}"), &[("error", &e)]);
                self.ui.status_error = true;
            }
            Ok(Some(_)) if !copy => crate::discard_ui::saved_document(self, ctx, doc),
            // A background save releases the close prompt when it finishes (`jobs_ui`).
            Ok(_) => {}
        }
    }

    /// A print worker may still be handing a job to the system queue.
    pub(crate) fn printing(&self) -> bool {
        self.session.jobs().iter().any(|j| matches!(j.command.as_str(), "file.print" | "file.printOneCopy"))
    }

    /// A save is running in the background.
    pub(crate) fn saving(&self) -> bool {
        !self.jobs.saves.is_empty()
    }

    /// Save through the control session's capability-scoped writer. No file
    /// picker or ambient writer is reachable from this path. Returns the path
    /// written and the export warnings (also shown to the user).
    pub fn save_automation(&mut self, path: Option<String>) -> Result<Value, String> {
        self.save_automation_with(path, FormatChoices::default())
    }

    /// [`Self::save_automation`] writing with the format `choices` given (a Targa's `None`: 32
    /// with an alpha channel or transparency, else 24; a DDS texture's: uncompressed without
    /// mipmaps; a JPEG's: the file's own quality, Baseline). Automation saves never prompt.
    pub fn save_automation_with(&mut self, path: Option<String>, choices: FormatChoices) -> Result<Value, String> {
        self.save_automation_as(path, choices, true)
    }

    /// [`Self::save_automation_with`] as a document save (`document_save`, which says when the document's Content
    /// Credentials could not be attached) or as an export, which says nothing (#16838). The MCP bridge's `doc_export`
    /// arrives as `app.save {documentSave: false}`, which calls [`Self::save_automation_typed`] directly.
    pub fn save_automation_as(&mut self, path: Option<String>, choices: FormatChoices, document_save: bool) -> Result<Value, String> {
        self.save_automation_typed(path, choices, None, document_save).map_err(|error| error.to_string())
    }

    /// [`Self::save_automation_as`] with a JPEG or lossy WebP `quality_percent` (`app.save`'s `qualityPercent`),
    /// returning the typed automation error.
    pub(crate) fn save_automation_typed(
        &mut self,
        path: Option<String>,
        choices: FormatChoices,
        quality_percent: Option<u8>,
        document_save: bool,
    ) -> photocraft_engine::Result<Value> {
        use photocraft_engine::EngineError;
        use photocraft_engine::error::AutomationErrorCode;

        let no_document = || EngineError::Automation { code: AutomationErrorCode::NoDocument, message: "no document".into() };
        if path.is_none() && self.session.active().is_some_and(|st| st.file_in_question) {
            return Err(EngineError::Automation { code: AutomationErrorCode::CommandDisabled, message: FILE_IN_QUESTION.into() });
        }
        // A pending Free Transform is refused as for the menu's Save over automation (#24995): the file
        // would hold the layer without it (#26171).
        crate::transform_tool::commit_for_save(self, true)
            .map_err(|message| EngineError::Automation { code: AutomationErrorCode::CommandDisabled, message })?;
        // The file holds the committed text and its name, not the layer's provisional "Layer N" (#12047).
        crate::type_tool::commit_before_reading(self);
        // Without `path` it is a plain Save.
        let own_file = path.is_none();
        let choices = if own_file { self.with_own_merged_image(choices) } else { choices };
        let needs_path = || {
            EngineError::Automation {
            code: AutomationErrorCode::InvalidParameters,
            message: "pass `path`: a save without one writes back only to the document's own PSD, PSB, .pcraft or OpenRaster file, and to OpenRaster only when it holds everything (adjustment layers, styles and masks don't fit); with Content Credentials on, only to a .pcraft file".into(),
        }
        };
        // Drawing only adds to a document: with no file, a flat one, or one that can't hold the document as it is,
        // there is nothing to write back to whatever is drawn. Refuse before the path being drawn goes in (#33131).
        if path.is_none() && self.session.active().is_some_and(|state| own_file_holding(state).is_none()) {
            return Err(needs_path());
        }
        // And the path being drawn, before asking whether its own file can hold the document (#33131).
        crate::vector_ui::save_draft(self).map_err(|message| EngineError::Automation { code: AutomationErrorCode::CommandDisabled, message })?;
        let target = {
            let state = self.session.active().ok_or_else(no_document)?;
            // As File › Save: without `path` only a layered file is written back (#416).
            path.or_else(|| own_file_holding(state)).ok_or_else(needs_path)?
        };
        let state = self.session.active().ok_or_else(no_document)?;
        self.check_mockup_export(&state.doc, &target, true)
            .map_err(|message| EngineError::Automation { code: AutomationErrorCode::InvalidParameters, message })?;
        let copy = mockup_export_loses_editability(&state.doc, &target)
            || loses_content_credentials(&state.doc, &target)
            || g4_loses_document_data(&state.doc, &target, &choices);
        let reply = |path: &str, warnings: &[String]| json!({"path": path, "warnings": warnings});
        // The document's file is where the write lands, not the request path: File › Save writes the
        // recorded path itself, and a root-relative one names a file in the working directory (#21863).
        // Read now, so a write root changed or removed while a background save runs doesn't move it.
        // Without the service the request path is the file; `None`: the service can't name it.
        let location = match &self.services.automation_write_location {
            Some(locate) => locate(&target),
            None => Some(target.clone()),
        };
        // Only the target is granted: a linked smart object's stored path is document data, so
        // PSD export writes that layer as pixels instead of embedding the file.
        let invalid = |message: String| EngineError::Automation { code: AutomationErrorCode::InvalidParameters, message };
        if own_file && let Some(pdf) = &choices.pdf {
            pdf.check_own_file(&target).map_err(invalid)?;
        }
        let settings = ExportSettings { read_linked_files: false, document_save, ..choices.apply(self.save_settings()) };
        let mut settings = self.with_pdf_choice(&choices, &state.doc, &target, settings, true).map_err(invalid)?;
        if let Some(quality) = quality_percent {
            settings.jpeg_quality = Some(quality);
            settings.webp_quality = Some(quality);
            settings.webp_lossless = false;
        }
        // #2017: the File › Save worker path, so the encode doesn't block the frame loop.
        if self.background_jobs
            && let Some(save) = self.services.automation_save.clone()
        {
            return match jobs_ui::start_automation_save(self, target.clone(), location, settings, copy, save)? {
                Some((path, warnings)) => Ok(reply(&path, &warnings)),
                None => Ok(json!({"path": target, "job": self.jobs.last_started, "pending": true, "warnings": []})),
            };
        }
        if let Some(message) = jobs_ui::save_running_to(self, &target, location.as_deref(), true) {
            return Err(EngineError::Automation { code: AutomationErrorCode::CommandDisabled, message });
        }
        let state = self.session.active().ok_or_else(no_document)?;
        ensure_memory_to_save(&state.doc, &target, &settings)
            .map_err(|message| EngineError::Automation { code: AutomationErrorCode::BudgetExceeded, message })?;
        let (doc, revision) = (state.doc.id, state.revision);
        let merged = Self::written_merged_image(&settings, &state.doc);
        let g4_drops_data = Self::written_g4_drops_data(&settings, &state.doc, &target);
        let export = self.services.export.as_ref().ok_or_else(|| EngineError::Other("no exporter configured".into()))?;
        let (bytes, warnings) = export(&state.doc, &target, &settings).map_err(EngineError::Other)?;
        let write = self.services.automation_write.as_mut().ok_or_else(|| EngineError::Automation {
            code: AutomationErrorCode::PathNotAuthorized,
            message: "automation write authority is not configured".into(),
        })?;
        write(&target, &bytes)?;
        self.note_merged_image(doc, &target, location.as_deref(), merged, copy, true);
        self.note_lossy_g4_overwrite(doc, &target, location.as_deref(), g4_drops_data, true);
        self.saved_automation(doc, revision, &target, location.as_deref(), &warnings, copy);
        Ok(reply(&target, &warnings))
    }
}

fn is_tiff_path(path: &str) -> bool {
    matches!(photocraft_engine::file_cmds::extension(path).as_deref(), Some("tif" | "tiff"))
}

fn single_layer_has_transparency(doc: &photocraft_doc::Document) -> bool {
    let [layer] = doc.layers.as_slice() else { return false };
    let photocraft_doc::LayerContent::Raster(surface) = &layer.content else { return false };
    if !surface.format().alpha {
        return false;
    }
    let bounds = doc.bounds();
    if bounds.is_empty() {
        return false;
    }
    let channels = surface.channels();
    let mut buf = Vec::new();
    for tc in bounds.tiles() {
        surface.read_region_into(tc.rect().intersect(&bounds), &mut buf);
        if buf.chunks_exact(channels).any(|px| px.last().is_some_and(|a| *a < 1.0)) {
            return true;
        }
    }
    false
}

fn doc_has_g4_dropped_data(doc: &photocraft_doc::Document) -> bool {
    photocraft_engine::file_cmds::tiff_would_write_layers(doc) || !doc.channels.is_empty() || doc.quick_mask.is_some() || single_layer_has_transparency(doc)
}

/// Whether saving `doc` to `path` with CCITT Group 4 TIFF compression discards layers, extra
/// channels, or transparency (1-bit bilevel TIFF cannot store layers, named alpha/spot channels,
/// a Quick Mask, or pixel transparency).
fn g4_loses_document_data(doc: &photocraft_doc::Document, path: &str, choices: &FormatChoices) -> bool {
    is_tiff_path(path) && choices.tiff.is_some_and(|t| t.ccitt_g4) && doc_has_g4_dropped_data(doc)
}

/// The document's own file, when it holds the whole document: what a save without a path writes back to (#416).
fn own_file_holding(state: &photocraft_engine::DocState) -> Option<String> {
    state.file_to_save().filter(|p| photocraft_engine::file_cmds::holds_at(&state.doc, p)).map(str::to_owned)
}

/// The file a replayed File › Save writes back to: the document's own, when it holds the whole document, or its flat
/// file while the document is still a plain raster and that file held just this one image.
fn replay_save_file(state: &photocraft_engine::DocState) -> Option<String> {
    let flat_own = |p: &str| {
        !photocraft_engine::file_cmds::saves_in_place(p)
            && plain_raster(&state.doc).is_some()
            // A flat file can't hold the setting: with Content Credentials on, the write would be a copy over the
            // document's own file that Save asks about in Save As (#27779).
            && !loses_content_credentials(&state.doc, p)
            && state.doc.file_encoding.source_images.is_none()
            && photocraft_engine::file_cmds::extension(p)
                .is_some_and(|e| photocraft_formats::from_extension(&e).is_some_and(|f| f.capabilities().write == photocraft_formats::Availability::Available))
    };
    own_file_holding(state).or_else(|| state.file_to_save().filter(|p| flat_own(p)).map(str::to_owned))
}

/// Why a replayed File › Save has no file to write back to.
const REPLAY_SAVE_OWN_FILE: &str = "Save writes back only to the document's own PSD, PSB, .pcraft or OpenRaster file (OpenRaster only when it holds everything, and with Content Credentials on only .pcraft), or to its own flat file while the document is a single plain layer and the file held only that image";

/// The name a new document starts with.
const UNTITLED: &str = "Untitled-1";

impl PhotocraftApp {
    /// File › New's settings: those of the last document made with the dialog (Photoshop starts from
    /// them, #1810), else PhotoCraft's defaults. The name is always the default one. A stored value
    /// the dialog cannot show is ignored.
    #[allow(clippy::field_reassign_with_default)] // `DocumentOptions` is `#[non_exhaustive]`: it cannot be built with a struct expression here.
    pub(crate) fn new_document_options(&mut self) -> DocumentOptions {
        let last =
            craft::ui::runtime::memory::saved_value::<Option<DocumentOptions>>(self.ctx(), &crate::new_doc_ui::LAST_CREATED).filter(DocumentOptions::fits);
        let mut options = last.unwrap_or_else(|| {
            let mut defaults = DocumentOptions::default();
            defaults.size = PixelSize::new(1920, 1080);
            defaults.pixels_per_inch = 72.0;
            defaults
        });
        options.name = UNTITLED.to_owned();
        options
    }

    /// The size of the image on the clipboard, which File › New offers as its Clipboard preset.
    /// Opening the dialog is an explicit request, so the OS clipboard is read here, as for a paste.
    pub(crate) fn new_document_clipboard(&mut self) -> Option<PixelSize> {
        self.import_os_clipboard().ok()?;
        self.session.clipboard.as_ref().filter(|c| !c.bounds.is_empty()).map(|c| PixelSize::new(c.bounds.width(), c.bounds.height()))
    }
}

/// Whether writing `doc` to `path` leaves out Content Credentials that are on, so it is a copy.
fn loses_content_credentials(doc: &photocraft_engine::doc::Document, path: &str) -> bool {
    photocraft_engine::file_cmds::loses_content_credentials(doc, photocraft_engine::file_cmds::extension(path).as_deref())
}

fn mockup_export_loses_editability(doc: &photocraft_engine::doc::Document, path: &str) -> bool {
    photocraft_engine::file_cmds::mockup_export_loses_editability(doc, photocraft_engine::file_cmds::extension(path).as_deref())
}

/// Refuses a save that won't fit in memory, before any encoding starts (#10024): on the web a
/// failed allocation aborts the module and the unsaved document is lost with it. The document
/// stays open and unchanged, and the message says how to free memory. `settings` are the ones the
/// save writes with: a TIFF saved without its layers is charged as the flat file it is (#17243).
pub(crate) fn ensure_memory_to_save(doc: &photocraft_engine::doc::Document, path: &str, settings: &ExportSettings) -> Result<(), String> {
    let name = file_open::display_name(path);
    let need = photocraft_io::estimate_export_bytes_with(doc, path, settings.tiff_layers);
    photocraft_engine::memory_gate::ensure_for_save(&format!("save \u{201c}{name}\u{201d}"), need).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A document from a server that is off does not hold the window while a save looks for the other documents of the
    /// file it wrote, and does not hide one of them. Later saves start no second check for it.
    #[test]
    fn a_server_that_is_off_does_not_hold_up_a_save() {
        static ASKED_OFF: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        fn same_file(own: &str, path: &str) -> Option<bool> {
            if own == "off" {
                ASKED_OFF.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                loop {
                    std::thread::park();
                }
            }
            assert_ne!(own, path, "the same spelling needs no look at the disk");
            Some(own.trim_start_matches("link to ") == path)
        }
        let bound = ["off", "a", "link to b", "b"].iter().zip(1..).map(|(own, id)| (DocId(id), own.to_string())).collect();
        let mut files = other_files::OtherFiles::default();
        files.same_file = same_file;
        let ctx = egui::Context::default();
        files.written("b", DocId(0), bound);
        let mut same: Vec<_> = files.wait("b", &ctx).into_iter().filter(|a| a.written_over.is_some()).map(|a| a.doc).collect();
        same.sort_by_key(|doc| doc.0);
        assert_eq!(same, [DocId(3), DocId(4)]);
        assert!(files.holds(DocId(1)), "the file that has not answered is still asked about");
        files.written("c", DocId(0), Vec::new());
        files.wait("c", &ctx);
        assert_eq!(ASKED_OFF.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    /// A file that could not be read says nothing: its document waits and is asked about again later. Nor does an answer read
    /// before a later write of the file say anything about that write.
    #[test]
    fn an_unread_file_or_an_answer_older_than_a_write_settles_nothing() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
        static LOOKS: AtomicUsize = AtomicUsize::new(0);
        static RELEASED: AtomicBool = AtomicBool::new(false);
        static READABLE: AtomicBool = AtomicBool::new(false);
        fn same_file(own: &str, path: &str) -> Option<bool> {
            match own {
                "unread" => READABLE.load(SeqCst).then_some(false),
                "half" => (path == "c").then_some(true),
                // The first look at it finds another file, the later one, after the file was written again, the same.
                _ if LOOKS.fetch_add(1, SeqCst) == 0 => {
                    while !RELEASED.load(SeqCst) {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Some(false)
                }
                _ => Some(true),
            }
        }
        let mut files = other_files::OtherFiles::default();
        files.same_file = same_file;
        let ctx = egui::Context::default();
        let settle_one = |files: &mut other_files::OtherFiles| {
            loop {
                if let Some(answer) = files.poll(&ctx).pop() {
                    return (answer.doc, answer.written_over);
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        files.written("b", DocId(0), vec![(DocId(1), "unread".into()), (DocId(2), "moved".into())]);
        assert!(files.wait("b", &ctx).is_empty());
        assert!(files.holds(DocId(1)) && !files.awaits(DocId(1)), "held, but nothing waits for a file that cannot be read");
        assert!(files.awaits(DocId(2)));
        files.written("b", DocId(0), Vec::new());
        RELEASED.store(true, SeqCst);
        assert_eq!(settle_one(&mut files), (DocId(2), Some("b".into())));

        files.written("b", DocId(0), vec![(DocId(3), "half".into())]);
        files.wait("b", &ctx);
        files.written("c", DocId(1), Vec::new());
        assert!(!files.awaits(DocId(3)), "still not waited for");
        assert_eq!(settle_one(&mut files), (DocId(3), Some("c".into())), "a file that can be read is not kept back by one that cannot");

        READABLE.store(true, SeqCst);
        ctx.run_ui(egui::RawInput { time: Some(1e6), ..Default::default() }, |_| {}).textures_delta.clear();
        assert_eq!(settle_one(&mut files), (DocId(1), None), "asked again: another file");
    }

    /// A file found to be the same one still means that the document was written over, when its name was written again before the
    /// answer came: the later write may have reached another file, but the earlier one did not.
    #[test]
    fn a_same_file_answer_holds_for_a_name_written_again_since() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
        static LOOKS: AtomicUsize = AtomicUsize::new(0);
        static RELEASED: AtomicBool = AtomicBool::new(false);
        fn same_file(_: &str, _: &str) -> Option<bool> {
            let first = LOOKS.fetch_add(1, SeqCst) == 0;
            while !RELEASED.load(SeqCst) {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            // The first look found the file written over, a later one, after the name was pointed elsewhere, another file.
            Some(first)
        }
        let mut files = other_files::OtherFiles::default();
        files.same_file = same_file;
        let ctx = egui::Context::default();
        files.written("b", DocId(0), vec![(DocId(1), "link to b".into())]);
        assert!(files.poll(&ctx).is_empty());
        files.written("b", DocId(0), Vec::new());
        RELEASED.store(true, SeqCst);
        let answer = loop {
            if let Some(answer) = files.poll(&ctx).pop() {
                break answer;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        assert_eq!((answer.doc, answer.written_over), (DocId(1), Some("b".into())));
    }

    /// The thread is asked about the file a save wrote as it was resolved when the save was recorded, not about the name, which
    /// may point elsewhere by the time the thread looks.
    #[test]
    fn the_check_is_about_the_file_resolved_when_it_was_written() {
        static ASKED: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
        fn same_file(_: &str, path: &str) -> Option<bool> {
            *ASKED.lock().unwrap() = Some(path.to_string());
            Some(false)
        }
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a");
        std::fs::write(&file, "a").unwrap();
        // Another spelling of the same file, as a link or a mapped drive letter is.
        let spelled = dir.path().join(".").join("a").to_string_lossy().into_owned();
        let mut files = other_files::OtherFiles::default();
        files.same_file = same_file;
        let ctx = egui::Context::default();
        files.written(&spelled, DocId(0), vec![(DocId(1), "other".into())]);
        while files.wait(&spelled, &ctx).is_empty() {}
        let asked = ASKED.lock().unwrap().clone().expect("asked");
        assert_eq!(asked, std::fs::canonicalize(&file).unwrap().to_string_lossy());
        assert_ne!(asked, spelled);
    }

    /// #32920: a document whose file answers after the save has stopped waiting is not closed without asking or saved over that
    /// file meanwhile, and is detached or given its file back by the answer.
    #[test]
    fn a_late_answer_settles_the_held_document() {
        static ANSWER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        fn same_file(own: &str, path: &str) -> Option<bool> {
            while !ANSWER.load(std::sync::atomic::Ordering::SeqCst) {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            Some(own == format!("link to {path}"))
        }
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.other_files.same_file = same_file;
        let mut docs = Vec::new();
        for path in [None, Some("link to b"), Some("other"), Some("edited")] {
            app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
            let st = app.session.active_mut().unwrap();
            st.path = path.map(str::to_string);
            st.saved_revision = st.revision;
            docs.push(st.doc.id);
        }
        let state = |app: &PhotocraftApp, i: usize| {
            let st = &app.session.documents()[i];
            (st.path.clone(), st.is_dirty())
        };
        app.detach_others_from_file("b", docs[0]);
        for i in [1, 2, 3] {
            let st = &app.session.documents()[i];
            assert!(st.is_dirty() && st.file_to_save().is_none(), "held: closing it asks and its Save asks for a name");
        }
        assert_eq!(app.replay_save("file.save", &json!({})).unwrap_err(), FILE_IN_QUESTION);
        assert_eq!(app.save_automation_with(None, FormatChoices::default()).unwrap_err(), FILE_IN_QUESTION);
        let refused = app.session.execute("file.revert", json!({})).unwrap_err().to_string();
        assert!(refused.contains("saved over this document's file"), "it could load the other document: {refused}");
        assert!(app.ui.notices.is_empty(), "nothing is known yet");
        // Not an edit, so it leaves the document as clean as it was.
        app.session.set_active(2);
        let layer = app.session.active().unwrap().active_layer.unwrap();
        app.session.select_layer(layer).unwrap();
        app.session.set_active(3);
        app.session.execute("layer.new.layer", json!({})).unwrap();

        ANSWER.store(true, std::sync::atomic::Ordering::SeqCst);
        while !app.other_files.is_idle() {
            std::thread::sleep(std::time::Duration::from_millis(5));
            app.poll_other_files();
        }
        assert_eq!(state(&app, 1), (None, true), "written over");
        assert_eq!(state(&app, 2), (Some("other".to_string()), false), "another file");
        assert_eq!(state(&app, 3), (Some("edited".to_string()), true), "another file, and edited since");
        assert_eq!(app.ui.notices.len(), 1);
    }

    /// #11117: when Image Assets partially failed after a successful user save, the failures
    /// were dropped with the hook result and the status only counted the assets that worked.
    #[test]
    fn a_user_save_reports_image_assets_outputs_that_failed() {
        let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let root = std::env::temp_dir().join(format!("photocraft-11117-{}-{unique}", std::process::id()));
        let assets = root.join("probe-assets");
        std::fs::create_dir_all(&assets).unwrap();
        // `blocked` is a regular file, so the `blocked/fail.png` asset cannot create its folder;
        // `good.png` stays writable. No permissions or artificial results are involved.
        std::fs::write(assets.join("blocked"), "not a folder").unwrap();
        let path = root.join("probe.psd").to_string_lossy().into_owned();

        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        // A save script closes this earlier tab, shifting the saved document's index.
        app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        let doc = app.session.active().unwrap().doc.id;
        for name in ["good.png", "blocked/fail.png"] {
            let id = app.session.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
            // A layer with no pixels is "the layer is empty" before its path is even looked at,
            // so both layers carry a painted pixel and only the blocked folder can fail.
            app.session.execute("edit.fill", json!({"contents": "color", "color": "#808080"})).unwrap();
            app.session.execute("layer.renameLayer", json!({"layer": id, "name": name})).unwrap();
        }
        app.session.prefs.edit(|p| p.plug_ins.generator_enabled = true);
        app.session.file_menu.image_assets.push(doc);
        app.session
            .execute("file.scripts.scriptEventsManager", json!({"enabled": true, "add": {"event": "saveDocument", "steps": [["file.close", {"document": 0}]]}}))
            .unwrap();

        let revision = app.session.active().unwrap().revision;
        app.saved(doc, revision, &path, &[], false);

        assert_eq!(app.session.documents().len(), 1);
        assert_eq!(app.session.active().unwrap().doc.id, doc);

        assert_eq!(app.session.active().unwrap().path.as_deref(), Some(path.as_str()), "the document save itself succeeded");
        assert!(assets.join("good.png").is_file(), "the good asset was exported");
        let notice =
            app.ui.notices.iter().find(|notice| notice.tone == craft::theme::variant::Tone::Bad).expect("the failed asset is reported as an error notice");
        assert_eq!(notice.title, format!("Saved {path}: 1 Image Assets output failed"), "the failure names the saved document by its full path");
        assert_eq!(notice.lines.len(), 1, "{:?}", notice.lines);
        assert!(notice.lines[0].starts_with("blocked/fail.png: asset path"), "{:?}", notice.lines[0]);
        assert!(app.ui.status_error, "the status line carries the failure");
        assert!(app.ui.status.starts_with(&notice.title), "{}", app.ui.status);
        assert!(
            app.ui.status.contains("1 written to") && app.ui.status.contains("blocked/fail.png"),
            "the status keeps the success count, folder and first failure: {}",
            app.ui.status
        );
        // A clean generation afterwards reports the success line with no error notice (#11079 control).
        app.ui.notices.clear();
        app.session.execute("file.scripts.scriptEventsManager", json!({"enabled": false})).unwrap();
        std::fs::remove_file(assets.join("blocked")).unwrap();
        let revision = app.session.active().unwrap().revision;
        app.saved(doc, revision, &path, &[], false);
        assert!(app.ui.notices.iter().all(|notice| notice.tone != craft::theme::variant::Tone::Bad), "no notice when every asset went out");
        assert!(!app.ui.status_error);
        assert!(app.ui.status.contains("image assets: 2 in"), "{}", app.ui.status);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #21863: after a layered automation save to a path relative to the write root, inline or on a
    /// worker, File › Save wrote the document into the working directory, since the request path
    /// was recorded as the document's file. It writes back to the file below the write root.
    #[test]
    fn file_save_after_a_root_relative_automation_save_writes_below_the_write_root() {
        use std::sync::{Arc, Mutex};
        for background in [false, true] {
            let automation: Arc<Mutex<Vec<String>>> = Arc::default();
            let user: Arc<Mutex<Vec<String>>> = Arc::default();
            let (inline, worker, interactive) = (automation.clone(), automation.clone(), user.clone());
            let services = crate::Services {
                export: Some(Box::new(|_: &photocraft_doc::Document, _: &str, _: &ExportSettings| Ok((b"saved".to_vec(), Vec::new())))),
                write: Some(Box::new(move |path: &str, _: &[u8]| {
                    interactive.lock().unwrap().push(path.to_owned());
                    Ok(())
                })),
                automation_write: Some(Box::new(move |path: &str, _: &[u8]| {
                    inline.lock().unwrap().push(path.to_owned());
                    Ok(())
                })),
                automation_save: Some(Arc::new(move |_: &photocraft_doc::Document, path: &str, _: &ExportSettings, _: &jobs_ui::SaveCtl| {
                    worker.lock().unwrap().push(path.to_owned());
                    Ok(Vec::new())
                })),
                automation_write_location: Some(Box::new(|path: &str| Some(format!("/write-root/{path}")))),
                ..Default::default()
            };
            let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
            app.background_jobs = background;
            let ctx = app.ctx().clone();
            app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
            let reply = app.save_automation(Some("t.psd".into())).unwrap();
            assert_eq!(reply["path"], "t.psd", "background={background}: the reply keeps the request's spelling");
            for _ in 0..200 {
                if !app.saving() {
                    break;
                }
                jobs_ui::tick(&mut app, &ctx);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(!app.saving(), "background={background}: the save finished");
            assert_eq!(*automation.lock().unwrap(), ["t.psd"], "background={background}");
            assert!(!app.session.active().unwrap().is_dirty(), "background={background}: the save was recorded");

            app.session.execute("layer.new.layer", json!({})).unwrap();
            crate::menus::invoke(&mut app, &ctx, "file.save", json!({})).unwrap();
            assert_eq!(*user.lock().unwrap(), ["/write-root/t.psd"], "background={background}: File › Save writes the file below the write root");
            assert!(!app.session.active().unwrap().is_dirty(), "background={background}");
        }
    }

    /// A layered automation save that writes its file but whose location below the write root has no
    /// lossless path leaves the document with no file, not with the root-relative request path (which
    /// File › Save would resolve against the working directory) nor with the file it held before. File ›
    /// Save then writes nowhere by itself, and a tab holding another file of the request's name keeps
    /// it (#21863).
    #[test]
    fn file_save_after_an_automation_save_with_no_recordable_location_writes_no_file() {
        use std::sync::{Arc, Mutex};
        for background in [false, true] {
            let automation: Arc<Mutex<Vec<String>>> = Arc::default();
            let user: Arc<Mutex<Vec<String>>> = Arc::default();
            let (inline, worker, interactive) = (automation.clone(), automation.clone(), user.clone());
            let services = crate::Services {
                export: Some(Box::new(|_: &photocraft_doc::Document, _: &str, _: &ExportSettings| Ok((b"saved".to_vec(), Vec::new())))),
                write: Some(Box::new(move |path: &str, _: &[u8]| {
                    interactive.lock().unwrap().push(path.to_owned());
                    Ok(())
                })),
                automation_write: Some(Box::new(move |path: &str, _: &[u8]| {
                    inline.lock().unwrap().push(path.to_owned());
                    Ok(())
                })),
                automation_save: Some(Arc::new(move |_: &photocraft_doc::Document, path: &str, _: &ExportSettings, _: &jobs_ui::SaveCtl| {
                    worker.lock().unwrap().push(path.to_owned());
                    Ok(Vec::new())
                })),
                automation_write_location: Some(Box::new(|_: &str| None)),
                ..Default::default()
            };
            let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
            app.background_jobs = background;
            let ctx = app.ctx().clone();
            // Another tab holds a file with the request's name, which isn't the file written.
            app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
            app.session.saved_to("t.psd".to_string());
            let local = app.session.active().unwrap().doc.id;
            let local_saved = app.session.active().unwrap().saved_revision;
            app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
            app.session.saved_to("/write-root/old.psd".to_string());
            app.session.execute("layer.new.layer", json!({})).unwrap();
            app.save_automation(Some("t.psd".into())).unwrap();
            // As when the agent link stops while a background save runs.
            app.services.set_automation(Default::default());
            for _ in 0..200 {
                if !app.saving() {
                    break;
                }
                jobs_ui::tick(&mut app, &ctx);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(!app.saving(), "background={background}: the save finished");
            assert_eq!(*automation.lock().unwrap(), ["t.psd"], "background={background}: the file was written");
            assert!(!app.ui.status_error, "background={background}: the save is reported as done: {}", app.ui.status);
            assert_eq!(app.session.active().unwrap().path, None, "background={background}: the document records no file");
            let other = app.session.documents().iter().find(|st| st.doc.id == local).unwrap();
            assert_eq!(other.path.as_deref(), Some("t.psd"), "background={background}: the tab with a file of the request's name keeps it");
            assert_eq!(other.saved_revision, local_saved, "background={background}: and still reads as saved");

            let _ = crate::menus::invoke(&mut app, &ctx, "file.save", json!({}));
            assert!(user.lock().unwrap().is_empty(), "background={background}: File › Save wrote {:?} by itself", user.lock().unwrap());
        }
    }

    /// An automation save over a file that another tab holds under its location below the write root
    /// (as an automation open or save records it) unbinds that tab, whether the request names the file
    /// by a root-relative path or by that location. A tab whose file merely has the request's name in
    /// the working directory keeps its file (#21863).
    #[test]
    fn automation_save_unbinds_a_tab_bound_to_the_request_path() {
        use std::sync::Arc;
        for background in [false, true] {
            let services = crate::Services {
                export: Some(Box::new(|_: &photocraft_doc::Document, _: &str, _: &ExportSettings| Ok((b"saved".to_vec(), Vec::new())))),
                automation_write: Some(Box::new(|_: &str, _: &[u8]| Ok(()))),
                automation_save: Some(Arc::new(|_: &photocraft_doc::Document, _: &str, _: &ExportSettings, _: &jobs_ui::SaveCtl| Ok(Vec::new()))),
                automation_write_location: Some(Box::new(|path: &str| {
                    Some(if path.starts_with("/write-root/") { path.to_owned() } else { format!("/write-root/{path}") })
                })),
                ..Default::default()
            };
            let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
            app.background_jobs = background;
            let ctx = app.ctx().clone();
            app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
            app.session.saved_to("/write-root/t.psd".to_string());
            let first = app.session.active().unwrap().doc.id;
            app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
            app.session.saved_to("t.psd".to_string());
            let working_directory = app.session.active().unwrap().doc.id;
            app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
            app.save_automation(Some("t.psd".into())).unwrap();
            for _ in 0..200 {
                if !app.saving() {
                    break;
                }
                jobs_ui::tick(&mut app, &ctx);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(!app.saving(), "background={background}: the save finished");
            let tab = app.session.documents().iter().find(|st| st.doc.id == first).unwrap();
            assert_eq!(tab.path, None, "background={background}: the tab bound to the location lost its file");
            assert!(tab.is_dirty(), "background={background}: and reads as unsaved");
            let other = app.session.documents().iter().find(|st| st.doc.id == working_directory).unwrap();
            assert_eq!(other.path.as_deref(), Some("t.psd"), "background={background}: a file of the same name elsewhere is not the saved one");
            // Saving again without a path names the file by its location: the same file as before.
            let saver = app.session.active().unwrap().doc.id;
            app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
            app.session.saved_to("/write-root/t.psd".to_string());
            let late = app.session.active().unwrap().doc.id;
            let index = app.session.documents().iter().position(|st| st.doc.id == saver).unwrap();
            app.session.set_active(index);
            app.session.execute("layer.new.layer", json!({})).unwrap();
            app.save_automation(None).unwrap();
            for _ in 0..200 {
                if !app.saving() {
                    break;
                }
                jobs_ui::tick(&mut app, &ctx);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let late = app.session.documents().iter().find(|st| st.doc.id == late).unwrap();
            assert_eq!(late.path, None, "background={background}: a save without a path unbinds a tab bound to the location");
        }
    }

    /// One writer per file, though a document an automation save recorded names the file by its
    /// location below the write root while a running automation save names it by its request path:
    /// neither a save without `path` nor File › Save on that document starts a second worker.
    #[test]
    fn a_save_to_a_recorded_location_waits_for_a_running_save_to_its_request_path() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        let release = Arc::new(AtomicBool::new(false));
        let writes = Arc::new(AtomicUsize::new(0));
        let hold = |release: Arc<AtomicBool>| {
            Arc::new(move |_: &photocraft_doc::Document, _: &str, _: &ExportSettings, _: &jobs_ui::SaveCtl| {
                while !release.load(Ordering::Acquire) {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                Ok(Vec::new())
            }) as crate::SaveFileFn
        };
        let services = crate::Services {
            export: Some(Box::new(|_: &photocraft_doc::Document, _: &str, _: &ExportSettings| Ok((b"saved".to_vec(), Vec::new())))),
            automation_write: Some(Box::new(|_: &str, _: &[u8]| Ok(()))),
            write: Some({
                let writes = writes.clone();
                Box::new(move |_: &str, _: &[u8]| {
                    writes.fetch_add(1, Ordering::Relaxed);
                    Ok(())
                })
            }),
            automation_save: Some({
                let save = hold(release.clone());
                Arc::new(move |doc: &photocraft_doc::Document, path: &str, settings: &ExportSettings, ctl: &jobs_ui::SaveCtl| {
                    save(doc, path, settings, ctl).map_err(photocraft_engine::EngineError::Other)
                }) as crate::AutomationSaveFn
            }),
            save_file: Some(hold(release.clone())),
            // As `AuthorizedWorkspace::write_location`: a path below the root keeps its spelling.
            automation_write_location: Some(Box::new(|path: &str| {
                Some(if path.starts_with("/write-root/") { path.to_owned() } else { format!("/write-root/{path}") })
            })),
            ..Default::default()
        };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
        let ctx = app.ctx().clone();
        app.background_jobs = false;
        app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        app.save_automation(Some("t.psd".into())).unwrap();
        let recorded = app.session.active().unwrap().doc.id;
        assert_eq!(app.session.active().unwrap().path.as_deref(), Some("/write-root/t.psd"));
        app.background_jobs = true;
        app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        app.save_automation(Some("t.psd".into())).unwrap();
        assert_eq!(app.jobs.saves.len(), 1, "the second document's save is running");

        let index = app.session.documents().iter().position(|st| st.doc.id == recorded).unwrap();
        app.session.set_active(index);
        app.session.execute("layer.new.layer", json!({})).unwrap();
        assert!(app.save_automation(None).is_err(), "a save without `path` waits");
        assert_eq!(app.jobs.saves.len(), 1, "no second worker writes the file");
        let _ = crate::menus::invoke(&mut app, &ctx, "file.save", json!({}));
        assert_eq!(app.jobs.saves.len(), 1, "File › Save starts no second worker either");
        // A recorded File › Save writes inline, as the action runner plays it: it waits too.
        app.background_jobs = false;
        assert!(app.replay_save("file.save", &json!({})).is_err(), "a played File › Save waits");
        assert_eq!(writes.load(Ordering::Relaxed), 0, "nothing is written under the running save");
        // The same request path in the working directory is another file: that write goes ahead.
        app.write_document("t.psd".into(), &ExportSettings::default(), true).expect("a working-directory t.psd isn't the running save's file");
        assert_eq!(writes.load(Ordering::Relaxed), 1);
        app.background_jobs = true;

        release.store(true, Ordering::Release);
        for _ in 0..200 {
            if !app.saving() {
                break;
            }
            jobs_ui::tick(&mut app, &ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!app.saving(), "the save finished");
    }

    /// A write root spelled another way than the folder a plain save names (through `..`, or a symlink to it) holds
    /// the same files: a save there waits for a running automation save to the same file.
    #[test]
    fn a_save_through_another_name_for_the_write_root_waits_for_a_running_save() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        std::fs::create_dir_all(work.join("sub")).unwrap();
        #[cfg(unix)]
        let roots = {
            std::os::unix::fs::symlink(&work, dir.path().join("alias")).unwrap();
            [work.join("sub").join(".."), dir.path().join("alias")]
        };
        #[cfg(not(unix))]
        let roots = [work.join("sub").join("..")];
        for root in roots {
            let release = Arc::new(AtomicBool::new(false));
            let save = {
                let release = release.clone();
                Arc::new(move |_: &photocraft_doc::Document, _: &str, _: &ExportSettings, _: &jobs_ui::SaveCtl| {
                    while !release.load(Ordering::Acquire) {
                        std::thread::sleep(std::time::Duration::from_millis(1));
                    }
                    Ok(Vec::new())
                }) as crate::AutomationSaveFn
            };
            let root_text = root.to_string_lossy().into_owned();
            let services = crate::Services {
                export: Some(Box::new(|_: &photocraft_doc::Document, _: &str, _: &ExportSettings| Ok((b"saved".to_vec(), Vec::new())))),
                write: Some(Box::new(|_: &str, _: &[u8]| Ok(()))),
                automation_write: Some(Box::new(|_: &str, _: &[u8]| Ok(()))),
                automation_save: Some(save),
                automation_write_location: Some(Box::new(move |path: &str| Some(std::path::Path::new(&root_text).join(path).to_string_lossy().into_owned()))),
                ..Default::default()
            };
            let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
            let ctx = app.ctx().clone();
            app.background_jobs = true;
            app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
            app.save_automation(Some("t.psd".into())).unwrap();
            assert_eq!(app.jobs.saves.len(), 1, "the automation save is running");

            app.background_jobs = false;
            app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
            let same = work.join("t.psd").to_string_lossy().into_owned();
            assert!(app.write_document(same, &ExportSettings::default(), true).is_err(), "{} names the running save's file", root.display());
            let other = work.join("u.psd").to_string_lossy().into_owned();
            assert!(app.write_document(other, &ExportSettings::default(), true).is_ok(), "another file in the folder is written");

            release.store(true, Ordering::Release);
            for _ in 0..200 {
                if !app.saving() {
                    break;
                }
                jobs_ui::tick(&mut app, &ctx);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(!app.saving(), "the save finished");
        }
    }

    /// An app whose automation saves record their file through `location` and run in the background until the
    /// returned flag is set, with a new document open.
    fn app_with_held_automation_saves(
        location: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
    ) -> (Box<PhotocraftApp>, std::sync::Arc<std::sync::atomic::AtomicBool>) {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        let release = Arc::new(AtomicBool::new(false));
        let save = {
            let release = release.clone();
            Arc::new(move |_: &photocraft_doc::Document, _: &str, _: &ExportSettings, _: &jobs_ui::SaveCtl| {
                while !release.load(Ordering::Acquire) {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                Ok(Vec::new())
            }) as crate::AutomationSaveFn
        };
        let services = crate::Services {
            export: Some(Box::new(|_: &photocraft_doc::Document, _: &str, _: &ExportSettings| Ok((b"saved".to_vec(), Vec::new())))),
            write: Some(Box::new(|_: &str, _: &[u8]| Ok(()))),
            automation_write: Some(Box::new(|_: &str, _: &[u8]| Ok(()))),
            automation_save: Some(save),
            automation_write_location: Some(Box::new(location)),
            ..Default::default()
        };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
        app.background_jobs = true;
        app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        (app, release)
    }

    fn finish_held_saves(app: &mut PhotocraftApp, release: &std::sync::atomic::AtomicBool) {
        release.store(true, std::sync::atomic::Ordering::Release);
        let ctx = app.ctx().clone();
        for _ in 0..200 {
            if !app.saving() {
                break;
            }
            jobs_ui::tick(app, &ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!app.saving(), "the saves finished");
    }

    /// A running save is compared by the file it resolved when it started. Once the write root's link points at
    /// another folder, a second save of the same name still writes through the held folder (its location now
    /// spelled by the canonical root), so it waits; the link's spelling resolved again would name the other folder.
    #[cfg(unix)]
    #[test]
    fn a_running_save_keeps_its_file_after_the_write_root_link_is_retargeted() {
        use std::sync::{Arc, Mutex};
        let dir = tempfile::tempdir().unwrap();
        let (held, other, alias) = (dir.path().join("held"), dir.path().join("other"), dir.path().join("alias"));
        std::fs::create_dir_all(&held).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::os::unix::fs::symlink(&held, &alias).unwrap();
        let root = Arc::new(Mutex::new(alias.clone()));
        let (mut app, release) = {
            let root = root.clone();
            app_with_held_automation_saves(move |path| root.lock().ok().map(|root| root.join(path).to_string_lossy().into_owned()))
        };
        app.save_automation(Some("t.psd".into())).unwrap();
        assert_eq!(app.jobs.saves.len(), 1, "the automation save is running");

        std::fs::remove_file(&alias).unwrap();
        std::os::unix::fs::symlink(&other, &alias).unwrap();
        *root.lock().unwrap() = std::fs::canonicalize(&held).unwrap();
        app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        assert!(app.save_automation(Some("t.psd".into())).is_err(), "the second save writes the running save's file");
        assert!(app.save_automation(Some("u.psd".into())).is_ok(), "another file in the folder is written");
        finish_held_saves(&mut app, &release);
    }

    /// Two names that differ only in case are one file in a folder that ignores case, also before either save has
    /// written it; in a folder that keeps case they are two files.
    #[test]
    fn a_save_to_a_case_variant_of_a_running_save_s_new_file_follows_the_folder_s_case_rules() {
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        let ignores_case = {
            std::fs::write(work.join("Probe"), b"").unwrap();
            let ignores = work.join("probe").exists();
            std::fs::remove_file(work.join("Probe")).unwrap();
            ignores
        };
        let root = work.to_string_lossy().into_owned();
        let (mut app, release) = app_with_held_automation_saves(move |path| Some(std::path::Path::new(&root).join(path).to_string_lossy().into_owned()));
        app.save_automation(Some("Draft.psd".into())).unwrap();
        assert_eq!(app.jobs.saves.len(), 1, "the automation save is running");
        assert!(!work.join("Draft.psd").exists(), "the running save has not written its file yet");

        app.background_jobs = false;
        app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        let variant = work.join("draft.psd").to_string_lossy().into_owned();
        assert_eq!(app.write_document(variant, &ExportSettings::default(), true).is_err(), ignores_case, "draft.psd waits only where it names Draft.psd");
        let other = work.join("other.psd").to_string_lossy().into_owned();
        assert!(app.write_document(other, &ExportSettings::default(), true).is_ok(), "another file in the folder is written");
        finish_held_saves(&mut app, &release);
    }

    /// #28449: only a save of the document's own file decides whether its later plain Saves write the merged image.
    #[test]
    fn only_the_documents_own_file_decides_the_merged_image() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        app.session.execute("layer.new.layer", json!({})).unwrap();
        app.session.saved_to("a.psd".to_string());
        // Notes a save to `path` and returns the document's choice after it.
        let note = |app: &mut PhotocraftApp, path: &str, merged: bool, copy: bool, automation: bool| {
            let doc = app.session.active().unwrap().doc.id;
            app.note_merged_image(doc, path, automation.then_some(path), merged, copy, automation);
            app.session.active().unwrap().doc.file_encoding.psd_merged_image
        };
        assert_eq!(note(&mut app, "a.psd", false, false, false), Some(false));
        assert_eq!(note(&mut app, "copy.psd", true, true, false), Some(false), "a copy elsewhere");
        assert_eq!(note(&mut app, "a.psd", true, true, false), Some(true), "a copy over the document's file");
        app.services.write_unconfirmed = true;
        assert_eq!(note(&mut app, "a.psd", false, false, false), Some(true), "a download over the document's file");
        assert_eq!(note(&mut app, "copy.psd", false, true, false), Some(true), "a copy as a download");
        assert_eq!(note(&mut app, "a.psd", false, false, true), Some(false), "a scripted save is known to be done");
        assert_eq!(note(&mut app, "b.psd", true, false, false), Some(true), "a download under a new name");
        assert_eq!(note(&mut app, "b.psb", false, false, false), None, "a PSB has no choice, also as a download");
        app.services.write_unconfirmed = false;
        assert_eq!(note(&mut app, "b.psd", true, false, false), Some(true));
        // A PSD can't hold this layer, so a scripted save to one stays a copy.
        app.session.execute("layer.newAdjustmentLayer.clarityDehaze", json!({"clarity": 20})).unwrap();
        assert!(!photocraft_engine::file_cmds::holds_at(&app.session.active().unwrap().doc, "c.psd"));
        assert_eq!(note(&mut app, "c.psd", false, false, true), Some(true), "a scripted save that loses something");
        assert_eq!(note(&mut app, "a.psd", false, false, true), Some(false), "the same over the document's file");
        // With a write root, the file a scripted save wrote is its location, not its request path.
        let scripted = |app: &mut PhotocraftApp, path: &str, location: Option<&str>, merged: bool| {
            let doc = app.session.active().unwrap().doc.id;
            app.note_merged_image(doc, path, location, merged, false, true);
            app.session.active().unwrap().doc.file_encoding.psd_merged_image
        };
        assert_eq!(scripted(&mut app, "other.psd", Some("a.psd"), true), Some(true), "written over the document's file");
        assert_eq!(scripted(&mut app, "a.psd", Some("/write-root/a.psd"), false), Some(true), "another file of the request's name");
        assert_eq!(scripted(&mut app, "a.psd", None, false), Some(true), "a file with no recordable location");
    }

    /// #28449: the choice a save leaves comes from the document that was written, not the live one, which a
    /// command may have changed meanwhile (Indexed Color needs the real merged image in a PSD).
    #[test]
    fn the_merged_image_choice_comes_from_the_written_snapshot() {
        let services = crate::Services {
            export: Some(Box::new(|_: &photocraft_doc::Document, _: &str, _: &ExportSettings| Ok((b"saved".to_vec(), Vec::new())))),
            write: Some(Box::new(|_: &str, _: &[u8]| Ok(()))),
            ..Default::default()
        };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
        app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        app.session.saved_to("a.psd".to_string());
        let choice = |app: &PhotocraftApp| app.session.active().unwrap().doc.file_encoding.psd_merged_image;
        let snapshot = app.session.active().unwrap().doc.clone();
        assert!(!photocraft_io::psd_always_has_merged_image(&snapshot));
        app.run("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": false})).unwrap();
        assert!(photocraft_io::psd_always_has_merged_image(&app.session.active().unwrap().doc), "the live document needs the merged image");
        let settings = ExportSettings { psd_maximize_compatibility: false, ..ExportSettings::default() };
        crate::view_cmds::write_copy_with(&mut app, &snapshot, "a.psd", &settings).unwrap();
        assert_eq!(choice(&app), Some(false), "a copy over the document's file writes what the snapshot needs");
        let indexed = app.session.active().unwrap().doc.clone();
        crate::view_cmds::write_copy_with(&mut app, &indexed, "a.psd", &settings).unwrap();
        assert_eq!(choice(&app), Some(true), "a document that can't be written without it");
    }

    /// #28449: a plain Save writes the merged image the PSD has and leaves out one it lacks. Save As
    /// and a scripted save to a path follow the preference, and an answer wins; the document keeps
    /// what any of them wrote, and nothing of a save that failed.
    #[test]
    fn a_plain_save_keeps_the_merged_image_choice_of_the_psd() {
        use photocraft_engine::prefs::Ask;
        use std::sync::{Arc, Mutex};
        let layered = |merged: bool| {
            let mut s = photocraft_engine::Session::new();
            s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
            s.execute("layer.new.layer", json!({})).unwrap();
            let opts = photocraft_io::ExportOptions { psd_maximize_compatibility: merged, ..Default::default() };
            photocraft_io::export(&s.active().unwrap().doc, "a.psd", &opts).unwrap().bytes
        };
        for (background, preference) in [(false, Ask::Never), (false, Ask::Ask), (false, Ask::Always), (true, Ask::Never), (true, Ask::Always)] {
            for own in [true, false] {
                // What each save asked for; a save to "fail.psd" fails.
                let seen: Arc<Mutex<Vec<bool>>> = Arc::default();
                let record = |seen: &Arc<Mutex<Vec<bool>>>| {
                    let seen = seen.clone();
                    move |path: &str, settings: &ExportSettings| {
                        seen.lock().unwrap().push(settings.psd_maximize_compatibility);
                        if path == "fail.psd" { Err("no space left".to_string()) } else { Ok(()) }
                    }
                };
                let (inline, user, automation) = (record(&seen), record(&seen), record(&seen));
                let services = crate::Services {
                    import: Some(Box::new(|name: &str, bytes: &[u8], opts: &photocraft_io::ImportOptions| {
                        photocraft_io::import_with_options(name, bytes, opts).map(|r| (r.document, r.warnings)).map_err(|e| e.to_string())
                    })),
                    export: Some(Box::new(move |_: &photocraft_doc::Document, path: &str, settings: &ExportSettings| {
                        inline(path, settings).map(|()| (b"saved".to_vec(), Vec::new()))
                    })),
                    write: Some(Box::new(|_: &str, _: &[u8]| Ok(()))),
                    automation_write: Some(Box::new(|_: &str, _: &[u8]| Ok(()))),
                    save_file: Some(Arc::new(move |_: &photocraft_doc::Document, path: &str, settings: &ExportSettings, _: &jobs_ui::SaveCtl| {
                        user(path, settings).map(|()| Vec::new())
                    })),
                    automation_save: Some(Arc::new(move |_: &photocraft_doc::Document, path: &str, settings: &ExportSettings, _: &jobs_ui::SaveCtl| {
                        automation(path, settings).map(|()| Vec::new()).map_err(photocraft_engine::EngineError::Other)
                    })),
                    ..Default::default()
                };
                let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
                app.session.prefs.edit(|p| p.file_handling.maximize_psd_compatibility = preference);
                app.background_jobs = false;
                app.open_bytes("a.psd", &layered(own)).unwrap();
                app.background_jobs = background;
                app.session.saved_to("a.psd".to_string());
                let ctx = app.ctx().clone();
                // Edits the document, runs one save and returns what it asked for.
                let mut save = |run: &dyn Fn(&mut PhotocraftApp)| {
                    app.session.execute("layer.new.layer", json!({})).unwrap();
                    seen.lock().unwrap().clear();
                    run(&mut app);
                    for _ in 0..200 {
                        if !app.saving() {
                            break;
                        }
                        jobs_ui::tick(&mut app, &ctx);
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    let seen = seen.lock().unwrap();
                    assert_eq!(seen.len(), 1, "one save");
                    seen[0]
                };
                let menu = |id: &'static str, params: Value| {
                    move |app: &mut PhotocraftApp| {
                        let ctx = app.ctx().clone();
                        let _ = crate::menus::invoke(app, &ctx, id, params.clone());
                    }
                };
                let agent = |path: Option<&'static str>| move |app: &mut PhotocraftApp| drop(app.save_automation(path.map(String::from)).unwrap());
                let case = format!("background={background}, {preference:?}, own {own}");
                let preferred = preference != Ask::Never;
                assert_eq!(save(&menu("file.save", json!({}))), own, "{case}: Save");
                assert_eq!(save(&agent(None)), own, "{case}: automation's plain save");
                assert_eq!(save(&menu("file.saveAs", json!({"path": "fail.psd", "maximizeCompatibility": !own}))), !own, "{case}: the answer wins");
                assert_eq!(save(&menu("file.save", json!({}))), own, "{case}: the failed save left the choice");
                assert_eq!(save(&menu("file.save", json!({"maximizeCompatibility": !own}))), !own, "{case}: an answer to a plain Save wins");
                assert_eq!(save(&agent(None)), !own, "{case}: and is kept");
                assert_eq!(save(&menu("file.saveAs", json!({"path": "b.psd"}))), preferred, "{case}: Save As follows the preference");
                assert_eq!(save(&menu("file.save", json!({}))), preferred, "{case}: and the next Save keeps it");
                assert_eq!(save(&menu("file.saveAs", json!({"path": "b.psd", "maximizeCompatibility": !preferred}))), !preferred, "{case}: an answer");
                assert_eq!(save(&agent(None)), !preferred, "{case}: is kept too");
                let copy_over = |app: &mut PhotocraftApp| drop(app.replay_save("file.saveACopy", &json!({"path": "b.psd", "overwrite": true})).unwrap());
                assert_eq!(save(&copy_over), preferred, "{case}: Save a Copy follows the preference");
                assert_eq!(save(&agent(None)), preferred, "{case}: and over the document's file it decides");
                assert_eq!(save(&agent(Some("c.psd"))), preferred, "{case}: a scripted save to a path follows the preference");
                let download = |app: &mut PhotocraftApp| {
                    app.services.write_unconfirmed = true;
                    menu("file.saveAs", json!({"path": "d.psd", "maximizeCompatibility": !preferred}))(app);
                };
                assert_eq!(save(&download), !preferred, "{case}: a download");
                assert_eq!(save(&agent(None)), !preferred, "{case}: decides for the file the document is now");
                assert_eq!(save(&agent(Some("e.psb"))), preferred, "{case}: a PSB follows the preference");
                let other = |app: &mut PhotocraftApp| {
                    app.session.prefs.edit(|p| p.file_handling.maximize_psd_compatibility = if preferred { Ask::Never } else { Ask::Always });
                    agent(None)(app);
                };
                assert_eq!(save(&other), !preferred, "{case}: also its plain Save, when the preference changes");
            }
        }
    }

    #[test]
    fn g4_save_treats_background_with_extra_channels_as_copy() {
        let make_app = || {
            let services = crate::Services {
                export: Some(Box::new(|_: &photocraft_doc::Document, _: &str, _: &ExportSettings| Ok((b"saved".to_vec(), Vec::new())))),
                write: Some(Box::new(|_: &str, _: &[u8]| Ok(()))),
                automation_write: Some(Box::new(|_: &str, _: &[u8]| Ok(()))),
                ..Default::default()
            };
            let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
            app.background_jobs = false;
            app
        };

        let make_bitmap_bg = || {
            let mut doc =
                photocraft_doc::Document::new("bm", photocraft_geom::Size::new(4, 4), photocraft_color::ColorMode::Bitmap, photocraft_color::SampleType::U8);
            let mut surface = photocraft_raster::Surface::new(doc.pixel_format());
            surface.fill_rect(photocraft_geom::Rect::new(0, 0, 4, 4), &[1.0, 1.0]);
            let mut bg = photocraft_doc::Layer::new("Background", photocraft_doc::LayerContent::Raster(surface));
            bg.locks.transparency = true;
            bg.locks.position = true;
            doc.layers.push(bg);
            doc
        };

        let g4_choices =
            FormatChoices { tiff: Some(crate::dialogs::tiff_options_ui::TiffChoice { ccitt_g4: true, ..Default::default() }), ..Default::default() };

        // Plain Bitmap Background without extra channels: normal save (not a copy).
        let mut app = make_app();
        app.session.open_document(make_bitmap_bg(), None);
        app.session.active_mut().unwrap().revision += 1;
        app.write_save("plain.tif".into(), Some(true), &g4_choices).unwrap();
        let st = app.session.active().unwrap();
        assert_eq!(st.path.as_deref(), Some("plain.tif"), "plain Background G4 save binds path");
        assert_eq!(st.saved_revision, st.revision, "plain Background G4 save marks revision saved");

        // Bitmap Background with a named alpha channel: saved as a copy so closing keeps unsaved channels.
        let mut app = make_app();
        let mut doc_alpha = make_bitmap_bg();
        doc_alpha.channels.push(photocraft_doc::AlphaChannel::new("Alpha 1", photocraft_raster::Surface::new(photocraft_color::PixelFormat::GRAY8)));
        app.session.open_document(doc_alpha, None);
        app.session.active_mut().unwrap().revision += 1;
        app.write_save("alpha.tif".into(), Some(true), &g4_choices).unwrap();
        let st = app.session.active().unwrap();
        assert_eq!(st.path, None, "Background + alpha channel G4 save must be a copy");
        assert_ne!(st.saved_revision, st.revision, "Background + alpha channel G4 save must leave revision unsaved");

        // Bitmap Background with a spot channel: also saved as a copy.
        let mut app = make_app();
        let mut doc_spot = make_bitmap_bg();
        let mut spot = photocraft_doc::AlphaChannel::new("Spot 1", photocraft_raster::Surface::new(photocraft_color::PixelFormat::GRAY8));
        spot.spot = Some((photocraft_color::Color::BLACK, 1.0));
        doc_spot.channels.push(spot);
        app.session.open_document(doc_spot, None);
        app.session.active_mut().unwrap().revision += 1;
        app.write_save("spot.tif".into(), Some(true), &g4_choices).unwrap();
        let st = app.session.active().unwrap();
        assert_eq!(st.path, None, "Background + spot channel G4 save must be a copy");
        assert_ne!(st.saved_revision, st.revision, "Background + spot channel G4 save must leave revision unsaved");

        // Bitmap Background with a quick mask: also saved as a copy.
        let mut app = make_app();
        let mut doc_qm = make_bitmap_bg();
        doc_qm.quick_mask = Some(photocraft_doc::AlphaChannel::new("Quick Mask", photocraft_raster::Surface::new(photocraft_color::PixelFormat::GRAY8)));
        app.session.open_document(doc_qm, None);
        app.session.active_mut().unwrap().revision += 1;
        app.write_save("qm.tif".into(), Some(true), &g4_choices).unwrap();
        let st = app.session.active().unwrap();
        assert_eq!(st.path, None, "Background + quick mask G4 save must be a copy");
        assert_ne!(st.saved_revision, st.revision, "Background + quick mask G4 save must leave revision unsaved");

        // Automation save of Bitmap Background + alpha channel with G4 must also be a copy.
        let mut app = make_app();
        let mut doc_auto = make_bitmap_bg();
        doc_auto.channels.push(photocraft_doc::AlphaChannel::new("Alpha 1", photocraft_raster::Surface::new(photocraft_color::PixelFormat::GRAY8)));
        app.session.open_document(doc_auto, None);
        app.session.active_mut().unwrap().revision += 1;
        app.save_automation_typed(Some("auto.tif".into()), g4_choices, None, true).unwrap();
        let st = app.session.active().unwrap();
        assert_eq!(st.path, None, "automation G4 save with alpha channel must be a copy");
        assert_ne!(st.saved_revision, st.revision, "automation G4 save with alpha channel must leave revision unsaved");
    }

    #[test]
    fn g4_save_overwriting_clean_own_file_marks_document_dirty() {
        use std::sync::Arc;

        let make_bitmap_bg_with_alpha = || {
            let mut doc =
                photocraft_doc::Document::new("bm", photocraft_geom::Size::new(4, 4), photocraft_color::ColorMode::Bitmap, photocraft_color::SampleType::U8);
            let mut surface = photocraft_raster::Surface::new(doc.pixel_format());
            surface.fill_rect(photocraft_geom::Rect::new(0, 0, 4, 4), &[1.0, 1.0]);
            let mut bg = photocraft_doc::Layer::new("Background", photocraft_doc::LayerContent::Raster(surface));
            bg.locks.transparency = true;
            bg.locks.position = true;
            doc.layers.push(bg);
            doc.channels.push(photocraft_doc::AlphaChannel::new("Alpha 1", photocraft_raster::Surface::new(photocraft_color::PixelFormat::GRAY8)));
            doc
        };

        let make_app = |background: bool, fail_write: bool| {
            let services = crate::Services {
                export: Some(Box::new(|_: &photocraft_doc::Document, _: &str, _: &ExportSettings| Ok((b"saved".to_vec(), Vec::new())))),
                write: Some(Box::new(move |_: &str, _: &[u8]| if fail_write { Err("disk full".into()) } else { Ok(()) })),
                automation_write: Some(Box::new(
                    move |_: &str, _: &[u8]| {
                        if fail_write { Err(photocraft_engine::EngineError::Other("disk full".into())) } else { Ok(()) }
                    },
                )),
                save_file: Some(Arc::new(
                    move |_: &photocraft_doc::Document, _: &str, _: &ExportSettings, _: &jobs_ui::SaveCtl| {
                        if fail_write { Err("disk full".into()) } else { Ok(Vec::new()) }
                    },
                )),
                automation_save: Some(Arc::new(
                    move |_: &photocraft_doc::Document, _: &str, _: &ExportSettings, _: &jobs_ui::SaveCtl| {
                        if fail_write { Err(photocraft_engine::EngineError::Other("disk full".into())) } else { Ok(Vec::new()) }
                    },
                )),
                ..Default::default()
            };
            let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
            app.background_jobs = background;
            app
        };

        let drain_saves = |app: &mut PhotocraftApp| {
            let ctx = app.ctx().clone();
            for _ in 0..200 {
                if !app.saving() {
                    break;
                }
                jobs_ui::tick(app, &ctx);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(!app.saving(), "background save should complete");
        };

        let g4_choices =
            FormatChoices { tiff: Some(crate::dialogs::tiff_options_ui::TiffChoice { ccitt_g4: true, ..Default::default() }), ..Default::default() };

        for background in [false, true] {
            // 1. User save (`write_save`): clean Bitmap + alpha bound to `x.tif`.
            let mut app = make_app(background, false);
            app.session.open_document(make_bitmap_bg_with_alpha(), Some("x.tif".into()));
            assert!(!app.session.active().unwrap().is_dirty(), "document starts clean (background={background})");

            // Saving G4 to a DIFFERENT path `y.tif` leaves `x.tif` bound and clean.
            app.write_save("y.tif".into(), Some(true), &g4_choices).unwrap();
            drain_saves(&mut app);
            let st = app.session.active().unwrap();
            assert_eq!(st.path.as_deref(), Some("x.tif"), "G4 copy to different path keeps bound path (background={background})");
            assert!(!st.is_dirty(), "G4 copy to different path keeps clean document clean (background={background})");

            // Saving G4 to the SAME path `x.tif` replaces the channel-preserving file -> must become dirty.
            app.write_save("x.tif".into(), Some(true), &g4_choices).unwrap();
            drain_saves(&mut app);
            let st = app.session.active().unwrap();
            assert_eq!(st.path.as_deref(), Some("x.tif"), "G4 copy over own file keeps bound path (background={background})");
            assert!(st.is_dirty(), "G4 copy replacing own file must mark clean document dirty (background={background})");

            // 2. Automation save (`save_automation_typed`): clean Bitmap + alpha bound to `x.tif`.
            let mut app = make_app(background, false);
            app.session.open_document(make_bitmap_bg_with_alpha(), Some("x.tif".into()));
            assert!(!app.session.active().unwrap().is_dirty());

            app.save_automation_typed(Some("y.tif".into()), g4_choices.clone(), None, true).unwrap();
            drain_saves(&mut app);
            let st = app.session.active().unwrap();
            assert_eq!(st.path.as_deref(), Some("x.tif"), "automation G4 copy to different path keeps bound path (background={background})");
            assert!(!st.is_dirty(), "automation G4 copy to different path keeps clean document clean (background={background})");

            app.save_automation_typed(Some("x.tif".into()), g4_choices.clone(), None, true).unwrap();
            drain_saves(&mut app);
            let st = app.session.active().unwrap();
            assert_eq!(st.path.as_deref(), Some("x.tif"), "automation G4 copy over own file keeps bound path (background={background})");
            assert!(st.is_dirty(), "automation G4 copy replacing own file must mark clean document dirty (background={background})");
        }

        // 3. Failed write over `x.tif` must leave the clean document clean.
        let mut app = make_app(false, true);
        app.session.open_document(make_bitmap_bg_with_alpha(), Some("x.tif".into()));
        assert!(app.write_save("x.tif".into(), Some(true), &g4_choices).is_err());
        let st = app.session.active().unwrap();
        assert_eq!(st.path.as_deref(), Some("x.tif"));
        assert!(!st.is_dirty(), "failed G4 write must not mark clean document dirty");

        // 4. Save a Copy (`write_copy`) with G4 over `x.tif` vs `y.tif`.
        let mut app = make_app(false, false);
        app.session.open_document(make_bitmap_bg_with_alpha(), Some("x.tif".into()));
        let snapshot = app.session.active().unwrap().doc.clone();
        crate::view_cmds::write_copy(&mut app, &snapshot, "y.tif", g4_choices.clone()).unwrap();
        assert!(!app.session.active().unwrap().is_dirty(), "Save a Copy G4 to different path keeps clean document clean");
        crate::view_cmds::write_copy(&mut app, &snapshot, "x.tif", g4_choices).unwrap();
        assert!(app.session.active().unwrap().is_dirty(), "Save a Copy G4 replacing own file must mark clean document dirty");
    }

    #[test]
    fn g4_save_treats_locked_single_layer_with_transparency_as_lossy() {
        let make_app = || {
            let services = crate::Services {
                export: Some(Box::new(|_: &photocraft_doc::Document, _: &str, _: &ExportSettings| Ok((b"saved".to_vec(), Vec::new())))),
                write: Some(Box::new(|_: &str, _: &[u8]| Ok(()))),
                automation_write: Some(Box::new(|_: &str, _: &[u8]| Ok(()))),
                ..Default::default()
            };
            let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
            app.background_jobs = false;
            app
        };

        // Single transparency-locked raster layer in a Bitmap document with transparent pixels
        // (e.g., after expanding canvas with transparent extension and locking transparency).
        let make_bitmap_with_transparency = || {
            let mut doc =
                photocraft_doc::Document::new("bm", photocraft_geom::Size::new(4, 4), photocraft_color::ColorMode::Bitmap, photocraft_color::SampleType::U8);
            let mut surface = photocraft_raster::Surface::new(doc.pixel_format());
            surface.fill_rect(photocraft_geom::Rect::new(0, 0, 2, 2), &[1.0, 1.0]);
            let mut layer = photocraft_doc::Layer::new("Layer 0", photocraft_doc::LayerContent::Raster(surface));
            layer.locks.transparency = true;
            doc.layers.push(layer);
            doc
        };

        let g4_choices =
            FormatChoices { tiff: Some(crate::dialogs::tiff_options_ui::TiffChoice { ccitt_g4: true, ..Default::default() }), ..Default::default() };

        // Unsaved document: G4 save must be treated as a copy so transparency loss is not marked saved.
        let mut app = make_app();
        app.session.open_document(make_bitmap_with_transparency(), None);
        app.session.active_mut().unwrap().revision += 1;
        app.write_save("trans.tif".into(), Some(true), &g4_choices).unwrap();
        let st = app.session.active().unwrap();
        assert_eq!(st.path, None, "G4 save discarding transparency must be a copy");
        assert_ne!(st.saved_revision, st.revision, "G4 save discarding transparency must leave revision unsaved");

        // Clean document bound to `x.tif`: G4 overwrite of `x.tif` must mark it dirty, while `y.tif` leaves it clean.
        let mut app = make_app();
        app.session.open_document(make_bitmap_with_transparency(), Some("x.tif".into()));
        assert!(!app.session.active().unwrap().is_dirty());
        app.write_save("y.tif".into(), Some(true), &g4_choices).unwrap();
        assert!(!app.session.active().unwrap().is_dirty(), "G4 copy to different path keeps clean document clean");
        app.write_save("x.tif".into(), Some(true), &g4_choices).unwrap();
        assert!(app.session.active().unwrap().is_dirty(), "G4 overwrite discarding transparency must mark clean document dirty");

        // Automation save of clean document over its own file must also mark it dirty.
        let mut app = make_app();
        app.session.open_document(make_bitmap_with_transparency(), Some("x.tif".into()));
        app.save_automation_typed(Some("x.tif".into()), g4_choices, None, true).unwrap();
        assert!(app.session.active().unwrap().is_dirty(), "automation G4 overwrite discarding transparency must mark clean document dirty");
    }
}
