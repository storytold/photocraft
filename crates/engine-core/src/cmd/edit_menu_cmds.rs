//! The rest of Photoshop's Edit menu: Fade, Purge, Content-Aware Fill and Scale, Define Brush
//! Preset / Custom Shape, Find and Replace Text, the Preset Manager and preset export/import.
//! Auto-Align and Auto-Blend Layers live in the vector crate's `align_cmds`.
//!
//! Check Spelling is not implemented: it needs a word list per language, and no permissively
//! licensed dictionary small enough to bundle (or a pure-Rust checker with one) was available.

use crate::preset_store::PresetStoreExt;
use crate::presets::PresetsExt;
use crate::presets::presets_changed;
use photocraft_color::{BlendMode, PixelFormat};
use photocraft_doc::vector::Path;
use photocraft_doc::{Document, Layer, LayerContent, LayerId};
use photocraft_geom::Rect;
use photocraft_paint::BrushPreset;
use photocraft_raster::{Surface, from_rgba_into, to_rgba};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::channel_cmds::Target;
use crate::commands::{CommandSpec, int, layer_param, parse_blend};
use crate::{EngineError, Result, Session};

// ------------------------------------------------------------------ state

pub use crate::state::{CustomShape, EditState, FadeSource, FadeTarget, FindCursor};

/// Edit › Fade's menu label, as the reference application shows it (#13803): `Fade <history name
/// of the step it fades>…` (`Fade Invert…`, `Fade Gaussian Blur…`) while Fade can run, plain
/// `Fade…` when it can't.
pub fn fade_menu_label(s: &Session) -> String {
    match s.edit_state.fade.as_ref().filter(|_| can_fade(s).is_ok()) {
        Some(f) => format!("Fade {}…", f.label),
        None => "Fade…".into(),
    }
}

/// Commands whose result Edit › Fade can blend back against the previous state.
fn fadeable(id: &str) -> bool {
    id.starts_with("filter.")
        || id.starts_with("image.adjustments.")
        || id.starts_with("paint.")
        || matches!(id, "edit.fill" | "edit.stroke" | "edit.contentAwareFill" | "image.autoTone" | "image.autoContrast" | "image.autoColor")
}

/// Called after every successful command: remember a fadeable result.
pub(crate) fn after_command(s: &mut Session, id: &str, params: &Value) {
    if !fadeable(id) {
        keep_after_visibility(s, id, params);
        return;
    }
    // This document's own record, taken whatever the outcome below, so a later step never reads this run's.
    let colors_hint = match s.active().map(|st| st.doc.id) {
        Some(doc) if matches!(id, crate::lens_cmds::LENS | crate::lens_cmds::WIDE) => {
            let hints = &mut s.edit_state.whole_layer_hints;
            hints.iter().position(|(d, _)| *d == doc).map(|i| hints.remove(i).1)
        }
        _ => None,
    };
    let Some(st) = s.active() else { return };
    // With History States = 1 no past row is left (`undo_label` is `None`): the current state's label
    // names the step, and its own record still holds the document before it.
    let label = st.history.undo_label().unwrap_or(st.history.current_label()).to_string();
    let before = st.history.past_len().checked_sub(1).and_then(|i| st.history.row_id(i));
    let before_doc = if st.history.past_len() == 0 { st.history.recorded_before() } else { None };
    let prev = before_doc.clone().or_else(|| st.history.state(st.history.past_len().wrapping_sub(1)));
    let prev = prev.as_deref();
    let surf_eq = |a: Option<&Surface>, b: Option<&Surface>| match (a, b) {
        (Some(a), Some(b)) => a.format() == b.format() && a.default_pixel() == b.default_pixel() && crate_fingerprint(a) == crate_fingerprint(b),
        (None, None) => true,
        _ => false,
    };
    // An alpha channel or the Quick Mask took the edit instead of the layer when the command ran
    // on it (#7382): its explicit `target`, or the one the Channels panel gave it. Only commands
    // routed to channels edit them, and some routed ones (Edit › Stroke, the Magic and Background
    // Erasers) still edit the layer whatever `target` says, so the channel must have changed.
    let run = crate::channel_cmds::inject_target(s, id, params.clone());
    let channel = match crate::channel_cmds::target_of(&run) {
        _ if !crate::channel_cmds::routed(id) => None,
        Target::Alpha(i) if i < st.doc.channels.len() => Some(FadeTarget::Channel(i)),
        Target::QuickMask if st.doc.quick_mask.is_some() => Some(FadeTarget::QuickMask),
        _ => None,
    };
    fn channel_surface<'a>(doc: &'a Document, target: &FadeTarget) -> Option<&'a Surface> {
        match target {
            FadeTarget::Channel(i) => doc.channels.get(*i).map(|c| &c.surface),
            _ => doc.quick_mask.as_ref().map(|c| &c.surface),
        }
    }
    let mut channel = channel.filter(|target| prev.is_none_or(|prev| !surf_eq(channel_surface(&st.doc, target), channel_surface(prev, target))));
    // Auto Tone and Auto Contrast on the composite of a Multichannel image made of inks change the inks, not the
    // Background. Fade follows the one ink that changed; it cannot blend several, so it is off then.
    if matches!(id, "image.autoTone" | "image.autoContrast") && crate::channel_cmds::target_of(&run) == Target::Pixels && st.doc.is_multichannel_inks_only() {
        let mut changed = (0..st.doc.channels.len())
            .map(FadeTarget::Channel)
            .filter(|target| prev.is_some_and(|prev| !surf_eq(channel_surface(&st.doc, target), channel_surface(prev, target))));
        channel = changed.next().filter(|_| changed.next().is_none());
        if channel.is_none() {
            s.edit_state.fade = None;
            return;
        }
    }
    if let Some(target) = channel {
        s.edit_state.fade = Some(FadeSource {
            doc: st.doc.id,
            revision: st.revision,
            before,
            before_doc,
            target,
            label,
            op_state: current_state(st),
            faded: None,
            ignored_selection: false,
        });
        return;
    }
    // Lens Correction and Adaptive Wide Angle may edit a layer their `layer` param names while
    // another is active: Fade follows the edit, never a layer the step left alone.
    let lens = matches!(id, crate::lens_cmds::LENS | crate::lens_cmds::WIDE);
    let layer = if lens && !matches!(params.get("layer"), None | Some(Value::Null)) {
        let changed: Vec<LayerId> = prev.map_or_else(Vec::new, |prev| {
            let layers = st.doc.walk().into_iter().map(|(_, _, l)| l);
            layers.filter(|l| !surf_eq(l.surface(), prev.layer(l.id).and_then(Layer::surface))).map(|l| l.id).collect()
        });
        // A Background that became "Layer 0" no longer answers to its selector, and a stack index
        // counts differently without it: the selector is looked up in the document before the step
        // too, and the layer the step touched (pixels changed, or a smart object) is the one named.
        let is_smart = |id: &LayerId| st.doc.layer(*id).is_some_and(|l| matches!(l.content, LayerContent::Smart(_)));
        let now = crate::commands::explicit_layer(s, params).ok().flatten();
        let then = prev.and_then(|prev| named_before(prev, st.active_layer, params));
        let named = [now, then].into_iter().flatten().find(|id| changed.contains(id) || is_smart(id)).or(now).or(then);
        let smart = named.filter(is_smart);
        match (smart, &changed[..]) {
            // A smart object takes a smart filter and keeps its pixels: the named one, whatever else changed.
            (Some(id), _) => Some(id),
            // The pixels tell even when the selector no longer does.
            (None, [only]) => Some(*only),
            // None (a layer mask took the edit) or several (a coalesced step): the named one.
            _ => named.filter(|id| changed.is_empty() || changed.contains(id)),
        }
    } else {
        st.active_layer
    };
    let Some(layer) = layer else {
        if lens {
            s.edit_state.fade = None;
        }
        return;
    };
    let mask = st.doc.layer(layer).is_some_and(|l| l.mask.is_some())
        && prev.is_some_and(|prev| {
            // The mask changed and the pixels didn't: the command painted the mask.
            let now = st.doc.layer(layer);
            let was = prev.layer(layer);
            surf_eq(now.and_then(|l| l.surface()), was.and_then(|l| l.surface()))
                && !surf_eq(now.and_then(|l| l.mask.as_ref().map(|m| &m.surface)), was.and_then(|l| l.mask.as_ref().map(|m| &m.surface)))
        });
    let target = if mask { FadeTarget::Mask(layer) } else { FadeTarget::Pixels(layer) };
    // Lens Correction and Adaptive Wide Angle change the whole pixel layer, not just the selection;
    // only a targeted set of colour channels still keeps them inside it (`lens_cmds::run_filter`).
    // The run's own view of the targeted channels, not the Channels view as it is now (a job finishes later).
    let no_colors = match colors_hint {
        Some(none) => none,
        None => crate::color_channels::target(s, params).is_ok_and(|colors| colors.is_none()),
    };
    let ignored_selection = lens && matches!(target, FadeTarget::Pixels(_)) && no_colors;
    s.edit_state.fade = Some(FadeSource {
        doc: st.doc.id,
        revision: st.revision,
        before,
        before_doc,
        target,
        label,
        op_state: current_state(st),
        faded: None,
        ignored_selection,
    });
}

/// The layer a `layer` param (a name, `{"name":..}`, `{"background":true}`, `{"index":n}`, `{"ordinal":..}`
/// or `{"psdId":n}`) names in `doc`, as [`crate::commands::explicit_layer`] finds it; ids are not looked up
/// here, they outlast the step. `active` is the layer the ordinals count from.
fn named_before(doc: &Document, active: Option<LayerId>, params: &Value) -> Option<LayerId> {
    let layers = doc.walk();
    let by_name = |name: &str| {
        let mut top_down = layers.iter().rev().map(|(_, _, l)| l);
        top_down.clone().find(|l| l.name == name).or_else(|| top_down.find(|l| l.name.to_lowercase() == name.to_lowercase())).map(|l| l.id)
    };
    match params.get("layer")? {
        Value::String(name) => by_name(name),
        selector @ Value::Object(o) if o.len() == 1 && ["index", "ordinal", "psdId"].iter().any(|key| o.contains_key(*key)) => {
            crate::commands::recorded_layer_in(doc, active, selector).ok().flatten()
        }
        Value::Object(o) if o.len() == 1 => match (o.get("name").and_then(Value::as_str), o.get("background")) {
            (Some(name), _) => by_name(name),
            (None, Some(Value::Bool(true))) => doc.background().map(|l| l.id),
            _ => None,
        },
        _ => None,
    }
}

/// Hiding or showing another layer right after a fadeable step keeps Fade available, as in
/// Photoshop (#13805): Fade still blends the step back towards the state before it. A step that
/// shows or hides the faded layer itself leaves Fade disabled.
fn keep_after_visibility(s: &mut Session, id: &str, params: &Value) {
    let only_visibility = match id {
        "layer.hideLayers" | "layer.showLayers" | "layer.showOnly" => true,
        // The Layers panel's eye.
        "layer.setProps" => {
            params.as_object().is_some_and(|o| o.contains_key("visible") && o.keys().all(|k| matches!(k.as_str(), "layer" | "layers" | "visible" | "coalesce")))
        }
        _ => false,
    };
    let (Some(st), Some(f)) = (s.active(), s.edit_state.fade.as_ref()) else { return };
    let (FadeTarget::Pixels(layer) | FadeTarget::Mask(layer)) = f.target else { return };
    // Each of these commands changes the document once, so Fade was available right before it.
    if !only_visibility || f.doc != st.doc.id || f.revision.checked_add(1) != Some(st.revision) {
        return;
    }
    let visible = |doc: &Document| doc.layer(layer).map(|l| l.visible);
    if fade::before_state(st, f).is_none_or(|before| visible(&before) != visible(&st.doc)) {
        return;
    }
    let (revision, state) = (st.revision, current_state(st));
    if let Some(f) = s.edit_state.fade.as_mut() {
        f.revision = revision;
        // The state a Fade is made from is now the hide's row: undoing a Fade made after it returns
        // there, and Fade is available again at that row (#13804).
        f.op_state = state;
    }
}

/// History id of the document's current state.
fn current_state(st: &crate::DocState) -> Option<u64> {
    st.history.row_id(st.history.past_len())
}

/// Tile identity of a surface (pointer equality of its COW tiles).
fn crate_fingerprint(s: &Surface) -> u64 {
    s.tiles().fold(s.tile_count() as u64, |h, (c, t)| {
        (h ^ std::sync::Arc::as_ptr(t) as usize as u64 ^ ((c.tx as u64) << 32 | c.ty as u32 as u64)).wrapping_mul(0x100_0000_01b3)
    })
}

// ------------------------------------------------------------------ helpers

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

fn f32_or(p: &Value, k: &str, d: f32) -> f32 {
    p.get(k).and_then(Value::as_f64).map_or(d, |v| v as f32)
}

fn str_or<'a>(p: &'a Value, k: &str, d: &'a str) -> &'a str {
    p.get(k).and_then(Value::as_str).unwrap_or(d)
}

fn bool_or(p: &Value, k: &str, d: bool) -> bool {
    p.get(k).and_then(Value::as_bool).unwrap_or(d)
}

fn always(_: &Session) -> std::result::Result<(), String> {
    Ok(())
}

fn pixel_layer(s: &Session) -> std::result::Result<LayerId, String> {
    let d = s.active().ok_or("no document open")?;
    let id = d.active_layer.ok_or("no active layer")?;
    pixel_layer_id(s, id)
}

/// The active layer if Content-Aware Scale can take it, a precondition for a call with no named layer that the menu
/// and the plan behind the command and its preview share: a pixel layer that its locks allow
/// ([`content_aware_scale_locked`]), not hidden by its own eye (#29665), with its pixels targeted rather than its
/// mask, in a document that is not Indexed Color ([`content_aware_scale_target`]). A layer its group hides was not
/// measured.
pub(crate) fn visible_pixel_layer(s: &Session) -> std::result::Result<LayerId, String> {
    let d = s.active().ok_or("no document open")?;
    let id = d.active_layer.ok_or("no active layer")?;
    any_pixel_layer_id(s, id)?;
    if let Some(why) = content_aware_scale_locked(&d.doc, id) {
        return Err(why);
    }
    if d.doc.layer(id).is_some_and(|l| !l.visible) {
        return Err("the active layer is hidden".into());
    }
    content_aware_scale_target(s, id)?;
    Ok(id)
}

/// Content-Aware Scale's lock rule, measured (#30944): Lock all refuses. Without a selection the layer's content is
/// scaled and moves, so Lock position refuses and Lock image pixels doesn't; with a selection only the selected pixels
/// change in place, so Lock image pixels refuses and Lock position doesn't, as for Warp and Free Transform (#28136).
/// Lock transparent pixels doesn't refuse. Locks a group passes down count, as for the other transforms. The
/// Background, which takes Content-Aware Scale only with a selection, keeps its rule: Lock all and Lock image pixels
/// refuse, its position lock doesn't. `Some(reason)` when refused.
pub(crate) fn content_aware_scale_locked(doc: &Document, id: LayerId) -> Option<String> {
    let l = doc.layer(id)?;
    let locks = doc.effective_locks(id);
    let moves = doc.selection.is_none() && !doc.is_background(id);
    let refused = locks.all || if moves { locks.position } else { locks.pixels };
    refused.then(|| format!("the layer \"{}\" is locked", l.name))
}

/// Content-Aware Scale scales a layer's pixels: not while the active layer's mask is targeted, and not in an Indexed
/// Color document, with or without a selection (#30944, measured).
fn content_aware_scale_target(s: &Session, id: LayerId) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    if d.active_layer == Some(id) && crate::pattern_cmds::layer_mask_targeted(s) {
        return Err("a layer mask is the target: Content-Aware Scale works on the layer's pixels".into());
    }
    if d.doc.mode == photocraft_doc::ColorMode::Indexed {
        return Err("Content-Aware Scale is not available in an Indexed Color document".into());
    }
    Ok(())
}

/// `id` if it is an unlocked pixel layer of the active document.
pub(crate) fn pixel_layer_id(s: &Session, id: LayerId) -> std::result::Result<LayerId, String> {
    let d = s.active().ok_or("no document open")?;
    let l = d.doc.layer(id).ok_or("no active layer")?;
    any_pixel_layer_id(s, id)?;
    let locks = d.doc.effective_locks(id);
    if locks.all || locks.pixels {
        return Err(format!("the layer \"{}\" is locked", l.name));
    }
    Ok(id)
}

/// `id` if Content-Aware Scale can scale it: a pixel layer its locks allow ([`content_aware_scale_locked`]), its
/// pixels targeted in a document that is not Indexed Color ([`content_aware_scale_target`]), and on the Background
/// only selected pixels, as the Edit menu has it (#30946). A run is refused by this. The command's `enabled` check
/// leaves the Background's selection out: the app greys the entry itself, and tells by that check that a selection or
/// a normal layer is all that is missing.
pub(crate) fn content_aware_scale_layer(s: &Session, id: LayerId) -> std::result::Result<LayerId, String> {
    let id = any_pixel_layer_id(s, id)?;
    let doc = &s.active().ok_or("no document open")?.doc;
    if let Some(why) = content_aware_scale_locked(doc, id) {
        return Err(why);
    }
    content_aware_scale_target(s, id)?;
    if doc.is_background(id) && doc.selection.is_none() {
        return Err("the Background needs a selection to scale".into());
    }
    Ok(id)
}

/// `id` if it is a pixel layer of the active document, locked or not.
fn any_pixel_layer_id(s: &Session, id: LayerId) -> std::result::Result<LayerId, String> {
    let d = s.active().ok_or("no document open")?;
    let l = d.doc.layer(id).ok_or("no active layer")?;
    if !matches!(l.content, LayerContent::Raster(_)) {
        return Err(format!("active layer is {} {} layer, not a pixel layer", l.content.article(), l.content.kind_name()));
    }
    Ok(id)
}

fn writable_surface(doc: &mut Document, id: LayerId) -> Result<&mut Surface> {
    let locks = doc.effective_locks(id);
    let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
    if locks.all || locks.pixels {
        return Err(EngineError::Other(format!("Could not complete your request because the layer \"{}\" is locked", l.name)));
    }
    l.surface_mut().ok_or_else(|| EngineError::Other("not a pixel layer".into()))
}

fn surface_of(doc: &Document, target: FadeTarget) -> Option<&Surface> {
    match target {
        FadeTarget::Pixels(id) => doc.layer(id)?.surface(),
        FadeTarget::Mask(id) => doc.layer(id)?.mask.as_ref().map(|m| &m.surface),
        FadeTarget::Channel(i) => doc.channels.get(i).map(|c| &c.surface),
        FadeTarget::QuickMask => doc.quick_mask.as_ref().map(|c| &c.surface),
    }
}

fn surface_of_mut(doc: &mut Document, target: FadeTarget) -> Option<&mut Surface> {
    match target {
        FadeTarget::Pixels(id) => doc.layer_mut(id)?.surface_mut(),
        FadeTarget::Mask(id) => doc.layer_mut(id)?.mask.as_mut().map(|m| &mut m.surface),
        FadeTarget::Channel(i) => doc.channels.get_mut(i).map(|c| &mut c.surface),
        FadeTarget::QuickMask => doc.quick_mask.as_mut().map(|c| &mut c.surface),
    }
}

/// Which preset of the library each brush preset of a file replaces; `None` adds it. Presets may share a name, so each
/// replaces at most one namesake: first its own copy in the same group, then any other, but a default brush only by
/// a copy from that brush's group (the default changed in place) or by another default.
fn replaced_brushes(library: &[BrushPreset], file: &[BrushPreset]) -> Vec<Option<usize>> {
    let passes: [fn(&BrushPreset, &BrushPreset) -> bool; 3] =
        [|old, new| old.group == new.group && old.builtin == new.builtin, |old, new| old.group == new.group, |old, new| !old.builtin || new.builtin];
    let mut taken = vec![false; library.len()];
    let mut replaces = vec![None; file.len()];
    // Each name's slots in the library, in order, indexed once: a file of many distinct names
    // must not rescan the whole library for each (quadratic, on the command thread).
    let mut by_name: std::collections::HashMap<&str, Vec<usize>> = std::collections::HashMap::new();
    for (i, old) in library.iter().enumerate() {
        by_name.entry(old.name.as_str()).or_default().push(i);
    }
    for fits in passes {
        for (new, slot) in file.iter().zip(&mut replaces).filter(|(_, slot)| slot.is_none()) {
            let free = by_name.get(new.name.as_str()).and_then(|slots| slots.iter().copied().find(|&i| !taken[i] && fits(&library[i], new)));
            if let Some(i) = free {
                taken[i] = true;
                *slot = Some(i);
            }
        }
    }
    replaces
}

fn export_import(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "edit.presets.exportImportPresets";
    let kinds: Vec<String> = p
        .get("kinds")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_else(|| ["brushes", "customShapes", "tools"].iter().map(ToString::to_string).collect());
    let want = |k: &str| kinds.iter().any(|x| x == k);
    match str_or(p, "action", "export") {
        "export" => {
            let file = PresetFile {
                format: PRESET_FORMAT.into(),
                version: 1,
                brushes: if want("brushes") {
                    let mut out: Vec<photocraft_paint::BrushPreset> =
                        s.tools.presets.iter().filter(|b| !b.builtin || bool_or(p, "includeBuiltins", false)).cloned().collect();
                    // The file embeds every bitmap: load the tips the preset store keeps (#1843).
                    for b in &mut out {
                        s.load_brush_tips(&mut b.brush).map_err(|e| bad(cmd, format!("brush preset `{}`: {e}", b.name)))?;
                    }
                    out
                } else {
                    Vec::new()
                },
                custom_shapes: if want("customShapes") { s.edit_state.custom_shapes.clone() } else { Vec::new() },
                tool_presets: if want("tools") {
                    let builtins = crate::presets::tools::builtin();
                    let all = &s.presets().tool_presets;
                    // Import tells the presets of one name and tool apart by their order (#28405), so an unchanged
                    // built-in goes into the file when another preset has its name and tool.
                    let shared = |preset: &crate::presets::tools::ToolPreset| {
                        all.iter().filter(|other| other.name == preset.name && other.tool.eq_ignore_ascii_case(&preset.tool)).count() > 1
                    };
                    all.iter().filter(|preset| bool_or(p, "includeBuiltins", false) || !builtins.contains(preset) || shared(preset)).cloned().collect()
                } else {
                    Vec::new()
                },
            };
            Ok(json!({"data": file, "brushes": file.brushes.len(), "customShapes": file.custom_shapes.len(), "tools": file.tool_presets.len()}))
        }
        "import" => {
            let data = p.get("data").cloned().ok_or_else(|| bad(cmd, "missing `data` (an exported preset file)"))?;
            let data = match data {
                Value::String(text) => serde_json::from_str(&text).map_err(|e| bad(cmd, format!("not a preset file: {e}")))?,
                v => v,
            };
            let file: PresetFile = serde_json::from_value(data).map_err(|e| bad(cmd, format!("not a preset file: {e}")))?;
            if file.format != PRESET_FORMAT {
                return Err(bad(cmd, format!("not a preset file (format `{}`)", file.format)));
            }
            // Validate the whole tool import before changing any preset library.
            let mut tools = s.presets().tool_presets.clone();
            let nt = if want("tools") { file.tool_presets.len() } else { 0 };
            if nt > crate::presets::tools::MAX_PRESETS {
                return Err(bad(cmd, "too many tool presets"));
            }
            if want("tools") {
                // Presets may share a name (#28405): the nth incoming row of a name and tool replaces the nth one
                // there, and the rest are added.
                let mut replaced = vec![false; tools.len()];
                let mut added: Vec<crate::presets::tools::ToolPreset> = Vec::new();
                for mut preset in file.tool_presets {
                    // A preset an older build saved under a numbered name has its real name back before its slot is chosen.
                    crate::presets::tools::take_real_name(&mut preset);
                    // Exact empty names are valid for tool presets (#19126); keep whitespace-only
                    // and otherwise malformed imported names on the ordinary validation path.
                    if !preset.name.is_empty() {
                        preset.name = crate::presets::tools::checked_name(&preset.name, cmd)?;
                    }
                    if preset.tool.trim().is_empty() || !preset.options.is_object() {
                        return Err(bad(cmd, "tool presets require a non-empty tool and an options object"));
                    }
                    let slot = tools
                        .iter_mut()
                        .zip(&mut replaced)
                        .find(|(old, replaced)| !**replaced && old.name == preset.name && old.tool.eq_ignore_ascii_case(&preset.tool));
                    if let Some((old, replaced)) = slot {
                        *old = preset;
                        *replaced = true;
                    } else if preset.name.is_empty() && tools.iter().chain(&added).any(|old| old.name.is_empty()) {
                        // The saved list keeps one empty name only (`presets::tools::load`).
                        return Err(bad(cmd, "only one tool preset can have an empty name; rename it before importing"));
                    } else if tools.len() + added.len() < crate::presets::tools::MAX_PRESETS {
                        added.push(preset);
                    } else {
                        return Err(bad(cmd, "too many tool presets"));
                    }
                }
                for preset in added {
                    crate::presets::tools::insert(&mut tools, preset, s.presets().tool_presets_sorted);
                }
            }
            let (mut nb, mut ns) = (0, 0);
            // Merge by name through an index built once: a file of many distinct names must not
            // rescan the growing library for each (quadratic, on the command thread).
            if want("brushes") {
                let previous_entry = s.tools.remembered_preset_entry();
                let replaces = replaced_brushes(&s.tools.presets, &file.brushes);
                for (mut b, replaces) in file.brushes.into_iter().zip(replaces) {
                    // Nested folders as the commands bound them (a hand-edited file can't build an
                    // absurd tree).
                    b.folder.retain(|f| !f.trim().is_empty());
                    b.folder.truncate(crate::brush_preset_cmds::MAX_FOLDER_DEPTH);
                    // Borrowed mutably (copying a shared list) only once the file has a brush.
                    let lib = std::sync::Arc::make_mut(&mut *s.tools.presets);
                    match replaces.and_then(|i| lib.get_mut(i)) {
                        Some(x) => *x = b,
                        None => lib.push(b),
                    }
                    nb += 1;
                }
                s.brush_presets_changed();
                // The current preset may be another group's now: save the brush's reference to it again.
                if s.tools.remembered_preset_entry() != previous_entry {
                    s.tools.brush_changed();
                }
            }
            if want("customShapes") {
                // Shapes may share a name, so each imported shape replaces a same-named shape of the
                // library as it was before the import, each of those at most once: the nth "TriS" of
                // the file replaces the nth "TriS" there, and the rest are added.
                // Each name's slots in that library, in order, indexed once.
                let mut by_name: std::collections::HashMap<String, std::collections::VecDeque<usize>> = std::collections::HashMap::new();
                for (i, x) in s.edit_state.custom_shapes.iter().enumerate() {
                    by_name.entry(x.name.clone()).or_default().push_back(i);
                }
                for c in file.custom_shapes {
                    let slot = by_name.get_mut(&c.name).and_then(std::collections::VecDeque::pop_front);
                    match slot.and_then(|i| s.edit_state.custom_shapes.get_mut(i)) {
                        Some(x) => *x = c,
                        None => s.edit_state.custom_shapes.push(c),
                    }
                    ns += 1;
                }
            }
            if want("tools") {
                s.presets_mut().tool_presets = tools;
                presets_changed(s);
            }
            Ok(json!({"brushes": nb, "customShapes": ns, "tools": nt}))
        }
        other => Err(bad(cmd, format!("unknown action `{other}` (export|import)"))),
    }
}

// ------------------------------------------------------------------ specs

macro_rules! spec {
    ($id:literal, $label:literal, [$($m:literal),*], $sc:expr, $params:literal, $en:expr, $run:expr) => {
        CommandSpec { id: $id, label: $label, menu: &[$($m),*], shortcut: $sc, params: $params, enabled: $en, run: $run, journal: true }
    };
}

mod content_aware;
mod content_aware_scale;
mod fade;
mod find_replace;
mod presets;
mod purge;

pub use presets::brush_default_name;

pub(crate) use content_aware::channel_mask;
pub(crate) use content_aware::content_aware_fill_refusal;
pub use content_aware::{
    CAF_LOCKED_GROUP, CAF_LOCKED_OUTPUT, CafPlan, FillEdit, MAX_CAF_EDITS, MAX_CAF_POINTS, SelOp, content_aware_plan, content_aware_plan_with,
};
use content_aware::{can_caf, can_caf_workspace, content_aware_fill, delete_and_fill};
use content_aware_scale::content_aware_scale;
pub use content_aware_scale::{ContentAwareScalePreview, content_aware_scale_source, content_aware_scale_vacate};
pub use fade::{FadePreview, fade_preview, fade_surface};
use fade::{can_fade, fade};
pub use find_replace::{
    BlockedTextLayer, FIELD_MAX_CHARS as FIND_REPLACE_MAX_CHARS, FindReplaceWarning, find_matches, find_matches_with, find_replace_warning,
};
use find_replace::{can_find_replace, find_replace};
pub(crate) use presets::current_path;
pub use presets::{
    EMPTY_PATH, MAX_SHAPE_NAME, PRESET_FORMAT, PresetFile, SHAPE_NAME_REQUIRED, ShapeRefusal, custom_shape_name, custom_shape_path, define_custom_shape_refusal,
};
use presets::{can_define_shape, define_brush_preset, define_custom_shape, preset_manager};
use purge::{can_purge_all, can_purge_clipboard, can_purge_histories, can_purge_undo, purge};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "edit.fade",
            "Fade…",
            ["Edit"],
            Some("Cmd+Shift+F"),
            r##"{"opacity":0..100 (whole %)=100,"mode":"normal|dissolve|darken|multiply|colorBurn|linearBurn|darkerColor|lighten|screen|colorDodge|linearDodge|lighterColor|overlay|softLight|hardLight|vividLight|linearLight|pinLight|hardMix|difference|exclusion|subtract|divide|hue|saturation|color|luminosity"}"##,
            can_fade,
            fade
        ),
        spec!("edit.purge.undo", "Undo", ["Edit", "Purge"], None, "{}", can_purge_undo, |s, _| purge(s, "undo")),
        spec!("edit.purge.clipboard", "Clipboard", ["Edit", "Purge"], None, "{}", can_purge_clipboard, |s, _| purge(s, "clipboard")),
        spec!("edit.purge.histories", "Histories", ["Edit", "Purge"], None, "{}", can_purge_histories, |s, _| purge(s, "histories")),
        spec!("edit.purge.videoCache", "Video Cache", ["Edit", "Purge"], None, "{}", always, |_, _| Ok(
            json!({"purged": [], "bytes": 0, "message": "nothing to purge (no video layers)"})
        )),
        spec!("edit.purge.all", "All", ["Edit", "Purge"], None, "{}", can_purge_all, |s, _| purge(s, "all")),
        spec!(
            "edit.contentAwareFill",
            "Content-Aware Fill…",
            ["Edit"],
            None,
            r##"{"sampling":"auto|rectangular|custom","margin":px?,"area":[x,y,w,h]?,"channel":index|name?,"samplingStrokes":[{"mode":"add|subtract","size":px,"points":[[x,y],…]}]? (the workspace's Sampling Brush, after the sampling option's area; added strokes may lie outside the window),"fillEdits":[{"op":"new|add|subtract|intersect","points":[[x,y],…]}|{"op":"expand|contract","by":px}]? (the workspace's lasso edits of the fill area, in order),"sampleAllLayers":bool=false,"colorAdaptation":"default|none|high|veryHigh","rotationAdaptation":"none|low|medium|high|full","scale":bool=false,"mirror":bool=false,"output":"current|new|duplicate","layer":id|name?=active (the layer filled and sampled),"seed":u64=1}"##,
            can_caf_workspace,
            content_aware_fill
        ),
        spec!("edit.deleteAndFillSelection", "Delete and Fill Selection", [], None, "{}", can_caf, delete_and_fill),
        spec!(
            "edit.contentAwareScale",
            "Content-Aware Scale",
            ["Edit"],
            Some("Cmd+Alt+Shift+C"),
            r##"{"width":px?,"height":px?,"scaleX":1..400=100,"scaleY":1..400=100,"x":px?,"y":px?,"amount":0..100=100,"protect":"none"|channel index|name,"protectSkinTones":bool=false,"layer":id?}"##,
            |s| {
                crate::distort_cmds::one_layer_distort(s)?;
                visible_pixel_layer(s).map(|_| ())
            },
            content_aware_scale
        ),
        spec!(
            "edit.defineBrushPreset",
            "Define Brush Preset…",
            ["Edit"],
            None,
            r##"{"name":text}"##,
            |s| s.disabled_reason("brush.defineFromSelection").map_or(Ok(()), Err),
            define_brush_preset
        ),
        spec!(
            "edit.defineCustomShape",
            "Define Custom Shape…",
            ["Edit"],
            None,
            r##"{"name":text,"path":"work|layer|<saved path name>"?}"##,
            can_define_shape,
            define_custom_shape
        ),
        spec!(
            "edit.findAndReplaceText",
            "Find and Replace Text…",
            ["Edit"],
            None,
            r##"{"find":text,"replace":text,"action":"changeAll|find|nextLayer|change|changeFind","caseSensitive":bool=false,"wholeWord":bool=false,"ignoreAccents":bool=false,"forward":bool=true,"allLayers":bool=true,"layer":id?,"layers":[id]? (with allLayers false: these layers instead of the selected ones),"caret":n?,"anchor":n?}"##,
            can_find_replace,
            find_replace
        ),
        spec!(
            "edit.presets.presetManager",
            "Preset Manager…",
            ["Edit", "Presets"],
            None,
            r##"{"action":"list|rename|delete|move","kind":"contours|tools|brushes|customShapes|patterns","index":n?,"name":str?,"newName":str?,"to":n?}"##,
            always,
            preset_manager
        ),
        spec!(
            "edit.presets.exportImportPresets",
            "Export/Import Presets…",
            // No menu item: the reference application has none (#14625). Automation only.
            [],
            None,
            r##"{"action":"export|import","kinds":["brushes","customShapes","tools"]?,"data":json (import),"includeBuiltins":bool=false}"##,
            always,
            export_import
        ),
    ]
}

/// The custom shape library (for the Custom Shape tool).
pub fn custom_shapes(s: &Session) -> &[CustomShape] {
    &s.edit_state.custom_shapes
}

/// Serialize tests that intentionally purge or seed the global smart caches.
#[cfg(test)]
pub(crate) static PURGE_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
#[path = "edit_menu_cmds/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "edit_menu_cmds/caf_select_all_tests.rs"]
mod caf_select_all_tests;

#[cfg(test)]
#[path = "edit_menu_cmds/caf_new_layer_name_tests.rs"]
mod caf_new_layer_name_tests;

#[cfg(test)]
#[path = "edit_menu_cmds/caf_locked_layer_tests.rs"]
mod caf_locked_layer_tests;

#[cfg(test)]
#[path = "edit_menu_cmds/define_custom_shape_ops_tests.rs"]
mod define_custom_shape_ops_tests;

#[cfg(test)]
#[path = "edit_menu_cmds/find_replace_change_tests.rs"]
mod find_replace_change_tests;
#[cfg(test)]
#[path = "edit_menu_cmds/find_replace_field_length_tests.rs"]
mod find_replace_field_length_tests;

#[cfg(test)]
#[path = "edit_menu_cmds/define_custom_shape_empty_tests.rs"]
mod define_custom_shape_empty_tests;

#[cfg(test)]
#[path = "edit_menu_cmds/find_replace_order_tests.rs"]
mod find_replace_order_tests;

#[cfg(test)]
#[path = "edit_menu_cmds/find_replace_accents_tests.rs"]
mod find_replace_accents_tests;

#[cfg(test)]
#[path = "edit_menu_cmds/find_replace_history_tests.rs"]
mod find_replace_history_tests;

#[cfg(test)]
#[path = "edit_menu_cmds/find_replace_document_tests.rs"]
mod find_replace_document_tests;

#[cfg(test)]
#[path = "edit_menu_cmds/caf_availability_tests.rs"]
mod caf_availability_tests;

#[cfg(test)]
#[path = "edit_menu_cmds/fade_smart_filter_tests.rs"]
mod fade_smart_filter_tests;

#[cfg(test)]
#[path = "edit_menu_cmds/content_aware_scale_selection_follows_tests.rs"]
mod content_aware_scale_selection_follows_tests;

#[cfg(test)]
#[path = "edit_menu_cmds/content_aware_scale_availability_tests.rs"]
mod content_aware_scale_availability_tests;
