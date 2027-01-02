use super::{
    DocId, PhotocraftApp, Value, actions, canvas, delete_layer_prompt, gpu_canvas, jobs_ui, json, mask_trash_prompt, notices, panel_docking, smart_svg_ui,
    state, transform_tool, type_transform, vector_ui,
};
use crate::canvas::rulers::GuideKinds;
use photocraft_engine::error::AutomationErrorCode;
use photocraft_engine::{EngineError, Result as EngineResult};

impl PhotocraftApp {
    /// Run an engine command, reporting errors in the status bar.
    pub fn run(&mut self, id: &str, params: Value) -> Result<Value, String> {
        self.run_typed(id, params).map_err(|error| error.to_string())
    }

    pub(crate) fn run_typed(&mut self, id: &str, params: Value) -> EngineResult<Value> {
        self.run_typed_with_target(id, params, None)
    }

    /// Save for Web's picker can finish while a different document is being edited. Scope only
    /// the engine command to the source; the app must reconcile views with the actual focused tab.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn run_web_export_for(&mut self, source: DocId, params: Value) -> Result<Value, String> {
        self.run_typed_with_target(crate::transform_tool::SAVE_FOR_WEB, params, Some(source)).map_err(|error| error.to_string())
    }

    fn run_typed_with_target(&mut self, id: &str, params: Value, target: Option<DocId>) -> EngineResult<Value> {
        // A command waits for the open live-shape question, which applies only to the document
        // as it was asked.
        if let Some(why) = crate::dialogs::live_shape_prompt::refusal(self, id) {
            self.ui.status = why.clone();
            self.ui.status_error = true;
            return Err(EngineError::Other(why));
        }
        // Panels and automation reach the engine here without the menus' check.
        if crate::canvas::compare_split::blocks(self, id) {
            let message = crate::canvas::compare_split::refusal();
            self.ui.status = message.clone();
            self.ui.status_error = true;
            return Err(EngineError::Automation { code: photocraft_engine::error::AutomationErrorCode::CommandDisabled, message });
        }
        // Selecting a layer, also the one already active, shows its own values in the type controls again (#31404).
        if id == "layer.select" {
            self.ui.chosen_type_preset = None;
        }
        let mut params = match id {
            "select.findLayers" => crate::layer_filter_ui::find::params_for_run(self, params),
            crate::layer_filter_ui::selected::ISOLATE => crate::layer_filter_ui::selected::params_for_run(self, params),
            _ => params,
        };
        // Type Mask deliberately keeps the original layer active. Its default text query
        // still describes the live editor, without selecting the hidden working layer.
        // Explicit layer selectors, stale edits and another document retain engine targeting.
        if id == "type.info"
            && (params.is_null() || params.is_object())
            && params.get("layer").is_none_or(Value::is_null)
            && let Some(edit) = crate::type_tool::active_edit(self).filter(|edit| edit.mask)
        {
            let layer = edit.layer;
            if params.is_null() {
                params = json!({});
            }
            if let Some(fields) = params.as_object_mut() {
                fields.insert("layer".into(), json!(layer));
            }
        }
        let library_change = matches!(id, "actions.clearAll" | "actions.reset" | "actions.replace" | "actions.undoLibrary");
        if library_change && let Err(error) = actions::library::idle(self, id) {
            self.ui.status = error.clone();
            self.ui.status_error = true;
            return Err(EngineError::Other(error));
        }
        // The Selection Brush paints with its round tip whatever sampled tip a preset left in its brush, so
        // ⇧[ / ⇧] step its hardness there too (#20341); the painting tools keep the no-op for sampled tips.
        if matches!(id, "tools.decreaseBrushHardness" | "tools.increaseBrushHardness")
            && self.ui.tool == state::Tool::SelectionBrush
            && self.session.tools.brush.tip.bitmap().is_some()
        {
            let next = photocraft_engine::brush_key_cmds::hardness_step(self.session.tools.brush.hardness, id == "tools.increaseBrushHardness");
            return self.run_command_typed("tools.setBrush", json!({"hardness": next}));
        }
        // Under a filter that deselects what it hides, the layer steps go to the listed rows (#27780).
        if let Some(result) = crate::layer_filter_ui::nav::intercept(self, id, &params) {
            return result;
        }
        if let Some(result) = crate::delete_group_alert::intercept(self, id, &params) {
            return result.map_err(EngineError::Other);
        }
        if let Some(result) = crate::dialogs::convert_layers_prompt::intercept(self, id, &params) {
            return result.map_err(EngineError::Other);
        }
        if let Some(result) = crate::dialogs::type_styles_clash_prompt::intercept(self, id, &params) {
            return result.map_err(EngineError::Other);
        }
        if let Some(result) = delete_layer_prompt::intercept(self, id, &params) {
            return result.map_err(EngineError::Other);
        }
        if let Some(result) = mask_trash_prompt::intercept(self, id, &params) {
            return result.map_err(EngineError::Other);
        }
        if let Some(result) = crate::dialogs::raw_options_ui::intercept(self, id, &params) {
            return result.map_err(EngineError::Other);
        }
        // Automation input also gates every step a command runs on its behalf (`actions.play`).
        let gate = if self.automation_input && self.session.authorize.is_none() { self.services.automation_authorize } else { None };
        if gate.is_some() {
            self.session.authorize = gate;
        }
        // Undoing a note deletion selects the restored note (#31274).
        crate::tools::analysis::retire_closed_note_records(self);
        let notes_before = crate::tools::analysis::note_count(self);
        let hint = crate::smart_objects_edit_contents_hint::before(self, id);
        // Canvas Size opens on the extension colour of the last run, with or without its dialog (#14581).
        let extension = (id == "image.canvasSize").then(|| crate::sizing::canvas_extension_of_params(&params));
        let journal_from = self.session.journal.len();
        let adjustment_notice = self.adjustment_warning_label(id, &params);
        let selected = crate::layer_filter_ui::settle::before_command(self, id, &params);
        let result = self.run_command_typed_with_target(id, params, target);
        crate::layer_filter_ui::settle::after_command(self, selected, result.is_ok());
        crate::type_tool::follow_foreground(self);
        // A run from an action, a script or the control channel updates the dialog it skipped (#14209).
        if result.is_ok() {
            crate::filter_dialog::remember_runs(self, journal_from);
        }
        if let (Some(documents), Ok(reply)) = (hint, &result) {
            crate::smart_objects_edit_contents_hint::after(self, documents, reply);
        }
        if gate.is_some() {
            self.session.authorize = None;
        }
        if library_change && result.is_ok() {
            actions::library_changed(self);
        }
        if id == "layer.smartObjects.convertToEmbedded"
            && let Ok(reply) = &result
        {
            notices::io_result_warnings(self, reply, tl!("Embedded the linked Smart Object"));
        }
        if let Some(color) = extension.filter(|_| result.is_ok()) {
            crate::sizing::note_canvas_extension(self, color);
        }
        if result.is_ok() {
            crate::tools::analysis::reselect_restored_note(self, notes_before);
        }
        // An explicit channel target (⌘2, ⌘\, ⌘3…) decides what the Layers panel targets too:
        // ⌘2 after the mask was targeted goes back to the layer's pixels.
        if result.is_ok() && id.starts_with("channel.target") {
            if let Some(t) = self.session.active().map(|st| st.channel_view.target) {
                use photocraft_engine::channel_cmds::ChannelTarget;
                self.ui.mask_target = t == ChannelTarget::LayerMask;
                self.ui.vector_mask_target = t == ChannelTarget::VectorMask;
            }
            self.sync_mask_targets();
        }
        // Find Layers sets the Layers panel's Name filter however it runs: the menu, the shortcut,
        // `engine.execute` or an action step (#10884).
        if id == "select.findLayers"
            && let Ok(reply) = &result
        {
            crate::layer_filter_ui::find::apply(self, reply);
        }
        // Isolate Layers is the Layers panel filter's Selected type, however it runs (#10882).
        if id == crate::layer_filter_ui::selected::ISOLATE
            && let Ok(reply) = &result
        {
            crate::layer_filter_ui::selected::follow(self, reply);
        }
        // A Gradient Map whose method isn't known draws Classic, and a RAW Develop layer leaves some controls out;
        // the reply says so and so does the window.
        if let Some(label) = adjustment_notice
            && let Ok(reply) = &result
        {
            notices::io_result_warnings(self, reply, label);
        }
        self.report_reply(id, &result);
        result
    }

    /// Reports what a successful reply to `id` says: the warnings of an export or a Smart Object command, and the
    /// result of a batch.
    fn report_reply(&mut self, id: &str, result: &EngineResult<Value>) {
        if id == "file.export.colorLookupTables"
            && let Ok(reply) = result
        {
            notices::io_result_warnings(self, reply, tl!("Exported the lookup table"));
        }
        if id == "layer.smartObjects.embedAllLinked"
            && let Ok(reply) = result
        {
            notices::io_result_warnings(self, reply, tl!("Embed All Linked"));
        }
        if matches!(id, "layer.smartObjects.updateModifiedContent" | "layer.smartObjects.updateAllModifiedContent")
            && let Ok(reply) = result
        {
            notices::io_result_warnings(self, reply, tl!("Updated the Smart Object contents"));
        }
        // SVG contents become layers here, and some of their shapes only pixels.
        if id == "layer.smartObjects.editContents"
            && let Ok(reply) = result
        {
            notices::io_result_warnings(self, reply, tl!("Edit Contents"));
        }
        if id == "layer.smartObjects.convertToLayers"
            && let Ok(reply) = result
        {
            notices::io_result_warnings(self, reply, tl!("Convert to Layers"));
        }
        if id == "layer.smartObjects.saveContents"
            && let Ok(reply) = result
        {
            notices::io_result_warnings(self, reply, tl!("Saved the Smart Object contents"));
        }
        if id == crate::dialogs::image_processor_ui::COMMAND
            && let Ok(reply) = result
        {
            crate::dialogs::image_processor_ui::first_raw::report_notices(self, reply);
        }
        if id == "file.automate.batch"
            && let Ok(reply) = result
        {
            crate::dialogs::batch_result(self, reply);
        }
    }

    /// What a warning in the reply to `id` is about: the adjustment the command makes, or the kind of the layer
    /// `layer.setAdjustment` edits. `None` for commands whose reply carries no adjustment warnings.
    fn adjustment_warning_label(&self, id: &str, params: &Value) -> Option<&'static str> {
        match id {
            "image.adjustments.gradientMap" | "layer.newAdjustmentLayer.gradientMap" => Some(tl!("Gradient Map")),
            "layer.newAdjustmentLayer.rawDevelop" => Some(tl!("RAW Develop")),
            // Made, converted or merged where the document can't hold a Light layer: what it lost.
            "layer.newAdjustmentLayer.light"
            | "image.mode.grayscale"
            | "image.mode.cmyk"
            | "image.mode.lab"
            | "image.mode.bits32"
            | "edit.convertToProfile" => Some(tl!("Light")),
            "layer.setAdjustment" => {
                let layer = photocraft_engine::commands::layer_param(&self.session, params).ok()?;
                match &self.session.active()?.doc.layer(layer)?.content {
                    photocraft_doc::LayerContent::Adjustment(photocraft_doc::Adjustment::GradientMap { .. }) => Some(tl!("Gradient Map")),
                    photocraft_doc::LayerContent::Adjustment(photocraft_doc::Adjustment::RawDevelop { .. }) => Some(tl!("RAW Develop")),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// An explicit color command that ends the Pencil's Auto Erase chain when it succeeds.
    pub(crate) fn color_command_resets_pencil_chain(id: &str, params: &Value) -> bool {
        matches!(id, "tools.swapColors" | "tools.defaultColors" | "swatches.use")
            || (id == "tools.setColors"
                && ["foreground", "background", "foregroundCmyk", "backgroundCmyk"].into_iter().any(|role| params.get(role).is_some_and(|v| !v.is_null())))
    }

    /// A command that ends the Pencil's Auto Erase chain when it succeeds: an explicit color
    /// command, or an added sampler (view state, so it does not advance document History).
    pub(crate) fn command_resets_pencil_chain(id: &str, params: &Value) -> bool {
        id == "view.colorSamplers.add" || Self::color_command_resets_pencil_chain(id, params)
    }

    /// Whether a script's reply holds a successful step that ends the chain: a script runs its
    /// steps on the session, past [`Self::run_command`]. The reply has no step parameters; an
    /// explicit `tools.setColors` step is found in the journal instead.
    fn script_reply_resets_pencil_chain(reply: &Value) -> bool {
        reply["results"].as_array().is_some_and(|steps| {
            steps.iter().filter(|step| step.get("error").is_none()).any(|step| {
                let id = step["command"].as_str().unwrap_or_default();
                Self::command_resets_pencil_chain(id, &Value::Null) || (id == "file.scripts.browse" && Self::script_reply_resets_pencil_chain(&step["result"]))
            })
        })
    }

    /// What a picked brush preset hands the tools, taken once the command that picked it has run. Every path that runs
    /// a pick calls this when its step ends: a command, an action step of any kind, the script events the shell fires
    /// (Start Application, Open Document, Save Document), and a background job's finishing step (Print fires its script
    /// event there), whether a frame or a resumed action applies it. These scripts run on the session. A value left
    /// pending would apply at a later command, under whatever tool is active then (#28230, #28241).
    pub(crate) fn apply_picked_preset_captures(&mut self) {
        // A preset saved with Include Pattern was picked: its pattern is the Pattern Stamp's again. Another tool leaves
        // the Pattern Stamp's choice alone (#28230). The pick checked that the library had the pattern. A script that
        // deleted it since leaves the ID, as separate commands would, and the stroke falls back.
        if let Some(pattern) = self.session.tools.picked_pattern.take()
            && self.ui.tool == state::Tool::PatternStamp
        {
            self.ui.tool_options.pattern_stamp_pattern = Some(pattern);
        }
        // So is the mode of a preset made with the Eraser. Block was not measured: it stays (#28241).
        let switched = std::mem::take(&mut self.session.tools.picked_eraser_mode_switched);
        if let Some(mode) = self.session.tools.picked_eraser_mode.take()
            && self.ui.tool == state::Tool::Eraser
            && !crate::eraser_ui::block_mode(self, state::Tool::Eraser)
        {
            // Picks of both modes changed it on the way, which ends the Shift-click line as separate picks would.
            if switched {
                self.last_stroke_end = None;
            }
            crate::canvas::strokes::set_eraser_mode(self, mode.name());
        }
    }

    /// Whether a successful `file.scripts.browse` ended the chain. Its color steps are journaled
    /// with their parameters from `journal_start` on, so setting the color it already had counts
    /// too (#17572); sampler adds are view state, not journaled, so they come from the reply.
    pub(crate) fn script_resets_pencil_chain(&self, reply: &Value, journal_start: usize) -> bool {
        Self::script_reply_resets_pencil_chain(reply)
            || self.session.journal.iter().skip(journal_start).any(|(id, params)| Self::color_command_resets_pencil_chain(id, params))
    }

    pub(crate) fn run_command(&mut self, id: &str, params: Value) -> Result<Value, String> {
        self.run_command_typed(id, params).map_err(|error| error.to_string())
    }

    /// Commands that can make another brush tip or preset current: a pick, a step through the presets, an import, a
    /// brush defined from the image. Others that touch the current preset, such as a rename, pick no tip.
    fn command_can_pick_brush_tip(id: &str) -> bool {
        matches!(
            id,
            "tools.setBrush"
                | "tools.previousBrush"
                | "tools.nextBrush"
                | "tools.firstBrush"
                | "tools.lastBrush"
                | "brush.presets.setCurrent"
                | "brush.presets.importAbr"
                | "brush.presets.importImage"
                | "brush.defineFromSelection"
                | "edit.defineBrushPreset"
        )
    }

    /// The selected Tool Presets row no longer names the brush (another tip is current), or its preset is gone.
    fn clear_tool_preset_highlight(&mut self) {
        self.ui.presets_ui.selected.remove("toolPresets");
        craft::ui::runtime::access::announce(self.ctx(), tl!("Tool preset selection cleared."), craft::ui::runtime::access::Politeness::Polite);
    }

    /// A background brush import applied its brushes after its command returned. The names it stores are new, so a
    /// current preset with the first one's name means the import picked it.
    pub(crate) fn brush_import_landed(&mut self, result: &Value) {
        let first = result.get("imported").and_then(|names| names.get(0)).and_then(Value::as_str);
        let picked = first.is_some() && first == self.session.tools.current_preset.as_deref();
        if picked && self.ui.presets_ui.selected.contains_key("toolPresets") && crate::paint_mouse::has_brush_picker(self.ui.tool) {
            self.clear_tool_preset_highlight();
        }
    }

    fn run_command_typed(&mut self, id: &str, params: Value) -> EngineResult<Value> {
        self.run_command_typed_with_target(id, params, None)
    }

    fn run_command_typed_with_target(&mut self, id: &str, params: Value, target: Option<DocId>) -> EngineResult<Value> {
        if id == "file.scripts.browse" {
            let ctx = self.ctx().clone();
            crate::tool_memory::persist_accepted_profiles(self, &ctx);
        }
        // View › Snap To belongs to the document active now, also between commands of one batch
        // with no frame in between, so a document this command creates starts with its targets (#19610).
        // `run` reaches here past `run_command`, so the sync sits on the path both take.
        crate::view_cmds::sync_snap_to(self);
        let resets_pencil_chain = Self::command_resets_pencil_chain(id, &params);
        // The tip grid names the brush separately from its settings. The picker sends both
        // together. A brush option edit alone keeps the shared Tool Presets highlight.
        let previous_tip = (Self::command_can_pick_brush_tip(id)
            && self.ui.presets_ui.selected.contains_key("toolPresets")
            && crate::paint_mouse::has_brush_picker(self.ui.tool))
        .then(|| {
            let tools = &self.session.tools;
            (tools.brush.tip.revision(), tools.current_preset.clone(), tools.current_preset_occurrence)
        });
        // A rename keeps its preset: its caller moves the selection to the new name. That is the panel's own rename
        // and the Preset Manager's.
        let renames = matches!(id, "tool.presets.edit" | "edit.presets.presetManager") && params.get("action").and_then(Value::as_str) == Some("rename");
        let may_remove_tool_preset = !renames && crate::preset_panels::tool_presets::selected_exists(self);
        let journal_start = self.session.journal.len();
        let selected = crate::tool_feedback::has_selection(self);
        // Package names its folder in the interface language (#13098). The name is made for the
        // language now, so a Batch run's worker thread writes it too.
        if self.run_depth == 0 {
            self.session.package_folder_name = Some(crate::dialogs::file_ui::package_folder_name());
        }
        let language = self.session.prefs().interface.language.clone();
        // All Layers takes the layers the Layers panel lists, however it runs (#27747).
        let all_layers = id == "select.allLayers";
        if all_layers {
            // An action step before this one may have made another document active without a sync in between.
            crate::layer_filter_ui::per_document::follow_document(self);
            self.session.listed_layers = crate::layer_filter_ui::listed_layers(self);
        }
        // A close here follows the layout as it is now, also when an earlier request of the same control drain,
        // or an earlier step of an action, rearranged the windows without a sync in between.
        self.refresh_neighbour_closes();
        // The open Type Mask, which the command may undo as a whole (#33252).
        let mask = crate::type_tool::open_mask(self);
        self.run_depth += 1;
        let r = self.run_command_at_depth(id, params, target);
        self.run_depth -= 1;
        self.apply_picked_preset_captures();
        if all_layers {
            // A refused command did not take them; the next one is not limited by them.
            self.session.listed_layers = None;
        }
        if r.is_ok()
            && let Some((tip, name, occurrence)) = previous_tip
        {
            let tools = &self.session.tools;
            let picked_another = tools
                .current_preset
                .as_ref()
                .is_some_and(|picked| occurrence != tools.current_preset_occurrence || !name.as_ref().is_some_and(|old| old.eq_ignore_ascii_case(picked)));
            if picked_another || tools.brush.tip.revision() != tip {
                self.clear_tool_preset_highlight();
            }
        }
        // Only a selection still there with its preset gone counts: a tool switch inside the command (a pick of a
        // preset of another tool) drops the selection itself, and the pick stores the new one after the command.
        if may_remove_tool_preset && r.is_ok() && crate::preset_panels::tool_presets::selected_is_missing(self) {
            self.clear_tool_preset_highlight();
        }
        if id == "tools.swapColors" && r.is_ok() {
            crate::tool_memory::colors_swapped(self);
        }
        // A command that switched the interface language (Window › Language, `prefs.set`, the
        // Preferences dialog) applies it now rather than on the next frame, and the package folder
        // name follows it: an Open Document script that runs before the next command packages in
        // the new language (#13098).
        if self.session.prefs().interface.language != language {
            crate::i18n::set_current(crate::i18n::Lang::from_pref(&self.session.prefs().interface.language));
            self.session.package_folder_name = Some(crate::dialogs::file_ui::package_folder_name());
        }
        if r.as_ref().is_ok_and(|reply| resets_pencil_chain || (id == "file.scripts.browse" && self.script_resets_pencil_chain(reply, journal_start))) {
            self.last_pencil_auto_erase = None;
        }
        // A new symmetry ends the sessions that frame the one it replaced, so their move can't land
        // on it: the handles and a Transform Symmetry box. A command that fails keeps them.
        if r.is_ok() && matches!(id, "paint.setSymmetry" | "paint.symmetryFromPath" | "paint.symmetryDisable" | "paint.symmetryLastUsed") {
            self.ui.symmetry_transform = None;
            if crate::symmetry_ui::in_box(self) {
                transform_tool::cancel(self);
            }
        }
        // A command that took the selection away puts the Selection Brush's bar back on Add at once, so a later
        // step of the same action that selects again doesn't find Subtract left on (#16848).
        if selected && !crate::tool_feedback::has_selection(self) {
            crate::retouch_ui::settle_selection_brush_mode(self);
        }
        if r.is_ok() {
            crate::type_tool::remember_history_step(self);
        }
        crate::type_tool::end_undone_mask(self, mask);
        r
    }

    /// Runs the job of `id`, with `target` focused when given, keeping the engine's typed error.
    fn run_job(&mut self, target: Option<DocId>, id: &str, params: Value) -> EngineResult<Value> {
        if crate::paint_mouse::is_mixer_toggle(id) {
            return crate::paint_mouse::run_mixer_toggle(self, id, params);
        }
        let Some(target) = target else {
            return jobs_ui::run_typed(self, id, params);
        };
        let mut typed = None;
        let refocused = self.with_document(target, |app| {
            typed = Some(jobs_ui::run_typed(app, id, params));
            Ok(())
        });
        match (refocused, typed) {
            (Ok(()), Some(result)) => result,
            (Err(error), _) => Err(EngineError::Other(error)),
            (Ok(()), None) => Err(EngineError::Other("no document".into())),
        }
    }

    fn check_image_processor_source(&self, id: &str, params: &Value) -> EngineResult<()> {
        use crate::dialogs::image_processor_ui;
        if id != image_processor_ui::COMMAND {
            return Ok(());
        }
        // A second run must not export the unconfirmed RAW preview.
        if image_processor_ui::first_raw::has_pending(self) {
            return Err(EngineError::Other(tl!("Finish the current RAW dialog before starting Image Processor.").into()));
        }
        // Document exports need committed pixels. Folder processing can run during Free Transform.
        if image_processor_ui::waits_for_transform(self, params.get("source").and_then(Value::as_str)) {
            return Err(EngineError::Other(tl!("Commit or cancel the transform first").into()));
        }
        Ok(())
    }

    /// A paste command enabled on the strength of the OS clipboard, which held no image: the reply of a quiet no-op.
    /// `None` after a purge: the engine refuses then, with its reason (#29695).
    fn nothing_to_paste(&mut self) -> Option<Value> {
        let unreadable = self.services.clipboard_unreadable.as_ref().is_some_and(|unreadable| unreadable());
        if unreadable {
            // The clipboard may well hold an image that can't be reached: say why.
            notices::clipboard_unreadable(self);
        }
        if crate::menus::clipboard_purged(self) {
            return None;
        }
        if !unreadable {
            let message = "Nothing to paste: the clipboard holds no image";
            self.ui.status = tl!(message).into();
            self.ui.status_error = false;
        }
        Some(serde_json::json!({"pasted": false}))
    }

    /// The active document and the tool in hand when closing that document commits the tool's shown Normal: the Paint
    /// Bucket on a Background-only document (#17738), the Pencil on an Indexed one (#28572) unless only a held letter
    /// picked the tool in hand. A Pencil the pen's eraser end stands in for is still the tool in hand. Closing an
    /// inactive document keeps the stored mode. A close that waited (for an answer or a running save) judges the active
    /// document, the tool and whether a Behind or Clear was stored by what its request found, not by the tab, tool or
    /// mode at the moment it resumes.
    fn normal_on_close(&mut self, id: &str) -> Option<(DocId, state::Tool)> {
        if !matches!(id, "file.close" | "file.closeAll" | "file.closeOthers") {
            return None;
        }
        // Consume only this close's origin, so a nested action/close qualifies at its own execution.
        let origin = self.close_request_active.take().unwrap_or_else(|| crate::discard_ui::CloseOrigin::capture(self));
        let active = origin.active.filter(|_| origin.stored)?;
        let st = self.session.documents().iter().find(|st| st.doc.id == active)?;
        let commits = match origin.tool {
            state::Tool::PaintBucket => st.doc.layers.len() == 1 && crate::panels::options_bar::fill::bucket_background_normal_for_document(self, st),
            state::Tool::Pencil => st.doc.mode == photocraft_doc::ColorMode::Indexed && !origin.held,
            _ => false,
        };
        commits.then_some((active, origin.tool))
    }

    /// Commits what [`Self::normal_on_close`] found, once the document really left the session.
    fn commit_normal_on_close(&mut self, closing: Option<(DocId, state::Tool)>) {
        let Some((closed, tool)) = closing else { return };
        if self.session.documents().iter().any(|st| st.doc.id == closed) {
            return;
        }
        if tool == state::Tool::Pencil {
            crate::brush_mode_menu::set_pencil_normal(self);
        } else {
            self.ui.tool_options.set_bucket_normal();
        }
    }

    fn run_command_at_depth(&mut self, id: &str, params: Value, target: Option<DocId>) -> EngineResult<Value> {
        self.sync_document_snap();
        self.sync_document_guide_lock();
        self.sync_document_show();
        // Commands never see Apply Data Set's Preview: it is not the document (a Save would write
        // it). The dialog shows it again on the next frame.
        crate::panels::apply_data_set_ui::end_preview(self);
        if !vector_ui::cancel_stale(self) {
            return Err(EngineError::Other(self.ui.status.clone()));
        }
        let clip_read = std::mem::take(&mut self.clip_read_for_paste);
        if self.automation_input
            && let Some(authorize) = self.services.automation_command.as_ref()
        {
            authorize(id, &params)?;
        }
        // An empty Type Mask ends before another command records its step, so its hidden working
        // layer doesn't stay behind (#12089).
        crate::type_tool::end_empty_mask_before(self, id, &params);
        // A copy of a layer still being edited would keep its provisional "Layer N" name (#12047).
        if id == "layer.duplicate" {
            crate::type_tool::commit_before_reading(self);
        }
        // The clipboard commands read the document's pixels, and the reference application
        // greys them while a Free Transform box is open rather than committing the box and
        // copying (#12876): Cut, Copy and Copy Merged do nothing, the box stays as it was and
        // the clipboard keeps what it held. Committing first would put the transform in History
        // for a command the user did not ask to run. Automation and an action's step hear that
        // nothing was copied: they see no greyed menu item, and their next Paste would read what
        // the clipboard held before.
        if transform_tool::holds_clipboard(self, id) {
            let by_hand =
                !self.automation_input && !self.programmatic_playback && !self.control_invoked && self.session.authorize.is_none() && self.run_depth == 1;
            if !by_hand {
                return Err(EngineError::Other(tl!("Commit or cancel the transform first").into()));
            }
            return Ok(Value::Null);
        }
        // A new layer while Free Transform is open applies the transform first, as Photoshop does
        // (#5667): History reads the transform (or Place Embedded), then New Layer. Only for a
        // command that can run; a transform refused or still being applied keeps the box open and
        // the command doesn't run.
        if photocraft_engine::PRECHECKED.contains(&id) && self.ui.transform.is_some() {
            // Bad params or a command that can't run leave the box as it is.
            self.session.precheck(id, &params)?;
            let asked = crate::dialogs::live_shape_prompt::open_question(self);
            transform_tool::commit(self);
            // The commit asked the live-shape question (Free Transform Points on a live shape): the
            // command waits for the answer, which applies the transform only to the document as
            // it was asked.
            if asked.is_none() && crate::dialogs::live_shape_prompt::open_question(self).is_some() {
                return Err(EngineError::Other(tl!("Answer the open question first.").into()));
            }
            if transform_tool::committing(self).is_some() {
                // A click stays a click: it runs when the commit lands (#9974). Only a click in the
                // committing document, one at a time: a script, a control request or an action step
                // needs its answer now, and a click in another tab wasn't meant for this one.
                let committing_here = self.transform_preview.as_ref().is_some_and(|pv| self.session.active().is_some_and(|st| st.doc.id == pv.doc.id));
                let click = !self.automation_input && self.session.authorize.is_none() && self.run_depth == 1;
                if !click || !committing_here || self.after_transform_commit.is_some() || crate::discard_ui::waiting_for_transform(self) {
                    return Err(EngineError::Other(tl!("Free Transform is still being applied; try again when it has finished.").into()));
                }
                self.after_transform_commit = Some((id.to_string(), params));
                return Ok(Value::Null);
            }
            if self.ui.transform.is_some() {
                let message = if self.ui.status.is_empty() { tl!("The transform couldn't be applied.").into() } else { self.ui.status.clone() };
                return Err(EngineError::Other(message));
            }
        }
        actions::suspended_guard(self, id).map_err(EngineError::Other)?;
        if let Some(result) = panel_docking::command(self, id, &params) {
            return result.map_err(EngineError::Other);
        }
        if let Some(result) = smart_svg_ui::intercept(self, id, &params) {
            return result.map_err(EngineError::Other);
        }
        self.check_image_processor_source(id, &params)?;
        if let Some(r) = transform_tool::intercept(self, id, &params) {
            return r.map_err(EngineError::Other);
        }
        // Deleting the selected snapshot is a History jump to the snapshot above it (#30344).
        let waits_as = crate::panels::history::waits_as(self, id, &params);
        // That jump moves the document under an open Free Transform box, as the panel's own hold avoids.
        if waits_as != id && self.ui.transform.is_some() {
            return Err(EngineError::Other(tl!("Commit or cancel the transform first").into()));
        }
        if let Some(r) = crate::distort_ui::intercept(self, id) {
            return r.map_err(EngineError::Other);
        }
        if let Some(r) = crate::crop_ui::intercept(self, waits_as) {
            return r.map_err(EngineError::Other);
        }
        if let Some(r) = crate::cam_transform::intercept(self, id) {
            return r.map_err(EngineError::Other);
        }
        // An open type edit takes back its own last change first (#16374).
        if let Some(r) = crate::type_tool::edit_steps::intercept(self, id) {
            return r.map_err(EngineError::Other);
        }
        if id == "edit.undo" && actions::library::edit_undo_label(self).is_some() {
            return actions::library::undo(self).map_err(EngineError::Other);
        }
        let t0 = gpu_canvas::now_ms();
        // Reject an ordinary Paste with no target before reading the operating system clipboard.
        if id == "edit.paste" && self.session.active().is_none() {
            return Err(EngineError::NoDocument);
        }
        // The OS clipboard is read only on an explicit paste or purge, never in the background (privacy, CPU).
        if matches!(id, "edit.paste" | "edit.pasteSpecial.pasteInPlace" | "file.newFromClipboard") {
            let paste_as = if id == "edit.paste" {
                match params.get("as") {
                    None => None,
                    Some(value) => match value.as_str() {
                        Some(mode @ ("pixels" | "path" | "shape" | "smart")) => Some(mode),
                        _ => {
                            return Err(EngineError::Automation {
                                code: AutomationErrorCode::InvalidParameters,
                                message: "`as` must be pixels, path, shape or smart".into(),
                            });
                        }
                    },
                }
            } else {
                None
            };
            if let Some(mode) = paste_as {
                // Pixels can come from the bitmap when the SVG can't be read; vectors can't.
                let (imported, svg_error) = match self.import_os_svg_clipboard() {
                    Ok(imported) => (imported, None),
                    Err(error) if mode == "pixels" => (false, Some(error)),
                    Err(error) => return Err(EngineError::Other(error)),
                };
                if mode == "pixels"
                    && !imported
                    && !clip_read
                    && let Err(error) = self.import_os_clipboard()
                {
                    return Err(EngineError::Other(svg_error.unwrap_or(error)));
                }
                if let Some(error) = svg_error {
                    if self.session.clipboard.is_none() {
                        return Err(EngineError::Other(error));
                    }
                    self.ui.status.clear();
                    self.ui.status_error = false;
                }
            } else if !clip_read {
                self.import_os_clipboard().map_err(EngineError::Other)?;
            }
            if paste_as.is_none()
                && self.session.clipboard.is_none()
                && self.services.clipboard_get_image.is_some()
                && let Some(reply) = self.nothing_to_paste()
            {
                return Ok(reply);
            }
        }
        let suppress_events = self.automation_input && self.session.prefs().script_events.enabled;
        if suppress_events {
            self.session.edit_prefs(|prefs| prefs.script_events.enabled = false);
        }
        // A Close held until a save ended skips the menus: its script must not edit a compared document either.
        crate::canvas::compare_split::end_before_close(self, id, &params);
        // Long commands become background jobs when enabled (`jobs_ui`); the rest run inline.
        // The colour handoff (#28363) and History moves can end a shown mask and leave the panel's own target on it; see `end_mask_target_with_view`.
        let viewed_mask = self.mask_viewed_before(id, &params);
        let params = self.with_mask_target(id, params);
        let params = vector_ui::with_active_path(self, id, params);
        let path_mask = vector_ui::takes_path_mask(id) && params.get("path").is_some_and(|v| !v.is_null());
        let on_active_layer = self
            .session
            .active()
            .is_some_and(|st| st.active_layer.is_some_and(|layer| params.get("layer").and_then(Value::as_u64).is_none_or(|target| target == layer.0)));
        let creates_active_mask =
            matches!(id, "layer.layerMask.revealAll" | "layer.layerMask.hideAll" | "layer.layerMask.revealSelection" | "layer.layerMask.hideSelection")
                && on_active_layer;
        let creates_active_vector_mask = matches!(
            id,
            "layer.vectorMask.add" | "layer.vectorMask.fromPath" | "layer.vectorMask.revealAll" | "layer.vectorMask.hideAll" | "layer.vectorMask.currentPath"
        ) && on_active_layer;
        let commits_normal = self.normal_on_close(id);
        let before_paste = self.active_layer_before_paste(id);
        let processor_params = (id == crate::dialogs::image_processor_ui::COMMAND).then(|| params.clone());
        let journal_before = self.session.journal.len();
        let before_activation = (id == "document.activate").then(|| crate::view_cmds::BeforeActivation::capture(self));
        let mut r = if id == "actions.play" {
            actions::play(self, &params)
        } else if photocraft_engine::actions_cmds::shell_view_command(id) {
            actions::runner::run_view(self, id, params).map_err(EngineError::Other)
        } else if id == "tool.presets.select" {
            crate::preset_panels::tool_presets::run_selection(self, params)
        } else {
            self.run_job(target, id, params)
        };
        if let (Some(params), Ok(reply)) = (processor_params, &r) {
            r = crate::dialogs::image_processor_ui::first_raw::start(self, params, reply.clone(), journal_before).map_err(EngineError::Other);
        }
        self.target_pasted_layer(before_paste, &r);
        if r.is_ok() {
            self.commit_normal_on_close(commits_normal);
        }
        let creates_adjustment_or_fill = id.starts_with("layer.newAdjustmentLayer.") || id.starts_with("layer.newFillLayer.");
        self.sync_command_side_effects(id, &r, creates_active_mask, creates_active_vector_mask, creates_adjustment_or_fill, path_mask);
        self.end_mask_target_with_view(viewed_mask, r.is_ok());
        self.perf.last_command = id.to_string();
        self.perf.command_ms = gpu_canvas::now_ms() - t0;
        if self.run_depth == 1 {
            self.perf.stage.command(id, self.perf.command_ms);
        }
        self.report_command_result(id, &r, before_activation.as_ref());
        self.alert_empty_area(id, &r);
        if suppress_events {
            self.session.edit_prefs(|prefs| prefs.script_events.enabled = true);
        }
        r
    }

    /// Refresh the views and report notices or refusals while command event suppression is still active.
    fn report_command_result(&mut self, id: &str, result: &EngineResult<Value>, before_activation: Option<&crate::view_cmds::BeforeActivation>) {
        match result {
            Ok(reply) => {
                if self.ui.status_error {
                    self.ui.status.clear();
                    self.ui.status_error = false;
                }
                self.sync_views();
                if let Some(before) = before_activation {
                    crate::view_cmds::limit_activated_tab(self, before);
                }
                crate::canvas::compare_split::settle_after(self, id);
                self.tell_side_results(id, reply);
            }
            Err(error) => {
                let e = error.to_string();
                if id == "file.scripts.imageProcessor" && e == "There were no source files that could be opened by PhotoCraft." {
                    crate::dialogs::alerts::alert(self, e.clone());
                }
                let quick_mask_refusal = photocraft_engine::channel_cmds::BITMAP_QUICK_MASK_REFUSAL;
                if id == crate::panels::QUICK_MASK && e == quick_mask_refusal {
                    crate::dialogs::alerts::alert(self, tl!("Quick Mask requires channels, and Bitmap documents have none."));
                }
                self.ui.status = refusal_status(&e);
                self.ui.status_error = true;
                // The reference application refuses a locked type layer (#14499) and a missing
                // replacement file (#14500) with an alert; the alert names no layer or file.
                let alert = [photocraft_engine::DATA_SET_LAYER_LOCKED, photocraft_engine::DATA_SET_FILE_MISSING]
                    .into_iter()
                    .find(|a| e == *a || e.strip_prefix(a).is_some_and(|rest| rest.starts_with(" (")));
                if id == "image.applyDataSet"
                    && let Some(alert) = alert
                {
                    let _ = crate::dialogs::alerts::alert(self, tl!(alert));
                }
            }
        }
    }

    /// Opens the alert of a Copy or Cut refused for an empty selected area (#29664), if the command was picked in the
    /// app: one sent by `engine.execute` or run as a step of an action gets the error alone.
    fn alert_empty_area(&mut self, id: &str, result: &EngineResult<Value>) {
        if self.run_depth != 1 || self.programmatic_playback {
            return;
        }
        match result {
            // A Copy that runs as a job finds the area empty only later: its end alerts then.
            Ok(reply) if id == "edit.copy" => self.jobs.alerting_copies.extend(jobs_ui::pending_job(reply)),
            Ok(_) => {}
            Err(error) => {
                if let Some(message) = empty_area_refusal(&error.to_string()) {
                    crate::dialogs::alerts::alert(self, message);
                }
            }
        }
    }

    /// Keep one view per document, in tab order: a view and its windows stay with their document
    /// when tabs move (`document.move`) or close.
    /// Selects the newly attached type path on composite channel target so the path becomes immediately editable:
    /// type on a path's, and area type's (#12313), in front of the path it was made from.
    fn select_attached_type_path(&mut self, command: &str, result: &EngineResult<Value>) {
        if !matches!(command, "type.attachToPath" | "type.fillPath") {
            return;
        }
        let attached = result.as_ref().ok().and_then(|value| value.get("layer")).and_then(Value::as_u64);
        let active = self.session.active().and_then(|state| state.active_layer).map(|layer| layer.0);
        if attached.is_some() && attached == active {
            // New path text becomes the editable target; its source work path stays intact.
            let _ = self.session.execute("channel.target.composite", json!({}));
            self.ui.selected_path = Some("layer".into());
            self.ui.selected_path_saved = false;
            self.ui.vector_mask_target = false;
            self.ui.mask_target = false;
        }
    }

    /// Tells in the status bar what a successful command did that the canvas does not show.
    pub(crate) fn tell_side_results(&mut self, id: &str, reply: &Value) {
        let removed = self.session.take_samplers_removed();
        if removed > 0 && !self.ui.status_error {
            // A canvas-size change (crop, Canvas Size, Image Size, rotation) dropped Color
            // Sampler points that fell outside the new canvas (#1046).
            self.ui.status = crate::i18n::trn(crate::i18n::current(), removed as u64, "{n} sample point removed", "{n} sample points removed");
            self.ui.status_error = false;
        }
        if id == "type.loadDefaultTypeStyles" {
            self.ui.status = loaded_type_styles_status(reply);
            self.ui.status_error = false;
        }
        // The tool is switched but part of the preset was not applied (its shape is gone, or its options do not
        // decode): the message stays until the next command that succeeds.
        if id == "tool.presets.select"
            && let Some(warning) = reply["warning"].as_str()
        {
            self.ui.status = warning.to_owned();
            self.ui.status_error = true;
        }
    }

    /// Updates secondary UI state following command execution.
    fn sync_command_side_effects(
        &mut self,
        id: &str,
        result: &EngineResult<Value>,
        creates_active_mask: bool,
        creates_active_vector_mask: bool,
        creates_adjustment_or_fill: bool,
        path_mask: bool,
    ) {
        if result.is_ok() && ADDS_LAYER_MASK.contains(&id) {
            // Adding an explicit mask targets it, as in Photoshop (#2166).
            self.ui.mask_target = true;
            self.ui.vector_mask_target = false;
            self.ui.properties_layer = None;
        } else if result.is_ok() && creates_adjustment_or_fill {
            // Panel Options may suppress a fill layer's default mask. Never target a
            // nonexistent mask; an active path creates a vector mask instead.
            let masks = self
                .session
                .active()
                .and_then(|st| st.active_layer.and_then(|id| st.doc.layer(id)))
                .map(|layer| (layer.mask.is_some(), layer.vector_mask.is_some()))
                .unwrap_or((false, false));
            self.ui.mask_target = masks.0;
            self.ui.vector_mask_target = !masks.0 && masks.1;
            // Keep Properties on the new layer contents, as on main (#3369).
            self.ui.properties_layer = self.session.active().and_then(|st| st.active_layer).map(|l| l.0);
        }
        if result.is_ok() && creates_adjustment_or_fill {
            // Properties comes to the front, shown and expanded, so the new layer's settings can
            // be edited at once, as in Photoshop (#4028). The layer is made whatever happens here.
            let _ = panel_docking::show_panel(self, "properties", Some(true));
        }
        // Showing an overlay from View › Show turns Extras back on.
        if id == photocraft_engine::artboard_cmds::SHOW_NAMES_COMMAND && matches!(result, Ok(Value::Bool(true))) {
            self.ui.view.extras = true;
        }
        // A new layer based slice shows the slices again when View > Show > Slices or Extras hid them (#30830).
        if id == "layer.newLayerBasedSlice" && result.is_ok() {
            self.reveal_slices();
        }
        // Making a new selection reveals its outline while View > Extras is off (#5597), and only that: Extras and
        // what else it hides stay off (#21684).
        // These interactive selection commands complete inline; a failed command, deselection,
        // or painting inside an existing selection must leave the user's view choice alone.
        if result.as_ref().is_ok_and(|v| v.get("changed") != Some(&Value::Bool(false)) && v.get("pending") != Some(&Value::Bool(true)))
            && matches!(
                id,
                "select.rect"
                    | "select.lasso"
                    | "select.magneticLasso"
                    | "select.magicWand"
                    | "select.quick"
                    | "select.brush"
                    | "select.object"
                    | "select.loadSelection"
                    | "select.loadLuminosity"
                    | "channel.load.slot3"
                    | "channel.load.slot4"
                    | "channel.load.slot5"
                    | "channel.load.slot6"
                    | "channel.load.slot7"
                    | "channel.load.slot8"
                    | "channel.load.slot9"
                    | "channel.load.slot10"
                    | "channel.load.slot11"
                    | "path.toSelection"
                    | "path.addToSelection"
                    | "path.subtractFromSelection"
                    | "path.intersectWithSelection"
            )
            && self.session.active().is_some_and(|st| st.doc.selection.is_some())
        {
            self.reveal_selection_edges();
        }
        if let Ok(result) = result {
            self.target_added_filter_mask(id, result);
            // A legacy ⌥⌘ channel key that loaded nothing more than half selected warns (#18436); as a job, `jobs_ui` does if its document is
            // still shown.
            crate::shortcut_dispatch::warn_weak_channel_load(self, id, result);
            self.end_mask_targets_after_jump(id, result);
        }
        self.select_attached_type_path(id, result);
        if result.is_ok() && matches!(id, "select.toWorkPath" | "type.createWorkPath") {
            // Make Work Path and Create Work Path select the new work path in the Paths panel, so the canvas draws it
            // with any tool (#28145).
            self.ui.selected_path = Some("work".into());
        }
        if result.is_ok() && path_mask {
            // The new layer's vector mask becomes the active path, as in Photoshop: the path it
            // was made from is no longer selected, so the next fill layer isn't masked by it too.
            self.ui.selected_path = Some("layer".into());
            self.ui.selected_path_saved = false;
        }
        if result.is_ok() && creates_active_mask {
            // Adding a mask selects its thumbnail: the next brush or footer Delete targets it.
            self.ui.mask_target = true;
            self.ui.vector_mask_target = false;
            self.target_mask_over_colour_rows();
            // Redo targets the mask again, as adding it does (#31478). An alpha channel or Quick Mask that stayed
            // the target stays it on redo too.
            if self.layer_mask_targeted() {
                photocraft_engine::channel_cmds::target_layer_mask_on_redo(&mut self.session);
            }
        }
        if result.is_ok() && creates_active_vector_mask {
            // Likewise a new vector mask (#4728): Properties shows its Density and Feather, and a
            // mask made from a path becomes the active path.
            self.ui.vector_mask_target = true;
            self.ui.mask_target = false;
            if matches!(id, "layer.vectorMask.currentPath" | "layer.vectorMask.fromPath") {
                self.ui.selected_path = Some("layer".into());
                self.ui.selected_path_saved = false;
            }
        }
        // A copy that runs as a background job is mirrored when it lands (`jobs_ui`).
        if result.as_ref().is_ok_and(|v| v.get("pending") != Some(&Value::Bool(true))) && matches!(id, "edit.copy" | "edit.cut" | "edit.copyMerged") {
            self.clip_external = false;
            self.export_os_clipboard();
        }
        if result.is_ok() {
            self.after_clipboard_purge(id);
        }
    }

    /// Reconciles the active Snap flag and initialises newly attached documents.
    pub(crate) fn sync_document_snap(&mut self) {
        let active = self.session.active().map(|st| st.doc.id);
        let generation = self.session.documents_generation();
        let snap = &mut self.ui.document_snap;
        if snap.active == active && snap.generation == generation {
            return;
        }
        let inherited = self.ui.extras.snap;
        if let Some(previous) = snap.active {
            snap.values.insert(previous, self.ui.extras.snap);
        }
        let docs = self.session.documents();
        snap.values.retain(|id, _| docs.iter().any(|st| st.doc.id == *id));
        for st in docs {
            snap.values.entry(st.doc.id).or_insert(inherited);
        }
        self.ui.extras.snap = active.and_then(|id| snap.values.get(&id).copied()).unwrap_or(snap.last_toggle);
        snap.active = active;
        snap.generation = generation;
    }

    pub(crate) fn document_snap(&self, document: Option<DocId>) -> bool {
        let snap = &self.ui.document_snap;
        let inherited = self.ui.extras.snap;
        match document {
            Some(id) if snap.active == Some(id) => self.ui.extras.snap,
            Some(id) => snap.values.get(&id).copied().unwrap_or(inherited),
            None => snap.last_toggle,
        }
    }

    pub(crate) fn active_snap(&self) -> bool {
        self.document_snap(self.session.active().map(|st| st.doc.id))
    }

    pub(crate) fn set_snap(&mut self, on: bool) {
        self.sync_document_snap();
        if self.active_snap() != on {
            self.ui.extras.snap = on;
            self.ui.document_snap.last_toggle = on;
        }
    }

    /// Reconciles the active document's Lock Guides and initialises newly attached documents (#30845).
    pub(crate) fn sync_document_guide_lock(&mut self) {
        let active = self.session.active().map(|st| st.doc.id);
        let generation = self.session.documents_generation();
        let lock = &self.ui.document_guide_lock;
        if lock.active == active && lock.generation == generation {
            return;
        }
        let (kept, fresh) = self.guide_lock_openings();
        let lock = &mut self.ui.document_guide_lock;
        let session = &self.session;
        let docs = session.documents();
        if let Some(previous) = lock.active.filter(|previous| kept.contains(previous)) {
            lock.values.insert(previous, self.ui.extras.lock_guides);
        }
        lock.values.retain(|id, _| kept.contains(id));
        lock.values.extend(fresh);
        lock.serials = docs.iter().filter_map(|st| session.document_serial(st.doc.id).map(|serial| (st.doc.id, serial))).collect();
        lock.emptied = session.documents_emptied();
        self.ui.extras.lock_guides = active.and_then(|id| lock.values.get(&id).copied()).unwrap_or(lock.last_toggle);
        lock.active = active;
        lock.generation = generation;
    }

    /// What the next reconciliation decides, before it runs: the documents still open as the opening the lock was
    /// kept for (an ID a document took again after a close is a new opening, and does not get the closed one's lock),
    /// and the lock each other open document starts with.
    ///
    /// No document was open in between when none was tracked at the last sync, or when a close left none open since
    /// ([`photocraft_engine::Session::documents_emptied`]): the final list cannot show that, as a document opened
    /// before the last old one closed looks the same. The first document opened after that takes the lock shown
    /// then; those opened beside it, or beside one that was still open, start unlocked.
    fn guide_lock_openings(&self) -> (Vec<DocId>, Vec<(DocId, bool)>) {
        let lock = &self.ui.document_guide_lock;
        let session = &self.session;
        let docs = session.documents();
        let kept: Vec<DocId> = docs.iter().map(|st| st.doc.id).filter(|&id| lock.tracks(id, session.document_serial(id))).collect();
        let from_empty = lock.serials.is_empty() || lock.emptied != session.documents_emptied();
        let inherited = if lock.active.is_none() { self.ui.extras.lock_guides } else { lock.last_toggle };
        let mut fresh: Vec<DocId> =
            session.document_opening_order().iter().copied().filter(|id| docs.iter().any(|st| st.doc.id == *id) && !kept.contains(id)).collect();
        let unordered: Vec<DocId> = docs.iter().map(|st| st.doc.id).filter(|id| !kept.contains(id) && !fresh.contains(id)).collect();
        fresh.extend(unordered);
        let fresh = fresh.into_iter().enumerate().map(|(n, id)| (id, from_empty && n == 0 && inherited)).collect();
        (kept, fresh)
    }

    pub(crate) fn document_guide_lock(&self, document: Option<DocId>) -> bool {
        let lock = &self.ui.document_guide_lock;
        let Some(id) = document else { return lock.last_toggle };
        if !lock.tracks(id, self.session.document_serial(id)) {
            // Not reconciled yet: the lock it will start with.
            return self.guide_lock_openings().1.iter().any(|&(fresh, on)| fresh == id && on);
        }
        if lock.active == Some(id) { self.ui.extras.lock_guides } else { lock.values.get(&id).copied().unwrap_or(false) }
    }

    pub(crate) fn active_guide_lock(&self) -> bool {
        self.document_guide_lock(self.session.active().map(|st| st.doc.id))
    }

    pub(crate) fn set_guide_lock(&mut self, on: bool) {
        self.sync_document_guide_lock();
        if self.active_guide_lock() != on {
            self.ui.extras.lock_guides = on;
            self.ui.document_guide_lock.last_toggle = on;
        }
    }

    /// Reconciles per-document View › Show flags and initialises newly attached documents (#18534).
    pub(crate) fn sync_document_show(&mut self) {
        let active = self.session.active().map(|st| st.doc.id);
        let generation = self.session.documents_generation();
        if self.ui.document_show.active == active && self.ui.document_show.generation == generation {
            return;
        }
        if let Some(previous) = self.ui.document_show.active {
            let live = crate::view_cmds::PerDocShow::from_ui(&self.ui);
            self.ui.document_show.values.insert(previous, live);
        }
        let docs = self.session.documents();
        self.ui.document_show.values.retain(|id, _| docs.iter().any(|st| st.doc.id == *id));
        let defaults = self.ui.document_show.defaults;
        for st in docs {
            self.ui.document_show.values.entry(st.doc.id).or_insert_with(|| crate::view_cmds::PerDocShow::for_new(defaults));
        }
        let next = active.and_then(|id| self.ui.document_show.values.get(&id).copied()).unwrap_or_else(|| crate::view_cmds::PerDocShow::for_new(defaults));
        next.apply_to_ui(&mut self.ui);
        self.ui.document_show.active = active;
        self.ui.document_show.generation = generation;
    }

    pub(crate) fn document_show(&self, document: Option<DocId>) -> crate::view_cmds::PerDocShow {
        let ds = &self.ui.document_show;
        match document {
            Some(id) if ds.active == Some(id) => crate::view_cmds::PerDocShow::from_ui(&self.ui),
            Some(id) => ds.values.get(&id).copied().unwrap_or_else(|| crate::view_cmds::PerDocShow::for_new(ds.defaults)),
            None if ds.active.is_none() => crate::view_cmds::PerDocShow::from_ui(&self.ui),
            None => crate::view_cmds::PerDocShow::for_new(ds.defaults),
        }
    }

    pub(crate) fn active_show(&self) -> crate::view_cmds::PerDocShow {
        self.document_show(self.session.active().map(|st| st.doc.id))
    }

    pub(crate) fn set_show_grid(&mut self, on: bool) {
        self.sync_document_show();
        self.ui.extras.grid = on;
        self.ui.document_show.defaults.grid = on;
        let over_extras = on && !self.ui.view.extras;
        self.ui.document_show.grid_over_extras = over_extras;
        self.ui.document_show.defaults.grid_over_extras = over_extras;
    }

    /// Whether `document`'s grid is visible, so it is drawn and can pull: View › Show › Grid is on, and View › Extras is
    /// too unless Grid was turned on after Extras went off (#18532, #28098).
    pub(crate) fn grid_visible(&self, document: Option<DocId>) -> bool {
        let show = self.document_show(document);
        show.grid && (self.ui.view.extras || show.grid_over_extras)
    }

    /// Shows the active document's selection outline while View › Extras is off, until Extras is next turned off
    /// (#5597, #21684).
    pub(crate) fn reveal_selection_edges(&mut self) {
        self.sync_document_show();
        if !self.ui.view.extras {
            self.ui.document_show.selection_over_extras = true;
        }
    }

    /// Whether `document`'s selection outline may show: View › Show › Selection Edges is on, and View › Extras is too
    /// unless the selection was made after Extras went off.
    pub(crate) fn selection_edges_visible(&self, document: Option<DocId>) -> bool {
        let show = self.document_show(document);
        show.selection_edges && (self.ui.view.extras || show.selection_over_extras)
    }

    pub(crate) fn set_show_guide_kinds(&mut self, canvas: bool, artboard: bool) {
        self.sync_document_show();
        self.ui.view.show.canvas_guides = canvas;
        self.ui.view.show.artboard_guides = artboard;
        self.ui.extras.guides = canvas || artboard;
        self.ui.document_show.defaults.canvas_guides = canvas;
        self.ui.document_show.defaults.artboard_guides = artboard;
    }

    /// Turns on View › Show for `kinds` of guide; the other kind, and one already on, keep their settings.
    pub(crate) fn reveal_guide_kinds(&mut self, kinds: GuideKinds) {
        self.sync_document_show();
        let (show, defaults) = (&mut self.ui.view.show, &mut self.ui.document_show.defaults);
        if kinds.canvas && !show.canvas_guides {
            (show.canvas_guides, defaults.canvas_guides) = (true, true);
        }
        if kinds.artboard && !show.artboard_guides {
            (show.artboard_guides, defaults.artboard_guides) = (true, true);
        }
        self.ui.extras.guides = show.canvas_guides || show.artboard_guides;
    }

    /// Tell the session which documents keep the neighbouring-tab choice when they close: the ones in floating
    /// windows or arranged panes.
    fn refresh_neighbour_closes(&mut self) {
        let windows = &self.ui.document_windows;
        let panes = windows.arrangement.is_some() && windows.docked.len() > 1;
        let mut apart: Vec<DocId> = windows.floating.iter().flat_map(|(group, _)| group.documents.iter().map(|key| key.doc)).collect();
        if panes {
            apart.extend(windows.docked.iter().flat_map(|group| group.documents.iter().map(|key| key.doc)));
        }
        self.session.set_neighbour_close_documents(apart);
    }

    /// Bring the shell's per-document state back in line with the engine's open documents, after
    /// a command may have opened, closed or reordered them: tool work in progress that belongs to
    /// another document or tool is cancelled, each view and window follows its document to its new
    /// index (an untracked view keeps its own), and, with Open Documents as Tabs off, a document
    /// that has just appeared gets a floating window of its own.
    pub fn sync_views(&mut self) {
        // Direct and temporary tool changes must expose the same stroke in the bar, inspection and canvas paint.
        if self.ui.tool_options.needs_shape_stroke_sync(self.ui.tool) {
            self.ui.tool_options.sync_shape_stroke(self.ui.tool);
        }
        self.sync_document_snap();
        self.sync_document_guide_lock();
        // The Layers panel filter belongs to the active document (#10877).
        crate::layer_filter_ui::per_document::follow_document(self);
        // So does the status bar item (#27867).
        let open: Vec<_> = self.session.documents().iter().map(|st| (st.doc.id, self.session.document_serial(st.doc.id))).collect();
        crate::chrome_ui::follow_status_items(&mut self.ui.chrome, &open);
        self.sync_document_show();
        // The Paths panel selection and canvas context menu belong to the active document.
        // Ordinary edits replace the snapshot and advance its revision; a replaced snapshot
        // without a newer revision is a reopened document, even with the same ID, unless it is the same open document
        // (same ID and admission serial) at the same revision: a save that is no edit can move it to a new allocation.
        let document = self.session.active().map(|st| (st.doc.id, st.revision, std::sync::Arc::downgrade(&st.doc), self.session.document_serial(st.doc.id)));
        // The document that was active before this sync, which a new document opens next to (#19797).
        let previous = self.path_document.as_ref().map(|(id, ..)| *id);
        // Crop's Fill goes back to its default entry when another document that was already open
        // becomes active (a tab switch, or closing the active one), as in the reference
        // application. A new or opened document isn't in `view_docs` yet, so it keeps the setting,
        // as do tool switches, commits and cancels, which leave the active document alone (#10894).
        if let (Some((id, ..)), Some((old_id, ..))) = (&document, &self.path_document)
            && id != old_id
            && self.view_docs.contains(id)
        {
            self.ui.tool_options.crop.fill = craft::draw::ui::crop::CropFill::Background;
            // The user's own options, kept while a paused action's Crop step shows its recorded ones, reset with them.
            if let Some(saved) = self.paused_playbacks.crop_options.as_deref_mut() {
                saved.fill = craft::draw::ui::crop::CropFill::Background;
            }
        }
        // So does Content-Aware Fill once the layer selection can't use it (a smart object, a type layer, the Background
        // among other layers, several layers or none, #28492); it stays on the default after a pixel layer is active
        // again (#17687).
        // A paused action's recorded Content-Aware Fill stays until the user picks another Fill.
        let recorded_fill = crate::crop_ui::keeps_recorded_fill(self);
        if self.ui.tool_options.crop.fill == craft::draw::ui::crop::CropFill::ContentAware && !recorded_fill && crate::crop_ui::content_aware_fill_greyed(self)
        {
            self.ui.tool_options.crop.fill = craft::draw::ui::crop::CropFill::Background;
        }
        let same_document = match (&self.path_document, &document) {
            (Some((old_id, old_revision, old_source, old_serial)), Some((id, revision, source, serial))) => {
                old_id == id && (revision > old_revision || old_source.ptr_eq(source) || (revision == old_revision && serial.is_some() && serial == old_serial))
            }
            (None, None) => true,
            _ => false,
        };
        if !same_document {
            self.ui.selected_path = None;
            self.ui.selected_path_saved = false;
            self.ui.canvas_tool_menu = None;
        }
        // A document that greys the Gradient tool's mode resets it to Normal as it becomes active (#17543).
        if document.as_ref().map(|d| d.0) != self.path_document.as_ref().map(|d| d.0) {
            crate::tools::gradient_ui::reset_greyed_mode(self);
            // The Eraser's last point ends with a visit to another document, so the next ⇧-click there is a lone mark
            // (#28525). Lines of the other painting tools were not measured.
            let elsewhere = self.last_stroke_end.is_some_and(|(id, _)| document.as_ref().map(|d| d.0) != Some(id));
            if elsewhere && self.ui.tool == state::Tool::Eraser {
                self.last_stroke_end = None;
            }
        }
        self.path_document = document;
        vector_ui::cancel_stale_pen(self);
        crate::direct_select::cancel_stale(self);
        type_transform::cancel_stale(self);
        crate::cam_transform::cancel_stale(self);
        crate::distort_ui::cancel_stale(self);
        // A pen path under construction belongs to the document it was started on too.
        vector_ui::cancel_stale(self);
        // Object Selection's analysis put aside by an Adjustment Brush hover goes with its document (#17619).
        crate::object_finder::drop_stale_kept(self);
        // Before anything draws, each document has its own Snap To targets and Pattern Preview, also one reopened under a
        // closed one's id (#19610, #32397).
        crate::view_cmds::sync_snap_to(self);
        let ids: Vec<DocId> = self.session.documents().iter().map(|d| d.doc.id).collect();
        // A document closed and reopened under its id is another opening: the path it interrupted is gone with it.
        let openings: Vec<(DocId, u64)> = self.session.documents().iter().map(|d| (d.doc.id, d.source())).collect();
        self.interrupted_pens.retain(|p| openings.contains(&(p.document(), p.source())));
        // Tracked sources identify open instances even when close/reopen preserves the document ID.
        let documents = self.session.documents();
        // The Type tool's kept layouts go with their document, so a file reopened under its id is laid out anew (#5400).
        if self.type_layout.as_ref().is_some_and(|((doc, ..), _)| !ids.iter().any(|id| id.0 == *doc)) {
            self.type_layout = None;
        }
        self.ui.drawn_work_paths.retain(|source, _| documents.iter().any(|document| document.source() == *source));
        self.ui.type_size_overrides.retain(|source, _| documents.iter().any(|document| document.source() == *source));
        // So does a document's Pattern Preview Tile Bounds choice, which a document reopened under its id doesn't take (#18315).
        self.ui.view.tile_bounds_hidden.retain(|(id, source)| documents.iter().any(|document| document.doc.id == *id && document.source() == *source));
        crate::menus::retain_transform_modes(self);
        // The Navigator's texture for the layers over a Free Transform box lasts as long as the box (#17186).
        let boxed = self.transform_preview.as_ref().map(|pv| pv.doc.id);
        let ctx = self.ctx().clone();
        for id in ids.iter().filter(|id| Some(**id) != boxed) {
            crate::transform_tool::forget_navigator_above(&ctx, *id);
        }
        crate::menus::remember_type_convert(self);
        // Where the document of view `i` is now. Views not tracked yet keep their index.
        let now = |i: usize| match self.view_docs.get(i) {
            Some(id) => ids.iter().position(|d| d == id),
            None => (i < ids.len()).then_some(i),
        };
        let mut views: Vec<Option<state::View>> = ids.iter().map(|_| None).collect();
        for (i, v) in std::mem::take(&mut self.ui.views).into_iter().enumerate() {
            if let Some(slot) = now(i).and_then(|to| views.get_mut(to)) {
                *slot = Some(v);
            }
        }
        self.ui.views = views.into_iter().map(Option::unwrap_or_default).collect();
        canvas::document_windows::sync_documents(self, &ids);
        if self.session.prefs().workspace.open_documents_as_tabs
            && let Some(previous) = previous
        {
            let new_docs: Vec<DocId> = ids.iter().filter(|id| !self.view_docs.contains(id)).copied().collect();
            canvas::document_windows::join_active_window(self, previous, &new_docs);
        }
        if !self.session.prefs().workspace.open_documents_as_tabs {
            // Each new document floats in a window of its own, as Photoshop opens them with
            // Open Documents as Tabs off: floating, so it isn't a tab as well (#9728). The
            // preference decides where a document opens; the ones already open stay where they
            // are, and Window › Arrange › Consolidate All to Tabs docks them.
            let new_docs: Vec<DocId> = ids.iter().filter(|id| !self.view_docs.contains(id)).copied().collect();
            let ctx = self.ctx().clone();
            for id in new_docs {
                // A document already in a floating window keeps it.
                if !crate::view_cmds::document_is_floating(self, id) {
                    crate::view_cmds::invoke(self, &ctx, "window.arrange.floatInWindow", &json!({"document": id.0, "opening": true}));
                }
            }
        }
        // A new document opens on a zoom stop below its fit only in a docked tab (#17927); one that opens in a floating
        // window keeps the exact fit it had.
        for (i, id) in ids.iter().enumerate() {
            if !self.view_docs.contains(id)
                && crate::view_cmds::document_is_floating(self, *id)
                && self.ui.views[i].pending == [craft::ui::canvas::ViewRequest::Open]
            {
                self.ui.views[i].clear_pending();
                self.ui.views[i].place(craft::ui::canvas::ViewCommands::FitOnScreen);
            }
        }
        self.canvases.retain(|(doc, _), _| ids.contains(doc));
        self.raster_logs.retain(|(doc, _), _| ids.contains(doc));
        self.navigator_textures.retain(|doc, _| ids.contains(doc));
        canvas::crop_past_canvas::drop_stale(self);
        // Closing a document cancels its page work; its GPU pages go with `retain_gpu_documents`.
        self.streams.retain(|doc, _| ids.contains(doc));
        // A parameter dialog holds a target in a document that has left the session: it closes with it.
        let closed: Vec<DocId> = self.view_docs.iter().filter(|d| !ids.contains(d)).cloned().collect();
        if !closed.is_empty() {
            let ctx = self.ctx().clone();
            for doc in &closed {
                crate::transform_tool::forget_navigator_above(&ctx, *doc);
            }
            crate::dialogs::cancel_for_closed(self, &ctx, &closed);
        }
        self.view_docs = ids;
        self.refresh_neighbour_closes();
        self.sync_mask_targets();
        // With no document left, no canvas paints the Levels clipping display to drop its cache.
        if self.session.documents().is_empty() {
            self.levels_clipping = None;
        }
        // Commands may close and reopen a preserved-ID document before the next repaint.
        canvas::retain_gpu_documents(self);
    }
}

/// Layer › Layer Mask commands that add a layer mask: Photoshop targets the new mask (#2166).
const ADDS_LAYER_MASK: [&str; 5] = [
    "layer.layerMask.revealAll",
    "layer.layerMask.hideAll",
    "layer.layerMask.revealSelection",
    "layer.layerMask.hideSelection",
    "layer.layerMask.fromTransparency",
];

/// The status line of Load Default Type Styles (#27923), which changes nothing on the canvas: what it added, or
/// why it added nothing.
fn loaded_type_styles_status(reply: &Value) -> String {
    match reply["reason"].as_str() {
        Some("noTypeLayer") => return tl!("No type styles were loaded: the document has no type layer").into(),
        Some("allNamesExist") => return tl!("No type styles were loaded: the document already has styles with these names").into(),
        Some("cancelled") => return tl!("No type styles were loaded").into(),
        Some(_) => return tl!("No type styles were loaded: there are no saved default type styles").into(),
        None => {}
    }
    let lang = crate::i18n::current();
    let added: u64 = [&reply["characterStyles"], &reply["paragraphStyles"]].into_iter().filter_map(Value::as_u64).sum();
    let names = |key: &str| -> usize { reply[key].as_object().map_or(0, |kinds| kinds.values().filter_map(Value::as_array).map(Vec::len).sum()) };
    let kept = names("skipped");
    let mut status = crate::i18n::trn(lang, added + names("replaced") as u64, "{n} type style loaded", "{n} type styles loaded");
    if kept > 0 {
        status.push_str(". ");
        status.push_str(&crate::i18n::trn(lang, kept as u64, "{n} was kept as the document has it", "{n} were kept as the document has them"));
    }
    status
}

/// The status line of a failed command run: the refusal in the interface language (see [`translated_refusal`], which
/// leaves out the engine's wrapper), and any other error as the engine gave it, but for the wrapper of a Revert
/// refusal: a file found missing when Revert runs gives its reason alone (#30124).
pub(crate) fn refusal_status(error: &str) -> String {
    translated_refusal(error).unwrap_or_else(|| error.replacen("command `file.revert` is not available right now: ", "", 1))
}

/// Copy's or Cut's refusal of an empty selected area (#29664) in the interface language; `None` for any other error.
pub(crate) fn empty_area_refusal(error: &str) -> Option<String> {
    use photocraft_engine::edit_cmds::{EMPTY_AREA_COPY, EMPTY_AREA_CUT};
    matches!(error, EMPTY_AREA_COPY | EMPTY_AREA_CUT).then(|| refusal_status(error))
}

/// `before` (the text ahead of a refusal) without the engine's "command `id` is not available right now: " wrapper
/// that directly precedes the refusal: the status names the reason, not the command id, and the wrapper is English.
/// Outer text such as "action `X` step N failed: " stays.
fn without_wrapper(before: &str) -> &str {
    before.strip_suffix("` is not available right now: ").and_then(|head| head.rfind("command `")).and_then(|at| before.get(..at)).unwrap_or(before)
}

const COLOR_BALANCE_BITMAP_ALERT: &str = "The command \"Color Balance\" is not currently available.";

/// The engine refusal in `error` that the status bar shows in the interface language: Brightness/
/// Contrast's hidden and empty layer alerts (#14359), Global Light's Background-only reason (#14681), a
/// filter greyed on a locked layer, Content-Aware Fill's output into a locked layer (#20560), an edit
/// refused by a locked group around the layer (#20890) or on a hidden layer (#27088), Convert to Smart Object refused while a smart object's contents are
/// open for editing, Warp Text's position lock (#32434), Copy's and Cut's empty selected area (#29664), and Exposure's document-mode refusal (#14746),
/// alone or at the end of a longer message after a `: ` (a greyed command's reason, a failed action
/// step, a batch's first failure). What comes before the refusal is kept as it was, except the engine's
/// "command `id` is not available right now: " wrapper; only the refusal is translated. The command's own
/// error keeps the English text for automation. Global Light's, the locked layer's, Exposure's, and Copy's and
/// Cut's reasons are spelled out so `cargo xtask i18n-coverage` lists them; the Brightness/Contrast and Warp Text alerts are the engine's
/// constants and are looked up as they are.
pub(crate) fn translated_refusal(error: &str) -> Option<String> {
    use crate::enable_rules::PIN_WARP_FIRST;
    use crate::shortcut_dispatch::LAYER_LOCKED;
    use photocraft_engine::adjust_cmds::{BRIGHTNESS_CONTRAST_EMPTY, BRIGHTNESS_CONTRAST_UNAVAILABLE, exposure_mode_refusal_parts};
    use photocraft_engine::commands::GROUP_LOCKED;
    use photocraft_engine::edit_cmds::{EMPTY_AREA_COPY, EMPTY_AREA_CUT};
    use photocraft_engine::edit_menu_cmds::{CAF_LOCKED_GROUP, CAF_LOCKED_OUTPUT};
    use photocraft_engine::filters::BOX_BLUR_EMPTY;
    use photocraft_engine::filters::DIFFUSE_EMPTY;
    use photocraft_engine::filters::MINIMUM_EMPTY;
    use photocraft_engine::filters::MOTION_BLUR_EMPTY;
    use photocraft_engine::filters::OFFSET_EMPTY;
    use photocraft_engine::filters::SELECTED_AREA_EMPTY;
    use photocraft_engine::hidden_target::HIDDEN;
    use photocraft_engine::layer_menu_cmds::GLOBAL_LIGHT_BACKGROUND_ONLY;
    use photocraft_engine::render_cmds::PICTURE_FRAME_TOO_SMALL;
    use photocraft_engine::smart_cmds::SMART_CONTENTS_OPEN;
    use photocraft_engine::type_extra_cmds::{WARP_TEXT_LOCKED, WARP_TEXT_ONE_LOCKED};
    if let Some((before, mode)) = exposure_mode_refusal_parts(error) {
        let mode = match mode {
            "CMYK Color" => tl!("CMYK Color"),
            "Lab Color" => tl!("Lab Color"),
            "Indexed Color" => tl!("Indexed Color"),
            "Multichannel" => tl!("Multichannel"),
            other => other,
        };
        let sentence = crate::i18n::fmt(tl!("Exposure needs an RGB or Grayscale document (this one is {mode})"), &[("mode", mode)]);
        return Some(format!("{}{sentence}", without_wrapper(before)));
    }
    [
        BRIGHTNESS_CONTRAST_UNAVAILABLE,
        BRIGHTNESS_CONTRAST_EMPTY,
        DIFFUSE_EMPTY,
        BOX_BLUR_EMPTY,
        MINIMUM_EMPTY,
        OFFSET_EMPTY,
        GLOBAL_LIGHT_BACKGROUND_ONLY,
        LAYER_LOCKED,
        CAF_LOCKED_OUTPUT,
        CAF_LOCKED_GROUP,
        GROUP_LOCKED,
        SMART_CONTENTS_OPEN,
        COLOR_BALANCE_BITMAP_ALERT,
        HIDDEN,
        SELECTED_AREA_EMPTY,
        MOTION_BLUR_EMPTY,
        WARP_TEXT_LOCKED,
        WARP_TEXT_ONE_LOCKED,
        EMPTY_AREA_COPY,
        EMPTY_AREA_CUT,
        PICTURE_FRAME_TOO_SMALL,
        PIN_WARP_FIRST,
    ]
    .into_iter()
    .find_map(|reason| {
        let before = error.strip_suffix(reason).filter(|before| before.is_empty() || before.ends_with(": "))?;
        let text = match reason {
            BOX_BLUR_EMPTY => tl!("Could not complete the Box Blur command because the selected area is empty."),
            MINIMUM_EMPTY => tl!("Could not complete the Minimum command because the selected area is empty."),
            OFFSET_EMPTY => tl!("Could not complete the Offset command because the selected area is empty."),
            GLOBAL_LIGHT_BACKGROUND_ONLY => tl!("the document has only the Background layer"),
            LAYER_LOCKED => tl!("the layer is locked"),
            CAF_LOCKED_OUTPUT => tl!("the layer is locked, so Content-Aware Fill cannot fill it"),
            CAF_LOCKED_GROUP => tl!("the layer's group is locked, so Content-Aware Fill cannot add a layer to it"),
            GROUP_LOCKED => tl!("Could not complete your request because its group is locked"),
            COLOR_BALANCE_BITMAP_ALERT => tl!("The command \"Color Balance\" is not currently available."),
            HIDDEN => tl!("Could not complete your request because the target layer is hidden."),
            SELECTED_AREA_EMPTY => tl!("Could not complete the command because the selected area is empty."),
            MOTION_BLUR_EMPTY => tl!("Could not complete the Motion Blur command because the selected area is empty."),
            EMPTY_AREA_COPY => tl!("Copy found no pixels: the selected area is empty."),
            EMPTY_AREA_CUT => tl!("Cut found no pixels: the selected area is empty."),
            SMART_CONTENTS_OPEN => {
                tl!("a smart object's contents are open for editing; close the contents document (save it first to keep its edits) before converting it")
            }
            PIN_WARP_FIRST => tl!("Apply or cancel the pin warp first."),
            _ => tl!(reason),
        };
        Some(format!("{}{text}", without_wrapper(before)))
    })
}

#[cfg(test)]
mod color_balance_bitmap_alert_tests {
    use super::*;

    #[test]
    fn bitmap_color_balance_shows_the_translated_alert_without_the_command_wrapper() {
        let mut session = photocraft_engine::Session::new();
        session.execute("file.new", json!({"width": 16, "height": 16, "mode": "grayscale", "background": "white"})).unwrap();
        session.execute("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
        let mut app = PhotocraftApp::new(session, crate::Services::default());
        let catalog: &'static str = format!("\t{COLOR_BALANCE_BITMAP_ALERT}\tCommande Balance des couleurs indisponible\n").leak();
        let language = crate::i18n::fixture_lang("fr", catalog);
        let error = crate::i18n::with_language(language, || app.run("image.adjustments.colorBalance", json!({"midtones": [8, 0, 0]}))).unwrap_err();

        assert!(error.ends_with(COLOR_BALANCE_BITMAP_ALERT));
        assert_eq!(app.ui.status, "Commande Balance des couleurs indisponible");
    }
}

#[cfg(test)]
mod crystallize_empty_layer_alert_tests {
    use super::*;

    #[test]
    fn crystallize_on_an_empty_layer_shows_the_translated_message() {
        const EMPTY: &str = "Could not complete the command because the selected area is empty.";
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 16, "height": 16, "background": "transparent"})).unwrap();
        let catalog: &'static str = format!("\t{EMPTY}\tLa zone est vide\n").leak();
        let language = crate::i18n::fixture_lang("fr", catalog);
        let error = crate::i18n::with_language(language, || app.run("filter.pixelate.crystallize", json!({}))).unwrap_err();
        assert!(error.ends_with(EMPTY), "the error stays English for automation: {error}");
        assert_eq!(app.ui.status, "La zone est vide");
    }

    #[test]
    fn motion_blur_on_an_empty_layer_shows_its_translated_message_and_adds_no_history_state() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 16, "height": 16, "background": "transparent"})).unwrap();
        use photocraft_engine::filters::MOTION_BLUR_EMPTY;
        let catalog: &'static str = format!("\t{MOTION_BLUR_EMPTY}\tLa zone est vide\n").leak();
        let language = crate::i18n::fixture_lang("fr", catalog);
        let error = crate::i18n::with_language(language, || app.run("filter.blur.motionBlur", json!({"angle": 30, "distance": 10}))).unwrap_err();
        assert!(error.ends_with(MOTION_BLUR_EMPTY), "the error stays English for automation: {error}");
        assert_eq!(app.ui.status, "La zone est vide");
        assert!(app.ui.status_error);
        assert_eq!(app.session.active().unwrap().history.past_len(), 0, "no history state was added");
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod image_processor_empty_source_tests {
    use super::*;

    #[test]
    fn confirming_image_processor_with_no_source_replaces_the_form_with_an_alert() {
        let input = tempfile::tempdir().unwrap();
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, "file.scripts.imageProcessor", json!({})).unwrap();
        let id = app.framework.dialogs.stack().top().unwrap();
        let output = input.path().join("processed");
        app.framework.dialogs.set_json_field(&ctx, id, "input", json!(input.path())).unwrap();
        app.framework.dialogs.set_json_field(&ctx, id, "output", json!(output)).unwrap();

        crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
        assert!(app.framework.dialogs.get_dyn(id).is_none());
        assert_eq!(crate::dialogs::alerts::alerts(&app).len(), 1);
        assert_eq!(app.ui.status, "There were no source files that could be opened by PhotoCraft.");
        assert!(!output.exists());
    }
}
