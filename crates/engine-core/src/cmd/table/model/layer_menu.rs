use std::collections::HashSet;

use crate::cmd::{
    Adjustment, Color, ColorMode, CommandSpec, EngineError, Fill, Layer, LayerContent, LayerId, LayerMask, Result, Session, Value, adjustment_kind, arrange,
    bad, cmyk_param, color_param, has_doc, has_layer, has_selection, json, layer_copy, layer_panel_option, layer_param, mask_new_layer, merge_down,
    merge_group, move_mask, parse_blend, set_clipped, set_mask, set_mask_and_deselect,
};
use photocraft_color::BlendMode;
use photocraft_doc::{Document, LabelColor};

mod replace_adjustment;
mod reset_adjustment;

/// Layer menu, first run: new layers and groups to the solid color fill layer.
pub fn specs_before_gradient() -> Vec<CommandSpec> {
    [creation(), duplication(), deletion_and_selection(), order_and_clipping(), masks(), merging(), solid_color_fill()].into_iter().flatten().collect()
}

/// Layer menu, last run: adjustment layers, move and translate.
pub fn specs_after_gradient() -> Vec<CommandSpec> {
    [adjustments(), vec![replace_adjustment::spec(), reset_adjustment::spec()], placement()].into_iter().flatten().collect()
}

/// New layers and groups, and grouping the selected layers.
fn creation() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "layer.new.layer",
            "Layer…",
            ["Layer", "New"],
            Some("Cmd+Shift+N"),
            r##"{"name":str?,"clipToPrevious":bool=false (Use Previous Layer to Create Clipping Mask; inside a clip group the layer joins it anyway),"color":"none|red|orange|yellow|green|seafoam|blue|indigo|magenta|fuchsia|violet|gray"="none","mode":"Normal|Multiply|…"="Normal","opacity":0..1=1,"fillNeutral":bool=false (fill with the mode's neutral color: modes without one are an error),"position":"above|below"="above" (below: the Layers panel's Cmd/Ctrl-click; never under the Background)} (above the active layer, or the top layer inside it when it is an open group)"##,
            crate::new_layer::enabled,
            crate::new_layer::run
        ),
        cmd!(
            "layer.new.group",
            "Group…",
            ["Layer", "New"],
            None,
            r##"{"name":text?,"color":"none|red|orange|yellow|green|seafoam|blue|indigo|magenta|fuchsia|violet|gray"="none","mode":str="passThrough" (blend mode),"opacity":0..100=100 (percent),"position":"above|below"="above" (below: the active layer, never under the Background)} (above the top selected layer for non-group siblings, otherwise above the active layer, also when it is an open group; inside the group when the active layer is in one; above a clipping stack instead of splitting it)"##,
            crate::edit_cmds::layer_new_mode_enabled,
            |s, p| {
                let opts = crate::group_options::GroupOptions::parse("layer.new.group", p)?;
                let below = crate::group_options::below("layer.new.group", p)?;
                let place = if below { crate::layer_place::Place::Below } else { crate::layer_place::Place::NewGroup };
                let top = if below { None } else { s.active().and_then(|st| crate::layer_place::selected_siblings_top(&st.doc, st.selected_layers())) };
                let id = s.edit("New Group", |doc, active| {
                    let name = opts.name.clone().unwrap_or_else(|| doc.next_numbered_layer_name("Group"));
                    let mut group = Layer::group(name, vec![]);
                    opts.apply(&mut group, false);
                    let bg = crate::background_cmds::background_id(doc);
                    // An expanded group (not an artboard) takes New Layer inside it, but a new group goes directly above it.
                    let anchor = top.or(*active);
                    let open_group =
                        anchor.and_then(|a| doc.layer(a)).is_some_and(|l| l.artboard().is_none() && matches!(&l.content, LayerContent::Group(g) if g.expanded));
                    let place = if open_group && matches!(place, crate::layer_place::Place::Auto | crate::layer_place::Place::NewGroup) {
                        crate::layer_place::Place::Above
                    } else {
                        place
                    };
                    let id = crate::layer_place::insert_new(doc, anchor, group, place);
                    crate::background_cmds::keep_background_at_bottom(bg, doc)?;
                    *active = Some(id);
                    Ok(id)
                })?;
                Ok(json!({ "layer": id.0 }))
            }
        ),
        cmd!(
            "layer.groupLayers",
            "Group Layers",
            ["Layer"],
            Some("Cmd+G"),
            r##"{"layer":id?,"name":text?,"color":"none|red|orange|yellow|green|seafoam|blue|indigo|magenta|fuchsia|violet|gray"="none","mode":str="passThrough" (blend mode),"opacity":0..100=100 (percent)} (no layer: every selected layer; the new group starts open for one layer or group, closed for two or more)"##,
            crate::layer_multi_cmds::can_group_layers,
            crate::layer_multi_cmds::group_layers
        ),
    ]
}

/// Duplicate Layer needs an active layer, and is disabled in Bitmap, Indexed Color and Multichannel
/// documents, as the Layer › New entries are (#27888).
fn can_duplicate(s: &Session) -> std::result::Result<(), String> {
    crate::edit_cmds::layer_new_mode_enabled(s)?;
    has_layer(s)
}

/// Duplicate Layer, into the same document or a new one.
fn duplication() -> Vec<CommandSpec> {
    vec![cmd!(
        "layer.duplicate",
        "Duplicate Layer…",
        ["Layer"],
        None,
        r##"{"layer":id?,"inPlace":bool=false (artboards: keep the copy on the original instead of beside it),"withLinks":bool=false (also copy every layer linked to a selected one; the copies are linked only among themselves, as the Move tool's Alt-drag copies; not with "document":"new"),"name":str? (one copy: its name; ignored for the Background copied with "document":"new", which keeps its own name),"document":index|"new"=same document (Photoshop's Destination: "new" makes a new document the size of this canvas holding just the copies),"documentName":str? (the new document's name),"artboard":str? (one layer that is not a group, in the same document: another artboard, by name, the topmost of that name: the copy goes on top of it, at its place relative to its own artboard, or to the canvas outside every artboard, centred when that puts it wholly off; the layer's own artboard changes nothing),"artboardId":int? (the same by layer id, instead of `artboard`: exact when several artboards share a name)} (no layer: every selected layer)"##,
        can_duplicate,
        |s, p| {
            let with_links = p.get("withLinks").and_then(Value::as_bool).unwrap_or(false);
            let to_board = ["artboard", "artboardId"].iter().any(|key| p.get(key).is_some_and(|v| !v.is_null()));
            if to_board && (with_links || p.get("document").and_then(Value::as_str) == Some("new") || crate::layer_multi_cmds::multi(s, p)) {
                return Err(EngineError::BadParams {
                    cmd: "layer.duplicate".into(),
                    msg: "an artboard takes one layer of the same document, without `withLinks`".into(),
                });
            }
            if let Some(d) = p.get("document") {
                if d.as_str() == Some("new") {
                    if with_links {
                        return Err(EngineError::BadParams {
                            cmd: "layer.duplicate".into(),
                            msg: "`withLinks` is not supported with \"document\": \"new\"".into(),
                        });
                    }
                    return crate::layer_copy_cmds::duplicate_to_new_document(s, p);
                }
                let same = d.as_u64().is_some_and(|i| s.active_index().is_some_and(|a| i == a as u64));
                if !same {
                    return Err(EngineError::BadParams {
                        cmd: "layer.duplicate".into(),
                        msg: if d.as_u64().is_some() {
                            "the destination is another open document (use layer.copyToDocument)".into()
                        } else {
                            "`document` must be a document index or \"new\"".into()
                        },
                    });
                }
            }
            let in_place = p.get("inPlace").and_then(Value::as_bool).unwrap_or(false);
            let name = p.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()).map(str::to_string);
            if p.get("layer").is_none() && with_links {
                return crate::layer_multi_cmds::duplicate_selected_with_links(s, in_place, name.as_deref(), "Duplicate Layers");
            }
            if crate::layer_multi_cmds::multi(s, p) {
                return crate::layer_multi_cmds::duplicate_selected(s, in_place, "Duplicate Layer");
            }
            let id = layer_param(s, p)?;
            let add_copy = layer_panel_option(s, "addCopyToCopiedLayersAndGroups", true);
            // The dialog offers Duplicate Layer's own name: only a different one was typed (#9023).
            let mut typed = None;
            let mut shift = (0, 0);
            let nid = s.edit("Duplicate Layer", |doc, active| {
                let board = crate::layer_copy_cmds::duplicate_board(doc, id, p)?;
                let mut dup = layer_copy(doc, id, add_copy)?;
                if let Some(name) = name.as_ref().filter(|n| **n != dup.name) {
                    dup.name.clone_from(name);
                    typed = Some(name.clone());
                }
                let nid = match board {
                    Some(board) => crate::layer_copy_cmds::insert_on_board(doc, id, dup, board)?,
                    None => doc.insert_above(Some(id), dup),
                };
                crate::clip_group::release_above_copy(doc, nid);
                // A lone copy joins its original's link group, as in the reference application (#11217).
                crate::layer_multi_cmds::relink_copies(doc, &[nid])?;
                if !in_place {
                    shift = crate::artboard_cmds::place_copy(doc, nid)?;
                }
                *active = Some(nid);
                Ok(nid)
            })?;
            crate::artboard_cmds::follow_shift(s, shift);
            if let Some(name) = typed {
                crate::type_cmds::note_typed_name(s, nid, &name);
            }
            Ok(json!({ "layer": nid.0 }))
        }
    )]
}

/// `layer.delete`: one layer, or every selected one. A group's step is named Delete Group (#17361),
/// an artboard's that goes with its contents Delete Artboard (#30866), and a group's with `deleteKey`
/// Delete Layer, as the Delete key on the canvas asks (#30498).
/// With `groupOnly` the group goes and its children take its place in the stack, the topmost
/// one active; without it the group goes with its contents and the row below becomes active.
/// A layer that was alone in its group leaves that group active (#32055).
/// `targetColors` in Quick Mask, as the Delete key asks: the colour channels are active afterwards, not the Quick Mask.
fn delete_layer(s: &mut Session, p: &Value) -> Result<Value> {
    let target_colors = p.get("targetColors").and_then(Value::as_bool).unwrap_or(false)
        && s.active().is_some_and(|st| st.doc.quick_mask.is_some() && st.doc.mode != ColorMode::Multichannel);
    if !target_colors {
        return remove_layers(s, p);
    }
    let before = crate::channel_cmds::view_before_step(s);
    let reply = remove_layers(s, p)?;
    crate::channel_cmds::activate_colors_after_delete(s, before);
    Ok(reply)
}

fn remove_layers(s: &mut Session, p: &Value) -> Result<Value> {
    let group_only = p.get("groupOnly").and_then(Value::as_bool).unwrap_or(false);
    if crate::layer_multi_cmds::multi(s, p) {
        if group_only {
            return Err(EngineError::Other("groupOnly deletes one group: name it with \"layer\" or select only the group".into()));
        }
        return crate::layer_multi_cmds::delete_selected(s);
    }
    let id = layer_param(s, p)?;
    let layer = s.active().and_then(|st| st.doc.layer(id));
    let is_group = layer.is_some_and(|l| matches!(l.content, LayerContent::Group(_)));
    let is_artboard = layer.is_some_and(|l| l.artboard().is_some());
    if group_only && !is_group {
        return Err(EngineError::Other("groupOnly needs a group; this layer is not one".into()));
    }
    let by_key = !group_only && p.get("deleteKey").and_then(Value::as_bool).unwrap_or(false);
    let name = match (is_group && !by_key, is_artboard && !group_only) {
        (_, true) => "Delete Artboard",
        (true, false) => "Delete Group",
        (false, false) => "Delete Layer",
    };
    s.edit(name, |doc, active| {
        let neighbours = crate::layer_multi_cmds::deletion_neighbours(doc, id);
        let before = crate::clip_group::Before::read(doc, &[id]);
        let bound = crate::variables_cmds::bound_layers(doc);
        let path = doc.path_of(id).ok_or(EngineError::NoLayer(id))?;
        let mut removed = doc.remove(id).ok_or(EngineError::NoLayer(id))?;
        let mut top = None;
        if group_only && let Some(children) = removed.children_mut() {
            let (&index, parent) = path.split_last().ok_or(EngineError::NoLayer(id))?;
            let siblings =
                if parent.is_empty() { &mut doc.layers } else { doc.layer_at_mut(parent).and_then(Layer::children_mut).ok_or(EngineError::NoLayer(id))? };
            top = children.last().map(|l| l.id);
            // The group's bottom clipped run has no base inside it and draws unclipped; promoted as it is, it would
            // clip to the layer below the group. Clipped children above an unclipped one keep their base.
            for child in children.iter_mut() {
                if !child.clipped {
                    break;
                }
                child.clipped = false;
            }
            for (k, child) in std::mem::take(children).into_iter().enumerate() {
                siblings.insert(index + k, child);
            }
        }
        crate::clip_group::settle(doc, &[], &before, false);
        if doc.layers.is_empty() {
            return Err(EngineError::Other("a document must keep at least one layer".into()));
        }
        crate::variables_cmds::drop_unbound(doc, &bound);
        if top.is_some() {
            *active = top;
        } else if active.is_some_and(|current| doc.layer(current).is_none()) {
            let emptied = path.split_last().and_then(|(_, parent)| doc.layer_at(parent)).filter(|g| g.children().is_some_and(|c| c.is_empty())).map(|g| g.id);
            *active = emptied.or_else(|| neighbours.into_iter().find(|candidate| doc.layer(*candidate).is_some()));
        }
        Ok(())
    })?;
    Ok(Value::Null)
}

/// The enabled side of `layer.delete` for the menu, which passes no params.
fn can_delete(s: &Session) -> std::result::Result<(), String> {
    delete_refusal(s, &Value::Null)
}

/// Why `layer.delete` with `p` can't run: a target with Lock All, its own or a group's (#30489). A call that names its
/// layer is judged on that layer alone. Without one it needs an active layer, and every selected layer counts, so one of
/// them keeps the others too. Partial locks, the Background's among them, don't stop it. What was not measured is
/// deleted as before: the Lock All of an artboard, an unlocked group that holds a locked layer, and a document in Quick
/// Mask. No Lock All, its own or a group's, stops the Type tool deleting a new layer it keeps nothing of
/// ([`Session::type_tool_dropping_layer`]); the same call from anywhere else is refused.
pub fn delete_refusal(s: &Session, p: &Value) -> std::result::Result<(), String> {
    let named = p.get("layer").is_some();
    if p.get("layer").is_none_or(Value::is_null) {
        has_layer(s)?;
    }
    let d = s.active().ok_or("no document open")?;
    if d.doc.quick_mask.is_some() {
        return Ok(());
    }
    // A named target that doesn't resolve is the command's own error.
    let target = if named { layer_param(s, p).ok() } else { None };
    let targets = if named { target.as_slice() } else { d.selected_layers() };
    for &id in targets {
        let Some(path) = d.doc.path_of(id) else { continue };
        if s.type_tool_dropping_layer == Some(id) {
            continue;
        }
        let locked = (1..=path.len()).filter_map(|n| d.doc.layer_at(path.get(..n)?)).any(|l| l.locks.all && l.artboard().is_none());
        if locked {
            crate::commands::check_all_unlocked(&d.doc, id).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Deleting and selecting layers, and setting their properties.
fn deletion_and_selection() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "layer.delete",
            "Delete Layer",
            ["Layer", "Delete"],
            None,
            r##"{"layer":id?,"groupOnly":bool?=false,"targetColors":bool?=false,"deleteKey":bool?=false} (no layer: every selected layer; groupOnly: delete one group and keep its contents in its place; targetColors: in Quick Mask, make the colour channels active afterwards and hide the Quick Mask, as the Delete key does; deleteKey: delete one group with its contents without asking and name the step Delete Layer, as the Delete key on the canvas does; no effect on several layers or with groupOnly; refused while a target has Lock All, its own or its group's, but not in Quick Mask; an artboard's lock does not count)"##,
            can_delete,
            delete_layer
        ),
        cmd!(
            "layer.select",
            "Select Layer",
            [],
            None,
            r##"{"layer":id|str|{"name":str}|{"background":true}|{"psdId":uint}|{"index":uint}|{"ordinal":"Trgt|Frwr|Bckw|Frnt|Back"}?,"name":str?,"occurrence":index?,"mode":"replace|toggle|range|add|remove"="replace","layers":[id,…]?} (psdId: the layer's id in its PSD file; choose layer, name, or layers; layers selects exactly those IDs with the last active; typed references use the recorded full layer stack; name occurrence is zero-based document walk order and is required for duplicate names; remove keeps at least one layer selected)"##,
            has_doc,
            crate::layer_multi_cmds::select
        ),
        cmd!(
            "layer.setProps",
            "Layer Properties",
            [],
            None,
            r##"{"layer":id?,"layers":[id|name|{"name":str,"occurrence":n},…]|"selectedNonBackground"? (the current selection except the Background, or the listed layers by id, unique name or zero-based occurrence; the same change to each, one step: the Layers panel's controls with several layers selected),"name":str? (one layer only),"visible":bool?,"opacity":0..1?,"fill":0..1?,"blend":"Multiply|…"?,"clipped":bool?,"locked":bool?,"locks":{"transparency","pixels","position","artboard","all":bool}?,"channels":[bool,…]? (Advanced Blending: which colour channels blend, R G B / C M Y K / L a b)}"##,
            has_layer,
            set_props
        ),
    ]
}

/// Arranging layers and clipping masks.
fn order_and_clipping() -> Vec<CommandSpec> {
    vec![
        cmd!("layer.arrange.bringForward", "Bring Forward", ["Layer", "Arrange"], Some("Cmd+]"), r##"{"layer":id?}"##, has_layer, |s, p| arrange(
            s,
            p,
            "Bring Forward",
            1
        )),
        cmd!("layer.arrange.sendBackward", "Send Backward", ["Layer", "Arrange"], Some("Cmd+["), r##"{"layer":id?}"##, has_layer, |s, p| arrange(
            s,
            p,
            "Send Backward",
            -1
        )),
        cmd!("layer.arrange.bringToFront", "Bring to Front", ["Layer", "Arrange"], Some("Cmd+Shift+]"), r##"{"layer":id?}"##, has_layer, |s, p| arrange(
            s,
            p,
            "Bring To Front",
            i32::MAX
        )),
        cmd!("layer.arrange.sendToBack", "Send to Back", ["Layer", "Arrange"], Some("Cmd+Shift+["), r##"{"layer":id?}"##, has_layer, |s, p| arrange(
            s,
            p,
            "Send To Back",
            i32::MIN
        )),
        cmd!(
            "layer.createClippingMask",
            "Create Clipping Mask",
            ["Layer"],
            Some("Cmd+Alt+G"),
            r##"{"layer":id?} (named layer: clips just that layer. Missing or null layer: clips the selection, with the lowest selected layer as the base when several layers are selected)"##,
            can_create_clipping_mask,
            |s, p| set_clipped(s, p, true)
        ),
        cmd!(
            "layer.releaseClippingMask",
            "Release Clipping Mask",
            ["Layer"],
            None,
            r##"{"layer":id?} (no layer: every selected layer)"##,
            has_layer,
            |s, p| set_clipped(s, p, false)
        ),
    ]
}

/// The menu checks the selection, as it passes no params.
fn can_create_clipping_mask(s: &Session) -> std::result::Result<(), String> {
    create_clip_refusal(s, &Value::Null)
}

/// Create Clipping Mask checks the named layer when supplied, or the selection otherwise (#30561).
/// A single target cannot be the Background, a group or artboard without a frame, or the bottom
/// layer inside a group. Multiple selected layers must be adjacent siblings. Adjacent selections
/// with a group among them were not measured and keep today's behaviour.
pub(crate) fn create_clip_refusal(s: &Session, p: &Value) -> std::result::Result<(), String> {
    let st = s.active().ok_or("no document open")?;
    let named;
    let targets = if p.get("layer").is_some_and(|layer| !layer.is_null()) {
        named = layer_param(s, p).map_err(|e| e.to_string())?;
        std::slice::from_ref(&named)
    } else {
        has_layer(s)?;
        st.selected_layers()
    };
    match targets {
        [] => Err("no active layer".into()),
        [id] => {
            let Some(layer) = st.doc.layer(*id) else { return Err(format!("no layer {}", id.0)) };
            if st.doc.is_background(*id) {
                return Err("the Background cannot be clipped".into());
            }
            if matches!(layer.content, LayerContent::Group(_)) && layer.frame.is_none() {
                return Err("a group cannot be clipped".into());
            }
            let Some(path) = st.doc.path_of(*id) else { return Err("no active layer".into()) };
            if path.len() > 1 && path.last() == Some(&0) {
                return Err("nothing lies below this layer in its group".into());
            }
            Ok(())
        }
        many => {
            if !are_adjacent_siblings(&st.doc, many) {
                return Err("selected layers must be adjacent to create a clipping mask".into());
            }
            Ok(())
        }
    }
}

/// Whether `selected` (ordered depth-first, bottom-to-top) are consecutive siblings in the same
/// parent list.
fn are_adjacent_siblings(doc: &Document, selected: &[LayerId]) -> bool {
    let mut paths = selected.iter().map(|&id| doc.path_of(id));
    let Some(Some(first)) = paths.next() else { return false };
    let Some((&first_idx, parent)) = first.split_last() else { return false };
    let mut prev_idx = first_idx;
    for path in paths {
        let Some(path) = path else { return false };
        let Some((&idx, p)) = path.split_last() else { return false };
        if p != parent || idx != prev_idx.saturating_add(1) {
            return false;
        }
        prev_idx = idx;
    }
    true
}

/// Layer mask commands.
fn masks() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "layer.layerMask.revealAll",
            "Reveal All",
            ["Layer", "Layer Mask"],
            None,
            r##"{"layer":id?} (no layer: every selected layer that can take a mask)"##,
            has_layer,
            |s, p| set_mask(s, p, "Add Layer Mask", Some(LayerMask::reveal_all()))
        ),
        cmd!(
            "layer.layerMask.hideAll",
            "Hide All",
            ["Layer", "Layer Mask"],
            None,
            r##"{"layer":id?} (no layer: every selected layer that can take a mask)"##,
            has_layer,
            |s, p| set_mask(s, p, "Add Layer Mask", Some(LayerMask::hide_all()))
        ),
        cmd!(
            "layer.layerMask.revealSelection",
            "Reveal Selection",
            ["Layer", "Layer Mask"],
            None,
            r##"{"layer":id?} (no layer: every selected layer that can take a mask)"##,
            has_selection,
            |s, p| {
                let sel = s.active().and_then(|d| d.doc.selection.clone()).ok_or(EngineError::Other("no selection".into()))?;
                let mask = LayerMask { surface: sel, ..LayerMask::reveal_all() };
                // The selection becomes the mask, so Photoshop drops it (as Hide Selection does): a
                // following Invert (⌘I) on the targeted mask then inverts all of it, not just the
                // part inside the old selection. Same undo step as the mask.
                set_mask_and_deselect(s, p, "Add Layer Mask", mask)
            }
        ),
        cmd!("layer.layerMask.delete", "Delete", ["Layer", "Layer Mask"], None, r##"{"layer":id?}"##, crate::extra_cmds::has_mask, |s, p| set_mask(
            s,
            p,
            "Delete Layer Mask",
            None
        )),
        cmd!(
            "layer.layerMask.moveTo",
            "Move Layer Mask",
            [],
            None,
            r##"{"layer":id? (the mask's layer, default active),"to":id|name (the layer or group it goes to; a recorded step names it),"toOccurrence":n? (which of several layers named `to`, in document order),"copy":bool=false (⌥-drag: a copy goes and the original stays),"replace":bool=false (replace a mask already there; otherwise refused)} → {layer,to,copy}"##,
            has_layer,
            move_mask
        ),
    ]
}

/// Merge Down, Merge Group and Flatten Image.
fn merging() -> Vec<CommandSpec> {
    vec![
        cmd!("layer.mergeDown", "Merge Down", ["Layer"], None, r##"{"layer":id?}"##, crate::layer_multi_cmds::can_merge_down, |s, p| {
            let id = layer_param(s, p)?;
            merge_down(s, id)
        }),
        cmd!("layer.mergeGroup", "Merge Group", ["Layer"], None, r##"{"layer":id?}"##, has_layer, |s, p| {
            let id = layer_param(s, p)?;
            if !s.active().and_then(|d| d.doc.layer(id)).is_some_and(|l| matches!(l.content, LayerContent::Group(_))) {
                return Err(EngineError::Other("Merge Group needs a group".into()));
            }
            merge_group(s, id)
        }),
        cmd!("layer.flattenImage", "Flatten Image", ["Layer"], None, "{}", has_doc, |s, _| {
            let edit = |doc: &mut Document, active: &mut Option<LayerId>, _: &crate::jobs::JobCtx| {
                let fmt = doc.pixel_format();
                // The composite is a layer the size of the canvas: one past the budget can't be held.
                crate::allocation::check_layer(doc.bounds(), fmt.bytes_per_pixel() as u64, "Flatten Image")?;
                let mut bg = Layer::raster("Background", fmt);
                bg.locks.transparency = true;
                bg.locks.position = true;
                if let Some(background) = doc.background().filter(|layer| layer.visible) {
                    bg.id = background.id;
                }
                *crate::pixels_mut(&mut bg)? = photocraft_compose::flatten_to_surface(doc, fmt, Some([1.0, 1.0, 1.0]));
                *active = Some(bg.id);
                crate::cmd::slice_cmds::keep_layer_slices(doc);
                doc.layers = vec![bg].into();
                Ok(())
            };
            crate::jobs::edit_job(s, "Flatten Image", edit, |()| Value::Null)
        }),
    ]
}

/// Unlike Layer › New › Group, Solid Color stays available in Multichannel (#26631).
fn solid_color_enabled(s: &Session) -> std::result::Result<(), String> {
    match s.active().ok_or("no document open")?.doc.mode {
        ColorMode::Bitmap => Err("not available in Bitmap mode".into()),
        ColorMode::Indexed => Err("not available in Indexed Color mode".into()),
        _ => Ok(()),
    }
}

/// What the New Layer step of Layer › New Fill Layer › Solid Color… sets on the layer (#26628).
struct SolidColorLayerOptions {
    /// `None`: the next "Color Fill N".
    name: Option<String>,
    label: LabelColor,
    mode: BlendMode,
    opacity: f32,
    clipped: Option<bool>,
}

/// The optional `name`, `labelColor`, `mode`, `opacity` and `clipped` of `layer.newFillLayer.solidColor`. A missing or
/// null one is the default the command always had; a value of the wrong kind or out of range is an error.
fn solid_color_layer_options(p: &Value) -> Result<SolidColorLayerOptions> {
    let refuse = |msg: String| bad("layer.newFillLayer.solidColor", msg);
    let given = |key: &str| p.get(key).filter(|v| !v.is_null());
    let name = match given("name") {
        None => None,
        // A name of spaces only is no name, as in New Layer.
        Some(v) => Some(v.as_str().ok_or_else(|| refuse("`name` must be a string".into()))?).filter(|n| !n.trim().is_empty()).map(str::to_string),
    };
    let label = match given("labelColor") {
        None => LabelColor::None,
        Some(v) => v.as_str().and_then(LabelColor::from_id).ok_or_else(|| refuse(format!("`labelColor` must be a layer color id, not {v}")))?,
    };
    let mode = match given("mode") {
        None => BlendMode::Normal,
        Some(v) => {
            let name = v.as_str().ok_or_else(|| refuse("`mode` must be a blend mode name".into()))?;
            parse_blend(name).filter(|m| *m != BlendMode::PassThrough).ok_or_else(|| refuse(format!("unknown layer blend mode `{name}`")))?
        }
    };
    let opacity = match given("opacity") {
        None => 1.0,
        Some(v) => v.as_f64().filter(|o| (0.0..=1.0).contains(o)).ok_or_else(|| refuse("`opacity` must be a number from 0 to 1".into()))? as f32,
    };
    let clipped = given("clipped").map(|v| v.as_bool().ok_or_else(|| refuse("`clipped` must be true or false".into()))).transpose()?;
    Ok(SolidColorLayerOptions { name, label, mode, opacity, clipped })
}

/// Reject invalid New Layer options before dispatch settles a floating selection.
pub(crate) fn check_solid_color_options(s: &Session, id: &str, params: &Value) -> Result<()> {
    if id == "layer.newFillLayer.solidColor" {
        let options = solid_color_layer_options(params)?;
        // The modes the New Layer step greys are refused, as `layer.new.layer` refuses them.
        if let Some(st) = s.active() {
            crate::pixel_fill::check_layer_mode_available(id, &st.doc, options.mode)?;
        }
    }
    Ok(())
}

/// The action step of `layer.newFillLayer.solidColor`: the colour and path as before, without the New Layer step's
/// `name`, `labelColor`, `mode`, `opacity` and `clipped`. What the reference records of them is not measured (#26628),
/// so a replay names and places the fill as it always did, and the step matches its .atn export.
pub(crate) fn recorded_solid_color(mut step: Value) -> Value {
    if let Some(fields) = step.as_object_mut() {
        for key in ["name", "labelColor", "mode", "opacity", "clipped"] {
            fields.remove(key);
        }
    }
    step
}

/// Solid color fill layer.
fn solid_color_fill() -> Vec<CommandSpec> {
    vec![cmd!(
        "layer.newFillLayer.solidColor",
        "Solid Color…",
        ["Layer", "New Fill Layer"],
        None,
        r##"{"color":"#rrggbb"=foreground,"cmyk":[c,m,y,k]? (inks 0..1 the colour was picked as: a CMYK document's fill holds exactly these; default the foreground's CMYK pick),"path":"work"|saved path name|{…path}? (the active path: becomes the vector mask, making a shape; else the selection is the layer mask),"name":str?=the next "Color Fill N","labelColor":"none|red|orange|yellow|green|seafoam|blue|indigo|magenta|fuchsia|violet|gray"="none","mode":blend mode name="Normal" (not Pass Through),"opacity":0..1=1,"clipped":bool? (true clips to the layer below, false places above its clipping stack, omitted follows the insertion slot)}"##,
        solid_color_enabled,
        |s, p| {
            solid_color_enabled(s).map_err(|why| EngineError::Disabled("layer.newFillLayer.solidColor".into(), why))?;
            let c = color_param("layer.newFillLayer.solidColor", p, "color", s.tools.foreground)?;
            // The inks the colour was picked as, so CMYK 50/50/50/100 stays 50/50/50/100 instead
            // of what its sRGB stand-in converts back to through the document profile (#8568).
            let inks = match cmyk_param("layer.newFillLayer.solidColor", p, "cmyk")? {
                Some(k) => Some(k),
                None if p.get("color").is_none_or(Value::is_null) => s.tools.picked_role_cmyk(0),
                None => s.tools.matching_cmyk([c[0], c[1], c[2]]),
            };
            let options = solid_color_layer_options(p)?;
            let default_mask = layer_panel_option(s, "useDefaultMasksOnFillLayers", true);
            let id = s.edit("New Color Fill Layer", |doc, active| {
                let fill = match inks {
                    Some(k) if doc.mode == ColorMode::Cmyk => Fill::Solid(Color { mode: ColorMode::Cmyk, c: k, alpha: c[3] }),
                    _ => Fill::Solid(Color::rgba(c[0], c[1], c[2], c[3])).in_mode(doc.mode),
                };
                // One above the highest "Color Fill N", as the reference names it (#26630).
                let name = options.name.clone().unwrap_or_else(|| doc.next_numbered_layer_name("Color Fill"));
                let mut l = Layer::new(name, LayerContent::Fill(fill));
                l.label = options.label;
                l.blend = options.mode;
                l.opacity = options.opacity;
                mask_new_layer(doc, &mut l, p, "layer.newFillLayer.solidColor", default_mask)?;
                // When omitted, keep the normal insertion rule inside a clipping stack.
                let place = if options.clipped == Some(false) { crate::layer_place::Place::Unclipped } else { crate::layer_place::Place::Auto };
                let id = crate::layer_place::insert_new(doc, *active, l, place);
                if options.clipped == Some(true) {
                    crate::clip_group::settle(doc, &[id], &Default::default(), true);
                }
                *active = Some(id);
                Ok(id)
            })?;
            Ok(json!({ "layer": id.0 }))
        }
    )]
}

/// Editing an adjustment layer's properties.
fn adjustments() -> Vec<CommandSpec> {
    vec![cmd!(
        "layer.setAdjustment",
        "Adjustment Properties",
        [],
        None,
        r##"{"layer":id?, …params of that adjustment kind, "historyName":"Reset"? (History state "Reset <kind>" instead of "Modify <kind> Layer")} (Levels, Curves: "eyedropper":{"point":"black|gray|white","at":[x,y],"size":1..101=1} or {"point",…,"color":[r,g,b] 0..1} = the Properties panel's Set Black/Neutral Gray/White Point, sampling the image below the layer: Levels in RGB, CMYK, Grayscale (no gray) and Lab (no gray), Curves in RGB and Grayscale (no gray) only; Vibrance: "eyedropper":{"point":"whiteBalance","at"|"color",…} = the White balance button, sets Temperature and Tint so the sample turns neutral and keeps Vibrance and Saturation, 8- and 16-bit RGB only)"##,
        has_layer,
        |s, p| {
            // The Properties panel's Reset of a Vibrance layer is a state of its own, "Reset <kind>" (#19660).
            let reset = match p.get("historyName") {
                None | Some(Value::Null) => false,
                Some(v) if v.as_str() == Some("Reset") => true,
                Some(_) => return Err(bad("layer.setAdjustment", "`historyName` must be \"Reset\" or null")),
            };
            let mut rest = p.clone();
            if let Some(o) = rest.as_object_mut() {
                o.remove("historyName");
            }
            let p = &rest;
            let id = layer_param(s, p)?;
            // Remember a changed Color Balance checkbox after the edit succeeds. A reset that leaves the
            // checkbox alone (or an unrelated tone edit on an older layer) doesn't replace the session choice.
            let color_balance_choice = match s.active().and_then(|d| d.doc.layer(id)).map(|l| &l.content) {
                Some(LayerContent::Adjustment(Adjustment::ColorBalance { preserve_luminosity, .. })) => {
                    p.get("preserveLuminosity").and_then(Value::as_bool).filter(|choice| choice != preserve_luminosity)
                }
                _ => None,
            };
            let eyedropped = crate::adjust_params::layer_eyedropper(s, id, p)?;
            // Named after the layer's kind, with the label of its "New … Layer" state (#17623).
            let label = match s.active().and_then(|d| d.doc.layer(id)).map(|l| &l.content) {
                Some(LayerContent::Adjustment(adj)) if reset => format!("Reset {}", adj.label()),
                Some(LayerContent::Adjustment(adj)) => format!("Modify {} Layer", adj.layer_label()),
                // Any other layer is refused below, so this name is never recorded.
                _ => "Modify Adjustment".to_string(),
            };
            let opening = s.active().ok_or(EngineError::NoDocument)?.opening;
            let (warnings, photo_filter_preserve) = s.edit(&label, |doc, _| {
                let mode = doc.mode;
                let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
                let LayerContent::Adjustment(adj) = &mut l.content else { return Err(EngineError::Other("not an adjustment layer".into())) };
                if matches!(adj, Adjustment::Unsupported { .. }) {
                    return Err(EngineError::Other("this adjustment can't be edited (kept as imported)".into()));
                }
                if matches!(adj, Adjustment::RawDevelop { .. }) {
                    // A layer kept through a mode conversion is shown, not edited, where its filter is refused.
                    crate::lens_cmds::raw_mode_of(mode).map_err(EngineError::Other)?;
                }
                let kind = adjustment_kind(adj);
                // No params resets to the defaults; otherwise params merge over the current values.
                *adj = if let Some(eyedropped) = eyedropped {
                    eyedropped
                } else if crate::adjust_params::user_keys(p).is_empty() {
                    crate::adjust_params::defaults_for_layer(kind, adj, mode)?
                } else if matches!(adj, Adjustment::Grain { .. }) {
                    crate::adjust_params::layer_from_params(kind, p, adj, mode, (opening, id))?
                } else {
                    crate::adjust_params::from_command_params(kind, p, Some(adj), mode)?
                };
                // Properties sends only changed keys. Other edits and new-layer overrides
                // must leave the session's last checkbox choice alone.
                let preserve = match adj {
                    Adjustment::PhotoFilter { .. } => p.get("preserveLuminosity").and_then(Value::as_bool),
                    _ => None,
                };
                Ok((crate::adjust_params::warnings(kind, p), preserve))
            })?;
            if let Some(choice) = color_balance_choice {
                s.edit_state.color_balance_preserve_luminosity = Some(choice);
            }
            if let Some(preserve) = photo_filter_preserve {
                s.edit_state.photo_filter_preserve_luminosity = Some(preserve);
            }
            Ok(crate::adjust_params::with_warnings(Value::Null, warnings))
        }
    )]
}

/// Moving layers in the stack and on the canvas.
fn placement() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "layer.moveTo",
            "Reorder Layer",
            [],
            None,
            r##"{"layer":id|name|{"name":str}|{"background":true}|{"index":uint}|{"ordinal":"Trgt|Frwr|Bckw|Frnt|Back"}?,"layers":[id,…]?,"target":id|name|{"index":uint},"targetOccurrence":n? (which of several layers named `target`, in document order),"position":"above|below|into"="above","copy":bool=false} (typed target: pre-move recorded stack boundary, omit position; layers: one undoable move, document order preserved; copy: place duplicates there and leave the layers, as ⌥-dragging a Layers panel row; recorded typed references retain their form)"##,
            has_layer,
            crate::layer_multi_cmds::move_to
        ),
        cmd!(
            "layer.translate",
            "Move Layer",
            [],
            None,
            r##"{"layer":id?,"dx":i32,"dy":i32,"units":"px"|"pt"="px" (pt: points, whole pixels at the document's resolution),"target":"pixels"|"mask"|"vectorMask"="pixels","selection":bool=false,"wrap":bool=false,"nest":bool=false,"stepName":"Free Transform"? (History step name; Properties sends it for a smart object; default "Move"; any other value is refused)} → null | {nested:[id]} (no layer: every selected layer; linked layers follow; target mask: a layer whose mask is unlinked moves that mask alone, a linked mask moves with the layer; target vectorMask: the same for the vector mask; selection: the selection moves too, in the same step; wrap: View › Pattern Preview, pixels that leave the canvas come back on the opposite edge so the tile stays seamless; nest: auto-nesting as the Move tool does it, a layer whose bounds centre lands on another artboard joins it and one whose centre is off every artboard leaves for the top level; a clipping base takes the layers clipped to it along and a clipped layer goes only where its base goes; artboards, the Background, empty layers, layers whose board doesn't change, groups that would nest too deep and layers locked with Prevent Auto-Nesting (on the layer, a group around it or the destination board) stay put, with their whole clipping group; nested lists the layers that changed board; a smart object last drawn with another Image Interpolation preference is drawn anew with the current one, but keeps its pixels when `nest` is given, true or false, as moves by hand give it: Move and Frame tool drags and arrow keys, and the Properties panel's X / Y)"##,
            has_layer,
            crate::layer_multi_cmds::translate
        ),
        cmd!(
            "layer.setPosition",
            "Set Layer Position",
            [],
            None,
            r##"{"layer":id?,"x":i32,"y":i32,"anchor":"topLeft|top|topRight|left|center|right|bottomLeft|bottom|bottomRight"="topLeft"} → {bounds:[x,y,w,h]|null} (no layer: the active one; moves the layer so the anchor point of its bounds, as layer.list reports them, lands on document point x, y: center is the middle rounded down, right and bottom the far edges; bounds are the layer's pixels as stored, a group's those of its children, with layer effects, masks and a clipping base not applied, and a shape layer partly off the canvas is measured by its whole extent, as Align does, while the reply gives its render clipped to the canvas, as layer.list does; a smart object that the move draws anew, as layer.translate does after a change of the Image Interpolation preference, is placed by its new bounds; one Move step through layer.translate, so linked layers follow, a position lock (even when the layer is already there), a hidden layer or several targeted colour channels refuse it and an empty layer is an error; on a document with artboards canvas growth can shift the document's origin, so the reply's bounds are the final ones and may differ from x, y)"##,
            has_layer,
            crate::layer_multi_cmds::set_position
        ),
    ]
}

/// Refuses a layer.setProps that would clip a filter layer, as Create Clipping Mask does (#32524).
/// Dispatch also asks this before a floating selection drops, so a refusal changes nothing.
pub(crate) fn clipping_refusal(s: &Session, p: &Value) -> Result<()> {
    if p.get("clipped").and_then(Value::as_bool) == Some(true) {
        crate::cmd::params::refuse_clipping_filter_layers(s, &prop_targets(s, p)?)?;
    }
    Ok(())
}

/// Applies layer.setProps to its target layers as one history step.
fn set_props(s: &mut Session, p: &Value) -> Result<Value> {
    refuse_locks_in_indexed(s, p)?;
    let ids = prop_targets(s, p)?;
    if ids.is_empty() {
        return Ok(Value::Null);
    }
    if ids.len() > 1 && p.get("name").is_some() {
        return Err(bad("layer.setProps", "`name` renames one layer, not several"));
    }
    let (opacity, fill) = (unit_prop(p, "opacity")?, unit_prop(p, "fill")?);
    clipping_refusal(s, p)?;
    // Dispatch asks this before a floating selection drops; a direct call of the command refuses too.
    crate::extra_cmds::admit_hiding_index_layer(s, "layer.setProps", p)?;
    let label = props_label(p, ids.len());
    // The eye: a history state only with History Options › Make Layer Visibility
    // Changes Undoable.
    let record = label != "Layer Visibility" || s.visibility_undoable();
    s.edit_with(label, record, |doc, _| {
        // The Background has no opacity, fill or blend mode: like Photoshop, setting
        // one that changes its look turns it into a normal layer ("Layer 0") first.
        let num = |k: &str| p.get(k).and_then(Value::as_f64).is_some_and(|v| v < 1.0);
        let blends = p.get("blend").and_then(Value::as_str).and_then(parse_blend).is_some_and(|b| b != photocraft_color::BlendMode::Normal);
        // These edits leave the tree structure unchanged. Resolve every path before the first
        // write, which invalidates the document's layer index.
        let targets = ids.iter().map(|&id| doc.path_of(id).map(|path| (id, path)).ok_or(EngineError::NoLayer(id))).collect::<Result<Vec<_>>>()?;
        let background = doc.background().map(|layer| layer.id);
        let index_layer = doc.mode == photocraft_color::ColorMode::Indexed && doc.color_table.as_ref().is_some_and(|table| table.transparent.is_some());
        for (id, path) in targets {
            let l = doc.layer_at_mut(&path).ok_or(EngineError::NoLayer(id))?;
            if background == Some(id) && (num("opacity") || num("fill") || blends) {
                crate::extra_cmds::unlock_background(l);
                // As `background_to_layer`: the transparent Exact Index layer's Prevent
                // Auto-Nesting lock is an Indexed-only Background trait and goes with them.
                if index_layer {
                    l.locks.artboard = false;
                }
            }
            apply_props(l, p, opacity, fill)?;
        }
        Ok(())
    })?;
    // The Layers panel's in-place rename: a name the user typed (#9023).
    if let (Some(name), [id]) = (p.get("name").and_then(Value::as_str), ids.as_slice()) {
        crate::type_cmds::note_typed_name(s, *id, name);
    }
    Ok(Value::Null)
}

/// Several layers at once (the Layers panel with several selected, as in Photoshop),
/// else the given or active one.
pub(crate) fn prop_targets(s: &Session, p: &Value) -> Result<Vec<LayerId>> {
    match p.get("layers") {
        None | Some(Value::Null) => Ok(vec![layer_param(s, p)?]),
        Some(Value::String(target)) if target == "selectedNonBackground" => {
            let st = s.active().ok_or(EngineError::NoDocument)?;
            Ok(st.selected_layers().iter().copied().filter(|id| !st.doc.is_background(*id)).collect())
        }
        Some(Value::Array(a)) if !a.is_empty() => {
            let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
            // Keep the allowance for scripted calls with repeated ids and let large documents
            // edit their entire selection as one history step.
            let limit = 10_000.max(doc.layer_count());
            if a.len() > limit {
                return Err(bad("layer.setProps", format!("`layers` allows up to {limit} entries, got {}", a.len())));
            }
            let names = if a.iter().all(Value::is_u64) { Default::default() } else { crate::layer_multi_cmds::layer_name_index(doc) };
            let mut ids = Vec::with_capacity(a.len());
            let mut seen = HashSet::with_capacity(a.len());
            for v in a {
                let id = if let Some(id) = v.as_u64().map(LayerId) {
                    doc.layer(id).ok_or(EngineError::NoLayer(id))?.id
                } else {
                    crate::layer_multi_cmds::named_layer_target("layer.setProps", &names, v)?
                };
                if seen.insert(id) {
                    ids.push(id);
                }
            }
            Ok(ids)
        }
        Some(v) => Err(bad("layer.setProps", format!("`layers` must be selectedNonBackground or a non-empty list of layer ids or names, got {v}"))),
    }
}

/// Opacity and Fill are fractions here, while the Layer Style commands take
/// percentages: a value outside 0..1 is refused, never clamped to 100 % (#5242).
fn unit_prop(p: &Value, key: &str) -> Result<Option<f32>> {
    let Some(v) = p.get(key) else { return Ok(None) };
    match v.as_f64() {
        Some(x) if (0.0..=1.0).contains(&x) => Ok(Some(x as f32)),
        _ => Err(bad("layer.setProps", format!("{key} must be a number in 0..1 (1 = 100 %), got {v}"))),
    }
}

/// Photoshop's History names for a single kind of change; a mix is "Layer Properties".
/// #31122: a single layer's lock button names its state "Lock Layer" when it turns a lock on and
/// "Unlock Layer" when it turns Lock All off. A single partial lock turned off, several locks in one
/// call, several layers, or locks mixed with other properties keep "Layer Properties".
fn props_label(p: &Value, targets: usize) -> &'static str {
    let changed: Vec<&str> =
        p.as_object().map(|o| o.keys().map(String::as_str).filter(|k| !matches!(*k, "layer" | "layers" | "coalesce")).collect()).unwrap_or_default();
    match changed.as_slice() {
        ["visible"] => "Layer Visibility",
        ["opacity"] => "Master Opacity Change",
        ["fill"] => "Fill Opacity Change",
        ["blend"] => "Blending Change",
        ["name"] => "Rename Layer",
        ["locks"] if targets == 1 => match p.get("locks").and_then(Value::as_object) {
            Some(m) if m.len() == 1 => match m.iter().next() {
                Some((key, Value::Bool(true))) if matches!(key.as_str(), "all" | "transparency" | "pixels" | "position" | "artboard") => "Lock Layer",
                Some((key, Value::Bool(false))) if key == "all" => "Unlock Layer",
                _ => "Layer Properties",
            },
            // A click on the lock at the right of a layer row, several selected layers or a mix
            // with other properties keep today's name (the issue leaves them not measured).
            _ => "Layer Properties",
        },
        _ => "Layer Properties",
    }
}

/// Sets the requested name, visibility, opacity, fill and blend mode on one layer.
fn apply_props(l: &mut Layer, p: &Value, opacity: Option<f32>, fill: Option<f32>) -> Result<()> {
    if let Some(v) = p.get("name").and_then(Value::as_str) {
        l.name = v.to_string();
    }
    if let Some(v) = p.get("visible").and_then(Value::as_bool) {
        l.visible = v;
    }
    if let Some(v) = opacity {
        l.opacity = v;
    }
    if let Some(v) = fill {
        l.fill_opacity = v;
    }
    if let Some(v) = p.get("blend").and_then(Value::as_str) {
        l.blend = blend_prop(l, v)?;
    }
    apply_clip_and_locks(l, p)
}

/// An Indexed Color document takes no layer locks: its Lock row is greyed, and setting a lock by
/// script fails as "not currently available", as in the reference application (#17606). Dispatch
/// asks this with the params checks, before a floating selection drops, so a refusal changes nothing.
pub(crate) fn refuse_locks_in_indexed(s: &Session, p: &Value) -> Result<()> {
    if p.get("locks").is_some() || p.get("locked").is_some() {
        locks_available(s).map_err(|why| EngineError::Disabled("layer.setProps".into(), why))?;
    }
    Ok(())
}

/// The precondition of the commands that only set locks (`/` and Layer › Lock Layers): greyed in
/// an Indexed Color document, for the same reason (#21686).
pub(crate) fn locks_available(s: &Session) -> std::result::Result<(), String> {
    if s.active().is_some_and(|d| d.doc.mode == ColorMode::Indexed) {
        return Err("Layer locks are not currently available in Indexed Color mode".into());
    }
    Ok(())
}

/// Sets the requested clipping, channel and lock flags on one layer.
fn apply_clip_and_locks(l: &mut Layer, p: &Value) -> Result<()> {
    if let Some(v) = p.get("clipped").and_then(Value::as_bool) {
        l.clipped = v;
    }
    if let Some(v) = p.get("locked").and_then(Value::as_bool) {
        l.locks.all = v;
    }
    if let Some(Value::Array(ch)) = p.get("channels") {
        // Blending Options › Advanced Blending › Channels: unchecked = left out.
        l.excluded_channels = ch.iter().take(32).enumerate().filter(|(_, v)| v.as_bool() == Some(false)).fold(0, |m, (i, _)| m | 1 << i);
    }
    if let Some(Value::Object(m)) = p.get("locks") {
        set_locks(l, m)?;
    }
    Ok(())
}

/// Parses a blend mode for the layer, refusing Pass Through on anything but a group.
fn blend_prop(l: &Layer, v: &str) -> Result<BlendMode> {
    let b = parse_blend(v).ok_or_else(|| bad("layer.setProps", format!("unknown blend mode `{v}`")))?;
    // Pass Through is a group's mode only, as in Photoshop.
    if b == BlendMode::PassThrough && !l.is_group() {
        return Err(bad("layer.setProps", format!("Pass Through applies to groups only; layer {} isn't one", l.id.0)));
    }
    Ok(b)
}

/// Sets each named lock, refusing an unknown name.
fn set_locks(l: &mut Layer, m: &serde_json::Map<String, Value>) -> Result<()> {
    for (k, v) in m {
        let v = v.as_bool().unwrap_or(false);
        if !l.locks.set(k, v) {
            return Err(bad("layer.setProps", format!("unknown lock `{k}`")));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "lock_history_name_tests.rs"]
mod lock_history_name_tests;

#[cfg(test)]
#[path = "delete_group_only_clip_tests.rs"]
mod delete_group_only_clip_tests;

#[cfg(test)]
#[path = "../../../layer_delete_lock_all_tests.rs"]
mod layer_delete_lock_all_tests;

#[cfg(test)]
#[path = "../../layer_indexed_lock_tests.rs"]
mod layer_indexed_lock_tests;

#[cfg(test)]
#[path = "../../solid_fill_indexed_bitmap_tests.rs"]
mod solid_fill_indexed_bitmap_tests;
