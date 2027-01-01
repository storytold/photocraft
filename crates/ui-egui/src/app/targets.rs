use super::{PhotocraftApp, Value, mask_thumbs_ui};

#[cfg(test)]
#[path = "add_mask_redo_target_tests.rs"]
mod add_mask_redo_target_tests;
#[cfg(test)]
#[path = "quick_mask_undo_mask_target_tests.rs"]
mod quick_mask_undo_mask_target_tests;

/// The paste commands, which write into a targeted mask instead of making a layer (#1035).
const PASTE_IDS: [&str; 4] = ["edit.paste", "edit.pasteSpecial.pasteInPlace", "edit.pasteSpecial.pasteInto", "edit.pasteSpecial.pasteOutside"];

/// The active layer is an adjustment layer. It has no pixels, so painting and filling it edit its
/// mask even when its icon thumbnail, not the mask, is the Layers panel's target, as in
/// Photoshop (#4298).
pub(crate) fn adjustment_layer_active(st: &photocraft_engine::DocState) -> bool {
    st.active_layer.and_then(|id| st.doc.layer(id)).is_some_and(|l| matches!(l.content, photocraft_doc::LayerContent::Adjustment(_)))
}

/// The active layer is a fill layer (Solid Color, Gradient or Pattern). It has no pixels to paste into.
fn fill_layer_active(st: &photocraft_engine::DocState) -> bool {
    st.active_layer.and_then(|id| st.doc.layer(id)).is_some_and(|l| matches!(l.content, photocraft_doc::LayerContent::Fill(_)))
}

/// The Mixer Brush refuses an adjustment layer's content instead of painting the mask it falls back to (#17750):
/// measured on an Invert adjustment layer with a mask. Other adjustment kinds, and a layer with no mask, keep their
/// behaviour (not measured).
pub(crate) fn mixer_refuses_adjustment_content(st: &photocraft_engine::DocState) -> bool {
    st.active_layer.and_then(|id| st.doc.layer(id)).is_some_and(mixer_refuses_layer)
}

pub(crate) fn mixer_refuses_layer(l: &photocraft_doc::Layer) -> bool {
    l.mask.is_some() && matches!(l.content, photocraft_doc::LayerContent::Adjustment(photocraft_doc::Adjustment::Invert))
}

impl PhotocraftApp {
    /// The layer that is active before command `id` runs, when `id` is a paste; for
    /// [`Self::target_pasted_layer`].
    pub(crate) fn active_layer_before_paste(&self, id: &str) -> Option<Option<photocraft_doc::LayerId>> {
        PASTE_IDS.contains(&id).then(|| self.session.active().and_then(|st| st.active_layer))
    }

    /// A paste that made a layer targets that layer's pixels: the mask target belonged to the layer
    /// that was active, and Paste Into / Outside and a copied layer bring a mask of their own. A
    /// paste into a mask or channel keeps its layer active, so its target stays. The engine takes the Channels panel's
    /// target off a mask itself when whole layers are pasted.
    pub(crate) fn target_pasted_layer<E>(&mut self, before: Option<Option<photocraft_doc::LayerId>>, result: &Result<Value, E>) {
        let (Some(before), Ok(reply)) = (before, result) else { return };
        let Some(active) = self.session.active().and_then(|st| st.active_layer) else { return };
        if Some(active) != before && reply.get("layer").and_then(Value::as_u64) == Some(active.0) {
            self.ui.mask_target = false;
            self.ui.vector_mask_target = false;
            self.ui.filter_mask_target = None;
        }
    }

    /// A filter mask just added to the active layer becomes the edit target (#30607). A background job gets here when
    /// its edit lands: until then the reply names no layer. A colour or alpha channel targeted before gives way to it.
    pub(crate) fn target_added_filter_mask(&mut self, command: &str, reply: &Value) {
        use photocraft_engine::channel_cmds::{ChannelTarget, target_composite};
        let Some(st) = self.session.active() else { return };
        let Some(active) = st.active_layer else { return };
        if command != "layer.smartFilter.addFilterMask" || reply.get("layer").and_then(Value::as_u64) != Some(active.0) {
            return;
        }
        if matches!(st.channel_view.target, ChannelTarget::Color(_) | ChannelTarget::Alpha(_)) {
            target_composite(&mut self.session);
        }
        self.select_filter_mask_target(Some(active.0));
    }

    /// The visible Quick Mask's document-space frame, using the live channel rather than the
    /// selection that was transferred into it on entry. Entered without a selection, the channel
    /// reads empty in Selected Areas mode until it is painted, and the frame is then the canvas;
    /// once painted, it is the channel's content in either mode (#23809).
    pub(crate) fn quick_mask_transform_bounds(&self) -> Option<photocraft_geom::Rect> {
        let st = self.session.active()?;
        if st.channel_view.quick_mask_hidden || !st.channel_view.quick_mask_targeted(&st.doc) {
            return None;
        }
        let mask = st.doc.quick_mask.as_ref()?;
        let content = photocraft_compose::bounds::content_bounds(&mask.surface);
        let unselected_start = st.doc.quick_mask_unselected && mask.indicates == photocraft_doc::ColorIndicates::SelectedAreas && content.is_empty();
        let bounds = if unselected_start { st.doc.bounds() } else { content };
        (!bounds.is_empty()).then_some(bounds)
    }

    /// `params` aimed at the active layer's mask (`"target":"mask"`) when the Layers panel targets
    /// it and command `id` edits the target (adjustments, filters, fills) without naming one:
    /// ⌘I then inverts the mask, as in Photoshop (#780). A targeted alpha channel or Quick Mask
    /// mode wins, as the engine routes those itself. Edit › Cut and Clear also get their `"wholeLayer"` here.
    pub fn with_mask_target(&self, id: &str, params: Value) -> Value {
        if (id.starts_with("edit.transform") && (params.get("layer").is_some_and(|v| !v.is_null()) || params.get("layers").is_some_and(|v| !v.is_null())))
            || (id == "select.float" && self.session.active().and_then(photocraft_engine::float_cmds::floating).is_some())
            || !photocraft_engine::channel_cmds::follows_target(id)
            || params.get("target").is_some()
        {
            return params;
        }
        // Paste on an adjustment layer makes a new layer above it: a new adjustment layer targets its mask, and
        // ⌘V there wrote the pasted picture into that mask (#9863). A shown mask (⌥-click) or one targeted in the
        // Channels panel still takes copied pixels, as the engine routes those itself (#1035).
        // A fill layer has no pixels either, and a new one targets its mask the same way.
        if PASTE_IDS.contains(&id) && self.session.active().is_some_and(|st| adjustment_layer_active(st) || fill_layer_active(st)) {
            return params;
        }
        // The panel's mask target is the active layer's: Rotate/Flip on a named layer turns that
        // layer, as the engine's admission keeps it (`channel_cmds::inject_target`).
        if photocraft_engine::channel_cmds::follows_vector_mask_target(id) && !matches!(params.get("layer"), None | Some(Value::Null)) {
            return params;
        }
        // A Magic Eraser call that names another layer erases that one, as the engine's admission has it (#34062).
        if id == "paint.magicEraser" && photocraft_engine::cmd::layer_param(&self.session, &params).ok() != self.session.active().and_then(|st| st.active_layer)
        {
            return params;
        }
        // A filter mask is painted, filled and filtered in place; it doesn't float or move, and
        // Edit › Transform, Apply Image and the dialog filters act on the smart object.
        // The Mixer Brush on measured adjustment content takes the mask only when it is targeted, not by a fallback.
        // The layer the command addresses (a script's `layer` param, else the active one), and not with a vector mask targeted.
        let mixer_content = id == "paint.mixerBrush"
            && !self.vector_mask_targeted()
            && self.session.active().is_some_and(|st| {
                photocraft_engine::cmd::layer_param(&self.session, &params).ok().and_then(|l| st.doc.layer(l)).is_some_and(mixer_refuses_layer)
            });
        // With a selection, a Move drag of an adjustment layer whose own icon is targeted moves the layer itself: only a
        // targeted mask gives up its selected part, and an unlinked mask stays where it is (#27066).
        let layer_itself = matches!(id, "paint.backgroundEraser" | "select.float")
            || id == "layer.translate" && self.session.active().is_some_and(|st| st.doc.selection.is_some());
        let target = if self.filter_mask_targeted() && photocraft_engine::channel_cmds::follows_filter_mask(id) {
            "filterMask"
        } else if self.vector_mask_targeted() && photocraft_engine::channel_cmds::follows_vector_mask_target(id) {
            // The Layers panel targets a vector mask: the Rotate/Flip presets turn its path
            // alone, whether it is linked or not (#12283).
            "vectorMask"
        } else if id == "paint.remove" && photocraft_engine::channel_cmds::remove_fills_pixels(&self.session, &params) {
            // The Remove tool leaves a pixel layer's selected mask alone (#32972).
            return params;
        } else if photocraft_engine::channel_cmds::whole_layers_pass_mask(&self.session, id) && self.layer_mask_targeted_with_fallbacks(true, false) {
            // Copy and Paste of whole layers leave the targeted mask alone (#22344). A mask that is only the picture
            // because every colour channel is off is shown, not targeted: it keeps taking the copy and the paste.
            return params;
        } else if self.layer_mask_targeted_with_fallbacks(!layer_itself && !mixer_content, !mixer_content) {
            "mask"
        } else {
            return self.with_whole_layer(id, params);
        };
        match params {
            Value::Object(mut m) => {
                m.insert("target".into(), Value::from(target));
                Value::Object(m)
            }
            _ => serde_json::json!({ "target": target }),
        }
    }

    /// `params` asking Edit › Cut and Clear for the whole layer while a path is selected in the Paths panel or a vector
    /// mask is targeted: there both run without a selection, which the engine refuses otherwise (#29608). Only a call
    /// it would refuse gets it, so a recorded Cut of a selection or a channel stays as it is.
    fn with_whole_layer(&self, id: &str, params: Value) -> Value {
        if !matches!(id, "edit.cut" | "edit.clear") || params.get("wholeLayer").is_some() {
            return params;
        }
        // The targeted vector mask is the active layer's, so it says nothing about a layer the call names.
        let live = self.path_selected() || self.vector_mask_targeted() && params.get("layer").is_none();
        if !live || !photocraft_engine::cmd::needs_selection(&self.session, id, &params) {
            return params;
        }
        match params {
            Value::Object(mut m) => {
                m.insert("wholeLayer".into(), Value::from(true));
                Value::Object(m)
            }
            _ => serde_json::json!({ "wholeLayer": true }),
        }
    }

    /// A path of the active document is selected in the Paths panel. A path that is gone (its creation undone), or a
    /// selection made in another document and not dropped yet by `sync_views`, doesn't count.
    pub(crate) fn path_selected(&self) -> bool {
        let (Some(name), Some(st)) = (self.ui.selected_path.as_deref(), self.session.active()) else { return false };
        self.path_document.as_ref().is_some_and(|(id, ..)| *id == st.doc.id)
            && match name {
                "work" if st.doc.work_path.is_some() => true,
                // The selection is a bare name: the Paths panel's flag says whether it is a saved path called "layer" or
                // the active layer's own path, and each is checked where it lives (#23869).
                "layer" if self.ui.selected_path_saved => st.doc.paths.iter().any(|path| path.name == "layer"),
                "layer" => crate::vector_ui::has_layer_row(&st.doc, st.active_layer),
                name => st.doc.paths.iter().any(|path| path.name == name),
            }
    }

    /// The Layers panel targets the active smart object's filter mask (FILE-215-3), and no alpha
    /// channel or Quick Mask takes over.
    pub fn filter_mask_targeted(&self) -> bool {
        self.session.active().is_some_and(|st| self.filter_mask_targeted_for_document(st))
    }

    pub(crate) fn filter_mask_targeted_for_document(&self, st: &photocraft_engine::DocState) -> bool {
        let Some(id) = st.active_layer.filter(|id| self.ui.filter_mask_target == Some(id.0)) else { return false };
        let composite = (st.channel_view.target == photocraft_engine::channel_cmds::ChannelTarget::Composite
            || (matches!(st.channel_view.target, photocraft_engine::channel_cmds::ChannelTarget::Color(_))
                && photocraft_engine::mask_view_cmds::current(st).is_some_and(|v| v.filter)))
            && !st.channel_view.quick_mask_takes_composite(&st.doc);
        composite && st.doc.layer(id).is_some_and(|l| matches!(&l.content, photocraft_doc::LayerContent::Smart(sm) if !sm.smart_filters.is_empty()))
    }

    /// The active layer's vector mask is the Layers panel's target, and no alpha channel or Quick
    /// Mask takes over (the engine routes those itself).
    pub fn vector_mask_targeted(&self) -> bool {
        if !self.ui.vector_mask_target {
            return false;
        }
        let Some(st) = self.session.active() else { return false };
        let alpha = matches!(st.channel_view.target, photocraft_engine::channel_cmds::ChannelTarget::Alpha(i) if i < st.doc.channels.len());
        !alpha && !st.channel_view.quick_mask_takes_composite(&st.doc)
    }

    /// The active layer's mask is what pixel commands edit: the Layers panel targets it, the layer
    /// is an adjustment layer (no pixels of its own), or every colour channel is off and that mask
    /// is the picture. An alpha channel or Quick Mask wins, as the engine routes those itself.
    pub fn layer_mask_targeted(&self) -> bool {
        self.layer_mask_targeted_with_fallbacks(true, true)
    }

    /// `adjustment_fallback`: an adjustment layer's mask counts as targeted; `colors_off_fallback`: so does the mask
    /// when every colour channel is off.
    fn layer_mask_targeted_with_fallbacks(&self, adjustment_fallback: bool, colors_off_fallback: bool) -> bool {
        let Some(st) = self.session.active() else { return false };
        if self.filter_mask_targeted_for_document(st) || photocraft_engine::mask_view_cmds::current(st).is_some_and(|v| v.filter) {
            return false;
        }
        let layer_mask = st.channel_view.target == photocraft_engine::channel_cmds::ChannelTarget::LayerMask;
        let composite = (st.channel_view.target == photocraft_engine::channel_cmds::ChannelTarget::Composite || layer_mask)
            && !st.channel_view.quick_mask_takes_composite(&st.doc);
        let has_mask = st.active_layer.and_then(|id| st.doc.layer(id)).is_some_and(|l| l.mask.is_some());
        if matches!(st.channel_view.target, photocraft_engine::channel_cmds::ChannelTarget::Color(_))
            && photocraft_engine::mask_view_cmds::current(st).is_some()
        {
            return true;
        }
        if !composite || !has_mask {
            return false;
        }
        if self.ui.mask_target || layer_mask || (adjustment_fallback && adjustment_layer_active(st)) {
            return true;
        }
        colors_off_fallback && st.channel_view.fallback_layer_mask(&st.doc, st.active_layer).is_some()
    }

    /// Targeting the pixels, the layer mask or the vector mask ends a shown filter mask (⌥-click
    /// on its thumbnail): while it shows, [`Self::sync_mask_targets`] keeps the filter mask
    /// targeted, so strokes would keep landing there.
    pub(crate) fn end_filter_mask_view(&mut self) {
        let Some(v) = self.session.active().and_then(photocraft_engine::mask_view_cmds::current).filter(|v| v.filter) else { return };
        let off = serde_json::json!({"layer": v.layer.0, "mode": "off", "mask": "filter"});
        if let Err(err) = self.session.execute(photocraft_engine::mask_view_cmds::ID, off) {
            log::warn!("could not end the filter mask view: {err}");
        }
    }

    /// Explicitly targeting a filter mask ends any conflicting mask view; untargeting it ends its
    /// own view too.
    pub(crate) fn select_filter_mask_target(&mut self, layer: Option<u64>) {
        if photocraft_engine::channel_transform::locked(&self.session) {
            self.ui.status = photocraft_engine::channel_transform::LOCKED.into();
            self.ui.status_error = true;
            return;
        }
        if layer.is_none() {
            self.end_filter_mask_view();
        }
        if layer.is_some() {
            if let Some(st) = self.session.active_mut() {
                if st.channel_view.layer_mask.is_some_and(|v| !v.filter || Some(v.layer.0) != layer) {
                    st.channel_view.layer_mask = None;
                }
                if matches!(
                    st.channel_view.target,
                    photocraft_engine::channel_cmds::ChannelTarget::LayerMask | photocraft_engine::channel_cmds::ChannelTarget::VectorMask
                ) {
                    st.channel_view.target = photocraft_engine::channel_cmds::ChannelTarget::Composite;
                }
            }
            self.ui.mask_target = false;
            self.ui.vector_mask_target = false;
        }
        self.ui.filter_mask_target = layer;
        self.sync_mask_targets();
    }

    /// Targeting a pixel layer's mask (its thumbnail, or a mask just added to it) takes the
    /// Channels panel off colour rows left selected and onto the mask, as in Photoshop, so tools,
    /// menu commands and the engine all edit the mask. A view change only: no command, no step.
    pub(crate) fn target_mask_over_colour_rows(&mut self) {
        self.target_mask_over_colour_rows_of(false);
    }

    /// [`Self::target_mask_over_colour_rows`]; `any_layer` also takes the rows off for a masked layer of any other kind
    /// (a name click on a masked artboard, #28376).
    pub(crate) fn target_mask_over_colour_rows_of(&mut self, any_layer: bool) {
        use photocraft_engine::channel_cmds::ChannelTarget;
        let Some(st) = self.session.active() else { return };
        let with_mask = st
            .active_layer
            .and_then(|id| st.doc.layer(id))
            .is_some_and(|l| l.mask.is_some() && (any_layer || matches!(l.content, photocraft_doc::LayerContent::Raster(_))));
        if matches!(st.channel_view.target, ChannelTarget::Color(_))
            && photocraft_engine::mask_view_cmds::current(st).is_none()
            && with_mask
            && let Some(st) = self.session.active_mut()
        {
            let v = &mut st.channel_view;
            v.target = ChannelTarget::LayerMask;
            v.selected_colors.clear();
            v.color_hidden.clear();
        }
    }

    /// After a jump in the History panel, the thumbnail of a mask is not the target any more if another layer is active or if
    /// a channel, which was the target instead, is gone (#28048). [`Self::sync_mask_targets`] checks that the mask is there.
    pub(crate) fn end_mask_targets_after_jump(&mut self, id: &str, reply: &Value) {
        if id == "history.selectState" && reply["targetKept"] == false {
            self.ui.mask_target = false;
            self.ui.vector_mask_target = false;
            self.ui.filter_mask_target = None;
        }
    }

    /// What `id` with `params` can change about the mask target through the colour handoff of `layer.delete`
    /// (`targetColors`, #28363) or through a History move that takes it back or makes it again: the mask shown now.
    pub(crate) fn mask_viewed_before(&self, id: &str, params: &Value) -> Option<MaskViewCapture> {
        let handoff = id == "layer.delete" && params.get("targetColors").and_then(Value::as_bool) == Some(true);
        let history = matches!(id, "edit.undo" | "edit.redo" | "edit.toggleLastState" | "history.stepBackward" | "history.stepForward" | "history.selectState");
        if !handoff && !history {
            return None;
        }
        Some(MaskViewCapture { viewed: self.session.active().and_then(photocraft_engine::mask_view_cmds::current), handoff })
    }

    /// A command ran after [`Self::mask_viewed_before`]. Once the colour channels are active with the Quick Mask row
    /// inactive, the panel's own target on a mask ends with them: a handoff targets the composite, as an explicit
    /// `channel.target` does, and a command that ended a shown mask view takes the target [`Self::sync_mask_targets`] set
    /// from it away, or fills would keep editing the mask. A mask the panel targets with no view shown, and no handoff,
    /// is left alone.
    pub(crate) fn end_mask_target_with_view(&mut self, capture: Option<MaskViewCapture>, ran: bool) {
        let Some(capture) = capture.filter(|_| ran) else { return };
        let Some((inactive, viewed_now)) =
            self.session.active().map(|st| (st.channel_view.quick_mask_inactive, photocraft_engine::mask_view_cmds::current(st).is_some()))
        else {
            return;
        };
        let ended = capture.viewed.is_some() && !viewed_now;
        if !inactive || !(capture.handoff || ended) {
            return;
        }
        if capture.viewed.is_some_and(|v| v.filter) {
            self.ui.filter_mask_target = None;
        } else {
            self.ui.mask_target = false;
        }
        if capture.handoff {
            self.ui.vector_mask_target = false;
        }
        self.sync_mask_targets();
    }

    /// Viewing a layer mask (#196) targets it; a vector-mask target needs a vector mask on the
    /// active layer (a shape layer's path is its content, not a mask). Targeting a mask or the
    /// pixels brings back that target's foreground/background pair, as in Photoshop (#2166).
    pub(crate) fn sync_mask_targets(&mut self) {
        if let Some(guard) = self.session.active().and_then(|st| st.channel_transform.as_ref()) {
            self.ui.mask_target = guard.target == "mask";
            self.ui.vector_mask_target = false;
            self.ui.filter_mask_target = None;
            self.session.set_tools_mask_target(self.ui.mask_target);
            self.session.sync_tools_quick_mask();
            return;
        }
        // Read through `active`, and borrow the document to change only for the one write below: the borrow moves its
        // `Tracked` revision, and this runs after every command and control request.
        let mut untarget_mask = false;
        if let Some(st) = self.session.active() {
            use photocraft_engine::channel_cmds::ChannelTarget;
            let channel = st.channel_view.target;
            match photocraft_engine::mask_view_cmds::current(st) {
                Some(v) if v.filter => {
                    self.ui.filter_mask_target = Some(v.layer.0);
                    self.ui.mask_target = false;
                    self.ui.vector_mask_target = false;
                }
                Some(_) => {
                    self.ui.mask_target = true;
                    self.ui.vector_mask_target = false;
                    self.ui.filter_mask_target = None;
                }
                None if channel == ChannelTarget::LayerMask => {
                    self.ui.mask_target = true;
                    self.ui.vector_mask_target = false;
                }
                None if channel == ChannelTarget::VectorMask => {
                    self.ui.vector_mask_target = true;
                    self.ui.mask_target = false;
                }
                // Quick Mask takes over from the pixel layer's mask. Drop the previous thumbnail
                // target as its swatches are put away, so it can't take over again on exit.
                None if self.ui.mask_target
                    && self.session.tools.mask_targeted
                    && st.channel_view.quick_mask_targeted(&st.doc)
                    && st
                        .active_layer
                        .and_then(|id| st.doc.layer(id))
                        .is_some_and(|layer| matches!(layer.content, photocraft_doc::LayerContent::Raster(_))) =>
                {
                    self.ui.mask_target = false;
                }
                None => {}
            }
            if self.ui.mask_target || self.ui.vector_mask_target {
                self.ui.filter_mask_target = None;
            }
            if self.ui.vector_mask_target && !mask_thumbs_ui::has_vector_mask(st) {
                self.ui.vector_mask_target = false;
            }
            if self.ui.mask_target && st.active_layer.and_then(|id| st.doc.layer(id)).is_none_or(|l| l.mask.is_none()) {
                self.ui.mask_target = false;
            }
            untarget_mask = !self.ui.mask_target && st.channel_view.target == photocraft_engine::channel_cmds::ChannelTarget::LayerMask;
            if !(self.ui.mask_target || self.ui.vector_mask_target) || self.ui.properties_layer != st.active_layer.map(|l| l.0) {
                self.ui.properties_layer = None;
            }
        }
        if untarget_mask && let Some(st) = self.session.active_mut() {
            st.channel_view.target = photocraft_engine::channel_cmds::ChannelTarget::Composite;
        }
        // Tell the engine when the adjustment layer's own icon, not its mask, is the thumbnail
        // target: Define Brush Preset and Define Pattern read it (#18822). Written only on change.
        let icon = self.session.active().and_then(|st| st.active_layer.filter(|_| !self.ui.mask_target && adjustment_layer_active(st)));
        if self.session.active().is_some_and(|st| st.channel_view.adjustment_icon != icon)
            && let Some(st) = self.session.active_mut()
        {
            st.channel_view.adjustment_icon = icon;
        }
        if self.ui.filter_mask_target.is_some() && !self.filter_mask_targeted() {
            self.ui.filter_mask_target = None;
        }
        let mask = self.layer_mask_targeted() || self.filter_mask_targeted();
        self.session.set_tools_mask_target(mask);
        self.session.sync_tools_quick_mask();
    }
}

/// The mask view shown before a command that can end it, and whether the command is the colour handoff of `layer.delete`.
#[derive(Clone, Copy)]
pub(crate) struct MaskViewCapture {
    viewed: Option<photocraft_engine::mask_view_cmds::LayerMaskView>,
    handoff: bool,
}
