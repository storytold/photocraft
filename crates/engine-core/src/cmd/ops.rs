use super::enabled::check_all_unlocked;
use super::layer_params::{layer_param, mask_at_depth};
use super::{Document, EngineError, Layer, LayerContent, LayerId, LayerMask, Result, Session, Value, json, pixels};

/// Bring to Front / Send to Back of a layer already there: nothing to do, which isn't an error
/// (a Photoshop action plays it without complaint).
const ALREADY_THERE: &str = "the layer is already at the front or back";

const CANNOT_MOVE: &str = "layer can't move further";

/// Is layer `id` already as far as it can go among its siblings in direction `dir` (up when positive)? True
/// at the top or bottom of its stack, or just above the Background, which stays at the bottom. The
/// Background itself is not: arranging it is refused outright.
pub(crate) fn arrange_at_end(doc: &Document, id: LayerId, dir: i32) -> bool {
    let Some(path) = doc.path_of(id) else { return false };
    let Some((&idx, parent)) = path.split_last() else { return false };
    let len = if parent.is_empty() {
        doc.layers.len()
    } else {
        match doc.layer_at(parent).and_then(Layer::children) {
            Some(children) => children.len(),
            None => return false,
        }
    };
    let bg = if parent.is_empty() { crate::background_cmds::background_id(doc) } else { None };
    if bg == Some(id) {
        return false;
    }
    let floor = usize::from(bg.is_some());
    if dir > 0 { idx.saturating_add(1) >= len } else { idx <= floor }
}

/// Is layer `id` already as far as Bring Forward (`dir` positive) or Send Backward can take it? Not
/// asked of the Background, which is refused outright.
pub(crate) fn one_row_at_end(doc: &Document, id: LayerId, dir: i32) -> bool {
    doc.path_of(id).is_some() && !doc.is_background(id) && !matches!(one_row_slot(doc, &[id], dir), OneRow::To(..))
}

/// What Bring Forward or Send Backward does with the layer that leads: see [`one_row_slot`].
enum OneRow {
    /// It lands in the group at this path (empty for the document), at this index, both once it is taken out.
    To(photocraft_doc::LayerPath, usize),
    /// It is at an end already: of the document, right above the Background or of a frame.
    AtEnd,
    /// Send Backward can't take it further: a filter layer would land in a clip group whose base is the Background,
    /// and there is no place below that.
    Refused,
}

/// The layer that leads when `block` (bottom to top) moves up (`dir` positive) or down: the topmost or the lowest.
fn lead(block: &[LayerId], dir: i32) -> Option<LayerId> {
    if dir > 0 { block.last() } else { block.first() }.copied()
}

/// Where Bring Forward or Send Backward puts the leading layer of `block` (bottom to top; one layer alone, or the
/// selected ones that move together), one visible row of the Layers panel on. It enters an open group or artboard at
/// the near end and leaves its own from the last row. A closed group is one row, and so is one that can't take the
/// layers: a frame, which holds only its image, any group for an artboard, or one the deepest subtree of the block
/// would nest too deep in. [`OneRow::AtEnd`] at the ends of the document, above the Background and at the ends of a
/// frame.
///
/// Send Backward with a filter layer: when the layer right above the landing place is clipped, the filter would land
/// in that clip group, and [`crate::clip_group::settle`] would lift it above the group again (#11408). It lands below
/// the clip group's base instead, so it passes the whole clip group as Bring Forward does, and is [`OneRow::Refused`]
/// when that base is the Background. This is so on leaving a clipped group with a filter layer in the block, and on
/// passing a clipped layer with a filter layer in the block: one that leads it when the block is already together
/// (with layers still to gather, the others come to it where it is), or one above the leading layer, which the
/// block's gathering puts above it.
fn one_row_slot(doc: &Document, block: &[LayerId], dir: i32) -> OneRow {
    lead(block, dir).and_then(|id| lead_slot(doc, block, id, dir > 0)).unwrap_or(OneRow::AtEnd)
}

/// [`one_row_slot`] for its leading layer `id`, moving up when `up`; `None` at an end.
fn lead_slot(doc: &Document, block: &[LayerId], id: LayerId, up: bool) -> Option<OneRow> {
    let path = doc.path_of(id)?;
    let layer = doc.layer_at(&path)?;
    let (&idx, parent) = path.split_last()?;
    let next = if up { idx.checked_add(1)? } else { idx.wrapping_sub(1) };
    let mut beside = parent.to_vec();
    beside.push(next);
    let is_filter = |id: &LayerId| doc.layer(*id).is_some_and(|l| matches!(l.content, LayerContent::Filter(_)));
    let Some(row) = doc.layer_at(&beside) else {
        let (&group, out) = parent.split_last()?;
        let in_frame = (1..path.len()).filter_map(|n| doc.layer_at(path.get(..n)?)).any(|g| g.frame.is_some());
        if in_frame {
            return None;
        }
        if !up
            && block.iter().any(is_filter)
            && let Some(below) = below_clip_group(doc, out, group)
        {
            return Some(below);
        }
        return Some(OneRow::To(out.to_vec(), group.saturating_add(usize::from(up))));
    };
    if doc.is_background(row.id) {
        return None;
    }
    let deepest = block.iter().filter_map(|&id| doc.layer(id)).map(crate::layer_place::subtree_depth).max().unwrap_or(0);
    let fits = beside.len().saturating_add(deepest) <= photocraft_doc::MAX_GROUP_DEPTH;
    Some(match &row.content {
        LayerContent::Group(g) if g.expanded && row.frame.is_none() && layer.artboard().is_none() && fits => {
            // Taking the layer out moves the group above it down by one.
            beside.pop();
            beside.push(if up { idx } else { next });
            OneRow::To(beside, if up { 0 } else { g.children.len() })
        }
        // The filter layers of the block come above its leading layer, so one that doesn't lead passes the clip group
        // whether or not the block is together; one that leads does only when it is, or it stays above it as before.
        _ => (!up && block.iter().any(is_filter) && (!is_filter(&id) || is_together(doc, block)))
            .then(|| below_clip_group(doc, parent, next))
            .flatten()
            .unwrap_or_else(|| OneRow::To(parent.to_vec(), next)),
    })
}

/// Whether the layers of `block` (bottom to top) sit directly on each other, so there is nothing to gather. A filter
/// layer also sits on the layer below it when only clipped layers are between them: it can't get any closer.
fn is_together(doc: &Document, block: &[LayerId]) -> bool {
    let above = |id: LayerId| crate::clip_group::place(doc, id, 1).and_then(|(_, above)| above);
    block.windows(2).all(|pair| {
        let is_filter = doc.layer(pair[1]).is_some_and(|l| matches!(l.content, LayerContent::Filter(_)));
        let mut next = above(pair[0]);
        while let Some(id) = next.filter(|&id| is_filter && id != pair[1] && doc.layer(id).is_some_and(|l| l.clipped)) {
            next = above(id);
        }
        next == Some(pair[1])
    })
}

/// Send Backward of a filter layer to right below the layer at index `above` of the list at path `list`: below the base
/// of the clip group that layer is clipped in, or refused when that base is the Background or there is none. `None` when
/// that layer isn't clipped, so the filter lands right below it.
fn below_clip_group(doc: &Document, list: &[usize], above: usize) -> Option<OneRow> {
    let mut path = list.to_vec();
    path.push(above);
    let row = doc.layer_at(&path).filter(|l| l.clipped)?;
    let base = crate::clip_group::base_of(doc, row.id).filter(|&base| !doc.is_background(base));
    // The layer is taken from above the base (in this list or a group above it): the base keeps its index.
    let at = base.and_then(|base| doc.path_of(base)).and_then(|path| path.last().copied());
    Some(at.map_or(OneRow::Refused, |at| OneRow::To(list.to_vec(), at)))
}

/// Bring Forward (`dir` positive) or Send Backward of the leading layer of `block`: see [`one_row_slot`].
fn move_one_row(doc: &mut Document, block: &[LayerId], dir: i32) -> Result<()> {
    let (OneRow::To(group, idx), Some(id)) = (one_row_slot(doc, block, dir), lead(block, dir)) else {
        return Err(EngineError::Other(CANNOT_MOVE.into()));
    };
    let layer = doc.remove(id).ok_or(EngineError::NoLayer(id))?;
    let list = if group.is_empty() { Some(&mut *doc.layers) } else { doc.layer_at_mut(&group).and_then(Layer::children_mut) };
    let list = list.ok_or(EngineError::NoLayer(id))?;
    list.insert(idx.min(list.len()), layer);
    Ok(())
}

/// Is layer `id` already as far as Bring to Front (`dir` positive) or Send to Back can take it?
pub(crate) fn front_or_back_at_end(doc: &Document, id: LayerId, dir: i32) -> bool {
    doc.path_of(id).is_some() && front_or_back_parent(doc, id, dir).is_none()
}

/// The path of the group Bring to Front or Send to Back puts layer `id` at the end of, empty for
/// the document itself; `None` when it is at the end already. A layer goes to the end of its own
/// group and from there one group further out with each use, an artboard counting as a group. A
/// group goes to the end of the document at once (#27025). A frame keeps its image.
fn front_or_back_parent(doc: &Document, id: LayerId, dir: i32) -> Option<photocraft_doc::LayerPath> {
    let path = doc.path_of(id)?;
    let (_, parent) = path.split_last()?;
    let at_end = arrange_at_end(doc, id, dir);
    let in_frame = doc.layer_at(parent).is_some_and(|g| crate::frame_cmds::frame_of(doc, g.id).is_some());
    if parent.is_empty() || in_frame {
        return (!at_end).then(|| parent.to_vec());
    }
    if doc.layer_at(&path).is_some_and(|l| l.frame.is_none() && matches!(l.content, LayerContent::Group(_))) {
        return Some(Vec::new());
    }
    let out = parent.split_last().map_or(parent, |(_, out)| out);
    Some(if at_end { out } else { parent }.to_vec())
}

/// Bring to Front (`dir` positive) or Send to Back of layer `id`, never below the Background.
fn move_to_front_or_back(doc: &mut Document, id: LayerId, dir: i32) -> Result<()> {
    let parent = front_or_back_parent(doc, id, dir).ok_or_else(|| EngineError::Other(ALREADY_THERE.into()))?;
    let floor = usize::from(parent.is_empty() && crate::background_cmds::background_id(doc).is_some());
    // `parent` holds the layer now, directly or deeper, so taking it out leaves the path valid.
    let layer = doc.remove(id).ok_or(EngineError::NoLayer(id))?;
    let list = if parent.is_empty() { Some(&mut *doc.layers) } else { doc.layer_at_mut(&parent).and_then(Layer::children_mut) };
    let list = list.ok_or(EngineError::NoLayer(id))?;
    list.insert(if dir > 0 { list.len() } else { floor }, layer);
    Ok(())
}

/// Whether an Arrange command would leave the layers it acts on where they are. `delta` as in [`arrange`].
pub(crate) fn arrange_moves_nothing(s: &Session, p: &Value, delta: i32) -> bool {
    let (Some(d), Ok(block)) = (s.active(), arranged_layers(s, p)) else { return false };
    match (block.as_slice(), delta) {
        (&[id], i32::MAX | i32::MIN) => front_or_back_at_end(&d.doc, id, delta.signum()),
        (&[id], _) => one_row_at_end(&d.doc, id, delta),
        (_, i32::MIN) => holds_lowest_layer(&d.doc, &block),
        (_, 1) => !matches!(one_row_slot(&d.doc, &block, 1), OneRow::To(..)),
        // Where the leading layer can't move down it stays, and the others still come to it.
        (_, -1) => matches!(one_row_slot(&d.doc, &block, -1), OneRow::Refused) && is_together(&d.doc, &block),
        _ => false,
    }
}

/// Moves the layers one step up or down (`delta` 1 or -1), or to the front or back (`i32::MAX` or `i32::MIN`).
pub(super) fn arrange(s: &mut Session, p: &Value, label: &str, delta: i32) -> Result<Value> {
    let block = arranged_layers(s, p)?;
    let edited = s.edit(label, |doc, _| {
        let old = doc.clone();
        match block.as_slice() {
            &[id] => arrange_one(doc, id, delta)?,
            _ => arrange_block(doc, &block, delta)?,
        }
        let moved = moved_layers(&old, doc, &block, delta);
        let mut before = crate::clip_group::Before::gathered(&old, &block, &moved);
        crate::clip_group::release_above_filters(&old, doc, &block, &mut before);
        crate::clip_group::settle(doc, &moved, &before, false);
        Ok(())
    });
    match edited {
        Err(EngineError::Other(m)) if m == ALREADY_THERE => Ok(json!({"moved": false})),
        r => r.map(|_| Value::Null),
    }
}

/// The layers of `block` that left their place: all but the leading ones that were at the end already.
fn moved_layers(old: &Document, new: &Document, block: &[LayerId], delta: i32) -> Vec<LayerId> {
    let ahead = if delta > 0 { 1 } else { -1 };
    let stayed = |id: &LayerId| crate::clip_group::place(old, *id, ahead) == crate::clip_group::place(new, *id, ahead);
    let mut from_the_lead = block.to_vec();
    if delta > 0 {
        from_the_lead.reverse();
    }
    from_the_lead.into_iter().skip_while(stayed).collect()
}

/// The layers an Arrange command acts on, bottom to top: the selected ones, or the one given by `layer`.
fn arranged_layers(s: &Session, p: &Value) -> Result<Vec<LayerId>> {
    let one = layer_param(s, p)?;
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    if !crate::layer_multi_cmds::multi(s, p) {
        return Ok(vec![one]);
    }
    let selected = crate::layer_multi_cmds::selected(s);
    Ok(if moves_as_block(doc, &selected) { crate::layer_multi_cmds::top_level(doc, &selected) } else { vec![one] })
}

/// The Background stays at the bottom, and artboards and frames keep their layers: with one of them involved only the
/// active layer moves.
fn moves_as_block(doc: &Document, selected: &[LayerId]) -> bool {
    let bg = crate::background_cmds::background_id(doc);
    let is_board = |id: LayerId| doc.layer(id).is_some_and(|l| l.artboard().is_some());
    let one_board = selected.windows(2).all(|pair| doc.artboard_of(pair[0]) == doc.artboard_of(pair[1]));
    // Asked of the parent: `frame_of` answers a frame with itself, also one inside another frame.
    let in_frame = |id: LayerId| {
        let parent = doc.path_of(id).and_then(|path| path.split_last().and_then(|(_, parent)| doc.layer_at(parent)));
        parent.is_some_and(|parent| crate::frame_cmds::frame_of(doc, parent.id).is_some())
    };
    one_board && !selected.iter().any(|&id| bg == Some(id) || is_board(id) || in_frame(id))
}

fn arrange_one(doc: &mut Document, id: LayerId, delta: i32) -> Result<()> {
    if crate::background_cmds::background_id(doc) == Some(id) {
        return Err(EngineError::Other("the Background layer can't be moved".into()));
    }
    if matches!(delta, i32::MAX | i32::MIN) {
        return move_to_front_or_back(doc, id, delta.signum());
    }
    move_one_row(doc, &[id], delta)
}

/// Moves several layers (bottom to top) and leaves them directly above each other: forward the topmost one leads, backward
/// the lowest. The leading one steps as it does alone, into an open group and out of its own (see [`one_row_slot`]).
fn arrange_block(doc: &mut Document, block: &[LayerId], delta: i32) -> Result<()> {
    let &[bottom, .., top] = block else { return Ok(()) };
    match delta {
        i32::MAX => put_at_end(doc, block, true)?,
        i32::MIN if holds_lowest_layer(doc, block) => return Err(EngineError::Other(ALREADY_THERE.into())),
        i32::MIN => put_at_end(doc, block, false)?,
        1.. => {
            // At the top of the document it can't move, and neither does the block.
            move_one_row(doc, block, 1)?;
            for &id in block.iter().filter(|&&id| id != top) {
                let layer = doc.remove(id).ok_or(EngineError::NoLayer(id))?;
                doc.insert_below(Some(top), layer);
            }
        }
        _ => {
            match one_row_slot(doc, block, -1) {
                OneRow::To(..) => move_one_row(doc, block, -1)?,
                OneRow::Refused if is_together(doc, block) => return Err(EngineError::Other(CANNOT_MOVE.into())),
                // It can't move down, so it stays, and the others still come to it.
                OneRow::AtEnd | OneRow::Refused => {}
            }
            for &id in block.iter().rev().filter(|&&id| id != bottom) {
                let layer = doc.remove(id).ok_or(EngineError::NoLayer(id))?;
                doc.insert_above(Some(bottom), layer);
            }
        }
    }
    crate::layer_multi_cmds::check_group_depth(doc, "Arrange")
}

/// Moves `block` to the top or bottom of the innermost group that holds all of it, or of the document.
fn put_at_end(doc: &mut Document, block: &[LayerId], top: bool) -> Result<()> {
    let group = common_group(doc, block);
    let floor = lowest_place(doc, group);
    let layers = block.iter().map(|&id| doc.remove(id).ok_or(EngineError::NoLayer(id))).collect::<Result<Vec<_>>>()?;
    let siblings = match group {
        Some(id) => doc.layer_mut(id).and_then(Layer::children_mut).ok_or(EngineError::NoLayer(id))?,
        None => &mut doc.layers,
    };
    let at = if top { siblings.len() } else { floor };
    siblings.splice(at..at, layers);
    Ok(())
}

/// Whether `block` holds the lowest layer that can move in the group or document it is arranged in.
fn holds_lowest_layer(doc: &Document, block: &[LayerId]) -> bool {
    let group = common_group(doc, block);
    let siblings = match group {
        Some(id) => doc.layer(id).and_then(Layer::children),
        None => Some(&doc.layers[..]),
    };
    siblings.and_then(|list| list.get(lowest_place(doc, group))).is_some_and(|lowest| block.contains(&lowest.id))
}

/// The lowest index a layer can have in `group` or in the document, where the Background stays below it.
fn lowest_place(doc: &Document, group: Option<LayerId>) -> usize {
    usize::from(group.is_none() && crate::background_cmds::background_id(doc).is_some())
}

/// The innermost group that holds every layer of `block`; `None` for the document itself.
fn common_group(doc: &Document, block: &[LayerId]) -> Option<LayerId> {
    let mut parents = block.iter().filter_map(|&id| doc.path_of(id)).map(|path| path[..path.len().saturating_sub(1)].to_vec());
    let first = parents.next()?;
    let shared = parents.fold(first, |shared, path| shared.iter().zip(&path).take_while(|(a, b)| a == b).map(|(a, _)| *a).collect());
    doc.layer_at(&shared).map(|group| group.id)
}

/// Add (`Some`) or remove (`None`) a layer mask. Adding acts on every selected layer that can take
/// one ([`crate::layer_multi_cmds::mask_targets`]), in one history step.
pub(super) fn set_mask(s: &mut Session, p: &Value, label: &str, mask: Option<LayerMask>) -> Result<Value> {
    set_mask_with(s, p, label, mask, false)
}

/// [`set_mask`] that also drops the selection the mask was made from, in the same history step.
pub(super) fn set_mask_and_deselect(s: &mut Session, p: &Value, label: &str, mask: LayerMask) -> Result<Value> {
    set_mask_with(s, p, label, Some(mask), true)
}

fn set_mask_with(s: &mut Session, p: &Value, label: &str, mask: Option<LayerMask>, deselect: bool) -> Result<Value> {
    let ids = if mask.is_some() { crate::layer_multi_cmds::mask_targets(s, p)? } else { vec![layer_param(s, p)?] };
    s.edit(label, |doc, _| {
        let mask = mask.clone().map(|mask| mask_at_depth(mask, doc.depth)).transpose()?;
        for id in &ids {
            check_all_unlocked(doc, *id)?;
            if mask.is_some() {
                crate::extra_cmds::background_to_layer_for_mask(doc, *id);
            }
            // A Pattern Fill's tiles stay where they are when its mask goes or changes (#19912).
            let anchor = crate::pattern_cmds::fill_anchor(doc, *id);
            doc.layer_mut(*id).ok_or(EngineError::NoLayer(*id))?.mask = mask.clone();
            crate::pattern_cmds::keep_tiles_in_place(doc, *id, anchor);
        }
        if deselect {
            doc.selection = None;
        }
        Ok(())
    })?;
    Ok(Value::Null)
}

/// Drag a layer mask's thumbnail onto another layer or group in the Layers panel: the mask moves
/// there (⌥: a copy goes there and the original stays), as in Photoshop (#10485). A layer that
/// already has a mask keeps it unless `replace` (Photoshop asks first). One history step, named
/// `Add Layer Mask` for a move and a copy alike, as Photoshop names the drop (#16786).
pub(super) fn move_mask(s: &mut Session, p: &Value) -> Result<Value> {
    let bad = |m: &str| EngineError::BadParams { cmd: "layer.layerMask.moveTo".into(), msg: m.into() };
    let from = layer_param(s, p)?;
    let to = mask_destination(s, p, "layer.layerMask.moveTo")?;
    let copy = p.get("copy").and_then(Value::as_bool).unwrap_or(false);
    let replace = p.get("replace").and_then(Value::as_bool).unwrap_or(false);
    if from == to {
        return Err(bad("the mask is already on that layer"));
    }
    s.edit("Add Layer Mask", |doc, _| {
        let mask = doc.layer(from).ok_or(EngineError::NoLayer(from))?.mask.clone().ok_or_else(|| bad("the layer has no layer mask"))?;
        if doc.is_background(to) {
            return Err(bad("the Background cannot receive a layer mask drop"));
        }
        if doc.layer(to).ok_or(EngineError::NoLayer(to))?.mask.is_some() && !replace {
            return Err(bad("the layer already has a layer mask (pass `replace`)"));
        }
        check_all_unlocked(doc, to)?;
        if !copy {
            check_all_unlocked(doc, from)?;
        }
        doc.layer_mut(to).ok_or(EngineError::NoLayer(to))?.mask = Some(mask);
        if !copy {
            doc.layer_mut(from).ok_or(EngineError::NoLayer(from))?.mask = None;
        }
        Ok(())
    })?;
    Ok(json!({"layer": from.0, "to": to.0, "copy": copy}))
}

/// The destination of a mask transfer, as an id or a recorded name and occurrence.
pub(super) fn mask_destination(s: &Session, p: &Value, cmd: &str) -> Result<LayerId> {
    let bad = |m: String| EngineError::BadParams { cmd: cmd.into(), msg: m };
    match p.get("to") {
        Some(Value::String(name)) => {
            let occurrence = p
                .get("toOccurrence")
                .map(|v| v.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad("`toOccurrence` must be a non-negative integer".into())))
                .transpose()?;
            let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
            let matches: Vec<_> = doc.walk().into_iter().filter(|(_, _, l)| &l.name == name).map(|(_, _, l)| l.id).collect();
            if matches.len() > 1 && occurrence.is_none() {
                return Err(bad(format!("multiple layers named `{name}`; specify `toOccurrence`")));
            }
            let index = occurrence.unwrap_or(0);
            matches.get(index).copied().ok_or_else(|| bad(format!("no layer named `{name}` at occurrence {index}")))
        }
        Some(v) => v.as_u64().map(LayerId).ok_or_else(|| bad("`to` must be a layer id or name".into())),
        None => Err(bad("missing `to`".into())),
    }
}

/// The PSD importer uses a placeholder ramp for gradients without readable stops (#6272).
/// Check the retained descriptor too: a real black-to-white gradient can be redrawn.
fn needs_fill_pixels(doc: &Document, fill: &photocraft_doc::Fill, blocks: &[([u8; 4], std::sync::Arc<Vec<u8>>)]) -> bool {
    use craft_psd::descriptor::{Value, VersionedDescriptor};
    use photocraft_color::Color;
    use photocraft_doc::Fill;

    match fill {
        Fill::Solid(_) => false,
        // Only an id match survives pattern.rename. A tile found by name alone can
        // disappear on the next rename, leaving no way to reproduce the imported pixels.
        Fill::Pattern { id, .. } => photocraft_doc::pattern::find(&doc.patterns, id, "").is_none_or(|p| !p.is_paintable()),
        Fill::Gradient { stops, .. } => {
            if stops.as_slice() != [(0.0, Color::BLACK), (1.0, Color::WHITE)] {
                return false;
            }
            let Some((_, data)) = blocks.iter().find(|(key, _)| key == b"GdFl") else { return false };
            let Ok((block, _)) = VersionedDescriptor::parse_prefix(data) else { return false };
            let Some(Value::Descriptor(grad) | Value::GlobalObject(grad)) = block.descriptor.get("Grad") else { return true };
            // A variable noise gradient (GrdF = ClNs) has no colour stops. The importer also
            // falls back to this ramp when none of the stored colours can be read.
            let Some(Value::List(colors)) = grad.get("Clrs") else { return true };
            !colors.iter().any(|stop| {
                let Value::Descriptor(stop) = stop else { return false };
                let Some(Value::Descriptor(c) | Value::GlobalObject(c)) = stop.get("Clr ") else { return false };
                photocraft_io::blocks::color_from_desc(c).is_some()
            })
        }
    }
}

enum FillMotion {
    Redraw,
    Canvas,
    Layer,
}

fn fill_motion(doc: &Document, layer: &Layer, cache: &photocraft_doc::FillCache) -> FillMotion {
    use photocraft_doc::Fill;

    let LayerContent::Fill(fill) = &layer.content else { return FillMotion::Redraw };
    if cache.fill != *fill || !needs_fill_pixels(doc, fill, &layer.psd_blocks) {
        return FillMotion::Redraw;
    }
    match fill {
        Fill::Pattern { link: true, .. } | Fill::Gradient { align: true, .. } => FillMotion::Layer,
        _ => FillMotion::Canvas,
    }
}

/// Imported pixels a whole-layer drag will shift, for the live preview's memory budget.
pub fn moving_fill_surface<'a>(doc: &Document, layer: &'a Layer) -> Option<&'a photocraft_raster::Surface> {
    let cache = layer.fill_cache.as_ref()?;
    matches!(fill_motion(doc, layer, cache), FillMotion::Layer).then_some(&cache.surface)
}

/// Both drag and commit redraw beyond the old import bounds (#34353), unless the cache is
/// the only rendering we have. Only a layer-relative fill follows the linked mask.
pub(super) fn move_fill_cache(doc: &Document, layer: &mut Layer, dx: i32, dy: i32, wrap: Option<photocraft_geom::Rect>) {
    if dx == 0 && dy == 0 {
        return;
    }
    let Some(cache) = &layer.fill_cache else { return };
    match fill_motion(doc, layer, cache) {
        FillMotion::Redraw => layer.fill_cache = None,
        FillMotion::Canvas => {}
        FillMotion::Layer => {
            let surface = match wrap {
                Some(tile) => crate::layer_multi_cmds::wrap_surface(&cache.surface, dx, dy, tile),
                None => crate::layer_multi_cmds::shift_surface(&cache.surface, dx, dy),
            };
            if let Some(cache) = &mut layer.fill_cache {
                cache.surface = surface;
            }
        }
    }
}

/// Move a layer's pixels, linked mask and type by whole pixels (vectors move via
/// `vector_cmds::translate_vectors`).
pub fn translate_layer(doc: &Document, l: &mut Layer, dx: i32, dy: i32) {
    translate_layer_wrapped(doc, l, dx, dy, None);
}

/// [`translate_layer`], and when `wrap` is the canvas, raster pixels and linked masks that leave
/// it come back on the opposite edge (View › Pattern Preview). Type, shapes and smart objects
/// still move in a straight line: their geometry is not a tile of samples, and a linked mask on
/// those layers follows that raw delta.
pub(crate) fn translate_layer_wrapped(doc: &Document, l: &mut Layer, dx: i32, dy: i32, wrap: Option<photocraft_geom::Rect>) {
    use crate::layer_multi_cmds::shift_surface as translate_surface;
    use crate::layer_multi_cmds::wrap_surface;
    let move_px = |s: &photocraft_raster::Surface, wrap: Option<photocraft_geom::Rect>| match wrap {
        Some(tile) => wrap_surface(s, dx, dy, tile),
        None => translate_surface(s, dx, dy),
    };
    // Linked patterns in the layer's effects move with it.
    if let Some(r) = &mut l.effects.reference {
        *r = (r.0 + f64::from(dx), r.1 + f64::from(dy));
    }
    let mask_wrap = wrap.filter(|_| crate::layer_multi_cmds::wraps_linked_masks(&l.content));
    if let Some(m) = &mut l.mask
        && m.linked
    {
        m.surface = move_px(&m.surface, mask_wrap);
    }
    // A video layer moves as a whole: every frame and its original footage, not only the frame the content shows.
    if let Some(v) = l.video.as_mut() {
        for f in v.frames.iter_mut().chain(v.original_frames.iter_mut().flatten()) {
            *f = move_px(f, wrap);
        }
    }
    // A generative layer moves whole: every variation, so picking another one shows it here (#17243).
    if let Some(g) = l.generative.as_mut() {
        for v in &mut std::sync::Arc::make_mut(g).variations {
            *v = move_px(v, wrap);
        }
    }
    match &mut l.content {
        LayerContent::Raster(s) => *s = move_px(s, wrap),
        LayerContent::Fill(_) => move_fill_cache(doc, l, dx, dy, mask_wrap),
        LayerContent::Text(t) => {
            t.transform = photocraft_geom::Affine::translate(dx as f64, dy as f64).mul(&t.transform);
            // A whole-pixel move shifts the rendered text and its PSD position as they are.
            // Re-rendering would replace Photoshop's rendering of imported type, and drop the
            // text when its font is missing (artboard export, moving type with the Move tool).
            let raw = t.psd_raw.as_deref().map(|r| photocraft_text::psd::translate_tysh(r, f64::from(dx), f64::from(dy)));
            match (&mut t.cache, raw) {
                (Some(c), Some(Some(r))) => {
                    *c = translate_surface(c, dx, dy);
                    t.psd_raw = Some(std::sync::Arc::new(r));
                }
                (Some(c), None) => *c = translate_surface(c, dx, dy),
                _ => crate::type_cmds::refresh(doc, t),
            }
        }
        LayerContent::Group(g) => {
            // Moving an artboard moves the board with its contents.
            if let Some(a) = &mut g.artboard {
                a.rect = a.rect.translate(dx, dy);
            }
            for c in &mut g.children {
                translate_layer_wrapped(doc, c, dx, dy, wrap);
            }
        }
        LayerContent::Smart(sm) => crate::smart_cmds::shift_smart(sm, dx, dy),
        _ => {}
    }
}

/// A copy of layer `id` as Layer › Duplicate Layer makes it, not yet in the document: a fresh id,
/// "… copy" appended to the name, and a copy of the Background layer is an ordinary, unlocked
/// layer (Photoshop).
pub(crate) fn layer_copy(doc: &Document, id: LayerId, add_copy: bool) -> Result<Layer> {
    let src = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    // A copy of the Background layer is an ordinary, unlocked layer (Photoshop).
    let from_background = doc.is_background(id);
    let mut dup = src.duplicate();
    if add_copy {
        dup.name = doc.copy_name(&dup.name);
    }
    if from_background {
        dup.locks = Default::default();
    }
    Ok(dup)
}

/// Layer › Merge Down: `upper` composited onto the layer right below it, into one raster layer
/// in that layer's place. From the desktop app ([`Session::start`]) the pair is composited on a
/// worker with the document locked (#210): on a 1.1-gigapixel storyboard that took 0.2–1.7 s on
/// the UI thread, long enough on Wayland for the compositor to drop the window.
pub(super) fn merge_down(s: &mut Session, upper: LayerId) -> Result<Value> {
    let doc = s.active().ok_or(EngineError::NoDocument)?.doc.clone();
    let lower = layer_below(&doc, upper)?;
    let label = "Merge Down";
    crate::jobs::run(
        s,
        label,
        true,
        move |ctx| {
            ctx.progress(0.0, label);
            let below = doc.layer(lower).ok_or(EngineError::NoLayer(lower))?;
            let above = doc.layer(upper).ok_or(EngineError::NoLayer(upper))?;
            pixels::merge_down(&doc, below, above)
        },
        move |s, merged| {
            s.edit(label, |doc, active| {
                // The document was locked while the job ran, so the pair is where it was.
                if layer_below(doc, upper)? != lower {
                    return Err(EngineError::Other("the layers changed while they were merged".into()));
                }
                let at = doc.path_of(lower).ok_or(EngineError::NoLayer(lower))?;
                doc.remove(upper);
                *doc.layer_at_mut(&at).ok_or(EngineError::NoLayer(lower))? = merged;
                *active = Some(lower);
                Ok(())
            })?;
            Ok(Value::Null)
        },
    )
}

/// The layer right below `id` in its group: the one Merge Down merges it into.
pub(super) fn layer_below(doc: &Document, id: LayerId) -> Result<LayerId> {
    let path = doc.path_of(id).ok_or(EngineError::NoLayer(id))?;
    let Some((&idx, parent)) = path.split_last() else { return Err(EngineError::NoLayer(id)) };
    if idx == 0 {
        return Err(EngineError::Other("no layer below to merge into".into()));
    }
    let mut below = parent.to_vec();
    below.push(idx - 1);
    Ok(doc.layer_at(&below).ok_or(EngineError::NoLayer(id))?.id)
}

/// Layer › Merge Group (⌘E with a group selected, #3832): the group's visible contents, as they
/// show, become one pixel layer in its place, named after it. Like Photoshop, the layer keeps the
/// group's opacity, blend mode (Pass Through becomes Normal), clipping and locks; the group's mask
/// and style are applied to the pixels.
///
/// From the desktop app ([`Session::start`]) the group is composited on a worker with the document
/// locked, as Merge Down is.
pub(super) fn merge_group(s: &mut Session, id: LayerId) -> Result<Value> {
    let doc = s.active().ok_or(EngineError::NoDocument)?.doc.clone();
    if !doc.layer(id).ok_or(EngineError::NoLayer(id))?.visible {
        return Err(EngineError::Other("the group is hidden".into()));
    }
    let label = "Merge Group";
    crate::jobs::run(
        s,
        label,
        true,
        move |ctx| {
            ctx.progress(0.0, label);
            merged_group(&doc, id)
        },
        move |s, merged| {
            s.edit(label, |doc, active| {
                *doc.layer_mut(id).ok_or(EngineError::NoLayer(id))? = merged;
                *active = Some(id);
                Ok(())
            })?;
            Ok(json!({ "layer": id.0 }))
        },
    )
}

/// Group `id` of `doc` composited into one raster layer, with the group's id, opacity, blend mode,
/// clipping and locks.
fn merged_group(doc: &Document, id: LayerId) -> Result<Layer> {
    let group = doc.layer(id).ok_or(EngineError::NoLayer(id))?.clone();
    let fmt = doc.pixel_format();
    let fmt = photocraft_color::PixelFormat::new(fmt.mode, fmt.sample, true);
    let mut solo = group.clone();
    solo.opacity = 1.0;
    solo.blend = photocraft_doc::BlendMode::Normal;
    solo.clipped = false;
    let mut tmp = doc.clone();
    tmp.layers = vec![solo].into();
    tmp.mark_from_artboard(doc, [id]);
    let mut merged = Layer::new(group.name.clone(), LayerContent::Raster(pixels::composite_layers_uncropped(&tmp, fmt)?));
    merged.id = group.id;
    merged.opacity = group.opacity;
    merged.blend = if group.blend == photocraft_doc::BlendMode::PassThrough { photocraft_doc::BlendMode::Normal } else { group.blend };
    merged.clipped = group.clipped;
    merged.locks = group.locks;
    Ok(merged)
}

#[cfg(test)]
#[path = "layer_mask_move_background_tests.rs"]
mod layer_mask_move_background_tests;

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    use photocraft_doc::{Artboard, BlendMode, Effect, FxCommon, FxPaint, Gradient, Layer, LayerContent, LayerId, StrokeFx, StrokePosition};
    use photocraft_geom::Rect;

    fn preview_and_commit(doc: &photocraft_doc::Document, dx: i32, wrap: Option<Rect>) -> [photocraft_doc::Document; 2] {
        let preview = crate::layer_multi_cmds::moved_wrapping(doc, &[doc.layers[0].id], dx, 0, false, wrap).unwrap();
        let mut committed = doc.clone();
        super::translate_layer_wrapped(doc, &mut committed.layers[0], dx, 0, wrap);
        [preview, committed]
    }

    #[test]
    fn a_moved_mask_reveals_the_fill_outside_its_imported_pixels() {
        use photocraft_doc::{ColorMode, Document, Fill, FillCache, LayerMask, SampleType, Size};

        let mut doc = Document::new("Fill", Size::new(16, 16), ColorMode::Rgb, SampleType::U8);
        let fill = Fill::Solid(photocraft_color::Color::BLACK);
        let mut layer = Layer::new("Black", LayerContent::Fill(fill.clone()));
        let bounds = Rect::new(12, 2, 16, 6);
        let mut surface = photocraft_raster::Surface::new(doc.pixel_format());
        surface.fill_rect(bounds, &[0.0, 0.0, 0.0, 1.0]);
        layer.fill_cache = Some(FillCache { fill, surface });
        let mut mask = LayerMask::hide_all();
        mask.surface.fill_rect(bounds, &[1.0]);
        layer.mask = Some(mask);
        let id = layer.id;
        doc.layers.push(Layer::group("Group", vec![layer]));
        let alpha = |d: &Document, x| photocraft_compose::render(d, Rect::from_xywh(x, 3, 1, 1)).px[0][3];
        let visible = alpha(&doc, 13);
        assert!(visible > 0.0);
        for stationary in preview_and_commit(&doc, 0, None) {
            assert_eq!(stationary.layer(id).unwrap().fill_cache, doc.layer(id).unwrap().fill_cache, "a zero move keeps the imported pixels");
        }

        for (dx, wrap, destination) in [(-8, None, 5), (6, Some(doc.bounds()), 3)] {
            for moved in preview_and_commit(&doc, dx, wrap) {
                assert_eq!(alpha(&moved, 13), 0.0, "the linked mask left the old position");
                assert_eq!(alpha(&moved, destination), visible, "the fill shows through the moved mask");
            }
        }

        let mut unlinked = doc.clone();
        unlinked.layer_mut(id).unwrap().mask.as_mut().unwrap().linked = false;
        super::translate_layer(&doc, &mut unlinked.layers[0], 0, 8);
        assert!(unlinked.layer(id).unwrap().fill_cache.is_none(), "the fill moved even though its mask stayed put");
        assert_eq!(alpha(&unlinked, 13), visible, "an unlinked mask stays put");
    }

    #[test]
    fn a_whole_tile_preview_keeps_the_import_only_when_the_whole_group_wraps() {
        use photocraft_doc::{ColorMode, Document, Fill, FillCache, SampleType, Size};

        let mut doc = Document::new("Tile", Size::new(16, 16), ColorMode::Rgb, SampleType::U8);
        let fill = Fill::Solid(photocraft_color::Color::BLACK);
        let mut layer = Layer::new("Imported", LayerContent::Fill(fill.clone()));
        layer.fill_cache = Some(FillCache { fill, surface: photocraft_raster::Surface::new(doc.pixel_format()) });
        let id = layer.id;
        let mut sibling = Layer::raster("Pixels", doc.pixel_format());
        let other = sibling.id;
        doc.layers.push(Layer::group("Group", vec![layer.clone(), sibling.clone()]));
        let preview = |d: &Document, wrap| crate::layer_multi_cmds::moved_wrapping(d, &[d.layers[0].id], -16, 16, false, wrap).unwrap();
        let tile = Some(doc.bounds());
        assert!(preview(&doc, tile).layer(id).unwrap().fill_cache.is_some());
        assert!(preview(&doc, None).layer(id).unwrap().fill_cache.is_none(), "a free move uses the raw delta");

        sibling.effects.reference = Some((3.0, 2.0));
        doc.layers = vec![Layer::group("Mixed", vec![layer, sibling])];
        let mut session = crate::session();
        let root = doc.layers[0].id;
        session.add_document(doc.clone(), None);
        session.execute("layer.translate", json!({"layer":root, "dx":-16, "dy":16, "wrap":true})).unwrap();
        for mixed in [&preview(&doc, tile), &session.active().unwrap().doc] {
            assert_eq!(mixed.layer(other).unwrap().effects.reference, Some((-13.0, 18.0)));
            assert!(mixed.layer(id).unwrap().fill_cache.is_none(), "the mixed group still moves");
        }
    }

    #[test]
    fn a_noise_fill_moves_its_imported_pixels_with_its_mask() {
        use craft_psd::descriptor::{Descriptor, Id, Value, VersionedDescriptor};
        use photocraft_doc::{ColorMode, Document, Fill, FillCache, LayerMask, SampleType, Size};

        let doc = Document::new("Noise", Size::new(16, 16), ColorMode::Rgb, SampleType::U8);
        let noise = Descriptor::new("Grdn")
            .with("GrdF", Value::Enumerated { type_id: Id::new("GrdF"), value: Id::new("ClNs") })
            .with("ClrS", Value::Enumerated { type_id: Id::new("ClrS"), value: Id::new("RGBC") })
            .with("Mnm ", Value::List(vec![Value::Integer(0); 4]))
            .with("Mxm ", Value::List(vec![Value::Integer(100); 4]));
        let data = VersionedDescriptor::new(Descriptor::new("null").with("Grad", Value::Descriptor(noise))).to_bytes();
        let fill = photocraft_io::blocks::parse_fill(b"GdFl", &data).unwrap();
        let mut layer = Layer::new("Noise", LayerContent::Fill(fill.clone()));
        layer.psd_blocks.push((*b"GdFl", data.into()));
        let bounds = Rect::new(12, 2, 16, 6);
        let mut surface = photocraft_raster::Surface::new(doc.pixel_format());
        surface.fill_rect(bounds, &[1.0, 0.0, 0.0, 1.0]);
        layer.fill_cache = Some(FillCache { fill: fill.clone(), surface });
        let mut mask = LayerMask::hide_all();
        mask.surface.fill_rect(bounds, &[1.0]);
        layer.mask = Some(mask);
        let id = layer.id;
        let pixel = |d: &Document, x| photocraft_compose::render(d, Rect::from_xywh(x, 3, 1, 1)).px[0];

        for (dx, wrap, destination) in [(-8, None, 5), (6, Some(doc.bounds()), 3)] {
            let mut source = doc.clone();
            source.layers.push(if wrap.is_some() { Layer::group("Group", vec![layer.clone()]) } else { layer.clone() });
            for moved in preview_and_commit(&source, dx, wrap) {
                assert_eq!(pixel(&moved, 13), [0.0; 4]);
                assert_eq!(pixel(&moved, destination), [1.0, 0.0, 0.0, 1.0], "the imported red pixel, not a sample of the placeholder ramp");
                assert_eq!(moved.layer(id).unwrap().psd_blocks, layer.psd_blocks);
            }
        }

        // The same noise descriptor with Align with Layer turned off stays on the canvas.
        let mut fixed = layer.clone();
        let (block, _) = VersionedDescriptor::parse_prefix(&fixed.psd_blocks[0].1).unwrap();
        let raw = VersionedDescriptor::new(block.descriptor.with("Algn", Value::Boolean(false))).to_bytes();
        let fixed_fill = photocraft_io::blocks::parse_fill(b"GdFl", &raw).unwrap();
        fixed.psd_blocks[0].1 = raw.into();
        fixed.content = LayerContent::Fill(fixed_fill.clone());
        fixed.fill_cache.as_mut().unwrap().fill = fixed_fill;
        let mut source = doc.clone();
        source.layers.push(fixed);
        for moved in preview_and_commit(&source, 6, Some(doc.bounds())) {
            let after = moved.layer(id).unwrap();
            assert_eq!(after.fill_cache, source.layer(id).unwrap().fill_cache);
            assert_eq!(after.mask.as_ref().unwrap().value(3, 3), 1.0, "only the linked mask wrapped");
            assert_eq!(pixel(&moved, 3), [0.0; 4]);
        }

        // A real ramp can have exactly the same stops. It should redraw beyond its old bounds.
        let mut ramp = layer.clone();
        let (key, raw) = photocraft_io::blocks::write_fill(&fill);
        ramp.psd_blocks = vec![(key, raw.into())];
        super::translate_layer(&doc, &mut ramp, -8, 0);
        assert!(ramp.fill_cache.is_none());

        layer.content = LayerContent::Fill(Fill::Solid(photocraft_color::Color::BLACK));
        super::translate_layer(&doc, &mut layer, -8, 0);
        assert!(layer.fill_cache.is_none(), "edited fills cannot reuse the old pixels");
    }

    #[test]
    fn a_missing_pattern_tile_needs_its_pixels_until_its_id_can_be_painted() {
        use photocraft_doc::{ColorMode, Document, Fill, FillCache, Pattern, SampleType, Size};

        let mut doc = Document::new("Patterns", Size::new(16, 16), ColorMode::Rgb, SampleType::U8);
        let mut surface = photocraft_raster::Surface::new(doc.pixel_format());
        surface.fill_rect(Rect::new(0, 0, 1, 1), &[1.0, 0.0, 0.0, 1.0]);
        let tile = Pattern::new("Tile", surface.clone(), 1, 1);
        let pattern = |link| {
            let fill = Fill::Pattern { name: tile.name.clone(), id: tile.id.clone(), scale: 1.0, angle: 0.0, link, phase: (0.0, 0.0) };
            let mut layer = Layer::new("Pattern", LayerContent::Fill(fill.clone()));
            layer.fill_cache = Some(FillCache { fill, surface: surface.clone() });
            layer
        };
        let mut layer = pattern(true);
        let mut fixed = pattern(false);
        fixed.fill_cache.as_mut().unwrap().surface.fill_rect(Rect::new(2, 0, 3, 1), &[0.0, 1.0, 0.0, 1.0]);
        let mut mask = photocraft_doc::LayerMask::hide_all();
        mask.surface.fill_rect(Rect::new(0, 0, 1, 1), &[1.0]);
        fixed.mask = Some(mask);
        doc.layers.push(fixed);
        let pixel = |d: &Document, x| photocraft_compose::render(d, Rect::from_xywh(x, 0, 1, 1)).px[0];
        assert_eq!(pixel(&doc, 0), [1.0, 0.0, 0.0, 1.0]);
        for moved in preview_and_commit(&doc, 2, None) {
            assert_eq!(moved.layers[0].fill_cache, doc.layers[0].fill_cache, "an unlinked missing tile stays on the canvas");
            assert_eq!(pixel(&moved, 0), [0.0; 4]);
            assert_eq!(pixel(&moved, 2), [0.0, 1.0, 0.0, 1.0], "the moved mask shows the green pixel already there");
        }
        super::translate_layer(&doc, &mut layer, 2, 3);
        assert_eq!(layer.fill_cache.as_ref().unwrap().surface.rgba(2, 3), [1.0, 0.0, 0.0, 1.0]);
        doc.patterns.push(tile);
        super::translate_layer(&doc, &mut layer, 2, 3);
        assert!(layer.fill_cache.is_none());
    }

    #[test]
    fn moving_a_pattern_found_only_by_name_keeps_its_pixels_after_a_rename() {
        use photocraft_doc::{ColorMode, Document, Fill, FillCache, LayerMask, Pattern, SampleType, Size};

        let mut doc = Document::new("Patterns", Size::new(8, 8), ColorMode::Rgb, SampleType::U8);
        let red = [1.0, 0.0, 0.0, 1.0];
        let green = [0.0, 1.0, 0.0, 1.0];
        let mut surface = photocraft_raster::Surface::new(doc.pixel_format());
        surface.fill_rect(Rect::new(0, 0, 1, 1), &green);
        surface.fill_rect(Rect::new(1, 0, 2, 1), &red);
        let tile = Pattern::new("Imported", surface, 2, 1);
        doc.patterns.push(tile.clone());

        // The one-pixel phase puts red, green, red under the old and new mask bounds.
        let mut samples = photocraft_raster::Surface::new(doc.pixel_format());
        samples.fill_rect(Rect::new(0, 0, 3, 1), &red);
        samples.fill_rect(Rect::new(1, 0, 2, 1), &green);
        let mut mask = LayerMask::hide_all();
        mask.surface.fill_rect(Rect::new(0, 0, 2, 1), &[1.0]);

        for (id, link) in [("missing", true), ("", false), (tile.id.as_str(), true)] {
            let fill = Fill::Pattern { name: tile.name.clone(), id: id.into(), scale: 1.0, angle: 0.0, link, phase: (1.0, 0.0) };
            let mut layer = Layer::new("Pattern", LayerContent::Fill(fill.clone()));
            layer.fill_cache = Some(FillCache { fill, surface: samples.clone() });
            layer.mask = Some(mask.clone());
            doc.layers = vec![layer];
            let expected = if link { [red, green] } else { [green, red] };
            for moved in preview_and_commit(&doc, 1, None) {
                assert_eq!(moved.layers[0].fill_cache.is_none(), id == tile.id.as_str(), "only a stable tile can redraw");
                let mut s = crate::session();
                s.patterns.items.push(tile.clone());
                s.add_document(moved, None);
                s.execute("pattern.rename", json!({"pattern": tile.id, "name": "Renamed"})).unwrap();
                let after = &s.active().unwrap().doc;
                assert_eq!(after.patterns[0].name, "Renamed");
                let pixels = photocraft_compose::render(after, Rect::new(0, 0, 3, 1));
                assert_eq!(pixels.px, [[0.0; 4], expected[0], expected[1]], "old position, overlap and new edge for id {id:?}, link {link}");
            }
        }
    }

    /// A 40 × 200 canvas whose artboard holds a group (a gradient stroke) over a white rectangle at
    /// y 170..190. Returns the session and the group's id.
    fn session_with_group_in_artboard() -> (Session, LayerId) {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 40, "height": 200})).unwrap();
        let mut group_id = LayerId(0);
        s.edit("setup", |doc, _| {
            let mut rect = Layer::raster("rect", doc.pixel_format());
            rect.surface_mut().unwrap().fill_rect(Rect::new(5, 170, 35, 190), &[1.0, 1.0, 1.0, 1.0]);
            let gradient = Gradient {
                stops: vec![(0.0, photocraft_color::Color::BLACK), (1.0, photocraft_color::Color::rgb(151.0 / 255.0, 36.0 / 255.0, 34.0 / 255.0))],
                angle: 90.0,
                align: true,
                ..Gradient::default()
            };
            let mut group = Layer::group("group", vec![rect]);
            group.effects.items = vec![Effect::Stroke(StrokeFx {
                common: FxCommon::new(BlendMode::Normal, 1.0),
                size: 5.0,
                position: StrokePosition::Inside,
                paint: FxPaint::Gradient(gradient),
                overprint: false,
                fill: Default::default(),
            })];
            group_id = group.id;
            let mut board = Layer::group("board", vec![group]);
            if let LayerContent::Group(g) = &mut board.content {
                g.artboard = Some(Artboard::new(Rect::new(0, 0, 40, 200)));
            }
            doc.layers.clear();
            doc.layers.push(board);
            Ok(())
        })
        .unwrap();
        (s, group_id)
    }

    fn pixel(s: &Session) -> [f32; 4] {
        photocraft_compose::render(&s.active().unwrap().doc, Rect::from_xywh(20, 170, 1, 1)).px[0]
    }

    #[test]
    fn merging_a_group_in_an_artboard_keeps_the_stroke_colours_the_canvas_shows() {
        let (mut s, group) = session_with_group_in_artboard();
        let shown = pixel(&s);
        // Its own frame, not the canvas: the stroke's top edge is dark only over the canvas.
        assert!(shown[0] > 0.4, "the artboard keeps the stroke's own frame: {shown:?}");
        s.execute("layer.mergeGroup", json!({ "layer": group.0 })).unwrap();
        let merged = pixel(&s);
        for c in 0..3 {
            assert!((merged[c] - shown[c]).abs() <= 2.0 / 255.0, "channel {c}: merged {merged:?} vs shown {shown:?}");
        }
    }

    /// #10485: dragging a layer's mask onto a group moves it there, ⌥ copies it (Photoshop). A
    /// layer that has a mask already keeps it unless asked to replace it; one undo puts it back.
    #[test]
    fn a_layer_mask_moves_or_copies_onto_another_layer_or_group() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
        let a = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
        s.execute("select.rect", json!({"x": 4, "y": 4, "width": 10, "height": 10})).unwrap();
        s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
        let b = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
        let group = s.execute("layer.groupLayers", json!({"layer": b})).unwrap()["layer"].as_u64().unwrap();
        let mask_of = |s: &Session, id: u64| s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().mask.clone();
        let original = mask_of(&s, a).expect("a has a mask");
        // Move onto the group.
        s.execute("layer.layerMask.moveTo", json!({"layer": a, "to": group})).unwrap();
        assert!(mask_of(&s, a).is_none(), "moved away");
        assert_eq!(mask_of(&s, group).unwrap().surface, original.surface, "the same mask on the group");
        // One undo puts it back.
        s.execute("edit.undo", json!({})).unwrap();
        assert!(mask_of(&s, a).is_some() && mask_of(&s, group).is_none());
        // ⌥: a copy.
        s.execute("layer.layerMask.moveTo", json!({"layer": a, "to": group, "copy": true})).unwrap();
        assert!(mask_of(&s, a).is_some() && mask_of(&s, group).is_some());
        assert_eq!(mask_of(&s, group).unwrap().surface, original.surface, "the copy on the group");
        // The group gets a mask of its own: refused unless replacing, which leaves a's on it.
        s.execute("layer.layerMask.delete", json!({"layer": group})).unwrap();
        s.execute("layer.layerMask.hideAll", json!({"layer": group})).unwrap();
        assert_ne!(mask_of(&s, group).unwrap().surface, original.surface, "the group's own mask differs");
        assert!(s.execute("layer.layerMask.moveTo", json!({"layer": a, "to": group})).is_err());
        s.execute("layer.layerMask.moveTo", json!({"layer": a, "to": group, "replace": true})).unwrap();
        assert!(mask_of(&s, a).is_none());
        assert_eq!(mask_of(&s, group).unwrap().surface, original.surface, "a's mask replaced the group's");
        // Bad input.
        assert!(s.execute("layer.layerMask.moveTo", json!({"layer": a, "to": group})).is_err(), "no mask to move");
        assert!(s.execute("layer.layerMask.moveTo", json!({"layer": group, "to": group})).is_err(), "onto itself");
        assert!(s.execute("layer.layerMask.moveTo", json!({"layer": group})).is_err(), "no target");
    }

    /// #10485: dropping a mask back on its own layer's row is a no-op: the mask keeps its pixels,
    /// enabled state and density, nothing else in the document changes, and no history step is added.
    #[test]
    fn dropping_a_layer_mask_on_its_own_layer_changes_nothing() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
        let a = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
        s.execute("select.rect", json!({"x": 4, "y": 4, "width": 10, "height": 10})).unwrap();
        s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
        s.execute("layer.layerMask.edit", json!({"layer": a, "density": 40})).unwrap();
        s.execute("layer.layerMask.enabled", json!({"layer": a, "enabled": false})).unwrap();
        let doc = s.active().unwrap().doc.clone();
        let mask = doc.layer(photocraft_doc::LayerId(a)).unwrap().mask.clone().expect("a has a mask");
        assert!(!mask.enabled && (mask.density - 0.4).abs() < 1e-6, "set up: disabled, 40% density");
        let history = s.active().unwrap().history.entries();
        for (copy, replace) in [(false, false), (true, false), (false, true), (true, true)] {
            let r = s.execute("layer.layerMask.moveTo", json!({"layer": a, "to": a, "copy": copy, "replace": replace}));
            assert!(r.is_err(), "copy: {copy}, replace: {replace}: refused");
            let st = s.active().unwrap();
            assert_eq!(st.doc.layer(photocraft_doc::LayerId(a)).unwrap().mask.as_ref(), Some(&mask), "copy: {copy}, replace: {replace}: the mask is untouched");
            assert!(st.doc == doc, "copy: {copy}, replace: {replace}: the document is unchanged");
            assert_eq!(st.history.entries(), history, "copy: {copy}, replace: {replace}: no history step");
        }
    }

    /// #10485: one undo after an ⌥-copy, or after a move or copy that replaces the target's own
    /// mask, puts both layers' masks back exactly (pixels, enabled, density, feather).
    #[test]
    fn undo_restores_both_masks_after_a_copy_or_a_replace() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
        let a = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
        s.execute("select.rect", json!({"x": 4, "y": 4, "width": 10, "height": 10})).unwrap();
        s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
        s.execute("layer.layerMask.edit", json!({"layer": a, "density": 60, "feather": 3})).unwrap();
        let b = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
        s.execute("select.rect", json!({"x": 18, "y": 2, "width": 6, "height": 20})).unwrap();
        s.execute("layer.layerMask.hideSelection", json!({"layer": b})).unwrap();
        s.execute("layer.layerMask.enabled", json!({"layer": b, "enabled": false})).unwrap();
        let c = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
        let mask_of = |s: &Session, id: u64| s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().mask.clone();
        let (mask_a, mask_b) = (mask_of(&s, a).expect("a has a mask"), mask_of(&s, b).expect("b has a mask"));
        assert_ne!(mask_a, mask_b, "set up: two different masks");
        let doc = s.active().unwrap().doc.clone();
        let history = s.active().unwrap().history.entries().len();
        let cases = [
            ("⌥-copy onto a layer without a mask", json!({"layer": a, "to": c, "copy": true}), c),
            ("⌥-copy replacing a mask", json!({"layer": a, "to": b, "copy": true, "replace": true}), b),
            ("move replacing a mask", json!({"layer": a, "to": b, "replace": true}), b),
        ];
        for (case, params, to) in cases {
            s.execute("layer.layerMask.moveTo", params).unwrap();
            assert_eq!(mask_of(&s, to).as_ref(), Some(&mask_a), "{case}: the target has a's mask");
            assert_eq!(s.active().unwrap().history.entries().len(), history + 1, "{case}: one history step");
            s.execute("edit.undo", json!({})).unwrap();
            assert_eq!(mask_of(&s, a).as_ref(), Some(&mask_a), "{case}: a's mask is back");
            assert_eq!(mask_of(&s, b).as_ref(), Some(&mask_b), "{case}: b's mask is back");
            assert!(mask_of(&s, c).is_none(), "{case}: c has no mask again");
            assert!(s.active().unwrap().doc == doc, "{case}: the document is as before");
        }
    }
}

#[cfg(test)]
#[path = "arrange_several_layers_tests.rs"]
mod arrange_several_layers_tests;
