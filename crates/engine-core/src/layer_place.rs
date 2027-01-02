//! Where a new layer goes, as in Photoshop. Above the active layer, or as the top layer inside the
//! active group when that group is open (an artboard, open or closed, when the layer's content is
//! on the board); with nothing active, at the top of the stack. A layer that lands inside a clipping mask joins it: it is clipped when the layer
//! just above its slot is clipped, the rule Photoshop follows on every insert (#2203), so a new
//! layer between a base and its clipped layers never becomes their (empty) base; a new group
//! goes directly above the clipping stack, unclipped (#25796).
//! Artboards are never nested or clipped: a new one goes to the top level.

use std::collections::HashSet;

use photocraft_doc::{Document, Layer, LayerContent, LayerId, LayerPath, MAX_GROUP_DEPTH};

/// Topmost of several selected root layers when none of them is a group.
pub(crate) fn topmost_ungrouped_selection(doc: &Document, selected: &[LayerId]) -> Option<LayerId> {
    topmost_selected_sibling(&doc.layers, selected)
}

/// New Group and new shape layers follow the topmost selected layer only when all are non-group siblings.
pub(crate) fn selected_siblings_top(doc: &Document, selected: &[LayerId]) -> Option<LayerId> {
    let siblings = match doc.layers.index().parent(*selected.first()?) {
        Some(parent) => doc.layer(parent)?.children()?,
        None => &doc.layers,
    };
    topmost_selected_sibling(siblings, selected)
}

fn topmost_selected_sibling(siblings: &[Layer], selected: &[LayerId]) -> Option<LayerId> {
    if selected.len() < 2 {
        return None;
    }
    let ids: HashSet<LayerId> = selected.iter().copied().collect();
    let mut layers = siblings.iter().rev().filter(|layer| layer.children().is_none() && ids.contains(&layer.id));
    let top = layers.next()?;
    (layers.count() + 1 == ids.len()).then_some(top.id)
}

/// New Layer follows the topmost selected panel row, including a selection across
/// two ordinary groups. Keep the active-layer fallback for other cross-group
/// selections. A selected group header is above its own selected descendants.
pub(crate) fn new_layer_selection_anchor(doc: &Document, selected: &[LayerId]) -> Option<LayerId> {
    if selected.len() < 2 {
        return None;
    }
    let index = doc.layers.index();
    let groups: HashSet<_> = selected
        .iter()
        .filter_map(|&id| index.parent(id))
        .filter(|&id| doc.layer(id).is_some_and(|parent| parent.artboard().is_none() && parent.frame.is_none()))
        .collect();
    if groups.len() > 1 && (groups.len() != 2 || selected.iter().any(|id| groups.contains(id) || doc.artboard_of(*id).is_some())) {
        return None;
    }
    index.roots(selected).last().copied()
}

/// New Layer's anchor with no layer selected: the topmost row when it is an open plain group, which
/// takes the layer. A topmost artboard is not measured and gives no anchor (#32063).
pub(crate) fn open_top_group(doc: &Document) -> Option<LayerId> {
    let top = doc.layers.last()?;
    matches!(&top.content, LayerContent::Group(g) if g.expanded && g.artboard.is_none()).then_some(top.id)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// New Layer, New Group, new adjustment and fill layers: inside the anchor when it is an open
    /// group (or an artboard the content is on), else directly above it. A locked group takes the
    /// layer too, as in Photoshop (checked with Lock All): the layer is locked through it.
    Auto,
    /// Like Auto, but place the layer above a clipping stack instead of joining it.
    Unclipped,
    /// A new adjustment layer with several layers selected: like [`Place::Auto`], but it also enters
    /// a collapsed active plain group. Not measured; with that group alone selected the layer goes
    /// above it, by [`Place::Auto`] (#28269).
    Adjustment,
    /// Canonical New Layer inside an expanded, visible, unlocked artboard: its optional neutral
    /// fill covers the document, so its centre must not disqualify that board.
    NewPlain,
    /// Canonical New Group (`layer.new.group` with default `position: "above"`): like
    /// [`Place::Auto`], except when it would split a clipping stack (outside the unmeasured
    /// artboard, group-base and locked/hidden active-layer cases) it goes directly above the top
    /// clipped layer, unclipped (#25796).
    NewGroup,
    /// [`Place::Auto`] for a layer that is edited right after it is made (Type, Shape, Place's
    /// transform box, Paste, the Gradient tool's live gradient, video layers, Render and Vanishing
    /// Point drawing, a new frame): never inside a group with a lock of its own (all, pixels,
    /// transparency or position) that would refuse that edit; the layer goes above the group.
    /// Never on an artboard its content is centred off, even beside a layer on that board: it goes
    /// above the board, or onto a higher board it is centred on, which would otherwise hide it.
    AutoEditable,
    /// Like AutoEditable, for a file dropped with this artboard active: it stays there even if
    /// transparent padding puts the visible pixels' centre off the board.
    OnArtboard,
    /// Editable content that must go above the artboard itself, using the same clipping rules as
    /// editable content placed off an artboard.
    AboveArtboard,
    /// Directly above the anchor, never inside it: a layer made from another layer, or the second
    /// and later of several new layers.
    Above,
    /// [`Place::Above`] for the second and later of several new layers (Paste, copied layers,
    /// video frames): directly above the anchor, but content centred off the board the anchor is
    /// on goes above that board, or onto a higher board it is centred on, as [`Place::AutoEditable`]
    /// puts it, where the board would otherwise clip it away or hide it.
    AboveNew,
    /// Directly below the anchor (⌘-click on the Layers panel's New Layer or New Group button). Never
    /// under the Background, where it goes above instead.
    Below,
}

/// Placement only for the canonical New Layer command, from the menu, the shortcut and the Layers
/// panel's New Layer button alike (Alt+click's dialog included, #20886). Its expanded/collapsed-
/// artboard rules must not change shared Auto callers, or the unmeasured locked/hidden cases.
/// `earlier_footer`: the Alt+click dialog's cases #20886 did not measure (Ctrl+Alt, a neutral
/// fill), which keep their earlier [`Place::Auto`].
pub(crate) fn new_plain_layer(doc: &Document, anchor: Option<LayerId>, below: bool, earlier_footer: bool) -> Place {
    if below {
        return Place::Below;
    }
    if earlier_footer {
        return Place::Auto;
    }
    let board = anchor.and_then(|id| doc.layers.iter().find(|layer| layer.id == id)).filter(|layer| layer.visible && !layer.locks.any());
    match board.map(|layer| &layer.content) {
        Some(LayerContent::Group(group)) if group.artboard.is_some() => {
            if group.expanded {
                Place::NewPlain
            } else {
                Place::Above
            }
        }
        _ => Place::Auto,
    }
}

/// The slot `layer` would take: its parent's path (empty for the root) and its index among the
/// parent's children (bottom to top). A missing or stale `anchor` means the top of the stack.
pub fn insertion_point(doc: &Document, anchor: Option<LayerId>, layer: &Layer, place: Place) -> (LayerPath, usize) {
    let root_top = (Vec::new(), doc.layers.len());
    // Beside a frame's image means beside the frame: the image slot stays whole.
    let Some(path) = anchor.and_then(|a| doc.insertion_path(a)) else { return root_top };
    // An artboard stays at the top level: beside the anchor's top-level layer.
    let path = if layer.artboard().is_some() { path.get(..1).map(<[usize]>::to_vec).unwrap_or_default() } else { path };
    let (Some((&k, parent)), Some(target)) = (path.split_last(), doc.layer_at(&path)) else { return root_top };
    // Beside a layer on an artboard, content placed off that board (Paste, Place, a Type or Shape
    // click: centred off it) goes above the board, as it does with the board itself as the anchor
    // ([`takes_new_layers`]): inside, the board would clip it away (a layer copied off every
    // board, pasted with a layer on a board selected). When a higher visible board holds its
    // centre it joins that board, or goes directly above it ([`above_board`]), where the layer
    // would otherwise sit hidden behind it. The other new layers ([`Place::Auto`]) are empty or
    // cover the canvas (a neutral fill), and stay on the board. A clipped later layer of a run
    // ([`Place::AboveNew`]) stays directly above its base, wherever that went: split from it, it
    // would lose its clipping mask.
    let editable_new = matches!(place, Place::AutoEditable | Place::OnArtboard) || (place == Place::AboveNew && !layer.clipped);
    if editable_new
        && place != Place::OnArtboard
        && let Some(board) = off_board(doc, &path, layer)
    {
        return above_board(doc, board, layer);
    }
    let locks = &target.locks;
    let editable = !(locks.all || locks.pixels || locks.transparency || locks.position);
    match place {
        Place::Auto | Place::Unclipped | Place::Adjustment | Place::AutoEditable | Place::NewPlain | Place::NewGroup | Place::OnArtboard
            if takes_new_layers(target, path.len(), layer, place) && (!editable_new || editable) =>
        {
            (path.clone(), target.children().map_or(0, <[Layer]>::len))
        }
        Place::Below if crate::background_cmds::background_id(doc) != Some(target.id) => (parent.to_vec(), k),
        // An artboard anchor that doesn't take the content (centred off it, or locked): above it,
        // unless another board covers that spot.
        Place::AutoEditable | Place::OnArtboard if parent.is_empty() && target.artboard().is_some() => above_board(doc, k, layer),
        _ => (parent.to_vec(), k + 1),
    }
}

/// Inserts `layer` at its [`insertion_point`], clipped when it lands inside a clipping mask (a
/// flag it already has is kept unless nothing is below it to clip to; an artboard is never
/// clipped); returns its id. Never fails: a slot that can't be reached puts
/// the layer on top of the stack.
pub fn insert_new(doc: &mut Document, anchor: Option<LayerId>, mut layer: Layer, place: Place) -> LayerId {
    let id = layer.id;
    let skip_clip_stack = place == Place::NewGroup
        && doc.layers.iter().all(|l| l.artboard().is_none())
        && anchor.and_then(|a| doc.path_of(a)).is_some_and(|p| doc.shown_at(&p) && !doc.locks_at(&p).any());
    let (parent, index) = insertion_point(doc, anchor, &layer, place);
    let sib = if parent.is_empty() { Some(&mut *doc.layers) } else { doc.layer_at_mut(&parent).and_then(Layer::children_mut) };
    if let Some(sib) = sib {
        let mut index = index.min(sib.len());
        if place == Place::Unclipped || layer.artboard().is_some() || matches!(layer.content, LayerContent::Filter(_)) {
            // Past the clipped layers above the slot, so their clipping mask stays whole. A filter
            // layer is never clipped either: it filters its whole stack beneath it.
            while sib.get(index).is_some_and(|above| above.clipped) {
                index += 1;
            }
            layer.clipped = false;
        } else if skip_clip_stack && sib.get(index).is_some_and(|above| above.clipped) && !clip_base_is_group(sib, index) {
            // A new group does not split a clipping stack: place it directly above the top clipped
            // layer, unclipped (#25796).
            while sib.get(index).is_some_and(|above| above.clipped) {
                index += 1;
            }
            layer.clipped = false;
        } else if matches!(place, Place::AutoEditable | Place::OnArtboard | Place::AboveArtboard | Place::AboveNew)
            && index > 0
            && sib.get(index - 1).is_some_and(|below| below.artboard().is_some() && (place != Place::AboveNew || Some(below.id) != anchor))
        {
            // New content placed directly above an artboard (pasted off its board, or beside a
            // board that doesn't take it): never clipped to it, where the board would clip it
            // away, and past the clipped layers above the slot so their clipping mask stays
            // whole, as a new artboard goes. A layer put [`Place::Above`] a board keeps its flag:
            // the layers after a pasted board, a duplicate.
            while sib.get(index).is_some_and(|above| above.clipped) {
                index += 1;
            }
            layer.clipped = false;
        } else if sib.get(index).is_some_and(|above| above.clipped) {
            layer.clipped = true;
        } else if index == 0 {
            // Nothing below to clip to (a copied clipped layer pasted into an empty group).
            layer.clipped = false;
        }
        sib.insert(index, layer);
    } else {
        doc.layers.push(layer);
    }
    id
}

/// Whether the clipping stack that `sib[index]` belongs to has a group as its base.
fn clip_base_is_group(sib: &[Layer], index: usize) -> bool {
    let Some(mut base) = index.checked_sub(1) else {
        return false;
    };
    while base > 0 && sib[base].clipped {
        base -= 1;
    }
    !sib[base].clipped && sib[base].children().is_some()
}

/// A plain, unlocked pixel layer with no pixels, mask, clipping or video: a layer Stamp Visible or a pattern fill fills instead of adding one.
/// Pixels it has only through a visible default pixel (no tiles stored) count as pixels.
pub fn is_empty_pixel_layer(doc: &Document, id: LayerId) -> bool {
    let Some(l) = doc.layer(id) else { return false };
    let locks = doc.effective_locks(id);
    // Only the default pixel's alpha counts: a mode or profile conversion keeps it transparent but
    // gives its colour channels other values (no ink in CMYK, a neutral a/b in Lab).
    matches!(&l.content, LayerContent::Raster(s)
        if s.content_bounds().is_empty() && s.format().alpha && s.default_pixel().last().is_some_and(|a| *a <= 0.0))
        && l.video.is_none()
        && l.visible
        && l.mask.is_none()
        && l.vector_mask.is_none()
        && !l.clipped
        && !(locks.all || locks.pixels || locks.transparency)
}

/// The pixel holding the middle of `bounds`, which decides the board content is on: a new or
/// pasted layer, or one the Move tool drops (auto-nesting). The edges are added before halving
/// (halving each first put 9..11 at 9) and the sum is floored, not truncated toward zero (which
/// put -4..3, whose middle is -0.5, at 0, inside a board starting there); in i64, so it can't
/// overflow. The middle of two i32 edges is itself an i32.
pub(crate) fn centre(bounds: photocraft_geom::Rect) -> (i32, i32) {
    let mid = |a: i32, b: i32| i32::try_from((i64::from(a) + i64::from(b)).div_euclid(2)).unwrap_or(a);
    (mid(bounds.x0, bounds.x1), mid(bounds.y0, bounds.y1))
}

/// Does the group `target` at depth `depth` (its path length) take a new `layer` as its top
/// child? An open group or an artboard does, locked or not (Photoshop puts a new layer inside a
/// group locked with Lock All), unless nesting would pass [`MAX_GROUP_DEPTH`]. An artboard
/// takes a layer with content only when that content is centred on the board, as callers place
/// it for the canvas (Place, Paste, a Type or Shape click): elsewhere the board would clip it.
/// Canonical New Layer with a neutral fill and a file explicitly dropped on a board bypass
/// that pixel-bounds check.
fn takes_new_layers(target: &Layer, depth: usize, layer: &Layer, place: Place) -> bool {
    let LayerContent::Group(g) = &target.content else { return false };
    let open = match &g.artboard {
        Some(board) => matches!(place, Place::NewPlain | Place::OnArtboard) || on_board(layer, board.rect),
        None => g.expanded || place == Place::Adjustment,
    };
    // A frame holds its image only (`layer.frame.set`/`setContent`), never new layers.
    open && target.frame.is_none() && layer.artboard().is_none() && depth + subtree_depth(layer) <= MAX_GROUP_DEPTH
}

/// Is `layer`'s content centred on the board at `rect`? A layer with no content is (it can go
/// anywhere).
fn on_board(layer: &Layer, rect: photocraft_geom::Rect) -> bool {
    crate::layer_multi_cmds::layer_bounds(layer).is_none_or(|b| {
        let (cx, cy) = centre(b);
        rect.contains(cx, cy)
    })
}

/// The top-level index of the artboard holding the layer at `path` (inside it, not the board
/// itself), when `layer`'s content is centred off that board.
fn off_board(doc: &Document, path: &[usize], layer: &Layer) -> Option<usize> {
    let (&top, inside) = path.split_first()?;
    let board = doc.layers.get(top)?.artboard()?;
    (!inside.is_empty() && !on_board(layer, board.rect)).then_some(top)
}

/// The slot of new content ([`Place::AutoEditable`]) that goes to the top level beside the
/// artboard at top-level index `board`: directly above that board, unless a visible board higher
/// in the stack holds the content's centre. Put under that board, the layer was hidden behind it
/// (#22471: a file placed beside one board and centred on another went behind the other). It
/// joins that board as its top layer instead, as a Move drop onto the board does, or goes
/// directly above it when the board doesn't take it (locked, or too deep to nest).
fn above_board(doc: &Document, board: usize, layer: &Layer) -> (LayerPath, usize) {
    let above = (Vec::new(), board + 1);
    if layer.artboard().is_some() {
        return above;
    }
    let Some((cx, cy)) = crate::layer_multi_cmds::layer_bounds(layer).map(centre) else { return above };
    // Topmost first: the board that is drawn over the others there.
    let cover = doc.layers.iter().enumerate().skip(board + 1).rev().find(|(_, l)| l.visible && l.artboard().is_some_and(|b| b.rect.contains(cx, cy)));
    let Some((i, cover)) = cover else { return above };
    let locks = &cover.locks;
    let editable = !(locks.all || locks.pixels || locks.transparency || locks.position || locks.artboard);
    if editable && takes_new_layers(cover, 1, layer, Place::AutoEditable) { (vec![i], cover.children().map_or(0, <[Layer]>::len)) } else { (Vec::new(), i + 1) }
}

/// Group nesting inside `layer` itself: 0 for a layer or an empty group, as
/// [`Document::max_group_depth`] counts it. Explicit stack: pasted groups can be deep.
pub(crate) fn subtree_depth(layer: &Layer) -> usize {
    let mut max = 0;
    let mut stack: Vec<(&Layer, usize)> = vec![(layer, 0)];
    while let Some((l, depth)) = stack.pop() {
        if let Some(children) = l.children().filter(|c| !c.is_empty()) {
            max = max.max(depth + 1);
            stack.extend(children.iter().map(|c| (c, depth + 1)));
        }
    }
    max
}

#[cfg(test)]
#[path = "layer_place_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "new_group_clipping_stack_tests.rs"]
mod new_group_clipping_stack_tests;
