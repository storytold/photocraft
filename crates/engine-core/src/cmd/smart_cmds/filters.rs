use super::rendering::{refresh_or_fail_in, unapplied_filter_names};
use super::source::source_bytes;
use super::{
    BlendMode, Document, EngineError, Layer, LayerContent, LayerId, LayerMask, Result, Session, SmartObject, Surface, Value, bad, json, layer_param, other,
    parse_blend,
};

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
pub(crate) fn filter_mask_paintable(l: &Layer) -> std::result::Result<(), String> {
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
    let renderable = source_bytes(&doc.metadata, &smart(doc, id)?.source).is_some();
    let sm = smart_mut(doc, id)?;
    if renderable {
        refuse_kept_filter(sm, None)?;
        if let Some(sel) = selection
            && sm.filter_mask.is_none()
        {
            sm.filter_mask = Some(mask_from_selection(sel));
        }
        sm.smart_filters.push(sf);
        return refresh_filter_edit(doc, id, ctx);
    }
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
    let out = super::rendering::adjusted(&sf, &sf.params, cache, icc.as_ref())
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
            *smart_mut(doc, id)? = edited;
            crate::layer_multi_cmds::validate_mockup_dependencies(doc, id)?;
            refresh_filter_edit(doc, id, ctx)
        },
        move |s, ()| {
            then(s);
            Ok(json!({"layer": id.0}))
        },
    )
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
fn refuse_kept_filter(sm: &SmartObject, removed: Option<usize>) -> Result<()> {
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
    edit_filters(s, p, "Smart Filter Visibility", |sm| {
        let i = filter_index(CMD, p, sm)?;
        let f = &mut sm.smart_filters[i];
        f.visible = p.get("visible").and_then(Value::as_bool).unwrap_or(!f.visible);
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

pub(super) fn set_filter_params(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "layer.smartFilter.setParams";
    let mut new = p.get("params").cloned().ok_or_else(|| bad(CMD, "pass `params` (merged into the filter's parameters, or replacing them with `replace`)"))?;
    // An editor holding all of a filter's settings replaces them, so a key it removed stops applying.
    let replace = p.get("replace").and_then(Value::as_bool).unwrap_or(false);
    let authorize = s.authorize;
    // `replace` sets the filter's whole settings, so they must be an object (without `replace`, a
    // non-object `params` still takes the slot, as before).
    if replace && !new.is_object() {
        return Err(bad(CMD, "`replace` needs `params` to be an object holding the filter's complete settings"));
    }
    let mode = s.active().ok_or(EngineError::NoDocument)?.doc.mode;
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
            if replace {
                // The settings stand alone, so they must read as this filter's: a key left out takes its
                // default, a wrong type or out-of-range value is refused before the filter is changed.
                let settings = edited_params.as_ref().unwrap_or(&new);
                // The check reads a Color Lookup's `file`, so the settings are authorized before it.
                if let Some(gate) = authorize {
                    gate(&f.command, settings)?;
                }
                validate_replacement(CMD, &f.command, &f.params, settings, mode)?;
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
                    (Value::Object(old), Value::Object(n)) => {
                        // `method` wins over the legacy `relative` within one call; a stored `method` must not win over
                        // the `relative` this edit asks for.
                        if f.command == crate::adjust_cmds::SELECTIVE_COLOR_ID && n.get("relative").is_some_and(Value::is_boolean) && !n.contains_key("method")
                        {
                            old.remove("method");
                        }
                        old.extend(n);
                    }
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

/// Checks that `new` can stand alone as the settings of smart filter `command` (see `replace`).
/// Adjustments are read as the renderer reads them; any other filter that read its old settings must
/// read the new ones (a filter we can't read at all is kept as is, so it isn't judged).
fn validate_replacement(cmd: &str, command: &str, old: &Value, new: &Value, mode: photocraft_doc::ColorMode) -> Result<()> {
    if let Some(kind) = command.strip_prefix("image.adjustments.") {
        return match kind {
            "shadowsHighlights" | "desaturate" | "equalize" => crate::filters::validate_params(command, new),
            "replaceColor" => {
                crate::filters::validate_params(command, new)?;
                crate::adjust_cmds::validate_replace_color_smart(new)
            }
            _ => {
                let new = crate::adjust_cmds::with_stored_lookup_file(kind, new)?;
                crate::adjust_params::from_params(kind, &new, None, mode).map(drop)
            }
        };
    }
    // The same range and type checks a fresh run of the filter gets: `params_for` defaults or clamps
    // a bad value (a text `radius`, 5000), which would commit settings other than the ones rendered.
    crate::filters::validate_params(command, new)?;
    if crate::filters::params_for(command, old).is_some() && crate::filters::params_for(command, new).is_none() {
        return Err(bad(cmd, format!("the new settings aren't valid for {command}")));
    }
    Ok(())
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
    let sm = smart(&s.active().ok_or(EngineError::NoDocument)?.doc, layer_param(s, p)?)?;
    let i = filter_index(CMD, p, sm)?;
    // Dialog filters carry the menu ellipsis. Keep the existing history name for immediate filters.
    let installed = crate::commands::find(&sm.smart_filters[i].command);
    let name = installed.and_then(|spec| spec.label.strip_suffix('…'));
    let label = name.map(|name| format!("Edit Filter Blending Options( {name} )"));
    edit_filters(s, p, label.as_deref().unwrap_or("Smart Filter Blending Options"), |sm| {
        let f = &mut sm.smart_filters[i];
        // A hidden imported effect without an installed command can still store blending but cannot be rendered.
        if installed.is_some() && sm.filters_enabled && p.get("showFilter").and_then(Value::as_bool) == Some(true) {
            f.visible = true;
        }
        if let Some(b) = blend {
            f.blend = b;
        }
        if let Some(o) = opacity {
            f.opacity = o.clamp(0.0, 1.0);
        }
        Ok(())
    })
}

#[cfg(test)]
#[path = "tests/blend_history_name.rs"]
mod blend_history_name;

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

/// Dragging smart filters onto another smart object in the Layers panel (#4271): they move there,
/// or are copied with `copy` (⌥-drag in Photoshop). One filter (`filter`) lands on top of the
/// target's filters; all of them (the Smart Filters row) are added on top too, with the filter
/// mask when the target has none. Both smart objects are re-rendered in one undo step.
pub(super) fn transfer_filters(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "layer.smartFilter.transfer";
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
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let src = smart(doc, from)?;
    let dst = smart(doc, to).map_err(|_| bad(CMD, "smart filters can only be dropped on a smart object"))?;
    refuse_kept_filter(dst, None)?;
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
    let (filters, mask) = match index {
        Some(i) => (vec![src.smart_filters[i].clone()], None),
        None => (src.smart_filters.clone(), src.filter_mask.clone()),
    };
    refuse_unrenderable_filters(&filters, dst.filters_enabled)?;
    let label = match (copy, index.is_some()) {
        (true, true) => "Copy Smart Filter",
        (true, false) => "Copy Smart Filters",
        (false, true) => "Move Smart Filter",
        (false, false) => "Move Smart Filters",
    };
    crate::jobs::edit_job(
        s,
        label,
        move |doc, _, ctx| {
            let dst = smart_mut(doc, to)?;
            dst.smart_filters.extend(filters);
            if dst.filter_mask.is_none() {
                dst.filter_mask = mask;
            }
            if !copy {
                let src = smart_mut(doc, from)?;
                match index {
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
            let changed = if copy { vec![to] } else { vec![from, to] };
            let mockups = crate::layer_multi_cmds::affected_mockups(doc, &changed, false);
            for &id in changed.iter().filter(|id| !mockups.contains(id)).chain(mockups.iter()) {
                refresh_or_fail_in(doc, id, ctx)?;
            }
            Ok(())
        },
        move |()| json!({"from": from.0, "to": to.0}),
    )
}
