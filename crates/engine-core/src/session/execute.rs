use super::history::{fix_selection, visibility_changes};
use super::{Arc, Document, EngineError, LayerId, Result, Session, Value, channel_cmds, commands, hidden_target, jobs, smart_cmds};
use crate::channel_transform;
use crate::color_channels;
use crate::warp_cmds;
use photocraft_color::{ColorMode, SampleType};

impl Session {
    /// Run a command by id with JSON params. Returns a JSON result.
    ///
    /// Any command accepts an optional `"coalesce": "<key>"` param: consecutive edits with the same
    /// key (and no other edit, undo or redo in between) share one history step, like Photoshop's
    /// single "Edit Type Layer" step for a whole typing session or one step per slider drag.
    ///
    /// Runs synchronously, including job-capable commands (see [`jobs`]; [`Session::start`] runs
    /// those in the background).
    pub fn execute(&mut self, id: &str, params: Value) -> Result<Value> {
        let before = self.active_layer_stamp();
        let result = self.dispatch(id, params, false);
        self.note_layer_change(before);
        // Undo, a document switch or a close can enter or leave Quick Mask too.
        self.sync_tools_quick_mask();
        match result? {
            jobs::Started::Done(v) => Ok(v),
            // Not reached: inline dispatch never starts a job. Waiting is still correct.
            jobs::Started::Job(j) => self.wait_job(j),
        }
    }

    /// Withdraw an offer the command didn't take.
    pub fn clear_live_stroke(&mut self) {
        self.live_commit = None;
    }

    /// The per-command value checks `dispatch` and `precheck` share: the documented keys, then the
    /// `check_params` hooks.
    pub(crate) fn validate_params(&self, id: &str, spec: &crate::registry::CommandSpec, params: &Value) -> Result<()> {
        crate::param_check::check(spec, params)?;
        crate::registry::hooks().check_params.iter().try_for_each(|check| check(self, id, params))?;
        if id == "layer.new.layer" {
            crate::new_layer::precheck_mode(self, params)?;
        }
        if id == crate::pattern_fill_cmds::CREATE {
            crate::pattern_cmds::precheck_fill_props(self, params)?;
        }
        if id == "layer.frame.setContent" {
            crate::frame_cmds::precheck_set_content(self, params)?;
        }
        if id == "layer.setProps" {
            crate::cmd::table::model::layer_menu::refuse_locks_in_indexed(self, params)?;
        }
        if id == "slice.combine" {
            crate::slice_cmds::precheck_combine(params)?;
        }
        if id == "history.deleteSnapshot" {
            crate::history_cmds::selected_param(params)?;
        }
        // The one place New Group and Group from Layers refuse a Mode the document greys (#18278): `execute` and
        // `precheck` both come through here.
        if id == "layer.new.group" || id == "layer.new.groupFromLayers" {
            let opts = crate::group_options::GroupOptions::parse(id, params)?;
            if let (Some(blend), Some(st)) = (opts.blend(), self.active()) {
                crate::pixel_fill::check_group_mode_available(id, &st.doc, blend)?;
            }
        }
        Ok(())
    }

    /// Check a call without running it: the command exists, its params have the shape
    /// [`Self::execute`] requires (New Layer's fully), and it can run now. For a caller that does
    /// something first only when the command will go through: Free Transform applies its box
    /// before a new layer is made.
    ///
    /// Complete for the commands in [`PRECHECKED`]: there it accepts what `execute` accepts, but
    /// for the group nesting limit (a test holds the two together). For others it checks only what they share.
    pub fn precheck(&mut self, id: &str, params: &Value) -> Result<()> {
        let spec = crate::registry::spec(id)?;
        if !(params.is_object() || params.is_null()) {
            return Err(EngineError::BadParams { cmd: id.to_string(), msg: "params must be a JSON object".into() });
        }
        // The params `dispatch` runs with: a clearing command's null is an empty object (#31240).
        let direct = crate::guide_layout::direct_params(self, id, params);
        let params = direct.as_ref().unwrap_or(params);
        self.validate_params(id, spec, params)?;
        if id == "layer.new.layer" {
            crate::new_layer::parse(params)?;
        }
        if id == "layer.new.group" {
            crate::group_options::below(id, params)?;
        }
        if id == "layer.new.group" || id == "layer.new.groupFromLayers" {
            crate::group_options::GroupOptions::parse(id, params)?;
        }
        if id == "layer.new.layerFromBackground" {
            crate::extra_cmds::precheck_layer_from_background(self, params)?;
        }
        // A command that takes `"layer"` (an id or a name, as it resolves it) fails on one the
        // document doesn't have.
        if spec.params.contains("\"layer\":id")
            && let Some(l) = commands::explicit_layer(self, params)?
            && self.active().is_none_or(|st| st.doc.layer(l).is_none())
        {
            return Err(EngineError::BadParams { cmd: id.to_string(), msg: format!("no layer {}", l.0) });
        }
        self.admit(id, spec, params).map(|_| ())
    }

    /// Menu availability and dispatch must resolve the same layer, mask or channel.
    fn targeted_params(&self, id: &str, params: Value) -> Result<Value> {
        let params = channel_cmds::inject_target(self, id, params);
        if channel_transform::resolves_geometry(id) { channel_transform::command_params(self, id, &params) } else { Ok(params) }
    }

    /// What `dispatch` checks once the params are valid, before a floating selection drops (so a
    /// refused command leaves it floating) and again after: a hidden layer the Edit commands and
    /// filters would change, the precondition (on a named layer for commands that take one), a job
    /// running on the document, a hidden target of the painting tools and Move, a refusal
    /// that would otherwise come after the drop (such as Black & White, a Levels pick in CMYK
    /// or Lab, or Warp Text on a locked position), then the
    /// engine crates' `admit` hooks (the Magic Eraser's colour-mode alert). The run params (the Channels panel's target filled in) when it
    /// may run.
    pub(crate) fn admit(&mut self, id: &str, spec: &commands::CommandSpec, params: &Value) -> Result<Value> {
        if let Some(reason) = channel_transform::refusal(self, id, params, spec.journal) {
            return Err(EngineError::Disabled(id.into(), reason.into()));
        }
        // Before the checks of the layer's kind: showing the layer comes first (#27088).
        if let Some(why) = hidden_target::menu_refusal(self, id, params) {
            // Greyed, so automation gets `command_disabled`; the message stays the bare alert text.
            return Err(EngineError::Automation { code: crate::error::AutomationErrorCode::CommandDisabled, message: why.into() });
        }
        let run_params = self.targeted_params(id, commands::inject_kind(id, params.clone()))?;
        // Ahead of the colour-channel check, which would ask to rasterize a type layer for a filter that is then refused.
        if let Some(why) = solarize_lab_refusal(self, id, &run_params) {
            return Err(EngineError::Disabled(id.into(), why.into()));
        }
        if difference_clouds_refused(self, id, &run_params) {
            return Err(EngineError::Disabled(id.into(), "not available in Lab mode".into()));
        }
        // Likewise for the filters of RGB 32-bit documents: rasterizing a type layer cannot make them available.
        if rgb_32_bit_filter_refused(self, id, &run_params) {
            return Err(EngineError::Disabled(id.into(), "not available in 32-bit documents".into()));
        }
        if let Some(why) = color_channels::refusal(self, id, &run_params) {
            return Err(EngineError::Disabled(id.into(), why));
        }
        if let Some(why) = commands::layer_style_background_refusal(self, id, &run_params) {
            return Err(EngineError::Disabled(id.into(), why));
        }
        // Both judge the target the command runs with, as `is_enabled_with` does (#10469).
        if let Err(why) = self.explicit_layer_enabled(spec, &run_params)?.unwrap_or_else(|| self.precondition(spec, &run_params)) {
            return Err(EngineError::Disabled(id.to_string(), why));
        }
        if let Some(why) = self.job_conflict(id, spec.journal) {
            return Err(EngineError::Disabled(id.to_string(), why));
        }
        // The last channel of a Multichannel document stays: refused here, before dispatch drops a floating selection.
        channel_cmds::refuse_last_channel_call(self, id, &run_params)?;
        // Checked here and not in the precondition, which menus ask while they draw.
        if id == "file.revert"
            && let Some(why) = crate::file_cmds::revert_refusal(self)
        {
            return Err(EngineError::Disabled(id.to_string(), why));
        }
        // Painting on or moving a hidden layer is refused, as in Photoshop (#571).
        if let Some(why) = hidden_target::refusal(self, id, params) {
            return Err(EngineError::Other(why.into()));
        }
        if let Some(why) = crate::video_cmds::paint_refusal(self, id, params) {
            return Err(EngineError::Other(why.into()));
        }
        // Refuse Flame and Tree before dispatch drops a floating selection (#30316, #32299).
        crate::render_cmds::smart_object_refusal(self, id, &run_params)?;
        // Box Blur, Minimum and Offset refuse empty targets before dispatch drops a floating selection (#27243, #30898, #31300).
        crate::filters::pre_drop_empty_refusal(self, id, &run_params)?;
        // An empty Black & White target stays enabled, but must refuse before dispatch drops a
        // floating selection: dropping it would move the selection and add a History step.
        // Shadows/Highlights likewise (#26564).
        if id == crate::adjust_cmds::BLACK_WHITE_ID && crate::float_cmds::drops_for(self, id) {
            crate::adjust_cmds::black_white_refusal(self, &run_params)?;
        }
        // The filters that need pixels, on an empty layer likewise (#27719, #30223, #31760).
        if crate::filters::requires_pixels(id) && crate::float_cmds::drops_for(self, id) {
            crate::filters::empty_layer_refusal(self, &run_params)?;
        }
        // A Color Halftone radius a smart object refuses likewise (#27337).
        if id == "filter.pixelate.colorHalftone" && crate::float_cmds::drops_for(self, id) {
            crate::filters::smart_halftone_refusal(self, id, &run_params)?;
        }
        if id == crate::adjust_cmds::SHADOWS_HIGHLIGHTS_ID && crate::float_cmds::drops_for(self, id) {
            crate::adjust_cmds::shadows_highlights_refusal(self, &run_params)?;
        }
        // Diffuse on an empty pixel layer likewise (#29484).
        if id == crate::filters::DIFFUSE_ID && crate::float_cmds::drops_for(self, id) {
            crate::filters::diffuse_empty_refusal(self, &run_params)?;
        }
        // A Levels pick in a CMYK or Lab document that cannot move its target refuses likewise (#25748).
        if id == "image.adjustments.levels" && crate::float_cmds::drops_for(self, id) {
            crate::adjust_params::levels_pick_refusal(self, &run_params)?;
        }
        // Posterize on an empty layer likewise (#25893).
        if id == crate::adjust_cmds::POSTERIZE_ID && crate::float_cmds::drops_for(self, id) {
            crate::adjust_cmds::posterize_empty_refusal(self, &run_params)?;
        }
        // Selective Color on an empty pixel layer likewise (#26545).
        if id == crate::adjust_cmds::SELECTIVE_COLOR_ID && crate::float_cmds::drops_for(self, id) {
            crate::adjust_cmds::selective_color_refusal(self, &run_params)?;
        }
        // Crop and Straighten Photos with several layers selected likewise (#29953).
        if id == "file.automate.cropAndStraightenPhotos" && crate::float_cmds::drops_for(self, id) {
            crate::photo_cmds::several_layers_refusal(self)?;
        }
        // Refuse Vibrance on empty pixels before placing a floating selection (#26733).
        if id == crate::adjust_cmds::VIBRANCE_ID && crate::float_cmds::drops_for(self, id) {
            crate::adjust_cmds::vibrance_empty_refusal(self, &run_params)?;
        }
        // Threshold on an empty pixel layer likewise (#26665).
        if id == crate::adjust_cmds::THRESHOLD_ID && crate::float_cmds::drops_for(self, id) {
            crate::adjust_cmds::threshold_refusal(self, &run_params)?;
        }
        // Content-Aware Fill on a locked layer likewise (#23469).
        if id == "edit.contentAwareFill" && crate::float_cmds::drops_for(self, id) {
            crate::edit_menu_cmds::content_aware_fill_refusal(self, &run_params)?;
        }
        // Warp Text on a layer with a locked position likewise (#32434).
        if id == "type.warpText"
            && crate::float_cmds::drops_for(self, id)
            && let Some(why) = crate::type_extra_cmds::warp_text_refusal(self, &run_params)
        {
            return Err(EngineError::Other(why.into()));
        }
        // Type › Orientation on a locked type layer, named or selected, likewise (#32350).
        if crate::float_cmds::drops_for(self, id) {
            crate::type_extra_cmds::orientation_lock_refusal(self, id, &run_params)?;
        }
        // Load Default Type Styles refused for its answers, a locked layer, text too large to draw or no free style id likewise (#28285).
        if id == "type.loadDefaultTypeStyles" && crate::float_cmds::drops_for(self, id) {
            crate::type_extra_cmds::load_defaults_refusal(self, &run_params)?;
        }
        // A place into a document that refuses placing (Indexed Color, Bitmap) must refuse before dispatch drops a
        // floating selection: dropping it would change pixels and the selection and add a Move step.
        if matches!(id, "file.placeEmbedded" | "file.placeLinked")
            && crate::float_cmds::drops_for(self, id)
            && let Some(reason) = self.active().and_then(|st| crate::file_cmds::place_refusal(&st.doc))
        {
            return Err(EngineError::Other(reason.into()));
        }
        // Apply Vector Mask on a layer it refuses likewise.
        if id == "layer.vectorMask.apply" && crate::float_cmds::drops_for(self, id) {
            crate::vector_cmds::vector_mask_apply_refusal(self, &run_params)?;
        }
        // A style on fully locked layers likewise (#32107).
        if id == "style.presets.apply" && crate::float_cmds::drops_for(self, id) {
            crate::presets::styles::locked_refusal(self, &run_params)?;
        }
        // Clipping a filter layer likewise (#32524).
        if id == "layer.setProps" && crate::float_cmds::drops_for(self, id) {
            crate::cmd::table::model::layer_menu::clipping_refusal(self, &run_params)?;
        }
        // Auto Tone with an algorithm it doesn't know, or one the document's mode can't use, likewise (#28043).
        if id == "image.autoTone" {
            crate::edit_cmds::auto_tone_kind(self, &run_params)?;
        }
        // Picture Frame in an area too small for it likewise (#31608).
        if id == crate::render_cmds::PICTURE_FRAME
            && crate::float_cmds::drops_for(self, id)
            && let Some(why) = crate::render_cmds::picture_frame_refusal(self)
        {
            return Err(EngineError::Other(why.into()));
        }
        // Trim based on Transparent pixels over a visible Background likewise (#26687).
        if id == "image.trim" && crate::float_cmds::drops_for(self, id) {
            crate::image_cmds::trim_refusal(self, &run_params)?;
        }
        // Bitmap that the conversion refuses (a bad seed or method, an output or off-canvas pixels too large to resample) likewise.
        if id == "image.mode.bitmap" && crate::float_cmds::drops_for(self, id) {
            crate::mode_cmds::bitmap_refusal(self, params)?;
        }
        // Make Selection with a wrong `subpaths` list likewise (#29267).
        if crate::float_cmds::drops_for(self, id) {
            crate::vector_cmds::make_selection_subpaths_refusal(self, id, params)?;
        }
        // A `layer.translate` step name other than Free Transform likewise (#31368).
        if id == "layer.translate" && crate::float_cmds::drops_for(self, id) {
            crate::layer_multi_cmds::translate_step_name(params)?;
        }
        // Copy and Cut of an area that is empty once the floating piece is placed likewise (#29664).
        if crate::float_cmds::drops_for(self, id) {
            crate::edit_cmds::empty_area_refusal(self, id, &run_params)?;
        }
        // Edit Smart Filter on a smart object with Lock All likewise (#31333). Not part of its precondition, so the
        // filter's dialog still opens.
        if id == "layer.smartFilter.setParams" && crate::float_cmds::drops_for(self, id) {
            smart_cmds::filter_edit_refusal(self, &run_params)?;
        }
        // A document with no room for another channel likewise (#29077).
        if crate::float_cmds::drops_for(self, id) {
            channel_cmds::admit_command(self, id, &run_params)?;
        }
        // Migrate Presets without a file fails; it must not do so after dropping a floating selection (#30854).
        if id == "edit.presets.migratePresets" {
            crate::migrate_cmds::require_path(params)?;
        }
        crate::layer_menu_cmds::authorize_stack_mode(self, id, params)?;
        if let Some(why) = crate::vector_cmds::combine_selection_refusal(self, id, params) {
            return Err(EngineError::Other(why.into()));
        }
        for admit in &crate::registry::hooks().admit {
            admit(self, id, params)?;
        }
        Ok(run_params)
    }

    /// Whether Solarize (or Last Filter repeating it) on `params`' target is refused for the document's Lab mode, which
    /// `rasterize_then_filter` asks before it rasterizes or checks locks for a filter that is then refused.
    pub(crate) fn lab_refuses_solarize(&self, id: &str, params: &Value) -> bool {
        solarize_lab_refusal(self, id, &channel_cmds::inject_target(self, id, params.clone())).is_some()
    }

    /// Whether Difference Clouds (or Last Filter repeating it) on `params`' target is refused for the document's Lab mode,
    /// which `rasterize_then_filter` asks before it rasterizes or checks locks for a filter that is then refused.
    pub(crate) fn lab_refuses_difference_clouds(&self, id: &str, params: &Value) -> bool {
        difference_clouds_refused(self, id, &channel_cmds::inject_target(self, id, params.clone()))
    }

    /// Whether Sharpen Edges, Reduce Noise or Despeckle (or Last Filter repeating one) on `params`' target is refused for an
    /// RGB 32-bit document, which `rasterize_then_filter` asks before it rasterizes a layer for a filter that is then refused.
    pub(crate) fn rgb_32_bit_refuses_filter(&self, id: &str, params: &Value) -> bool {
        let params = channel_cmds::inject_target(self, id, params.clone());
        ["filter.sharpen.sharpenEdges", "filter.noise.reduceNoise", "filter.noise.despeckle"].iter().any(|filter| rgb_32_bit_refused(self, id, &params, filter))
    }

    /// Whether Find Edges or Solarize (or Last Filter repeating one) on `params`' target is refused for an RGB 32-bit
    /// document, which `rasterize_then_filter` asks before it rasterizes a layer for a filter that is then refused.
    pub(crate) fn stylize_32_bit_refuses_filter(&self, id: &str, params: &Value) -> bool {
        stylize_32_bit_refused(self, id, &channel_cmds::inject_target(self, id, params.clone()))
    }

    /// Whether a filter of [`modes_without`]'s table (or Last Filter repeating it) is refused on `params`' target in this
    /// document, which `rasterize_then_filter` asks before it rasterizes a layer for a filter that is then refused.
    pub(crate) fn mode_refuses_filter(&self, id: &str, params: &Value) -> bool {
        filter_mode_refusal(self, id, params).is_some()
    }

    /// Is the command currently runnable? (drives menu enablement)
    pub fn is_enabled(&self, id: &str) -> bool {
        self.is_enabled_with(id, &Value::Null)
    }

    /// [`Self::is_enabled`] for a call with `params`: their `"target"` can enable a command, as a
    /// targeted layer mask enables Image › Adjustments › Invert on an adjustment layer (#780).
    pub fn is_enabled_with(&self, id: &str, params: &Value) -> bool {
        // An unknown id is disabled; its reason would rank every command id for "did you mean".
        commands::find(id).is_some_and(|spec| self.spec_disabled_reason(spec, id, params).is_none())
    }

    /// Why the command can't run now (None = it can): a hidden target layer (#10476, #27088), its own
    /// precondition, or a background job running on the active document.
    pub fn disabled_reason(&self, id: &str) -> Option<String> {
        self.disabled_reason_with(id, &Value::Null)
    }

    /// [`Self::disabled_reason`] for a call with `params`.
    pub fn disabled_reason_with(&self, id: &str, params: &Value) -> Option<String> {
        let spec = match crate::registry::spec(id) {
            Ok(spec) => spec,
            Err(e) => return Some(e.to_string()),
        };
        self.spec_disabled_reason(spec, id, params)
    }

    /// [`Self::disabled_reason_with`] for the catalogue entry `spec` of `id`.
    pub(crate) fn spec_disabled_reason(&self, spec: &commands::CommandSpec, id: &str, params: &Value) -> Option<String> {
        if let Some(why) = hidden_target::menu_refusal(self, id, params) {
            return Some(why.into());
        }
        let params = match self.targeted_params(id, params.clone()) {
            Ok(p) => p,
            Err(e) => return Some(e.to_string()),
        };
        if let Ok(Some(why)) = crate::render_cmds::smart_object_refusal_reason(self, id, &params) {
            return Some(why.into());
        }
        self.precondition(spec, &params).err().or_else(|| self.job_conflict(id, spec.journal))
    }

    /// Why a background job on the active document stops `id` now, if one does. The Frame tool's
    /// press uses this to keep the job-conflict message while the Bitmap/Indexed refusal stays
    /// silent (#13886).
    pub fn job_conflict_reason(&self, id: &str) -> Option<String> {
        let spec = commands::find(id)?;
        self.job_conflict(id, spec.journal)
    }

    /// The command's own precondition for a call with `params` (their target filled in).
    fn precondition(&self, spec: &commands::CommandSpec, params: &Value) -> std::result::Result<(), String> {
        if let Some(reason) = channel_transform::refusal(self, spec.id, params, spec.journal) {
            return Err(reason.into());
        }
        if warp_cmds::inline_edit(spec.id, params) {
            return Ok(());
        }
        if spec.id == "select.float" {
            return crate::float_cmds::can_float_target(self, params);
        }
        // Check the plane before dispatch drops a pending selection. The Smart
        // Objects alias must also pass its host check below.
        if matches!(spec.id, "edit.transform.warp" | "layer.smartObjects.warp") && channel_transform::isolated_job(spec.id, params) {
            let st = self.active().ok_or("no document open")?;
            let layer = commands::explicit_layer(self, params).map_err(|e| e.to_string())?.or(st.active_layer);
            channel_transform::check_locks(&st.doc, layer, params).map_err(|e| e.to_string())?;
            if channel_transform::is_color(params) {
                if !layer.and_then(|id| st.doc.layer(id)).is_some_and(|l| matches!(l.content, photocraft_doc::LayerContent::Raster(_))) {
                    return Err("colour transforms require a raster layer".into());
                }
            } else {
                crate::transform_cmds::lone_target(&st.doc, layer, params).map_err(|e| e.to_string())?;
            }
            if spec.id == "edit.transform.warp" {
                return Ok(());
            }
        }
        if (channel_transform::geometric(spec.id) || spec.id == "layer.translate") && channel_cmds::is_channel_target(params) {
            return self.active().map(|_| ()).ok_or_else(|| "no document open".into());
        }
        if let Some(why) = solarize_lab_refusal(self, spec.id, params) {
            return Err(why.into());
        }
        // Likewise ahead of the colour-channel check (#30233).
        if difference_clouds_refused(self, spec.id, params) {
            return Err("not available in Lab mode".into());
        }
        // And the 32-bit refusals of Sharpen Edges, Reduce Noise, Despeckle, Find Edges and Solarize (Last Filter repeating
        // one too): a type layer is not asked to be rasterized for a filter that stays refused.
        if rgb_32_bit_filter_refused(self, spec.id, params) {
            return Err("not available in 32-bit documents".into());
        }
        if let Some(why) = color_channels::refusal(self, spec.id, params) {
            return Err(why);
        }
        if matches!(spec.id, "edit.transform.warp" | "layer.smartObjects.warp") {
            return warp_cmds::one_warp_target(self, spec.id, params);
        }
        // Resolve a named style receiver without changing the active layer; preserve Lock All on effects.
        if commands::layer_style_rejects_background(spec.id) {
            commands::layer_style_allowed_with(self, params)?;
            if spec.id != "layer.layerStyle.blendingOptions" {
                let target = commands::layer_param(self, params).map_err(|e| e.to_string())?;
                crate::layer_style::check_not_lock_all(self, target).map_err(|e| e.to_string())?;
            }
            return Ok(());
        }
        if self.names_existing_layer(spec.id, params) {
            return Ok(());
        }
        if !params.is_null()
            && let Some(r) = channel_cmds::removal_call_enabled(self, spec.id)
        {
            return r;
        }
        if let Some(r) = channel_cmds::merge_call_enabled(self, spec.id, params) {
            return r;
        }
        if let Some(r) = crate::type_dynamic_cmds::enabled_for_layer(self, spec.id, params) {
            return r;
        }
        // Define Custom Shape on a path the call names (`work` or a saved path): the precondition judges that path,
        // not only the implicit one, as the command itself resolves it (CodeRabbit on #16186).
        if spec.id == "edit.defineCustomShape"
            && let Some(named) = params.get("path").and_then(Value::as_str)
        {
            let d = self.active().ok_or("no document open")?;
            return crate::edit_menu_cmds::current_path(&d.doc, d.active_layer, Some(named)).map(|_| ()).ok_or_else(|| "no such path".to_string());
        }
        // A recorded invalid comp index succeeds without an edit, even with no comps.
        // Ordinary Apply and references by id/name retain the command's usual precondition.
        if spec.id == "layerComp.apply"
            && params
                .get("comp")
                .and_then(Value::as_object)
                .is_some_and(|fields| fields.len() == 1 && fields.get("index").is_some_and(|index| index.as_u64().is_some() || index.as_i64().is_some()))
        {
            return self.active().map(|_| ()).ok_or_else(|| "no document open".into());
        }
        // `ifPresent`: with no Background there is nothing to do, which isn't an error.
        if spec.id == "layer.new.layerFromBackground" && params.get("ifPresent").and_then(Value::as_bool) == Some(true) {
            return self.active().map(|_| ()).ok_or_else(|| "no document open".into());
        }
        if spec.id == "layer.smartFilter.deleteFilterMask" && params.get("ifPresent").and_then(Value::as_bool) == Some(true) {
            // Needs only a smart object, but one with a filter mask and Lock All is refused, as the run refuses it.
            return smart_cmds::delete_mask_if_present_enabled(self, params);
        }
        // Older files can still have off-canvas pixels on a lone Background (#7086).
        // Keep explicit Reveal All calls working without scanning pixels to build the menu.
        if spec.id == "image.revealAll" && params.is_object() {
            return self.active().map(|_| ()).ok_or_else(|| "no document open".into());
        }
        // A loaded action's Blending Options step targets the active layer, as the format says; `activeLayer` keeps that
        // with several layers selected, where the menu entry and other calls without `layer` are refused (#30609).
        if spec.id == "layer.smartFilter.blendingOptions"
            && params.get("activeLayer").and_then(Value::as_bool) == Some(true)
            && params.get("layer").is_none_or(Value::is_null)
        {
            return smart_cmds::has_smart_filters(self);
        }
        // Artboard from Group run directly (a script or a recorded action, which pass an object)
        // on a layer that is not a plain group does nothing without an error; the menu, which
        // asks without params, stays greyed (#14560).
        if spec.id == "layer.new.artboardFromGroup" && params.is_object() {
            return self.active().map(|_| ()).ok_or_else(|| "no document open".into());
        }
        // Likewise the commands that clear guides in a document without any (#31240).
        if crate::guide_layout::CLEARING.contains(&spec.id) && params.is_object() && crate::guide_layout::has_guide(self).is_err() {
            return crate::guide_layout::may_clear_nothing(self, spec.id);
        }
        // Recorded Unlink can be repeated on a single, already-unlinked layer.
        // Keep the menu toggle's two-layer requirement when no state is supplied.
        if spec.id == "layer.linkLayers" && params.get("linked").and_then(Value::as_bool) == Some(false) {
            let d = self.active().ok_or_else(|| "no document open".to_string())?;
            return if d.selected_layers().is_empty() { Err("no layer selected".into()) } else { Ok(()) };
        }
        // A call can name its target, which decides whether Paste Into and Paste Outside need a
        // shown active layer; the menu (no params) reads the Channels panel's (#29687).
        if matches!(spec.id, "edit.pasteSpecial.pasteInto" | "edit.pasteSpecial.pasteOutside") {
            return crate::extra_cmds::paste_into_ready(self, params);
        }
        // An explicit `rect` defines a pattern directly without reading the active selection.
        if spec.id == "edit.definePattern" && params.get("rect").and_then(Value::as_array).is_some_and(|a| a.len() == 4) {
            self.active().ok_or_else(|| "no document open".to_string())?;
            return if crate::pattern_cmds::layer_mask_targeted(self) { Err("a layer mask is the target".into()) } else { Ok(()) };
        }
        // Scale Effects naming its layer (a script or agent) is not refused for a
        // multi-selection; only the menu entry and a call without `layer` are (#14993).
        if spec.id == "layer.layerStyle.scaleEffects" && params.get("layer").is_some_and(|l| !l.is_null()) {
            return crate::layer_menu_cmds::has_effects(self);
        }
        // Layer › Smart Filter naming its layer (the Layers panel, a dialog, a script) likewise (#30609).
        if params.get("layer").is_some_and(|l| !l.is_null())
            && let Some(check) = crate::smart_cmds::named_smart_filter_check(self, spec.id, params)
        {
            return check;
        }
        // Merge Down naming its layer (a script or an action) is not refused for the state of the pair; only the menu
        // entry and a call without `layer` are (#27146).
        if spec.id == "layer.mergeDown" && params.get("layer").is_some_and(|l| !l.is_null()) {
            return crate::active_layer_of(self).map(|_| ());
        }
        // Align To = Canvas (#10337 / PR #10358): an explicit `to: "canvas"` aligns one layer to the
        // canvas, so it needs only a document and one selected layer that is not position-locked; the
        // menu (no `to`) keeps the two-layer rule.
        if spec.id.starts_with("layer.align.") && params.get("to").and_then(Value::as_str) == Some("canvas") {
            return crate::layer_multi_cmds::can_align_to_canvas(self);
        }
        if let Some(why) = indexed_filter_refusal(self, spec.id, params) {
            return Err(why.into());
        }
        if let Some(why) = bitmap_mode_refusal(self, spec.id, params) {
            return Err(why.into());
        }
        if let Some(why) = smart_blur_depth_refusal(self, spec.id, params) {
            return Err(why.into());
        }
        if let Some(why) = deinterlace_mode_refusal(self, spec.id, params) {
            return Err(why.into());
        }
        if let Some(why) = filter_mode_refusal(self, spec.id, params) {
            return Err(why.into());
        }
        if let Some(why) = wind_mode_refusal(self, spec.id, params) {
            return Err(why.into());
        }
        if let Some(why) = commands::fill_several_layers_refusal(self, spec.id, params) {
            return Err(why.into());
        }
        // A catalogue request reads no pixels, even if the current layer cannot be filtered.
        if crate::gallery_cmds::is_catalogue_query(spec.id, params) {
            return self.active().map(|_| ()).ok_or_else(|| "no document open".into());
        }
        if let Some(why) = crate::gallery_cmds::mode_refusal(self, spec.id, params) {
            return Err(why);
        }
        // A named layer is converted whatever else is selected; the menu (no params) is greyed
        // with several layers selected (#17306).
        if spec.id == crate::background_cmds::CMD && params.get("layer").is_some_and(|l| !l.is_null()) {
            return crate::background_cmds::can_convert_active(self);
        }
        // An Outline Fill on a new layer paints only that layer, so the target needn't be paintable: a type or Smart
        // Object layer can sit under it. In place, the usual check stands.
        if spec.id == "paint.outlineFill" && params.get("newLayer").and_then(Value::as_bool) == Some(true) {
            return self.active().map(|_| ()).ok_or_else(|| "no document open".into());
        }
        // Select and Mask opened with no selection or layer mask makes its selection with the workspace's tools; OK
        // sends those edits, and they are what the command selects. The parameterless menu entry keeps its rule.
        if spec.id == "select.refineEdge" && makes_selection(params) {
            return crate::smartselect_cmds::select_mask_document(self);
        }
        // A warp that names its layer (an open warp session's commit) runs whatever else is
        // selected; the menu (no params) is greyed with several layers selected.
        if let Some(r) = crate::distort_cmds::named_layer_enabled(spec.id, self, params) {
            return r;
        }
        // Kana and Roman Italics listing their `layers` are judged on those layers, not on the
        // selection the menu reads (#18312).
        if let Some(r) = crate::type_extra_cmds::japanese_feature_enabled_with(spec.id, self, params) {
            return r;
        }
        // Reset Paragraph listing its `layers` is judged on those layers, not on the selection the menu reads (#31471).
        if let Some(r) = crate::type_extra_cmds::reset_paragraph_enabled_with(spec.id, self, params) {
            return r;
        }
        // A type convert command naming its layer is judged on that layer, not on the selection the
        // menu reads (#27881).
        if let Some(r) = crate::type_extra_cmds::named_convert_enabled(spec.id, self, params) {
            return r;
        }
        // Isolate Layers dropping its set (`{"on": false}`) needs a document only: the Layers panel drops a snapshot it
        // no longer lists also while no layer is active; the menu (no params) still needs an active layer (#10882).
        if spec.id == "select.isolateLayers" && params.get("on").and_then(Value::as_bool) == Some(false) {
            return self.active().map(|_| ()).ok_or_else(|| "no document open".into());
        }
        // A named layer takes Paste Shape Attributes whatever else is selected: the check resolves
        // the named layer itself, so an enablement query (no temporary activation) sees the same
        // target as the call; the menu (no params) checks every selected layer (#18487).
        if spec.id == "layer.pasteShapeAttributes" && params.get("layer").is_some_and(|l| !l.is_null()) {
            let target = commands::explicit_layer(self, params).map_err(|e| e.to_string())?;
            return crate::vector_cmds::shape_attributes_paste_refusal(self, target.as_slice());
        }
        // Group Layers naming an existing layer is judged on that layer, as the call runs it (the layer
        // temporarily active), so an enablement query (no temporary activation) agrees with it: naming
        // another layer groups it while only the Background is selected (#27147).
        if spec.id == "layer.groupLayers"
            && params.get("layer").is_some_and(|l| !l.is_null())
            && let Ok(Some(target)) = commands::explicit_layer(self, params)
            && self.active().is_some_and(|d| d.doc.layer(target).is_some())
        {
            return crate::layer_multi_cmds::can_group_named_layer(self, target);
        }
        // A named layer replaces the whole selection, even if it is itself selected (#30852).
        if spec.id == "view.newGuidesFromShape" && params.get("layer").is_some_and(|l| !l.is_null()) {
            return crate::file_cmds::has_shape(self, commands::explicit_layer(self, params).map_err(|e| e.to_string())?);
        }
        // Copy Shape Attributes naming its layer likewise copies that shape layer whatever is active
        // or selected.
        if spec.id == "layer.copyShapeAttributes" && params.get("layer").is_some_and(|l| !l.is_null()) {
            let target = commands::explicit_layer(self, params).map_err(|e| e.to_string())?;
            let d = self.active().ok_or("no document open")?;
            return match target.and_then(|id| d.doc.layer(id)) {
                Some(l) if matches!(l.content, photocraft_doc::LayerContent::Shape(_)) => Ok(()),
                Some(_) => Err("the named layer is not a shape layer".into()),
                None => Err("no such layer".into()),
            };
        }
        // Delete Layer naming its layer is judged on that layer's locks, not on the selection's (#30489).
        if spec.id == "layer.delete" {
            return commands::delete_refusal(self, params);
        }
        if spec.id == "layer.createClippingMask" {
            return crate::cmd::table::model::layer_menu::create_clip_refusal(self, params);
        }
        // Convert to Smart Object (or for Smart Filters) naming its layer is judged on that layer, not on the selection
        // the menu reads (#26177).
        channel_cmds::mask_target_enabled(self, spec.id, params)
            .or_else(|| smart_cmds::explicit_convert_enabled(self, spec.id, params))
            .or_else(|| smart_cmds::explicit_filter_lock_enabled(self, spec.id, params))
            .or_else(|| smart_cmds::explicit_replace_enabled(self, spec.id, params))
            .or_else(|| smart_cmds::explicit_export_enabled(self, spec.id, params))
            .or_else(|| smart_cmds::explicit_filter_edit_enabled(self, spec.id, params))
            .or_else(|| crate::layer_menu_cmds::explicit_mask_from_transparency_enabled(self, spec.id, params))
            .or_else(|| crate::slice_cmds::combine_enabled(self, spec.id, params))
            .or_else(|| crate::slice_cmds::arrange_enabled(self, spec.id, params))
            .unwrap_or_else(|| (spec.enabled)(self))?;
        // After the command's own check, so a layer without pixels keeps its reason (#29608).
        commands::needs_selection_refusal(self, spec.id, params).map_or(Ok(()), |why| Err(why.into()))
    }

    /// Whether `id` is a layer command whose `"layer"` param names an existing layer, so it needs no
    /// active layer (#2457). Matches how `layer_param` resolves the layer when the command runs.
    fn names_existing_layer(&self, id: &str, params: &Value) -> bool {
        ((matches!(id, "layer.hideLayers" | "layer.showLayers" | "layer.renameLayer")
            || (id == "layer.setProps"
                && params.as_object().is_some_and(|o| o.contains_key("visible") && o.keys().all(|k| matches!(k.as_str(), "layer" | "visible" | "coalesce")))))
            && params.get("layer").and_then(Value::as_u64).is_some_and(|l| self.active().is_some_and(|st| st.doc.layer(LayerId(l)).is_some())))
            // A nonempty Rename Layer list resolves its own targets even without a selection.
            || (id == "layer.renameLayer"
                && self.active().is_some()
                && params.get("layers").and_then(Value::as_array).is_some_and(|layers| !layers.is_empty()))
    }

    /// The precondition of a command whose params document `"layer":id` (it acts on that layer),
    /// when `params` name an existing layer of the active document: checked on that layer rather
    /// than on the active one, which stays active (#466). A script, action or agent can then
    /// Replace Contents, Rasterize or Merge Down a layer without selecting it first. `None` for
    /// other commands, or without such a layer; layer styles and New Guides From Shape refuse a
    /// missing one here with [`EngineError::UnknownLayer`].
    pub(crate) fn explicit_layer_enabled(&mut self, spec: &commands::CommandSpec, params: &Value) -> Result<Option<std::result::Result<(), String>>> {
        if !spec.params.contains("\"layer\":id") {
            return Ok(None);
        }
        // An ATN group-end index is a valid no-op only for Select. Let that command validate
        // its other parameters and preserve the current selection.
        if spec.id == "layer.select"
            && let Some(selector @ Value::Object(fields)) = params.get("layer")
            && (fields.contains_key("index") || fields.contains_key("ordinal"))
            && commands::recorded_layer(self, selector)?.is_none()
        {
            return Ok(None);
        }
        let target = match commands::explicit_layer(self, params) {
            Ok(Some(target)) => target,
            Ok(None) => return Ok(None),
            // Read-only queries keep their own parameter-error contract; recorded commands
            // must identify a missing named receiver before checking the active layer.
            Err(_) if !spec.journal => return Ok(None),
            Err(error) => return Err(error),
        };
        let Some(d) = self.active_mut() else { return Ok(None) };
        if d.doc.layer(target).is_none() {
            // New Guides From Shape likewise names the layers there are (#30852).
            if commands::layer_style_rejects_background(spec.id) || spec.id == "view.newGuidesFromShape" {
                return Err(EngineError::UnknownLayer { id: target, known: commands::layer_listing(&d.doc) });
            }
            return Ok(None);
        }
        let active = d.active_layer;
        // Swapping the active layer clears the adjustment icon target; a temporary check puts it back.
        let icon = d.channel_view.adjustment_icon;
        d.set_active_layer(Some(target));
        // The checks see the resolved id: a relative ordinal (`Frwr`, `Bckw`) would otherwise
        // resolve again from the swapped-in active layer and land one layer further.
        let mut resolved = params.clone();
        if let Some(fields) = resolved.as_object_mut() {
            fields.insert("layer".into(), Value::from(target.0));
        }
        let r = self.precondition(spec, &resolved);
        if let Some(d) = self.active_mut() {
            d.set_active_layer(active);
            d.channel_view.adjustment_icon = icon;
        }
        Ok(Some(r))
    }

    /// Apply an undoable edit to the active document.
    pub fn edit<R>(&mut self, label: &str, f: impl FnOnce(&mut Document, &mut Option<LayerId>) -> Result<R>) -> Result<R> {
        self.edit_with(label, true, f)
    }

    /// Lets a playing action that makes one history state take the active document as the one its state starts from,
    /// before a change that adds no history state of its own (such an edit through [`Self::edit_with`] with `record`
    /// off does not). Without one, the action's state would start from the document after that change and its Undo
    /// would leave the change in place. Nothing outside an action; a change that then fails leaves the document as
    /// it was, and the action adds no state for it.
    pub fn begin_unrecorded_action_edit(&mut self) {
        crate::actions_cmds::before_action_edit(self);
    }

    /// Apply a change of layer visibility (and nothing else): a history state when History
    /// Options › Make Layer Visibility Changes Undoable is on (the default, as in Photoshop),
    /// otherwise the document changes without one, so the History panel and Undo skip it.
    pub fn edit_visibility<R>(&mut self, label: &str, f: impl FnOnce(&mut Document, &mut Option<LayerId>) -> Result<R>) -> Result<R> {
        let record = self.visibility_undoable();
        self.edit_with(label, record, f)
    }

    /// History Options › Make Layer Visibility Changes Undoable.
    pub fn visibility_undoable(&self) -> bool {
        self.prefs().history_options.make_layer_visibility_changes_undoable
    }

    /// [`Self::edit`], recording a history state only when `record` is set. An unrecorded change
    /// still marks the document modified and leaves the redo states alone.
    pub fn edit_with<R>(&mut self, label: &str, record: bool, f: impl FnOnce(&mut Document, &mut Option<LayerId>) -> Result<R>) -> Result<R> {
        self.apply_edit(label, record, false, f)
    }

    pub(crate) fn edit_after_calibration<R>(&mut self, label: &str, f: impl FnOnce(&mut Document, &mut Option<LayerId>) -> Result<R>) -> Result<R> {
        self.apply_edit(label, true, true, f)
    }

    pub(crate) fn prepare_edit_document(
        before: &Document,
        doc: &mut Document,
        restrict: Option<color_channels::Restriction>,
        filter_mask_layer: Option<LayerId>,
        ctx: &jobs::JobCtx,
    ) -> Result<()> {
        ctx.check()?;
        if let Some(restrict) = restrict {
            channel_cmds::restrict_to_color(before, doc, restrict.layer, restrict.colors)?;
        }
        if let Some(id) = filter_mask_layer {
            smart_cmds::refresh_after_filter_mask_edit_in(doc, id, ctx)?;
        }
        smart_cmds::mockup::refresh_changed_calibration(before, doc, ctx)?;
        ctx.check()
    }

    fn apply_edit<R>(&mut self, label: &str, record: bool, prepared: bool, f: impl FnOnce(&mut Document, &mut Option<LayerId>) -> Result<R>) -> Result<R> {
        let guarded = channel_transform::locked(self);
        if guarded && !channel_transform::follows_visibility(self) {
            return Err(EngineError::Other(channel_transform::LOCKED.into()));
        }
        if record && !guarded {
            crate::actions_cmds::before_action_edit(self);
        }
        // Every mutation path (linked-file refresh, transform, place) re-renders smart objects
        // through this entry; the requesting session's authority must reach those renders.
        let _authorization = crate::jobs::render_authorization_scope(self.authorize);
        let _document = crate::doc_path::scope(self.active().and_then(|d| d.link_path()).map(std::path::Path::new));
        photocraft_compose::discard_unreadable_pixel_caches();
        let scratch_generation = photocraft_raster::spill::read_error_generation();
        let restrict = self.color_restrict;
        let ctx = self.inline_edit_ctx();
        let filter_mask_layer = self.filter_mask_layer;
        let sampler_map = self.sampler_map.take();
        let symmetry_map = self.symmetry_map.take();
        let canvas_step = self.canvas_step.take();
        let st = self.active_mut().ok_or(EngineError::NoDocument)?;
        let before = st.doc.clone();
        // Only this document's pixels gate its edits: an unreadable tile elsewhere (another
        // open document) does not block it.
        before.scratch_health().map_err(EngineError::Other)?;
        // Selecting layers is not a step, so the state this edit leaves behind targets what was
        // selected just before it (#1356): undoing a stroke keeps the painted layer active.
        let prior = st.layer_target();
        let previous_active_layer = st.active_layer;
        let mut doc = (*before).clone();
        let mut active = st.active_layer;
        let r = f(&mut doc, &mut active)?;
        // Without an artboard there is no shown position to keep, so the first one made later counts from the
        // canvas corner: growth with no board (Auto-Align Layers) or deleting the last one leaves no shift (#31362).
        if !doc.has_artboards() {
            doc.artboard_origin = [0, 0];
        }
        if !prepared {
            Self::prepare_edit_document(&before, &mut doc, restrict, filter_mask_layer, &ctx)?;
        }
        if let Err(error) = photocraft_raster::spill::check_since(scratch_generation).and_then(|()| before.scratch_health()).and_then(|()| doc.scratch_health())
        {
            st.set_active_layer(previous_active_layer);
            return Err(EngineError::Other(error));
        }
        ctx.check()?;
        // A live mask box admits only visibility edits. A refused edit must not
        // open a history boundary or change the layer that owns the box.
        let st = if guarded {
            if active != previous_active_layer || !channel_transform::visibility_only(&before, &doc) {
                return Err(EngineError::Other(channel_transform::LOCKED.into()));
            }
            if record {
                crate::actions_cmds::before_action_edit(self);
            }
            self.active_mut().ok_or(EngineError::NoDocument)?
        } else {
            st
        };
        // An edit without a canvas step can still resize the canvas; its map holds the shift (Auto-Align).
        let shift = symmetry_map.filter(|a| doc.size != before.size && a.m[..4] == [1.0, 0.0, 0.0, 1.0]).map_or((0, 0), |a| (a.m[4] as i32, a.m[5] as i32));
        st.before.note(&mut doc, canvas_step, shift);
        // The view the document had before another colour mode replaced its channels (#29067).
        let view_before_mode = (doc.mode != before.mode).then(|| st.channel_view.clone());
        *st.doc_mut() = Arc::new(doc);
        st.set_active_layer(active);
        if view_before_mode.is_some() {
            let after = channel_cmds::color_count(&st.doc);
            st.channel_view.change_mode(channel_cmds::color_count(&before), after);
        }
        crate::select_extra_cmds::isolate_new_layers(st, &before);
        fix_selection(st);
        channel_cmds::fix_view(st);
        // A canvas-size change (crop, Canvas Size, Image Size, rotation) moves the Color Sampler
        // points with their pixels and drops the ones that land outside the new canvas. The step
        // keeps both lists, for Undo and Redo. A mapped edit (the four above) gives the exact map; any other
        // size change falls back to dropping whatever is now outside.
        let mut samplers_removed = 0;
        let (samplers_before, sampler_ids_before) = (st.color_samplers.clone(), st.sampler_ids());
        // The points sit on pixel centres (#11725), so they follow the geometry map, the one the
        // symmetry gets: `sampler_map` is that map shifted for pixel indices (a flip or rotation).
        if let Some(a) = sampler_map.and(symmetry_map) {
            let bounds = st.doc.bounds();
            samplers_removed = st.retain_samplers(|p| {
                let q = a.apply(photocraft_geom::Point::new(p[0], p[1]));
                *p = [q.x, q.y];
                bounds.contains(q.x.floor() as i32, q.y.floor() as i32)
            });
        } else if st.doc.size != before.size {
            let bounds = st.doc.bounds();
            samplers_removed = st.retain_samplers(|p| bounds.contains(p[0].floor() as i32, p[1].floor() as i32));
        }
        // The painting symmetry stays on its pixels too (Photoshop keeps it as a path).
        let symmetry_before = st.symmetry.clone();
        if let Some(a) = symmetry_map {
            st.symmetry = st.symmetry.take().and_then(|sym| sym.transform(&a));
            st.last_symmetry = st.last_symmetry.take().and_then(|sym| sym.transform(&a));
            crate::symmetry_cmds::redraw_bound_path(st);
        }
        // The pixels the edit can have changed, as its undo would report them: nothing for a
        // selection, guides or a layer's name (a new lasso selection used to recomposite a large
        // document, seconds on the CPU path, #1773), a new or deleted layer's bounds (a
        // duplicate or a paste), and everything when that can't be bounded. A command may still
        // report its own, tighter damage after this.
        let damage = crate::damage::step_damage(&before, &st.doc);
        let keep_clean = st.keeps_clean(&before);
        #[cfg(any(test, debug_assertions))]
        let hint_before = before.clone();
        let key = self.coalesce_request.clone();
        let fold = self.typed_layer;
        let st = self.active_mut().ok_or(EngineError::NoDocument)?;
        let layers = st.layer_target();
        let from = st.history.row_id(st.history.past_len());
        st.edit_from = from;
        let can_coalesce = st.history.can_undo() || st.history.recorded_before().is_some();
        if record {
            let coalesced = key.is_some() && st.coalesce == key && can_coalesce;
            let limit = st.history.max_states;
            st.type_steps.note(key.as_deref(), coalesced, &before, fold, limit);
        }
        if !record {
            // Nothing to coalesce with: the next recorded step starts a state of its own.
            st.coalesce = None;
        } else if key.is_none() || st.coalesce != key || !can_coalesce {
            st.history.set_current_layers(prior);
            st.history.record(label, before.clone(), layers);
            let changes = visibility_changes(&before, &st.doc);
            st.history.add_current_visibility(&changes);
            st.trim_history();
            st.coalesce = key;
        } else {
            st.history.set_current_layers(layers);
            let changes = visibility_changes(&before, &st.doc);
            st.history.add_current_visibility(&changes);
            // Rasterizing for a filter is part of the filter's step, which takes its name once it has landed (#30213).
            if key.as_deref().is_some_and(|key| key.starts_with(crate::filters::one_step::KEY)) {
                st.history.set_current_label(label);
            }
            st.coalesce = key;
        }
        let mode_changed = view_before_mode.is_some();
        // Multichannel's channels are document channels, whose indices its own commands follow.
        let multichannel = [before.mode, st.doc.mode].contains(&photocraft_color::ColorMode::Multichannel);
        if record
            && !multichannel
            && let (Some(view), Some(from)) = (view_before_mode, from)
        {
            let redo = channel_cmds::RedoView::ChangeMode { before: channel_cmds::color_count(&before), after: channel_cmds::color_count(&st.doc) };
            channel_cmds::keep_step_view(st, from, Some(view), Some(redo));
        }
        st.note_dropped_samplers(&samplers_before, &sampler_ids_before);
        // The state the edit made keeps the symmetry in force, so Undo puts back one it moved and
        // Redo moves it again. An unrecorded edit that moved it leaves it on the current state.
        if record || symmetry_before != st.symmetry {
            crate::symmetry_cmds::state_made(st, from, symmetry_before);
        }
        st.bump_revision(keep_clean);
        st.last_damage = damage;
        st.record_damage();
        self.samplers_removed += samplers_removed;
        if mode_changed {
            crate::action_history::note_mode_step(self);
        }
        // An `Arc` clone (history keeps the same document); dropped when the command ends.
        #[cfg(any(test, debug_assertions))]
        {
            self.hint_before = Some(hint_before);
        }
        if damage.is_none_or(|d| !d.is_empty()) {
            for edited in &crate::registry::hooks().pixels_edited {
                edited(self);
            }
        }
        Ok(r)
    }

    /// A command's own rect for the pixels its latest [`Session::edit`] changed: sub-tile precise
    /// for a brush dab, where the edit's own damage ([`crate::layer_multi_cmds::step_damage`]) has tile
    /// precision. The redraw area becomes the intersection of the two, so a hint can only narrow
    /// it (or bound a change `step_damage` can't). The hint is first grown as `step_damage` grows
    /// a change (by a mask's feather and by effects, `grow_hint`), so the intersection keeps a
    /// dab's soft ring and shadow. In debug and test builds, a hint that misses a tile the edit
    /// changed is counted in [`Session::damage_misses`] and logged; it never panics.
    pub fn hint_damage(&mut self, rect: photocraft_geom::Rect) {
        #[cfg(any(test, debug_assertions))]
        if let Some(before) = self.hint_before.take()
            && let Some(st) = self.active()
            && st.doc.id == before.id
        {
            let misses = crate::damage::hint_misses(&before, &st.doc, rect);
            if misses > 0 {
                let step = st.history.undo_label().unwrap_or("?");
                eprintln!("warning: `{step}` hinted damage {rect:?} that misses {misses} changed tile(s); the canvas may not redraw them");
                self.damage_misses += misses;
            }
        }
        let Some(st) = self.active_mut() else { return };
        let rect = crate::damage::grow_hint(&st.doc, rect);
        st.last_damage = Some(st.last_damage.map_or(rect, |d| d.intersect(&rect)));
        st.record_damage();
    }
}

/// Whether `params` (a `select.refineEdge` call) carry a Select and Mask workspace edit that draws a selection: Quick
/// Selection, Brush, Lasso, Object Selection, Select Subject or Invert (of nothing: the whole canvas). Clear makes none.
fn makes_selection(params: &Value) -> bool {
    params.get("edits").and_then(Value::as_array).is_some_and(|edits| {
        edits.iter().any(|e| matches!(e.get("tool").and_then(Value::as_str), Some("quick" | "brush" | "lasso" | "object" | "subject" | "invert")))
    })
}

/// Limit new Smart Blur edits on layer pixels. Masks and alpha channels keep their own targets.
fn smart_blur_depth_refusal(s: &Session, id: &str, params: &Value) -> Option<&'static str> {
    use photocraft_color::SampleType;
    const SMART: &str = "filter.blur.smartBlur";
    if !matches!(id, SMART | "filter.lastFilter") {
        return None;
    }
    // Last Filter runs as the filter it repeats, so judge the target that filter gets (a shown filter
    // mask is the target of Smart Blur but not of Last Filter itself).
    let (filter, run_params) = match crate::filters::repeat_last_filter(s, id, params) {
        Some((filter, p)) => {
            let p = channel_cmds::inject_target(s, &filter, p);
            (filter, p)
        }
        None if id == SMART => (id.to_string(), channel_cmds::inject_target(s, id, params.clone())),
        None => return None,
    };
    if filter != SMART || channel_cmds::target_of(&run_params) != channel_cmds::Target::Pixels {
        return None;
    }
    match s.active()?.doc.depth {
        SampleType::U8 => None,
        SampleType::U16 => Some("not available in 16-bit documents"),
        SampleType::F32 => Some("not available in 32-bit documents"),
    }
}

/// Last Filter repeats on the current target. Only RGB pixels have the measured depth restriction (#30251).
fn sharpen_edges_refused(s: &Session, id: &str, params: &Value) -> bool {
    rgb_32_bit_refused(s, id, params, "filter.sharpen.sharpenEdges")
}

/// Reduce Noise is greyed in RGB 32-bit documents like Sharpen Edges; a grayscale target stays filterable (#31762).
fn reduce_noise_refused(s: &Session, id: &str, params: &Value) -> bool {
    rgb_32_bit_refused(s, id, params, "filter.noise.reduceNoise")
}

/// `filter` (or Last Filter about to repeat it) on RGB pixels of a 32-bit document.
fn rgb_32_bit_refused(s: &Session, id: &str, params: &Value, filter: &str) -> bool {
    if !(id == filter || id == "filter.lastFilter")
        || !s.active().is_some_and(|st| st.doc.mode == photocraft_color::ColorMode::Rgb && st.doc.depth == photocraft_color::SampleType::F32)
    {
        return false;
    }
    if id == filter {
        return channel_cmds::gray_target(params).is_none();
    }
    // A repeat is redirected before dispatch, so resolve the target as the repeated filter does.
    crate::filters::repeat_last_filter(s, id, params)
        .is_some_and(|(last, p)| last == filter && channel_cmds::gray_target(&channel_cmds::inject_target(s, filter, p)).is_none())
}

/// The image of an Indexed Color document takes no filter: the whole Filter menu is greyed there
/// (#27244). An alpha channel or the Quick Mask, which hold no palette colours, still take the
/// filters that draw into the targeted channel, and catalogue queries answer. The filters that
/// act on the image layer whatever is targeted (the Render filters Flame, Picture Frame and Tree,
/// `render_cmds::draw`; Convert for Smart Filters, which wraps the layer; Vanishing Point) ignore
/// a channel target, so it is no exception for them.
fn indexed_filter_refusal(s: &Session, id: &str, params: &Value) -> Option<&'static str> {
    let lists = id.ends_with(".list") || (id == "filter.filterGallery" && params.get("list").and_then(Value::as_bool) == Some(true));
    let draws_into_channel = channel_cmds::is_channel_target(params)
        && !matches!(
            id,
            "filter.render.flame" | "filter.render.pictureFrame" | "filter.render.tree" | "filter.convertForSmartFilters" | "filter.vanishingPoint"
        );
    (id.starts_with("filter.") && !lists && !draws_into_channel && s.active().is_some_and(|st| st.doc.mode == photocraft_color::ColorMode::Indexed))
        .then_some("not available in Indexed Color mode")
}

/// A Bitmap document holds only black and white, so Photoshop greys out its filters and its
/// Image › Adjustments, all but Invert (#10484), filter plug-ins included (`plugin.run`; the
/// other `plugin.*` commands manage plug-ins). Catalogue queries still answer.
fn bitmap_mode_refusal(s: &Session, id: &str, params: &Value) -> Option<&'static str> {
    let edits = (id.starts_with("filter.") || id.starts_with("image.adjustments.") || id == "plugin.run")
        && id != "image.adjustments.invert"
        && !id.ends_with(".list")
        // Only the Filter Gallery answers `{"list": true}` with its catalogue; other commands ignore it.
        && !(id == "filter.filterGallery" && params.get("list").and_then(Value::as_bool) == Some(true));
    (edits && s.active().is_some_and(|st| st.doc.mode == photocraft_color::ColorMode::Bitmap)).then_some(match id {
        "image.adjustments.colorBalance" => r#"The command "Color Balance" is not currently available."#,
        _ => "not available in Bitmap mode",
    })
}

/// CMYK and Indexed Color documents refuse De-Interlace on a layer's pixels, also when Last Filter
/// would repeat it (#28024). A targeted mask, alpha channel or Quick Mask still takes it.
fn deinterlace_mode_refusal(s: &Session, id: &str, params: &Value) -> Option<&'static str> {
    let repeated = crate::filters::repeat_last_filter(s, id, params);
    let (id, params) = repeated.as_ref().map_or((id, params), |(id, params)| (id.as_str(), params));
    if id != "filter.video.deInterlace" {
        return None;
    }
    let why = match s.active()?.doc.mode {
        photocraft_color::ColorMode::Cmyk => "not available in CMYK Color mode",
        photocraft_color::ColorMode::Indexed => "not available in Indexed Color mode",
        _ => return None,
    };
    let target = channel_cmds::target_of(&channel_cmds::inject_target(s, id, params.clone()));
    (target == channel_cmds::Target::Pixels).then_some(why)
}

/// Difference Clouds is not available in a Lab document, nor is a Last Filter that would repeat it (#30233). A targeted
/// mask, alpha channel or Quick Mask keeps taking it: the reference was not measured there.
fn difference_clouds_refused(s: &Session, id: &str, params: &Value) -> bool {
    const DIFFERENCE_CLOUDS: &str = "filter.render.differenceClouds";
    if !matches!(id, DIFFERENCE_CLOUDS | "filter.lastFilter") || !s.active().is_some_and(|st| st.doc.mode == photocraft_color::ColorMode::Lab) {
        return false;
    }
    if id == DIFFERENCE_CLOUDS {
        return channel_cmds::gray_target(params).is_none();
    }
    // A repeat is redirected before dispatch, so resolve the target as the repeated filter does: a shown filter mask
    // is followed by Difference Clouds but not by Last Filter.
    crate::filters::repeat_last_filter(s, id, params)
        .is_some_and(|(filter, p)| filter == DIFFERENCE_CLOUDS && channel_cmds::gray_target(&channel_cmds::inject_target(s, DIFFERENCE_CLOUDS, p)).is_none())
}

/// The documents the reference application does not offer `filter` for: the colour modes, and the bit depths of RGB
/// documents. A mode or depth that was not measured is not listed, and the filter runs there as before. Indexed Color takes
/// no filter at all ([`indexed_filter_refusal`]).
fn modes_without(filter: &str) -> (&'static [ColorMode], &'static [SampleType]) {
    use ColorMode::{Cmyk, Grayscale, Lab};
    match filter {
        "filter.noise.dustAndScratches" | "filter.noise.median" => (&[], &[SampleType::F32]),
        "filter.other.hsbHsl" => (&[Grayscale, Cmyk, Lab], &[SampleType::F32]),
        "filter.render.lensFlare" | "filter.stylize.oilPaint" | "filter.video.ntscColors" => (&[Grayscale, Cmyk, Lab], &[]),
        "filter.stylize.extrude" => (&[Lab], &[SampleType::U16, SampleType::F32]),
        // Tiles in RGB 16 and 32 bit (#32177).
        "filter.stylize.tiles" => (&[], &[SampleType::U16, SampleType::F32]),
        _ => (&[], &[]),
    }
}

/// Refuses a filter on a layer's pixels in the documents of [`modes_without`], also when Last Filter would repeat it. A
/// targeted mask, alpha channel or Quick Mask still takes it, and a smart filter such a document has already still renders.
fn filter_mode_refusal(s: &Session, id: &str, params: &Value) -> Option<&'static str> {
    let repeated = crate::filters::repeat_last_filter(s, id, params);
    let (id, params) = repeated.as_ref().map_or((id, params), |(id, params)| (id.as_str(), params));
    let (modes, depths) = modes_without(id);
    if modes.is_empty() && depths.is_empty() {
        return None;
    }
    let doc = &s.active()?.doc;
    let why = match doc.mode {
        ColorMode::Rgb if !depths.contains(&doc.depth) => return None,
        ColorMode::Rgb if doc.depth == SampleType::F32 => "not available in 32-bit documents",
        ColorMode::Rgb => "not available in 16-bit documents",
        mode if !modes.contains(&mode) => return None,
        ColorMode::Grayscale => "not available in Grayscale mode",
        ColorMode::Cmyk => "not available in CMYK mode",
        _ => "not available in Lab mode",
    };
    let target = channel_cmds::target_of(&channel_cmds::inject_target(s, id, params.clone()));
    (target == channel_cmds::Target::Pixels).then_some(why)
}

/// Solarize on a Lab document's colour channels, and Last Filter about to repeat it there: refused as in the reference
/// (#30264), which would otherwise fold a and b at their middle and shift the colours. A targeted mask, alpha channel or
/// Quick Mask is filtered as today. Last Filter is judged on the target Solarize gets when it repeats: a shown filter
/// mask is Solarize's target, but not one Last Filter itself is given.
fn solarize_lab_refusal(s: &Session, id: &str, params: &Value) -> Option<&'static str> {
    const SOLARIZE: &str = "filter.stylize.solarize";
    let lab = s.active().is_some_and(|st| st.doc.mode == photocraft_color::ColorMode::Lab);
    let repeats = || crate::filters::last_filter(s).is_some_and(|(last, _)| last == SOLARIZE);
    let pixels = || channel_cmds::target_of(&channel_cmds::inject_target(s, SOLARIZE, params.clone())) == channel_cmds::Target::Pixels;
    (lab && (id == SOLARIZE || (id == "filter.lastFilter" && repeats())) && pixels()).then_some("not available in Lab mode")
}

/// Despeckle, or a Last Filter that would repeat it, on the RGB pixels of a 32-bit document. A repeat uses the current
/// target too. Grayscale targets and rendering of previously stored smart filters stay independent of the RGB restriction
/// (#30194).
fn despeckle_32_bit_refused(s: &Session, id: &str, params: &Value) -> bool {
    const DESPECKLE: &str = "filter.noise.despeckle";
    matches!(id, DESPECKLE | "filter.lastFilter")
        && s.active().is_some_and(|st| st.doc.mode == photocraft_color::ColorMode::Rgb && st.doc.depth == photocraft_color::SampleType::F32)
        && channel_cmds::gray_target(params).is_none()
        && (id == DESPECKLE || crate::filters::last_filter(s).is_some_and(|(last, _)| last == DESPECKLE))
}

/// The filters refused on the RGB pixels of a 32-bit document, asked before the colour-channel refusal so that the reason
/// given is the one that rasterizing cannot fix.
fn rgb_32_bit_filter_refused(s: &Session, id: &str, params: &Value) -> bool {
    sharpen_edges_refused(s, id, params)
        || reduce_noise_refused(s, id, params)
        || despeckle_32_bit_refused(s, id, params)
        || stylize_32_bit_refused(s, id, params)
}

/// Find Edges and Solarize (or Last Filter repeating one) on the RGB pixels of a 32-bit document (#30263); Facet,
/// Fragment and the other filters, Grayscale and a targeted gray channel are not refused.
fn stylize_32_bit_refused(s: &Session, id: &str, params: &Value) -> bool {
    ["filter.stylize.findEdges", "filter.stylize.solarize"].iter().any(|filter| rgb_32_bit_refused(s, id, params, filter))
}

/// Wind is not available in 16-bit or 32-bit RGB documents (#32466; Indexed Color and Bitmap are
/// refused above). A targeted layer mask, smart filter mask, alpha channel or Quick Mask is not
/// measured in the reference application and keeps its previous behaviour.
fn wind_mode_refusal(s: &Session, id: &str, params: &Value) -> Option<&'static str> {
    const WIND: &str = "filter.stylize.wind";
    let is_wind = id == WIND || (id == "filter.lastFilter" && crate::filters::last_filter(s).is_some_and(|(last, _)| last == WIND));
    if !is_wind {
        return None;
    }
    // Last Filter runs as Wind, which takes a shown smart filter mask although Last Filter's own
    // target does not: judge the target the run takes.
    if channel_cmds::gray_target(&channel_cmds::inject_target(s, WIND, params.clone())).is_some() {
        return None;
    }
    let doc = &s.active()?.doc;
    if doc.mode != photocraft_color::ColorMode::Rgb {
        return None;
    }
    match doc.depth {
        photocraft_color::SampleType::U16 => Some("not available in 16-bit RGB documents"),
        photocraft_color::SampleType::F32 => Some("not available in 32-bit RGB documents"),
        photocraft_color::SampleType::U8 => None,
    }
}

#[cfg(test)]
mod bitmap_mode_tests {
    use serde_json::json;

    const COLOR_BALANCE: &str = "image.adjustments.colorBalance";
    const COLOR_BALANCE_ALERT: &str = r#"The command "Color Balance" is not currently available."#;

    /// #10484: Photoshop 2025 on a Bitmap document refuses Gaussian Blur, Add Noise, Levels and
    /// Brightness/Contrast, and runs Invert. They all ran.
    #[test]
    fn bitmap_documents_refuse_filters_and_adjustments_but_invert() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 16, "height": 16, "mode": "grayscale"})).unwrap();
        s.edit("mode", |doc, _| {
            doc.mode = photocraft_color::ColorMode::Bitmap;
            Ok(())
        })
        .unwrap();
        for id in ["filter.blur.gaussianBlur", "filter.noise.addNoise", "image.adjustments.levels", "image.adjustments.brightnessContrast"] {
            assert!(!s.is_enabled(id), "{id} is greyed out");
            let e = s.execute(id, json!({})).unwrap_err().to_string();
            assert!(e.contains("Bitmap mode"), "{id}: {e}");
        }
        assert!(s.is_enabled("image.adjustments.invert"));
        s.execute("image.adjustments.invert", json!({})).unwrap();
        assert!(s.execute("filter.filterGallery", json!({"list": true})).is_ok(), "a catalogue query still answers");
        // Grayscale again: the filters are back.
        s.edit("mode", |doc, _| {
            doc.mode = photocraft_color::ColorMode::Grayscale;
            Ok(())
        })
        .unwrap();
        assert!(s.is_enabled("filter.blur.gaussianBlur"));
    }

    #[test]
    fn bitmap_color_balance_reports_its_alert_without_editing() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 16, "height": 16, "mode": "grayscale", "background": "white"})).unwrap();
        s.execute("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
        let before = s.active().unwrap();
        let document = before.doc.clone();
        let steps = before.history.past_len();

        assert!(!s.is_enabled(COLOR_BALANCE));
        assert_eq!(s.disabled_reason(COLOR_BALANCE).as_deref(), Some(COLOR_BALANCE_ALERT));
        let err = s.execute(COLOR_BALANCE, json!({})).unwrap_err();
        assert_eq!(err, crate::EngineError::Disabled(COLOR_BALANCE.into(), COLOR_BALANCE_ALERT.into()));

        let after = s.active().unwrap();
        assert!(std::sync::Arc::ptr_eq(&document, &after.doc));
        assert_eq!(after.history.past_len(), steps);
        assert_eq!(s.disabled_reason("image.adjustments.levels").as_deref(), Some("not available in Bitmap mode"));
    }

    /// `{"list": true}` answers a catalogue only where the command has one (the Filter Gallery);
    /// HDR Toning ignored it and edited the Bitmap document.
    #[test]
    fn bitmap_documents_refuse_a_list_param_on_commands_without_a_catalogue() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 16, "height": 16, "mode": "grayscale", "background": "white"})).unwrap();
        s.execute("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
        let steps = s.active().unwrap().history.past_len();
        let list = json!({"list": true});
        for spec in crate::commands::command_specs() {
            let id = spec.id;
            let edits = (id.starts_with("filter.") || id.starts_with("image.adjustments."))
                && !matches!(id, "image.adjustments.invert" | "filter.filterGallery")
                && !id.ends_with(".list");
            if edits {
                let why = s.disabled_reason_with(id, &list);
                if id == COLOR_BALANCE {
                    assert_eq!(why.as_deref(), Some(COLOR_BALANCE_ALERT), "{id} with {{\"list\": true}}");
                } else {
                    assert!(why.as_deref().is_some_and(|w| w.contains("Bitmap mode")), "{id} with {{\"list\": true}}: {why:?}");
                }
            }
        }
        let e = s.execute("image.adjustments.hdrToning", json!({"list": true, "exposure": 1})).unwrap_err().to_string();
        assert!(e.contains("unknown parameter `list`"), "{e}");
        let e = s.execute("image.adjustments.hdrToning", json!({"exposure": 1})).unwrap_err().to_string();
        assert!(e.contains("Bitmap mode"), "{e}");
        assert_eq!(s.active().unwrap().history.past_len(), steps, "no edit");
        assert!(s.execute("filter.filterGallery", list).unwrap()["filters"].is_array(), "the gallery catalogue still answers");
        assert!(s.execute("image.adjustments.colorLookup.list", json!({})).is_ok());
    }
}

#[cfg(test)]
#[path = "../box_blur_indexed_tests.rs"]
mod box_blur_indexed_tests;
