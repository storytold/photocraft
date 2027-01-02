use super::rendering::{refresh_or_fail_in, unapplied_filter_names};
use super::source::source_bytes;
use super::{
    BlendMode, ColorMode, Document, EngineError, Layer, LayerContent, LayerId, LayerMask, Result, Session, SmartObject, Surface, Value, bad, json, layer_param,
    other, parse_blend,
};
use photocraft_doc::VarKind;

pub(super) fn smart(doc: &Document, id: LayerId) -> Result<&SmartObject> {
    match &doc.layer(id).ok_or(EngineError::NoLayer(id))?.content {
        LayerContent::Smart(sm) => Ok(sm),
        _ => Err(other("the layer is not a smart object")),
    }
}

pub(super) fn smart_mut(doc: &mut Document, id: LayerId) -> Result<&mut SmartObject> {
    match &mut doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?.content {
        LayerContent::Smart(sm) => Ok(sm),
        _ => Err(other("the layer is not a smart object")),
    }
}

/// Whether `l`'s filter mask can be painted (`"target":"filterMask"`): a smart object with smart
/// filters. Its filter mask need not exist yet: painting starts it white (Reveal All), the mask
/// Photoshop adds with the first smart filter.
pub fn filter_mask_paintable(l: &Layer) -> std::result::Result<(), String> {
    match &l.content {
        LayerContent::Smart(sm) if !sm.smart_filters.is_empty() => Ok(()),
        LayerContent::Smart(_) => Err(format!("smart object \"{}\" has no smart filters, so no filter mask", l.name)),
        other => Err(format!("the active layer is {} {} layer, not a smart object", other.article(), other.kind_name())),
    }
}

/// The filter mask surface of smart object `id` for painting into, made white (Reveal All) first
/// when the object has smart filters but no filter mask yet. The caller re-renders the object
/// afterwards ([`refresh_after_filter_mask_edit`]).
pub(crate) fn filter_mask_surface(doc: &mut Document, id: LayerId) -> Result<&mut Surface> {
    let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
    filter_mask_paintable(l).map_err(EngineError::Other)?;
    let sm = smart_mut_of(l)?;
    Ok(&mut sm.filter_mask.get_or_insert_with(LayerMask::reveal_all).surface)
}

/// Re-renders smart object `id` after its filter mask was painted, filled or filtered, so the
/// stroke shows (where the mask is black the smart filters don't). Part of the same history step.
#[cfg(test)]
pub(crate) fn refresh_after_filter_mask_edit(doc: &mut Document, id: LayerId) -> Result<()> {
    refresh_after_filter_mask_edit_in(doc, id, &crate::jobs::JobCtx::new())
}

pub(crate) fn refresh_after_filter_mask_edit_in(doc: &mut Document, id: LayerId, ctx: &crate::jobs::JobCtx) -> Result<()> {
    if let Some(LayerContent::Smart(sm)) = doc.layer(id).map(|l| &l.content) {
        refuse_kept_filter(sm, None)?;
        refresh_or_fail_in(doc, id, ctx)
    } else {
        Ok(())
    }
}

fn smart_mut_of(l: &mut Layer) -> Result<&mut SmartObject> {
    match &mut l.content {
        LayerContent::Smart(sm) => Ok(sm),
        _ => Err(other("the layer is not a smart object")),
    }
}

fn mask_from_selection(sel: &Surface) -> LayerMask {
    LayerMask { surface: sel.clone(), enabled: true, linked: true, density: 1.0, feather: 0.0 }
}

/// The first filter added without a selection brings a white (reveal-all) filter mask at the document's depth; a later
/// filter never brings back a mask the user deleted.
fn add_first_white_mask(sm: &mut SmartObject, selection: Option<&Surface>, depth: super::SampleType) -> Result<()> {
    if selection.is_none() && sm.filter_mask.is_none() && sm.smart_filters.is_empty() {
        sm.filter_mask = Some(crate::commands::mask_at_depth(LayerMask::reveal_all(), depth)?);
    }
    Ok(())
}

/// Appends a smart filter (from a `filter.*` command) and re-renders. A selection becomes the
/// filter mask, as in Photoshop. Without a renderable source the filter is applied to the cached
/// pixels (and still recorded).
pub(crate) fn add_smart_filter(doc: &mut Document, id: LayerId, sf: photocraft_doc::SmartFilter, selection: Option<&Surface>) -> Result<()> {
    add_smart_filter_in(doc, id, sf, selection, &crate::jobs::JobCtx::new())
}

/// Append a filter while retaining the job's cancellation context through its re-render.
pub(crate) fn add_smart_filter_in(
    doc: &mut Document,
    id: LayerId,
    sf: photocraft_doc::SmartFilter,
    selection: Option<&Surface>,
    ctx: &crate::jobs::JobCtx,
) -> Result<()> {
    ctx.check()?;
    let canvas = doc.bounds();
    let icc = crate::adjust_cmds::tone_profile(doc).cloned();
    let doc_mode = doc.mode;
    let doc_depth = doc.depth;
    let renderable = source_bytes(&doc.metadata, &smart(doc, id)?.source).is_some();
    let sm = smart_mut(doc, id)?;
    if renderable {
        refuse_kept_filter(sm, None)?;
        if let Some(sel) = selection
            && sm.filter_mask.is_none()
        {
            sm.filter_mask = Some(mask_from_selection(sel));
        } else {
            add_first_white_mask(sm, selection, doc_depth)?;
        }
        sm.smart_filters.push(sf);
        return refresh_filter_edit(doc, id, ctx);
    }
    // The first filter's white mask is made here too, so Delete and Disable Filter Mask are available whether or not the
    // source can be rendered.
    add_first_white_mask(sm, selection, doc_depth)?;
    // Applied to the cache, not rendered from the source: a Blur Gallery filter's pins are fractions of the canvas, not
    // of the object, and it is recorded as such.
    let mut sf = sf;
    if super::is_blur_gallery(&sf.command)
        && let Some(map) = sf.params.as_object_mut()
    {
        map.insert(super::PIN_SPACE.into(), json!("canvas"));
    }
    // A Blur Gallery filter's pins are fractions of the canvas whatever the selection is, as recorded (the re-render and the dialog, which ignores the selection on a smart layer, read them so too).
    // Offset, the filters that size their pattern by the canvas and Trace Contour use the canvas on a pixel layer as well.
    let by_canvas = super::is_blur_gallery(&sf.command) || crate::filters::params_for(&sf.command, &sf.params).is_some_and(|filter| filter.sizes_by_canvas());
    let bounds = selection.map(Surface::content_bounds).filter(|b| !b.is_empty() && !by_canvas).unwrap_or(canvas);
    let cache = sm.cache.as_ref().ok_or_else(|| other("smart object has no pixels"))?;
    // Desaturate rounds as the next render from the source will: by the filter mask the object has. A selection does not
    // become one here.
    let masked = sm.filter_mask.as_ref().is_some_and(super::rendering::mask_limits);
    let out = super::rendering::adjusted(&sf, &sf.params, cache, masked, icc.as_ref())
        .unwrap_or_else(|| {
            // Custom divides and rounds by the document's colour mode, which the cache's RGB format does not tell.
            photocraft_algo::paint::in_document_mode(Some(doc_mode), || {
                crate::filters::apply_filter_to_surface_in(&sf.command, &sf.params, cache, bounds, selection, canvas, ctx)
            })
        })?
        .ok_or_else(|| other(format!("unknown filter {}", sf.command)))?;
    sm.cache = Some(out);
    sm.smart_filters.push(sf);
    refresh_mockup_consumers(doc, id, ctx)
}

// ---------- smart filter editing ----------

/// Edits the smart filters of a smart object and re-renders it. The edit itself is instant, so its
/// errors (a bad index, say) are reported at once; the re-render runs as a background job when
/// started with `Session::start`, so the window keeps drawing (with progress, cancellable) while
/// a long filter stack recomputes.
pub(super) fn edit_filters(s: &mut Session, p: &Value, label: &str, f: impl FnOnce(&mut SmartObject) -> Result<()>) -> Result<Value> {
    edit_filters_then(s, p, label, f, |_| {})
}

/// [`edit_filters`] whose `then` runs on the session once the edit is committed: inline, or when the background job is
/// applied. A refused, failed or cancelled edit never runs it.
fn edit_filters_then(
    s: &mut Session,
    p: &Value,
    label: &str,
    f: impl FnOnce(&mut SmartObject) -> Result<()>,
    then: impl FnOnce(&mut Session) + Send + 'static,
) -> Result<Value> {
    edit_filters_excluding_then(
        s,
        p,
        label,
        |sm| {
            f(sm)?;
            Ok(None)
        },
        then,
    )
}

fn edit_filters_excluding(s: &mut Session, p: &Value, label: &str, f: impl FnOnce(&mut SmartObject) -> Result<Option<usize>>) -> Result<Value> {
    edit_filters_excluding_then(s, p, label, f, |_| {})
}

fn edit_filters_excluding_then(
    s: &mut Session,
    p: &Value,
    label: &str,
    f: impl FnOnce(&mut SmartObject) -> Result<Option<usize>>,
    then: impl FnOnce(&mut Session) + Send + 'static,
) -> Result<Value> {
    let id = layer_param(s, p)?;
    let current = smart(&s.active().ok_or(EngineError::NoDocument)?.doc, id)?;
    let mut edited = current.clone();
    let removed = f(&mut edited)?;
    if !edited.smart_filters.is_empty() {
        refuse_kept_filter(current, removed)?;
        refuse_unrenderable_filters(&edited.smart_filters, edited.filters_enabled)?;
    }
    crate::jobs::edit_job_then(
        s,
        label,
        move |doc, _, ctx| {
            let keeps_cache = mask_edit_keeps_cache(doc, id, &edited)?;
            *smart_mut(doc, id)? = edited;
            crate::layer_multi_cmds::validate_mockup_dependencies(doc, id)?;
            if keeps_cache {
                return Ok(());
            }
            refresh_filter_edit(doc, id, ctx)
        },
        move |s, ()| {
            then(s);
            Ok(json!({"layer": id.0}))
        },
    )
}

/// Add Filter Mask: the selection becomes the mask and is dropped; without one the mask is white.
pub(super) fn add_filter_mask(s: &mut Session, p: &Value) -> Result<Value> {
    let id = layer_param(s, p)?;
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    super::filter_mask_addable(s, id, smart(doc, id)?).map_err(EngineError::Other)?;
    let mask = doc.selection.as_ref().map_or_else(LayerMask::reveal_all, mask_from_selection);
    crate::jobs::edit_job(
        s,
        "Add Filter Mask",
        move |doc, _, ctx| {
            smart_mut(doc, id)?.filter_mask = Some(mask);
            doc.selection = None;
            refresh_filter_edit(doc, id, ctx)
        },
        move |()| json!({"layer": id.0}),
    )
}

/// Whether `edited` replaces smart object `id` without changing what a render would show, so the cached pixels stay as
/// they are: only its filter mask differs, before and after neither mask hides anything of the filtered result
/// ([`super::rendering::mask_limits`]), and the source cannot be rendered (a missing linked file), where the ordinary
/// re-render would refuse. With a renderable source the edit re-renders as usual.
fn mask_edit_keeps_cache(doc: &Document, id: LayerId, edited: &SmartObject) -> Result<bool> {
    let old = smart(doc, id)?;
    let limits = |m: &Option<LayerMask>| m.as_ref().is_some_and(super::rendering::mask_limits);
    Ok(source_bytes(&doc.metadata, &old.source).is_none()
        && old.source == edited.source
        && old.smart_filters == edited.smart_filters
        && old.filters_enabled == edited.filters_enabled
        && !limits(&old.filter_mask)
        && !limits(&edited.filter_mask))
}

fn refresh_filter_edit(doc: &mut Document, id: LayerId, ctx: &crate::jobs::JobCtx) -> Result<()> {
    refresh_or_fail_in(doc, id, ctx)?;
    refresh_mockup_consumers(doc, id, ctx)
}

fn refresh_mockup_consumers(doc: &mut Document, id: LayerId, ctx: &crate::jobs::JobCtx) -> Result<()> {
    for consumer in crate::layer_multi_cmds::affected_mockups(doc, &[id], false).into_iter().filter(|&layer| layer != id) {
        refresh_or_fail_in(doc, consumer, ctx)?;
    }
    Ok(())
}

/// A visible filter this build cannot re-render keeps its effect only in cached pixels.
pub(super) fn refuse_kept_filter(sm: &SmartObject, removed: Option<usize>) -> Result<()> {
    let kept = |index: usize, f: &photocraft_doc::SmartFilter| {
        sm.filters_enabled && f.visible && Some(index) != removed && crate::commands::find(&f.command).is_none()
    };
    if let Some((_, filter)) = sm.smart_filters.iter().enumerate().find(|(index, f)| kept(*index, f)) {
        let name = filter.params.get("name").and_then(Value::as_str).unwrap_or(&filter.command);
        // Deleting one of several kept filters re-renders without the others too, so "delete it
        // first" would send the user in a circle: they can only go together.
        let removed_is_kept =
            removed.and_then(|i| sm.smart_filters.get(i)).is_some_and(|f| sm.filters_enabled && f.visible && crate::commands::find(&f.command).is_none());
        let advice = if removed_is_kept { "clear the smart filters instead" } else { "delete it first" };
        return Err(other(format!("the {name} smart filter is not supported, so changing the smart filters would lose its effect; {advice}")));
    }
    Ok(())
}

/// A re-render can never bring a skipped effect into the pixels. Refuse newly enabled or copied
/// visible kept filters before changing the stack, instead of leaving later edits locked by the
/// imported-effect protection in [`refuse_kept_filter`]. Hidden and disabled records stay editable.
fn refuse_unrenderable_filters(filters: &[photocraft_doc::SmartFilter], enabled: bool) -> Result<()> {
    if let Some(name) = unapplied_filter_names(filters, enabled).next() {
        return Err(other(format!("the {name} smart filter is not supported, so PhotoCraft cannot render it when enabled")));
    }
    Ok(())
}

fn filter_index(cmd: &str, p: &Value, sm: &SmartObject) -> Result<usize> {
    let n = sm.smart_filters.len();
    if n == 0 {
        return Err(other("the smart object has no smart filters"));
    }
    match p.get("index") {
        None => Ok(n - 1),
        Some(v) => v.as_u64().map(|i| i as usize).filter(|i| *i < n).ok_or_else(|| bad(cmd, format!("`index` must be 0..{n} (0 = bottom filter)"))),
    }
}

pub(super) fn set_filter_visible(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "layer.smartFilter.setVisible";
    let sm = super::filter_target(s, p)?;
    let i = filter_index(CMD, p, sm)?;
    let f = &sm.smart_filters[i];
    let visible = p.get("visible").and_then(Value::as_bool).unwrap_or(!f.visible);
    let verb = if visible { "Enable" } else { "Disable" };
    let name = match f.command.as_str() {
        _ if f.params["__mockupSurface"] == true => "Mockup Settings",
        "image.adjustments.vibrance" => "Color and vibrance",
        command => crate::commands::find(command).map(|spec| spec.label).unwrap_or_else(|| f.params["name"].as_str().unwrap_or(command)),
    };
    let name = name.trim_end_matches('…').trim_end_matches("...");
    // A PSD filter stored without `Nm  ` is imported with an empty name.
    let name = if name.trim().is_empty() { "Smart filter" } else { name };
    let label = format!("{verb} Filter Effect ( {name} )");
    edit_filters(s, p, &label, |sm| {
        sm.smart_filters[i].visible = visible;
        Ok(())
    })
}

/// The Displace filter, whose map a smart filter keeps embedded in its params.
const DISPLACE: &str = "filter.distort.displace";

/// Merge a Shape Blur edit and resolve only geometry, before the cancellable re-render.
fn edited_shape_params(s: &Session, previous: &Value, patch: &Value) -> Result<Value> {
    let mut params = previous.clone();
    match (&mut params, patch) {
        (Value::Object(old), Value::Object(new)) => old.extend(new.clone()),
        (slot, new) => *slot = new.clone(),
    }
    // A changed selector replaces incompatible stored selectors and geometry. Explicit fields
    // in the patch still win; radius-only edits and echoed selectors keep portable geometry.
    let clear: &[&str] = if let Some(id) = patch.get("shapeId") {
        if Some(id) != previous.get("shapeId") { &["shapeName", "shapePath"] } else { &[] }
    } else if let Some(name) = patch.get("shapeName") {
        if Some(name) != previous.get("shapeName") { &["shapeId", "shapePath"] } else { &[] }
    } else if patch.get("shape").is_some() && patch.get("shapePath").is_none() {
        &["shapeId", "shapeName", "shapePath"]
    } else {
        &[]
    };
    if let Value::Object(map) = &mut params {
        for key in clear {
            if patch.get(*key).is_none() {
                map.remove(*key);
            }
        }
    }
    crate::filters_ext::resolve_shape_path(s, "filter.blur.shapeBlur", &mut params)?;
    Ok(params)
}

/// The part of the stack effect `new` that differs from the effect `stored` at its place, for checking an edit: its
/// `filter` and the settings whose value differs, so a stored value that an edit of another setting sends back is not
/// judged again. An effect of another filter, or one with nothing stored, is taken whole.
fn changed_settings(new: &Value, stored: Option<&Value>) -> Value {
    let (Some(filter), Some(stored)) = (new.get("filter"), stored) else { return new.clone() };
    if stored.get("filter") != Some(filter) {
        return new.clone();
    }
    let settings = |effect: &Value| effect.get("params").filter(|v| v.is_object()).unwrap_or(effect).as_object().cloned().unwrap_or_default();
    let before = settings(stored);
    let changed: serde_json::Map<String, Value> = settings(new).into_iter().filter(|(k, v)| before.get(k) != Some(v)).collect();
    json!({"filter": filter, "params": changed})
}

pub(super) fn set_filter_params(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "layer.smartFilter.setParams";
    let mut new = p.get("params").cloned().ok_or_else(|| bad(CMD, "pass `params` (merged into the filter's parameters, or replacing them with `replace`)"))?;
    // An editor holding all of a filter's settings replaces them, so a key it removed stops applying.
    let replace = p.get("replace").and_then(Value::as_bool).unwrap_or(false);
    let authorize = s.authorize;
    // A Displace given another open document as its map embeds that one in place of the old
    // (#7423). It is read here, before the edit, from the session; the request is authorized
    // first, as the merged params are below. A new `mapPath` stays a path (read next to the
    // document on each re-render) and only drops the old embedded map; an empty one, or a
    // negative `mapDocument` (the dialog's "None"), names no map.
    let new_map_asked = crate::filters_ext::map_document(&new).is_some();
    let new_path = crate::filters_ext::map_path(&new).is_some();
    let (displace, edited_params, color_balance_choice, label) = {
        let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
        let id = layer_param(s, p)?;
        super::lock_all(s, &[id])?;
        let sm = smart(doc, id)?;
        let f = sm.smart_filters.get(filter_index(CMD, p, sm)?).ok_or_else(|| bad(CMD, "no smart filter at this index"))?;
        if f.command == DISPLACE {
            super::mockup::validate_filter_edit(&f.params, &new, replace)?;
            super::mockup::strip_legacy_settings(&mut new);
        }
        // A texture file the edit names for the first time is read now, so a file that cannot be read refuses the edit
        // as the command refuses it (#30066); the request is authorized first, as a Displace map is.
        // The new values are checked as a new run checks them (a `textureFile` that is not a string is refused); the
        // stored ones keep decoding tolerantly.
        if f.command == crate::gallery_cmds::GALLERY || f.command.starts_with("filter.gallery.") {
            // Only the values the edit changes: an editor sends every stored value back, and a stored one another path wrote
            // is left as it was.
            let mut changed: serde_json::Map<String, Value> =
                new.as_object().into_iter().flatten().filter(|(k, v)| f.params.get(k.as_str()) != Some(*v)).map(|(k, v)| (k.clone(), v.clone())).collect();
            // A stack's effects one by one: an effect equal to the stored one at its place is not checked again, and of a
            // changed one only the settings that differ from the stored effect are.
            if let Some(Value::Array(effects)) = changed.get_mut("effects") {
                let stored = f.params.get("effects").and_then(Value::as_array);
                let mut kept = Vec::new();
                for (i, e) in effects.iter().enumerate() {
                    let before = stored.and_then(|s| s.get(i));
                    if before != Some(e) {
                        kept.push(changed_settings(e, before));
                    }
                }
                *effects = kept;
            }
            crate::gallery_cmds::validate_params(&f.command, &Value::Object(changed))?;
            if let Some(gate) = authorize {
                gate(&f.command, &new)?;
            }
            crate::gallery_cmds::check_new_textures(&f.command, &f.params, &new)?;
            // Another built-in texture picked without a file drops the stored file, as picking it in the window does.
            if !replace {
                crate::gallery_cmds::drop_replaced_texture(&f.command, &f.params, &mut new);
            }
        }
        let nothing = json!({});
        let previous = if replace { &nothing } else { &f.params };
        let edited_params = if f.command == "filter.blur.shapeBlur" {
            Some(edited_shape_params(s, previous, &new)?)
        } else if f.command == crate::lens_cmds::LENS {
            Some(crate::lens_cmds::edited_lens_params(s, &f.params, &new, replace)?)
        } else {
            None
        };
        let name = if f.params["__mockupSurface"] == true {
            "Mockup Settings".to_string()
        } else if f.command == "image.adjustments.vibrance" {
            "Color and vibrance".to_string()
        } else {
            crate::filter_layer::filter_name(&f.command)
        };
        // Changing a Color Balance filter's checkbox sets the session choice, as a layer's Properties do; an edit that sends
        // the checkbox as it already is (the dialog sends it with every tone) leaves the choice alone.
        let stored = f.params.get("preserveLuminosity").and_then(Value::as_bool).unwrap_or(true);
        let choice = (f.command == "image.adjustments.colorBalance")
            .then(|| new.get("preserveLuminosity").and_then(Value::as_bool).filter(|choice| *choice != stored))
            .flatten();
        (f.command == DISPLACE, edited_params, choice, format!("Edit Filter Effect ( {name} )"))
    };
    let new_map = if displace && new_map_asked {
        // The old embedded map, if the edit passed it back, gives way to the one named.
        let request = crate::filters_ext::displace_request(&new);
        if let Some(gate) = authorize {
            gate(DISPLACE, &request)?;
        }
        let mut fp = crate::filters::params_for(DISPLACE, &request).ok_or_else(|| bad(CMD, "unreadable Displace settings"))?;
        crate::filters_ext::resolve(s, &mut fp, &request)?;
        match fp {
            photocraft_algo::FilterParams::Displace { map, .. } => map,
            _ => None,
        }
    } else {
        None
    };
    edit_filters_then(
        s,
        p,
        &label,
        |sm| {
            let i = filter_index(CMD, p, sm)?;
            let f = &mut sm.smart_filters[i];
            if crate::commands::find(&f.command).is_none() {
                return Err(bad(CMD, "this smart filter isn't implemented in PhotoCraft: it is kept as is (it can only be deleted)"));
            }
            let old = f.params.clone();
            if let Some(params) = edited_params {
                f.params = params;
            } else if replace {
                // A Blur Gallery filter keeps the space its pins were recorded in unless the new params choose one: an
                // editor that holds the filter's settings may not know it, and dropping it would move the blur.
                let space = f.params.get(super::PIN_SPACE).cloned().filter(|_| super::is_blur_gallery(&f.command));
                f.params = new;
                if let (Some(space), Some(map)) = (space, f.params.as_object_mut()) {
                    map.entry(super::PIN_SPACE).or_insert(space);
                }
            } else {
                match (&mut f.params, new) {
                    (Value::Object(old), Value::Object(n)) => old.extend(n),
                    (slot, n) => *slot = n,
                }
            }
            if f.command == DISPLACE {
                if let Some(map) = &new_map {
                    f.params = photocraft_io::smart_map::displace_embed_map(&f.params, map)
                        .ok_or_else(|| bad(CMD, "the displacement map is too large to keep in a Smart Object's filter"))?;
                } else if new_path {
                    f.params = photocraft_io::smart_map::displace_without_map(&f.params);
                }
            }
            crate::filters::floor_new_maximum_radius(&f.command, &mut f.params, Some(&old));
            // As applying it does, the stored radius is the one the filter runs with (#30894).
            crate::filters::store_run_radius(&f.command, &mut f.params);
            // As applying it does: the re-render can't read the document's alpha channels.
            if f.command == "filter.blur.lensBlur" && f.params.get("depthMap").and_then(Value::as_str) == Some("channel") {
                return Err(EngineError::Other(crate::filters::LENS_BLUR_CHANNEL_ON_SMART.into()));
            }
            // Authorize the underlying command with the complete merged params, including paths
            // already stored in the document, before committing the edit or starting a worker.
            if let Some(gate) = authorize {
                gate(&f.command, &f.params)?;
            }
            Ok(())
        },
        move |s| {
            if let Some(choice) = color_balance_choice {
                s.edit_state.color_balance_preserve_luminosity = Some(choice);
            }
        },
    )
}

pub(super) fn blending_options(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "layer.smartFilter.blendingOptions";
    let blend = match p.get("blend").and_then(Value::as_str) {
        Some(b) => Some(parse_blend(b).filter(|m| *m != BlendMode::PassThrough).ok_or_else(|| bad(CMD, format!("unknown blend mode `{b}`")))?),
        None => None,
    };
    // Scripts can still set the modes greyed in Lab and Grayscale at 8 bits.
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    if let Some(mode) = blend
        && doc.mode == super::ColorMode::Rgb
        && doc.depth == super::SampleType::F32
    {
        crate::pixel_fill::check_mode_available(CMD, doc, mode)?;
    }
    let opacity = p.get("opacity").and_then(Value::as_f64).map(|o| if o > 1.0 { o / 100.0 } else { o } as f32);
    edit_filters(s, p, "Smart Filter Blending Options", |sm| {
        let i = filter_index(CMD, p, sm)?;
        let f = &mut sm.smart_filters[i];
        if let Some(b) = blend {
            f.blend = b;
        }
        if let Some(o) = opacity {
            f.opacity = o.clamp(0.0, 1.0);
        }
        Ok(())
    })
}

pub(super) fn delete_filter(s: &mut Session, p: &Value) -> Result<Value> {
    edit_filters_excluding(s, p, "Delete Smart Filter", |sm| {
        let i = filter_index("layer.smartFilter.delete", p, sm)?;
        sm.smart_filters.remove(i);
        if sm.smart_filters.is_empty() {
            sm.drop_filter_mask();
        }
        Ok(Some(i))
    })
}

pub(super) fn move_filter(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "layer.smartFilter.move";
    edit_filters(s, p, "Move Smart Filter", |sm| {
        let i = filter_index(CMD, p, sm)?;
        let n = sm.smart_filters.len();
        let to = p.get("to").and_then(Value::as_u64).map(|t| t as usize).filter(|t| *t < n).ok_or_else(|| bad(CMD, format!("`to` must be 0..{n}")))?;
        let f = sm.smart_filters.remove(i);
        sm.smart_filters.insert(to, f);
        Ok(())
    })
}

/// Whether smart filters dragged from another layer can land on layer `id`: a smart object takes them as it is, and
/// a pixel, type, shape or fill layer is converted to a smart object as they land (#12991), where Convert to Smart
/// Object is available (not in Bitmap or Indexed Color mode). As an empty layer is, a type layer with a Text
/// Replacement variable is offered the drop and `layer.smartFilter.transfer` refuses it with the reason.
pub fn takes_smart_filters(doc: &Document, id: LayerId) -> bool {
    doc.layer(id).is_some_and(|l| matches!(l.content, LayerContent::Smart(_)) || converts_for_smart_filters(doc, l))
}

/// The Text Replacement variable bound to type layer `l`, if it has one. Data sets replace the text of a type layer
/// only, so converting it would leave the variable doing nothing while applying a set still reports success.
fn text_variable<'a>(doc: &'a Document, l: &Layer) -> Option<&'a str> {
    if !matches!(l.content, LayerContent::Text(_)) {
        return None;
    }
    doc.variables.defs.iter().find(|d| d.layer == l.id && d.kind == VarKind::TextReplacement).map(|d| d.name.as_str())
}

/// A layer that a smart filter drop converts to a smart object first (#12991).
fn converts_for_smart_filters(doc: &Document, l: &Layer) -> bool {
    l.frame.is_none()
        && !matches!(doc.mode, ColorMode::Bitmap | ColorMode::Indexed)
        && matches!(l.content, LayerContent::Raster(_) | LayerContent::Text(_) | LayerContent::Shape(_) | LayerContent::Fill(_))
}

const TRANSFER: &str = "layer.smartFilter.transfer";

/// A `layer.smartFilter.transfer` call that passed its checks: the source smart object, the target (`convert`: not a
/// smart object yet) and the filter named (`index`; none: all of them).
struct Transfer<'a> {
    plan: Plan,
    src: &'a SmartObject,
}

/// What a checked transfer does, owned so that the edit job can carry it.
#[derive(Clone, Copy)]
struct Plan {
    from: LayerId,
    to: LayerId,
    copy: bool,
    convert: bool,
    index: Option<usize>,
}

/// Every refusal of `layer.smartFilter.transfer` that reads the document only, in the order the command gives them.
fn check_transfer<'a>(doc: &'a Document, p: &Value) -> Result<Transfer<'a>> {
    const CMD: &str = TRANSFER;
    let id_of = |key: &str| p.get(key).and_then(Value::as_u64).map(LayerId).ok_or_else(|| bad(CMD, format!("`{key}` must be a layer id")));
    let (from, to) = (id_of("from")?, id_of("to")?);
    if from == to {
        return Err(bad(CMD, "the smart filters are already on that layer"));
    }
    // The other `layer.smartFilter.*` commands name a filter `index`; here a guessed `index`
    // would otherwise be dropped and every filter moved.
    if p.get("index").is_some() {
        return Err(bad(CMD, "name the filter with `filter` (no `filter`: all of them)"));
    }
    let copy = p.get("copy").and_then(Value::as_bool).unwrap_or(false);
    let src = smart(doc, from)?;
    let target = doc.layer(to).ok_or(EngineError::NoLayer(to))?;
    let convert = !matches!(target.content, LayerContent::Smart(_));
    // A converted layer becomes a smart object with its filters enabled.
    let mut dst_enabled = true;
    if convert {
        if !converts_for_smart_filters(doc, target) {
            return Err(bad(CMD, "smart filters can only be dropped on a smart object or on a layer Convert to Smart Object takes"));
        }
        if let Some(name) = text_variable(doc, target) {
            return Err(other(format!(
                "the type layer has the Text Replacement variable `{name}`, which would stop working on a smart object; remove the variable first"
            )));
        }
    } else {
        let dst = smart(doc, to)?;
        refuse_kept_filter(dst, None)?;
        dst_enabled = dst.filters_enabled;
    }
    if !copy {
        refuse_kept_filter(src, None)?;
    }
    let n = src.smart_filters.len();
    if n == 0 {
        return Err(other("the smart object has no smart filters"));
    }
    let index = match p.get("filter") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_u64().map(|i| i as usize).filter(|i| *i < n).ok_or_else(|| bad(CMD, format!("`filter` must be 0..{n} (0 = bottom filter)")))?),
    };
    // A mockup filter that takes the target as its base or depth input would read the layer it sits on. A converted
    // target is retargeted to the new smart object, so it is the same cycle; the longer ones are found by the
    // dependency check of `place_filters`, which the admit hook runs on the document as shown while a piece floats.
    let moved = index.map_or(src.smart_filters.as_slice(), |i| std::slice::from_ref(&src.smart_filters[i]));
    refuse_unrenderable_filters(moved, dst_enabled)?;
    if moved.iter().any(|f| super::mockup::reads_layer(f, to)) {
        return Err(other(crate::layer_multi_cmds::MOCKUP_CYCLE));
    }
    Ok(Transfer { plan: Plan { from, to, copy, convert, index }, src })
}

/// The filters a transfer takes from `src` (the one at `index`, else all of them with the filter mask).
fn moved_filters(src: &SmartObject, index: Option<usize>) -> (Vec<photocraft_doc::SmartFilter>, Option<photocraft_doc::LayerMask>) {
    match index {
        Some(i) => (vec![src.smart_filters[i].clone()], None),
        None => (src.smart_filters.clone(), src.filter_mask.clone()),
    }
}

/// A filter mask that still is the white one a smart object's first filter brings: enabled, no painted
/// tiles, exactly white default, full density, no feather.
fn is_untouched_white_mask(m: &LayerMask) -> bool {
    m.enabled && m.density == 1.0 && m.feather == 0.0 && m.surface.tile_count() == 0 && m.surface.default_pixel().first().is_some_and(|v| *v == 1.0)
}

/// The edit of a transfer on `doc`, up to the mockup dependency check: converts the target when it is not a smart
/// object yet (`active` follows it), adds the filters (and the source mask when the target has none or only the
/// untouched white one), takes them off the source unless copied, and refuses a mockup cycle. Returns the smart
/// object that holds the filters.
fn place_filters(
    doc: &mut Document,
    active: &mut Option<LayerId>,
    t: Plan,
    mut filters: Vec<photocraft_doc::SmartFilter>,
    mask: Option<photocraft_doc::LayerMask>,
) -> Result<LayerId> {
    let to = if t.convert {
        let smart = super::placing::convert_layer(doc, t.to)?;
        if *active == Some(t.to) {
            *active = Some(smart);
        }
        // The conversion retargets the mockup inputs of filters in the document; these were captured
        // before it, so they follow too (a mockup filter dropped on its own base is then a cycle).
        super::mockup::retarget_filter_inputs(&mut filters, t.to, smart);
        smart
    } else {
        t.to
    };
    let dst = smart_mut(doc, to)?;
    dst.smart_filters.extend(filters);
    if mask.is_some() && dst.filter_mask.as_ref().is_none_or(is_untouched_white_mask) {
        dst.filter_mask = mask;
    }
    if !t.copy {
        let src = smart_mut(doc, t.from)?;
        match t.index {
            Some(i) => {
                src.smart_filters.remove(i);
                if src.smart_filters.is_empty() {
                    src.drop_filter_mask();
                }
            }
            None => {
                src.smart_filters.clear();
                src.drop_filter_mask();
            }
        }
    }
    crate::layer_multi_cmds::validate_mockup_dependencies(doc, to)?;
    Ok(to)
}

/// Re-renders what a transfer changed, as its edit does: the target (the source too when the filters move) and every
/// mockup that reads them, the mockups last. Fails when a render gives no pixels (a source that cannot be read, a
/// filter that cannot apply). `to` is the smart object that holds the filters.
fn refresh_transfer(doc: &mut Document, from: LayerId, to: LayerId, copy: bool, ctx: &crate::jobs::JobCtx) -> Result<()> {
    let changed = if copy { vec![to] } else { vec![from, to] };
    let mockups = crate::layer_multi_cmds::affected_mockups(doc, &changed, false);
    for &id in changed.iter().filter(|id| !mockups.contains(id)).chain(mockups.iter()) {
        refresh_or_fail_in(doc, id, ctx)?;
    }
    Ok(())
}

/// The transfer's refusals, given before a floating selection drops (`Session::admit`), so a refused drop leaves the
/// piece floating: no drop, no History step. The empty-layer, mockup-cycle and re-render refusals need the layers as
/// the drop leaves them: while a piece floats, the whole edit, re-render included, is tried on the document as shown
/// with the piece dropped, so an empty target, a longer mockup cycle and a source or filter that renders nothing are
/// refused too. Without a piece, the command's own edit refuses them and changes nothing.
pub(crate) fn admit_transfer(s: &Session, id: &str, p: &Value) -> Result<()> {
    match s.active() {
        Some(st) if id == TRANSFER => {
            let t = check_transfer(&st.doc, p)?;
            if let Some(mut shown) = crate::float_cmds::displayed(st, (0, 0)) {
                let (filters, mask) = moved_filters(t.src, t.plan.index);
                let to = place_filters(&mut shown, &mut None, t.plan, filters, mask)?;
                refresh_transfer(&mut shown, t.plan.from, to, t.plan.copy, &crate::jobs::JobCtx::new())?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Dragging smart filters onto another smart object in the Layers panel (#4271): they move there,
/// or are copied with `copy` (⌥-drag in Photoshop). One filter (`filter`) lands on top of the
/// target's filters; all of them (the Smart Filters row) are added on top too, with the filter
/// mask when the target has none or only the untouched white one (a painted, selection-made,
/// disabled or adjusted target mask is kept). Both smart objects are re-rendered in one undo step.
/// A pixel, type, shape or fill target is converted to a smart object first, in the same undo step, as
/// the reference application does (#12991); a type layer with a Text Replacement variable is
/// refused, so the variable keeps working.
pub(super) fn transfer_filters(s: &mut Session, p: &Value) -> Result<Value> {
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let Transfer { plan, src } = check_transfer(doc, p)?;
    let Plan { from, to, copy, index, .. } = plan;
    let (filters, mask) = moved_filters(src, index);
    let label = match (copy, index.is_some()) {
        (true, true) => "Copy Smart Filter",
        (true, false) => "Copy Smart Filters",
        (false, true) => "Move Smart Filter",
        (false, false) => "Move Smart Filters",
    };
    // The layer selection as the drop found it: the edit's own selection fix-up runs before `finish` and would drop
    // the replaced layer (or the rest of a multi-selection), so the converted layer takes its place in this one.
    let selection = s.active().map(|st| st.selected_layers.clone()).unwrap_or_default();
    crate::jobs::edit_job_then(
        s,
        label,
        move |doc, active, ctx| {
            let to = place_filters(doc, active, plan, filters, mask)?;
            refresh_transfer(doc, from, to, copy, ctx)?;
            Ok(to)
        },
        move |s, target| {
            if target != to
                && let Some(st) = s.active()
            {
                // The converted layer keeps its place in the layer selection, as Convert to Smart Object's result does.
                let selection = selection.into_iter().map(|id| if id == to { target } else { id }).collect();
                let active = st.active_layer;
                crate::layer_multi_cmds::reselect(s, selection, active);
            }
            Ok(json!({"from": from.0, "to": target.0, "converted": target != to}))
        },
    )
}
