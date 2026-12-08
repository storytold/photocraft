//! Conformance cases for the adapter: tile deltas, per-actor undo, layer fields, structure and
//! the live-session seam.

mod frame;
mod live;

use photocraft_collab_adapter::{
    Actor, ApplyError, ChangeSet, LayerIdIssuer, Part, PropertyDelta, PropertyKind, SERVER_ID_BASE, StructuralDelta, SurfaceAddr, TileAddr, TileDelta,
    TileImage, UndoLog, UndoRefusal,
    apply, diff, image_fingerprint, is_server_id,
};
use photocraft_color::{BlendMode, ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Layer, LayerContent, LayerId, LayerMask, SmartObject, SmartSource};
use photocraft_geom::{Affine, Rect, Size, TILE_SIZE, TileCoord};

fn document() -> Document {
    let mut doc = Document::new("collab", Size::new(600, 600), ColorMode::Rgb, SampleType::U8);
    doc.layers.push(Layer::raster("Paint", doc.pixel_format()));
    doc.layers.push(Layer::raster("Other", doc.pixel_format()));
    doc
}

fn layer(doc: &Document, index: usize) -> LayerId {
    doc.layers[index].id
}

fn paint(doc: &mut Document, layer: LayerId, x: i32, y: i32, rgba: [f32; 4]) {
    let l = doc.layer_mut(layer).unwrap();
    let surface = l.surface_mut().unwrap();
    let px = photocraft_raster::from_rgba(&surface.format(), rgba);
    surface.fill_rect(Rect::from_xywh(x, y, 8, 8), &px);
}

fn paint_mask(doc: &mut Document, layer: LayerId, x: i32, y: i32) {
    let l = doc.layer_mut(layer).unwrap();
    let mask = l.mask.get_or_insert_with(LayerMask::reveal_all);
    let px = [0.0f32];
    let surface = &mut mask.surface;
    surface.fill_rect(Rect::from_xywh(x, y, 8, 8), &px);
}

fn tile_addrs(set: &ChangeSet) -> Vec<TileAddr> {
    set.tiles.iter().map(TileDelta::addr).collect()
}

/// A layer with an id from the replica's server slice, as a live session creates it.
fn server_layer(issuer: &mut LayerIdIssuer, name: &str, format: PixelFormat) -> Layer {
    let mut layer = Layer::raster(name, format);
    layer.id = issuer.allocate().expect("the slice has room");
    layer
}

fn smart_layer(id: LayerId, bytes: Vec<u8>) -> Layer {
    let source = SmartSource::Embedded { file_name: "source.png".into(), bytes: std::sync::Arc::new(bytes) };
    let mut layer = Layer::new("Smart", LayerContent::Smart(SmartObject::new(source, Affine::IDENTITY, None)));
    layer.id = id;
    layer
}

/// A stroke in one corner names one tile of one layer; a stroke in another layer names another.
#[test]
fn diff_names_only_the_tiles_a_stroke_touched() {
    let doc = document();
    let (a, b) = (layer(&doc, 0), layer(&doc, 1));
    let before = doc.clone();
    let mut after = doc.clone();
    paint(&mut after, a, 10, 10, [1.0, 0.0, 0.0, 1.0]);
    paint(&mut after, b, 300, 300, [0.0, 1.0, 0.0, 1.0]);

    let set = diff(&before, &after).unwrap();
    assert_eq!(tile_addrs(&set), vec![TileAddr::new(a, Part::Pixels, TileCoord::new(0, 0)), TileAddr::new(b, Part::Pixels, TileCoord::new(1, 1)),]);

    // Applying the delta to the before document reproduces the after pixels, and the second
    // replica has nothing left to send.
    let mut replica = before.clone();
    apply(&mut replica, &set).unwrap();
    assert!(diff(&replica, &after).unwrap().tiles.is_empty());
}

/// The patch carries the changed pixels only: two 8×8 dabs are 128 pixels, not a whole tile.
#[test]
fn a_patch_carries_only_the_pixels_that_changed() {
    let doc = document();
    let a = layer(&doc, 0);
    let before = doc.clone();
    let mut after = doc.clone();
    paint(&mut after, a, 10, 10, [1.0, 0.0, 0.0, 1.0]);
    paint(&mut after, a, 100, 100, [0.0, 0.0, 1.0, 1.0]);

    let set = diff(&before, &after).unwrap();
    let [TileDelta::Patch { patch, .. }] = set.tiles.as_slice() else {
        panic!("expected one patch, got {:?}", set.tiles);
    };
    assert_eq!(patch.indices.len(), 128);
    assert_eq!(patch.pixels.len(), 128 * 4);
    assert!(set.tiles.iter().all(|d| matches!(d, TileDelta::Patch { .. })));
}

/// Two actors painting different pixels of one tile both keep their pixels; the server applies
/// each patch over whatever the tile holds.
#[test]
fn two_actors_in_one_tile_keep_each_others_pixels() {
    let doc = document();
    let a = layer(&doc, 0);
    let before = doc.clone();
    let mut after = doc.clone();
    paint(&mut after, a, 10, 10, [1.0, 0.0, 0.0, 1.0]);
    let first = diff(&before, &after).unwrap();

    let mut later = after.clone();
    paint(&mut later, a, 100, 100, [0.0, 1.0, 0.0, 1.0]);
    let second = diff(&after, &later).unwrap();

    // The server saw the second edit first, then the first one arrives.
    let mut server = later.clone();
    apply(&mut server, &second).unwrap();
    apply(&mut server, &first).unwrap();

    // The opposite order gives the same bytes: the two patches commute inside the tile.
    let mut other_order = after.clone();
    apply(&mut other_order, &first).unwrap();
    apply(&mut other_order, &second).unwrap();
    assert!(diff(&server, &other_order).unwrap().tiles.is_empty());
    // Both dabs are readable: neither patch wrote default pixels over the other.
    let surface = server.layer(a).unwrap().surface().unwrap();
    let bytes = surface.tile(TileCoord::new(0, 0)).unwrap().bytes().to_vec();
    let red = &bytes[(10 * 256 + 10) * 4..(10 * 256 + 10) * 4 + 4];
    let green = &bytes[(100 * 256 + 100) * 4..(100 * 256 + 100) * 4 + 4];
    assert_eq!(red, &[255, 0, 0, 255]);
    assert_eq!(green, &[0, 255, 0, 255]);
}

/// Undo is per actor: B's pixels in another tile stay when A undoes.
#[test]
fn undo_restores_only_the_actors_tiles() {
    let doc = document();
    let a = layer(&doc, 0);
    let b = layer(&doc, 1);
    let mut log = UndoLog::default();
    let actor_a = Actor(1);
    let actor_b = Actor(2);

    let mut doc = doc;
    let before_a = doc.clone();
    paint(&mut doc, a, 10, 10, [1.0, 0.0, 0.0, 1.0]);
    let change_a = diff(&before_a, &doc).unwrap();
    log.record(actor_a, 1, &before_a, &change_a, &doc).unwrap();

    let before_b = doc.clone();
    paint(&mut doc, b, 500, 500, [0.0, 1.0, 0.0, 1.0]);
    let change_b = diff(&before_b, &doc).unwrap();
    log.record(actor_b, 2, &before_b, &change_b, &doc).unwrap();

    log.undo(actor_a, &mut doc).unwrap();

    // A's tile is back to nothing, B's dab stays.
    let mut expected = before_a.clone();
    paint(&mut expected, b, 500, 500, [0.0, 1.0, 0.0, 1.0]);
    assert!(diff(&doc, &expected).unwrap().tiles.is_empty());
    assert!(log.history(actor_a).unwrap().can_redo());
    assert!(log.history(actor_b).unwrap().can_undo());
}

/// Undo refuses when another actor changed a pixel of the step, and leaves the document alone.
#[test]
fn undo_refuses_a_pixel_another_actor_changed() {
    let doc = document();
    let a = layer(&doc, 0);
    let mut doc = doc;
    let mut log = UndoLog::default();
    let actor_a = Actor(1);
    let actor_b = Actor(2);

    let before_a = doc.clone();
    paint(&mut doc, a, 10, 10, [1.0, 0.0, 0.0, 1.0]);
    let change_a = diff(&before_a, &doc).unwrap();
    log.record(actor_a, 1, &before_a, &change_a, &doc).unwrap();

    // B paints over A's pixels in the same tile.
    let before_b = doc.clone();
    paint(&mut doc, a, 10, 10, [0.0, 0.0, 1.0, 1.0]);
    let change_b = diff(&before_b, &doc).unwrap();
    log.record(actor_b, 2, &before_b, &change_b, &doc).unwrap();

    let snapshot = doc.clone();
    let refused = log.undo(actor_a, &mut doc).unwrap_err();
    let UndoRefusal::Conflict { addr } = refused else {
        panic!("expected a conflict, got {refused:?}");
    };
    assert_eq!(addr, TileAddr::new(a, Part::Pixels, TileCoord::new(0, 0)));
    assert!(diff(&doc, &snapshot).unwrap().tiles.is_empty());
    assert!(log.history(actor_a).unwrap().can_undo());
}

/// Redo puts the step's own pixels back after undo, and still ignores the other actor's.
#[test]
fn redo_reapplies_the_after_image() {
    let doc = document();
    let a = layer(&doc, 0);
    let mut doc = doc;
    let mut log = UndoLog::default();
    let actor = Actor(7);

    let before = doc.clone();
    paint(&mut doc, a, 10, 10, [1.0, 0.0, 0.0, 1.0]);
    let change = diff(&before, &doc).unwrap();
    log.record(actor, 1, &before, &change, &doc).unwrap();
    let after = doc.clone();

    log.undo(actor, &mut doc).unwrap();
    assert!(diff(&doc, &before).unwrap().tiles.is_empty());

    log.redo(actor, &mut doc).unwrap();
    assert!(diff(&doc, &after).unwrap().tiles.is_empty());
}

/// A mask edit is a tile of its own part and applies without touching the layer's pixels.
#[test]
fn a_mask_delta_is_separate_from_pixels() {
    let mut doc = document();
    let a = layer(&doc, 0);
    doc.layer_mut(a).unwrap().mask = Some(LayerMask::reveal_all());
    let before = doc.clone();
    let mut after = doc.clone();
    paint(&mut after, a, 10, 10, [1.0, 0.0, 0.0, 1.0]);
    paint_mask(&mut after, a, 200, 200);

    let set = diff(&before, &after).unwrap();
    assert_eq!(tile_addrs(&set), vec![TileAddr::new(a, Part::Pixels, TileCoord::new(0, 0)), TileAddr::new(a, Part::Mask, TileCoord::new(0, 0)),]);

    let mut pixels_only = before.clone();
    let pixels: ChangeSet = ChangeSet { tiles: vec![set.tiles[0].clone()], ..Default::default() };
    apply(&mut pixels_only, &pixels).unwrap();
    let l = pixels_only.layer(a).unwrap();
    assert!(l.mask.as_ref().unwrap().surface.tile(TileCoord::new(0, 0)).is_none());
    assert!(l.surface().unwrap().tile(TileCoord::new(0, 0)).is_some());
}

/// A pixel index at or above the tile's pixel count is refused before the byte offset is
/// computed: on a 32-bit target `index * bpp` would otherwise wrap and write pixel zero.
#[test]
fn apply_refuses_an_out_of_range_pixel_before_multiplying() {
    let doc = document();
    let a = layer(&doc, 0);
    let before = doc.clone();
    let mut after = doc.clone();
    paint(&mut after, a, 10, 10, [1.0, 0.0, 0.0, 1.0]);
    let set = diff(&before, &after).unwrap();
    let TileDelta::Patch { addr, .. } = &set.tiles[0] else {
        panic!("expected one patch, got {:?}", set.tiles);
    };
    for bad in [65_536u32, u32::MAX] {
        let mut broken = set.clone();
        let TileDelta::Patch { patch, .. } = &mut broken.tiles[0] else { unreachable!() };
        patch.indices.push(bad);
        patch.pixels.extend_from_slice(&[0, 0, 0, 255]);
        let mut target = before.clone();
        assert_eq!(apply(&mut target, &broken), Err(ApplyError::Pixel { addr: *addr }));
        assert!(diff(&target, &before).unwrap().tiles.is_empty());
    }
}

/// Undo checks surface metadata in the same pass as the changed pixels, so a mismatch refuses
/// before the first tile is written and leaves both the document and the history untouched.
#[test]
fn undo_refuses_a_metadata_change_before_writing_any_tile() {
    let mut doc = document();
    let (a, b) = (layer(&doc, 0), layer(&doc, 1));
    let actor = Actor(1);
    let mut log = UndoLog::default();
    let before = doc.clone();
    paint(&mut doc, a, 10, 10, [1.0, 0.0, 0.0, 1.0]);
    paint(&mut doc, b, 20, 20, [1.0, 0.0, 0.0, 1.0]);
    let change = diff(&before, &doc).unwrap();
    log.record(actor, 1, &before, &change, &doc).unwrap();

    // B gets a different default while the pixels the step changed keep their values.
    let format = doc.pixel_format();
    *doc.layer_mut(b).unwrap().surface_mut().unwrap() = photocraft_raster::Surface::with_default(format, &[0.0, 0.0, 0.0, 1.0]);
    paint(&mut doc, b, 20, 20, [1.0, 0.0, 0.0, 1.0]);

    let snapshot = doc.clone();
    let refused = log.undo(actor, &mut doc).unwrap_err();
    assert!(matches!(refused, UndoRefusal::Apply(ApplyError::Default { addr }) if addr.layer == b));
    // A, which sorts first, was not reverted before the refusal.
    assert!(diff(&doc, &snapshot).unwrap().tiles.is_empty());
    assert!(log.history(actor).unwrap().can_undo());
}

/// Applying a delta to a document whose layer is gone is a typed refusal, not a panic.
#[test]
fn apply_refuses_a_missing_layer() {
    let doc = document();
    let a = layer(&doc, 0);
    let before = doc.clone();
    let mut after = doc.clone();
    paint(&mut after, a, 10, 10, [1.0, 0.0, 0.0, 1.0]);
    let set = diff(&before, &after).unwrap();

    let mut target = document();
    target.layers.retain(|l| l.id != a);
    assert_eq!(apply(&mut target, &set), Err(ApplyError::NoLayer(a)));
}

/// The fingerprint names the format, not just its byte width: `Bitmap` and `Grayscale` are both
/// one byte per pixel, and a consumer that trusts the documented contract must see the change.
#[test]
fn image_fingerprint_separates_formats_of_the_same_width() {
    let bitmap = PixelFormat::new(ColorMode::Bitmap, SampleType::U8, false);
    let gray = PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false);
    assert_eq!(bitmap.bytes_per_pixel(), gray.bytes_per_pixel());

    let image = |format: PixelFormat| TileImage {
        format,
        default: vec![0; format.bytes_per_pixel()],
        bytes: vec![0; (TILE_SIZE as usize) * (TILE_SIZE as usize) * format.bytes_per_pixel()],
    };
    assert_ne!(image_fingerprint(&image(bitmap)), image_fingerprint(&image(gray)));
    // Identical images keep producing the same fingerprint.
    assert_eq!(image_fingerprint(&image(bitmap)), image_fingerprint(&image(bitmap)));
}

/// A reset-only (surface-default) change has no tile inverse yet, but it is still an edit: it
/// clears redo. An actually empty change stays a no-op.
#[test]
fn a_reset_only_change_clears_redo_but_an_empty_one_does_not() {
    let mut doc = document();
    let a = layer(&doc, 0);
    let actor = Actor(1);
    let mut log = UndoLog::default();
    let before = doc.clone();
    paint(&mut doc, a, 10, 10, [1.0, 0.0, 0.0, 1.0]);
    let change = diff(&before, &doc).unwrap();
    log.record(actor, 1, &before, &change, &doc).unwrap();
    log.undo(actor, &mut doc).unwrap();
    assert!(log.history(actor).unwrap().can_redo());

    log.record(actor, 2, &doc, &ChangeSet::default(), &doc).unwrap();
    assert!(log.history(actor).unwrap().can_redo());

    let reset = ChangeSet { resets: vec![SurfaceAddr { layer: a, part: Part::Pixels }], ..Default::default() };
    log.record(actor, 3, &doc, &reset, &doc).unwrap();
    assert!(!log.history(actor).unwrap().can_redo());
}

/// A delta is all-or-nothing: when a later tile cannot be applied, the first, valid tile must
/// not stay changed on the caller's document.
#[test]
fn apply_leaves_the_document_untouched_when_a_later_tile_fails() {
    let doc = document();
    let a = layer(&doc, 0);
    let before = doc.clone();
    let mut after = doc.clone();
    paint(&mut after, a, 10, 10, [1.0, 0.0, 0.0, 1.0]);
    let set = diff(&before, &after).unwrap();

    let ghost = LayerId(9_999);
    let format = doc.pixel_format();
    let mut broken = set.clone();
    broken.tiles.push(TileDelta::Replace {
        addr: TileAddr::new(ghost, Part::Pixels, TileCoord::new(0, 0)),
        image: TileImage { format, default: vec![0; format.bytes_per_pixel()], bytes: vec![0; (TILE_SIZE as usize) * (TILE_SIZE as usize) * format.bytes_per_pixel()] },
    });

    let mut target = before.clone();
    assert_eq!(apply(&mut target, &broken), Err(ApplyError::NoLayer(ghost)));
    assert_eq!(target, before);
}

/// A visibility, opacity, blend, name and lock change is a property delta, not a tile: the set
/// names exactly the fields that changed and applies them to another replica.
#[test]
fn diff_names_the_changed_layer_fields_and_applies_them() {
    let doc = document();
    let a = layer(&doc, 0);
    let before = doc.clone();
    let mut after = doc.clone();
    {
        let l = after.layer_mut(a).unwrap();
        l.visible = false;
        l.opacity = 0.5;
        l.blend = BlendMode::Multiply;
        l.name = "Renamed".into();
        l.locks.pixels = true;
    }

    let set = diff(&before, &after).unwrap();
    assert!(set.tiles.is_empty(), "fields do not become tiles");
    assert_eq!(
        set.properties.iter().map(PropertyDelta::kind).collect::<Vec<_>>(),
        vec![PropertyKind::Visible, PropertyKind::Opacity, PropertyKind::Blend, PropertyKind::Name, PropertyKind::Locks]
    );

    let mut replica = before.clone();
    apply(&mut replica, &set).unwrap();
    assert!(diff(&replica, &after).unwrap().properties.is_empty());
    // Redelivery is idempotent: the replica already holds the after state.
    apply(&mut replica, &set).unwrap();
}

/// A field another actor changed after the operation is refused instead of overwritten.
#[test]
fn apply_refuses_a_field_another_actor_changed() {
    let doc = document();
    let a = layer(&doc, 0);
    let before = doc.clone();
    let mut first_state = doc.clone();
    first_state.layer_mut(a).unwrap().opacity = 0.5;
    let first = diff(&before, &first_state).unwrap();

    let mut second_state = first_state.clone();
    second_state.layer_mut(a).unwrap().opacity = 0.25;

    let mut server = second_state.clone();
    assert_eq!(
        apply(&mut server, &first),
        Err(ApplyError::PropertyConflict { layer: a, property: PropertyKind::Opacity })
    );
    assert_eq!(server, second_state, "a refused set leaves the document untouched");
}

/// Per-actor undo refuses only the field another actor changed, and keeps the step for a retry.
#[test]
fn undo_refuses_a_field_another_actor_changed() {
    let mut doc = document();
    let a = layer(&doc, 0);
    let mut log = UndoLog::default();
    let actor_a = Actor(1);
    let actor_b = Actor(2);

    let before_a = doc.clone();
    doc.layer_mut(a).unwrap().opacity = 0.5;
    let change_a = diff(&before_a, &doc).unwrap();
    log.record(actor_a, 1, &before_a, &change_a, &doc).unwrap();

    let before_b = doc.clone();
    doc.layer_mut(a).unwrap().opacity = 0.25;
    let change_b = diff(&before_b, &doc).unwrap();
    log.record(actor_b, 2, &before_b, &change_b, &doc).unwrap();

    let snapshot = doc.clone();
    let refused = log.undo(actor_a, &mut doc).unwrap_err();
    assert!(matches!(
        refused,
        UndoRefusal::PropertyConflict { layer, property } if layer == a && property == PropertyKind::Opacity
    ));
    assert_eq!(doc, snapshot);
    assert!(log.history(actor_a).unwrap().can_undo());
}

/// Undo applies the swapped field pair, redo the original one: a swapped redo would find the
/// document already at its "after" value and silently keep the undone state.
#[test]
fn redo_reapplies_the_after_property_value() {
    let mut doc = document();
    let a = layer(&doc, 0);
    let mut log = UndoLog::default();
    let actor = Actor(3);

    let before = doc.clone();
    doc.layer_mut(a).unwrap().opacity = 0.5;
    let change = diff(&before, &doc).unwrap();
    assert!(change.properties.iter().any(|p| matches!(p, PropertyDelta::Opacity { .. })));
    log.record(actor, 1, &before, &change, &doc).unwrap();

    log.undo(actor, &mut doc).unwrap();
    assert_eq!(doc, before, "undo restores the value the step changed");

    log.redo(actor, &mut doc).unwrap();
    assert_eq!(doc.layer(a).unwrap().opacity, 0.5, "redo reapplies the step's own value");
}

/// Reordering siblings is one delta for the parent's list; undo restores the list and redo puts it
/// back. Undo refuses when another actor reordered the same group after the step.
#[test]
fn order_delta_round_trips_and_conflicts_per_group() {
    let mut doc = document();
    let before = doc.clone();
    let moved = doc.layers.remove(0);
    doc.layers.push(moved);
    assert_ne!(doc, before);

    let change = diff(&before, &doc).unwrap();
    assert!(change.properties.iter().any(|p| matches!(p, PropertyDelta::Order { parent: None, .. })));
    assert_eq!(change.properties.iter().filter(|p| matches!(p, PropertyDelta::Order { .. })).count(), 1);

    let mut log = UndoLog::default();
    let actor_a = Actor(1);
    log.record(actor_a, 1, &before, &change, &doc).unwrap();
    let reordered = doc.clone();
    log.undo(actor_a, &mut doc).unwrap();
    assert_eq!(doc, before);
    log.redo(actor_a, &mut doc).unwrap();
    assert_eq!(doc, reordered, "redo restores the order the step left, not the undone one");

    // Another actor reorders the same root, so A's step is no longer the list left behind.
    let actor_b = Actor(2);
    let before_b = doc.clone();
    let (first, rest) = doc.layers.split_first_mut().unwrap();
    std::mem::swap(first, &mut rest[0]);
    let change_b = diff(&before_b, &doc).unwrap();
    log.record(actor_b, 2, &before_b, &change_b, &doc).unwrap();
    let snapshot = doc.clone();
    let refused = log.undo(actor_a, &mut doc).unwrap_err();
    assert!(matches!(refused, UndoRefusal::OrderConflict { parent: None }));
    assert_eq!(doc, snapshot);
    assert!(log.history(actor_a).unwrap().can_undo());
}

/// A new layer travels whole, under the id the relay handed the replica, and needs no tile
/// deltas of its own. Redelivery is a no-op and a second replica ends byte-identical.
#[test]
fn a_created_layer_carries_the_server_id_and_its_pixels() {
    let doc = document();
    let mut issuer = LayerIdIssuer::for_replica(1);
    let id = issuer.allocate().unwrap();
    assert!(is_server_id(id));
    assert!(id.0 >= SERVER_ID_BASE);
    assert_eq!(issuer.allocate(), Some(LayerId(id.0 + 1)));

    let mut fresh = Layer::raster("Fresh", doc.pixel_format());
    fresh.id = id;
    let px = photocraft_raster::from_rgba(&doc.pixel_format(), [1.0, 0.0, 0.0, 1.0]);
    fresh.surface_mut().unwrap().fill_rect(Rect::from_xywh(10, 10, 8, 8), &px);
    let above = Some(layer(&doc, 1));

    let before = doc.clone();
    let mut after = doc.clone();
    after.insert_above(above, fresh.clone());
    let set = diff(&before, &after).unwrap();

    assert!(set.tiles.is_empty(), "a new layer's pixels travel with the layer");
    assert!(set.resets.is_empty());
    assert_eq!(set.structure.len(), 1);
    assert!(matches!(&set.structure[0], StructuralDelta::Create { layer, parent: None, above: Some(_) } if layer.id == id));

    let mut replica = before.clone();
    apply(&mut replica, &set).unwrap();
    assert_eq!(replica.layer(id), Some(&fresh));
    assert_eq!(replica.layers.len(), 3);
    apply(&mut replica, &set).unwrap();
    assert_eq!(replica.layers.len(), 3, "redelivery does not duplicate");
    assert!(diff(&replica, &after).unwrap().is_empty());
}

/// Two replicas mint from disjoint slices, so their creations can never collide on one server.
#[test]
fn created_layers_of_two_replicas_have_different_ids() {
    let mut a = LayerIdIssuer::for_replica(1);
    let mut b = LayerIdIssuer::for_replica(2);
    let from_a = server_layer(&mut a, "A", PixelFormat::RGBA8);
    let from_b = server_layer(&mut b, "B", PixelFormat::RGBA8);
    assert_ne!(from_a.id, from_b.id);
    assert!(from_a.id.0 < from_b.id.0);
}

/// A create whose anchor another actor removed is refused with the parent's order, not inserted
/// at the bottom where the pixels would land under the wrong layer.
#[test]
fn a_create_refuses_an_anchor_another_actor_removed() {
    let doc = document();
    let b = layer(&doc, 1);
    let mut issuer = LayerIdIssuer::for_replica(1);
    let new_layer = server_layer(&mut issuer, "Fresh", doc.pixel_format());
    let before = doc.clone();
    let mut after = doc.clone();
    after.insert_above(Some(b), new_layer);
    let set = diff(&before, &after).unwrap();

    let mut moved_away = before.clone();
    let _ = moved_away.remove(b);
    let snapshot = moved_away.clone();
    assert_eq!(apply(&mut moved_away, &set), Err(ApplyError::Order { parent: None }));
    assert_eq!(moved_away, snapshot);
}

/// An id already used by a different layer is a conflict, never a silent replacement.
#[test]
fn a_create_refuses_an_id_collision() {
    let doc = document();
    let mut issuer = LayerIdIssuer::for_replica(1);
    let layer = server_layer(&mut issuer, "Fresh", doc.pixel_format());
    let before = doc.clone();
    let mut after = doc.clone();
    after.insert_above(None, layer.clone());
    let set = diff(&before, &after).unwrap();

    let mut taken = before.clone();
    let mut imposter = Layer::raster("Imposter", doc.pixel_format());
    imposter.id = layer.id;
    taken.insert_above(None, imposter);
    let snapshot = taken.clone();
    assert_eq!(apply(&mut taken, &set), Err(ApplyError::Structure { layer: layer.id }));
    assert_eq!(taken, snapshot);
}

/// Deleting a group removes its subtree, redelivery is free, and per-actor undo puts the exact
/// group back at the same place.
#[test]
fn a_deleted_subtree_is_restored_by_undo() {
    let mut doc = document();
    let mut issuer = LayerIdIssuer::for_replica(1);
    let mut child = server_layer(&mut issuer, "Child", doc.pixel_format());
    child.mask = Some(LayerMask::hide_all());
    let mut group = Layer::group("Group", vec![child]);
    group.id = issuer.allocate().unwrap();
    let above = Some(layer(&doc, 0));
    doc.insert_above(above, group.clone());

    let before = doc.clone();
    let id = group.id;
    let _ = doc.remove(id);
    let set = diff(&before, &doc).unwrap();
    assert!(set.tiles.is_empty());
    assert_eq!(set.structure.len(), 1);
    assert!(matches!(&set.structure[0], StructuralDelta::Delete { layer, parent: None } if *layer == id));

    let mut replica = before.clone();
    apply(&mut replica, &set).unwrap();
    assert!(replica.layer(id).is_none());
    apply(&mut replica, &set).unwrap();
    assert!(replica.layer(id).is_none(), "redelivery is a no-op");

    let mut log = UndoLog::default();
    let actor = Actor(1);
    log.record(actor, 1, &before, &set, &doc).unwrap();
    log.undo(actor, &mut replica).unwrap();
    assert_eq!(replica, before, "the subtree, its mask and its position come back");
    log.redo(actor, &mut replica).unwrap();
    assert!(replica.layer(id).is_none());
}

/// A mask that appears is a structural mask delta, not a reset; a different mask on the target is
/// a field conflict and leaves the document untouched.
#[test]
fn a_mask_is_structural_and_conflicts_on_a_different_mask() {
    let doc = document();
    let a = layer(&doc, 0);
    let before = doc.clone();
    let mut after = doc.clone();
    let mut mask = LayerMask::hide_all();
    let px = [0.0f32];
    mask.surface.fill_rect(Rect::from_xywh(32, 32, 8, 8), &px);
    after.layer_mut(a).unwrap().mask = Some(mask);

    let set = diff(&before, &after).unwrap();
    assert_eq!(set.structure.len(), 1);
    assert!(matches!(&set.structure[0], StructuralDelta::Mask { layer, before: None, after: Some(_) } if *layer == a));
    assert!(!set.resets.iter().any(|addr| addr.part == Part::Mask && addr.layer == a));

    let mut replica = before.clone();
    apply(&mut replica, &set).unwrap();
    assert_eq!(replica.layer(a).unwrap().mask, after.layer(a).unwrap().mask);
    apply(&mut replica, &set).unwrap();

    let mut other = after.clone();
    other.layer_mut(a).unwrap().mask = Some(LayerMask::reveal_all());
    let snapshot = other.clone();
    assert_eq!(
        apply(&mut other, &set),
        Err(ApplyError::PropertyConflict { layer: a, property: PropertyKind::Mask })
    );
    assert_eq!(other, snapshot);
}

/// Replacing a smart object's source is a structural delta; a smart object another actor changed
/// is refused with its own field.
#[test]
fn a_smart_object_is_replaced_structurally() {
    let mut doc = document();
    let mut issuer = LayerIdIssuer::for_replica(1);
    let id = issuer.allocate().unwrap();
    doc.insert_above(None, smart_layer(id, vec![1, 2, 3]));
    let before = doc.clone();
    let mut after = doc.clone();
    let LayerContent::Smart(smart) = &mut after.layer_mut(id).unwrap().content else { unreachable!() };
    smart.source = SmartSource::Embedded { file_name: "source.png".into(), bytes: std::sync::Arc::new(vec![9, 9]) };

    let set = diff(&before, &after).unwrap();
    assert!(set.tiles.is_empty());
    assert!(matches!(&set.structure[0], StructuralDelta::Smart { layer, .. } if *layer == id));

    let mut replica = before.clone();
    apply(&mut replica, &set).unwrap();
    assert_eq!(replica, after);
    apply(&mut replica, &set).unwrap();

    let mut other = after.clone();
    let LayerContent::Smart(smart) = &mut other.layer_mut(id).unwrap().content else { unreachable!() };
    smart.source = SmartSource::Linked { path: "elsewhere.psd".into() };
    let snapshot = other.clone();
    assert_eq!(
        apply(&mut other, &set),
        Err(ApplyError::PropertyConflict { layer: id, property: PropertyKind::Smart })
    );
    assert_eq!(other, snapshot);
}

/// Moving a layer into a group is a structural move anchored on both stacks; undo moves it back.
#[test]
fn a_layer_move_between_groups_round_trips() {
    let mut doc = document();
    let mut issuer = LayerIdIssuer::for_replica(1);
    let mut group = Layer::group("Group", vec![]);
    group.id = issuer.allocate().unwrap();
    doc.insert_above(None, group.clone());
    let gid = group.id;
    let a = layer(&doc, 0);

    let before = doc.clone();
    let moved = doc.remove(a).unwrap();
    doc.layer_mut(gid).unwrap().children_mut().unwrap().push(moved);
    let set = diff(&before, &doc).unwrap();
    assert_eq!(set.structure.len(), 1);
    assert!(matches!(&set.structure[0], StructuralDelta::Move { layer, from_parent: None, to_parent: Some(p), .. } if *layer == a && *p == gid));

    let mut replica = before.clone();
    apply(&mut replica, &set).unwrap();
    assert_eq!(replica.layer(gid).unwrap().children().unwrap().len(), 1);
    apply(&mut replica, &set).unwrap();

    let mut log = UndoLog::default();
    let actor = Actor(1);
    log.record(actor, 1, &before, &set, &doc).unwrap();
    log.undo(actor, &mut replica).unwrap();
    assert_eq!(replica, before);
}

/// Undo of a creation is refused when another actor changed the created layer: the step is kept
/// and the document is left alone (ADR-0010 §3).
#[test]
fn undo_of_a_create_refuses_a_layer_another_actor_changed() {
    let mut doc = document();
    let mut issuer = LayerIdIssuer::for_replica(1);
    let layer = server_layer(&mut issuer, "Fresh", doc.pixel_format());
    let id = layer.id;
    let before = doc.clone();
    doc.insert_above(None, layer);
    let change = diff(&before, &doc).unwrap();

    let mut log = UndoLog::default();
    let actor = Actor(1);
    log.record(actor, 1, &before, &change, &doc).unwrap();

    let px = photocraft_raster::from_rgba(&doc.pixel_format(), [0.0, 1.0, 0.0, 1.0]);
    doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(Rect::from_xywh(1, 1, 4, 4), &px);
    let snapshot = doc.clone();

    let refused = log.undo(actor, &mut doc).unwrap_err();
    assert!(matches!(refused, UndoRefusal::Apply(ApplyError::Structure { layer }) if layer == id));
    assert_eq!(doc, snapshot);
    assert!(log.history(actor).unwrap().can_undo());
}

/// A content-kind change (Raster → Smart Object) under the same id is one structural delta, not a
/// reset of a surface the new layer does not have.
#[test]
fn a_content_kind_change_is_structural() {
    let doc = document();
    let a = layer(&doc, 0);
    let before = doc.clone();
    let mut after = doc.clone();
    after.layer_mut(a).unwrap().content = smart_layer(a, vec![4, 5]).content;

    let set = diff(&before, &after).unwrap();
    assert_eq!(set.structure.len(), 1);
    assert!(matches!(&set.structure[0], StructuralDelta::Content { layer, .. } if *layer == a));
    assert!(!set.resets.iter().any(|addr| addr.layer == a && addr.part == Part::Pixels));

    let mut replica = before.clone();
    apply(&mut replica, &set).unwrap();
    assert!(matches!(&replica.layer(a).unwrap().content, LayerContent::Smart(_)));
    apply(&mut replica, &set).unwrap();
    assert!(diff(&replica, &after).unwrap().is_empty());
}

/// A new group can enclose a layer that already existed. The create carries only the new
/// identities; the existing child moves in, so the replica never holds two layers with one id.
#[test]
fn a_group_created_around_an_existing_child_does_not_duplicate_it() {
    let mut doc = document();
    let a = layer(&doc, 0);
    let b = layer(&doc, 1);
    let mut issuer = LayerIdIssuer::for_replica(1);
    let before = doc.clone();
    let mut after = doc.clone();
    let moved = after.remove(a).expect("a is present");
    let mut group = Layer::group("Group", vec![moved]);
    group.id = issuer.allocate().unwrap();
    after.insert_above(Some(b), group);

    let set = diff(&before, &after).unwrap();
    let create = set
        .structure
        .iter()
        .find_map(|delta| match delta {
            StructuralDelta::Create { layer, .. } => Some(layer),
            _ => None,
        })
        .expect("the group is created");
    assert!(create.children().unwrap().iter().all(|child| child.id != a), "the existing child is not cloned into the create");
    assert!(set.structure.iter().any(|delta| matches!(delta, StructuralDelta::Move { layer, .. } if *layer == a)));

    let mut replica = before.clone();
    apply(&mut replica, &set).unwrap();
    assert_eq!(replica, after, "no layer is duplicated");
    apply(&mut replica, &set).unwrap();
    assert_eq!(replica, after, "redelivery is a no-op");
}

/// A create whose anchor is a layer still moving into the same group waits for that move instead
/// of failing with `Order` and failing again on every retry.
#[test]
fn a_create_above_a_layer_that_is_still_moving_in_waits_for_the_move() {
    let mut doc = document();
    let a = layer(&doc, 0);
    let mut issuer = LayerIdIssuer::for_replica(1);
    let mut group = Layer::group("Group", Vec::new());
    group.id = issuer.allocate().unwrap();
    let g = group.id;
    doc.insert_above(None, group);
    let before = doc.clone();
    let mut after = doc.clone();
    let moved = after.remove(a).expect("a is present");
    let fresh = server_layer(&mut issuer, "Fresh", after.pixel_format());
    let children = after.layer_mut(g).unwrap().children_mut().unwrap();
    children.push(moved);
    children.push(fresh);

    let set = diff(&before, &after).unwrap();
    let mut replica = before.clone();
    apply(&mut replica, &set).unwrap();
    assert_eq!(replica, after);
}

/// Ungrouping emits a move out of the group and a delete of the group; the delete runs last, so
/// the surviving child is not removed by it.
#[test]
fn deleting_a_group_waits_for_a_child_that_moves_out() {
    let mut doc = document();
    let mut issuer = LayerIdIssuer::for_replica(1);
    let child = server_layer(&mut issuer, "Child", doc.pixel_format());
    let child_id = child.id;
    let mut group = Layer::group("Group", vec![child]);
    group.id = issuer.allocate().unwrap();
    let g = group.id;
    let above = Some(layer(&doc, 0));
    doc.insert_above(above, group);

    let before = doc.clone();
    let mut after = doc.clone();
    let moved = after.remove(child_id).unwrap();
    let _ = after.remove(g);
    let anchor = Some(layer(&after, 0));
    after.insert_above(anchor, moved);

    let set = diff(&before, &after).unwrap();
    assert!(set.structure.iter().any(|delta| matches!(delta, StructuralDelta::Delete { layer, .. } if *layer == g)));
    let mut replica = before.clone();
    apply(&mut replica, &set).unwrap();
    assert_eq!(replica, after);
}

/// Two adjacent siblings move into one group. The lower is placed first, which changes what `below`
/// reports for the upper; the move must still apply, and the batch must land in the recorded order.
#[test]
fn a_batch_of_adjacent_moves_applies_after_a_sibling_leaves() {
    let mut doc = document();
    let a = layer(&doc, 0);
    let b = layer(&doc, 1);
    let mut issuer = LayerIdIssuer::for_replica(1);
    let mut group = Layer::group("Group", Vec::new());
    group.id = issuer.allocate().unwrap();
    let g = group.id;
    doc.insert_above(None, group);
    let before = doc.clone();
    let mut after = doc.clone();
    let moved_a = after.remove(a).unwrap();
    let moved_b = after.remove(b).unwrap();
    after.layer_mut(g).unwrap().children_mut().unwrap().extend([moved_a, moved_b]);

    let set = diff(&before, &after).unwrap();
    let mut replica = before.clone();
    apply(&mut replica, &set).unwrap();
    assert_eq!(replica, after);
}

/// A create at the bottom of the stack can accompany a reorder of the surviving siblings; the
/// order delta is computed against the stack the create produced, not the one before it.
#[test]
fn a_reorder_that_accompanies_a_create_is_preserved() {
    let mut doc = document();
    let a = layer(&doc, 0);
    let mut issuer = LayerIdIssuer::for_replica(1);
    let before = doc.clone();
    let mut after = doc.clone();
    let fresh = server_layer(&mut issuer, "Fresh", after.pixel_format());
    after.layers.insert(0, fresh);
    let moved = after.remove(a).unwrap();
    after.layers.push(moved);

    let set = diff(&before, &after).unwrap();
    assert!(set.properties.iter().any(|delta| matches!(delta, PropertyDelta::Order { .. })), "the reorder survives a structural create");
    let mut replica = before.clone();
    apply(&mut replica, &set).unwrap();
    assert_eq!(replica, after);
}

/// Undo of a reorder that came with a create: the inverse structure removes the created layer, and
/// the swapped order delta must still name the ids the receiver holds after that removal.
#[test]
fn undo_restores_a_reorder_that_accompanied_a_create() {
    let mut doc = document();
    let a = layer(&doc, 0);
    let mut issuer = LayerIdIssuer::for_replica(1);
    let before = doc.clone();
    let mut after = doc.clone();
    let fresh = server_layer(&mut issuer, "Fresh", after.pixel_format());
    after.layers.insert(0, fresh);
    let moved = after.remove(a).unwrap();
    after.layers.push(moved);

    let set = diff(&before, &after).unwrap();
    let mut replica = before.clone();
    apply(&mut replica, &set).unwrap();
    assert_eq!(replica, after);

    let actor = Actor(1);
    let mut log = UndoLog::default();
    log.record(actor, 1, &before, &set, &after).unwrap();
    log.undo(actor, &mut replica).unwrap();
    assert_eq!(replica, before);
    log.redo(actor, &mut replica).unwrap();
    assert_eq!(replica, after);
}

/// A surface reset cannot be expressed by a sparse patch. The set is refused as a whole rather
/// than reported as applied while the replica keeps the old default.
#[test]
fn apply_refuses_a_surface_reset_instead_of_reporting_success() {
    let doc = document();
    let a = layer(&doc, 0);
    let before = doc.clone();
    let mut after = doc.clone();
    paint(&mut after, a, 10, 10, [1.0, 0.0, 0.0, 1.0]);
    let mut set = diff(&before, &after).unwrap();
    let addr = SurfaceAddr { layer: a, part: Part::Pixels };
    set.resets.push(addr);

    let mut target = before.clone();
    assert_eq!(apply(&mut target, &set), Err(ApplyError::Reset { addr }));
    assert_eq!(target, before, "the valid tile in the same set did not land");
}

/// Undo of two moves into one group touches the source anchor of the second move before it is
/// restored; the inverse batch must still apply and put both layers back in their old groups.
#[test]
fn undo_restores_moves_whose_inverse_source_anchor_is_gone() {
    let mut doc = document();
    let mut issuer = LayerIdIssuer::for_replica(1);
    let a = server_layer(&mut issuer, "A", doc.pixel_format());
    let b = server_layer(&mut issuer, "B", doc.pixel_format());
    let mut g1 = Layer::group("G1", vec![a.clone()]);
    g1.id = issuer.allocate().unwrap();
    let mut g2 = Layer::group("G2", vec![b.clone()]);
    g2.id = issuer.allocate().unwrap();
    let mut g3 = Layer::group("G3", Vec::new());
    g3.id = issuer.allocate().unwrap();
    let g3_id = g3.id;
    doc.insert_above(None, g1);
    doc.insert_above(None, g2);
    doc.insert_above(None, g3);

    let before = doc.clone();
    let mut after = doc.clone();
    let moved_a = after.remove(a.id).unwrap();
    let moved_b = after.remove(b.id).unwrap();
    after.layer_mut(g3_id).unwrap().children_mut().unwrap().extend([moved_a, moved_b]);

    let set = diff(&before, &after).unwrap();
    let actor = Actor(1);
    let mut log = UndoLog::default();
    log.record(actor, 1, &before, &set, &after).unwrap();
    log.undo(actor, &mut after).unwrap();
    assert_eq!(after, before);
}

/// A new group whose child reuses an existing layer id must be refused: inserting it would commit
/// two layers with one identity.
#[test]
fn a_create_refuses_a_child_that_reuses_an_existing_id() {
    let doc = document();
    let a = layer(&doc, 0);
    let mut issuer = LayerIdIssuer::for_replica(1);
    let mut child = Layer::raster("Child", doc.pixel_format());
    child.id = a;
    let mut group = Layer::group("Group", vec![child]);
    group.id = issuer.allocate().unwrap();
    let set = ChangeSet {
        structure: vec![StructuralDelta::Create { layer: Box::new(group), parent: None, above: None }],
        ..Default::default()
    };

    let mut target = doc.clone();
    assert_eq!(apply(&mut target, &set), Err(ApplyError::Structure { layer: a }));
    assert_eq!(target, doc);
}

/// A layer that another actor moved before a delete arrives is not removed from its new parent:
/// the delete names the parent it saw.
#[test]
fn a_delete_refuses_a_layer_that_moved_before_it_arrived() {
    let mut doc = document();
    let a = layer(&doc, 0);
    let mut issuer = LayerIdIssuer::for_replica(1);
    let mut group = Layer::group("Group", Vec::new());
    group.id = issuer.allocate().unwrap();
    let g = group.id;
    doc.insert_above(None, group);
    let before = doc.clone();
    let mut after = doc.clone();
    let _ = after.remove(a);
    let set = diff(&before, &after).unwrap();

    let mut replica = before.clone();
    let moved = replica.remove(a).unwrap();
    replica.layer_mut(g).unwrap().children_mut().unwrap().push(moved);
    let snapshot = replica.clone();
    assert_eq!(apply(&mut replica, &set), Err(ApplyError::Structure { layer: a }));
    assert_eq!(replica, snapshot);
}

/// A sparse stroke retains only the changed pixels in history, not two whole tiles per step.
#[test]
fn a_sparse_step_keeps_only_the_changed_pixels() {
    let mut doc = document();
    let a = layer(&doc, 0);
    let before = doc.clone();
    paint(&mut doc, a, 10, 10, [1.0, 0.0, 0.0, 1.0]);
    let change = diff(&before, &doc).unwrap();
    let actor = Actor(1);
    let mut log = UndoLog::default();
    log.record(actor, 1, &before, &change, &doc).unwrap();

    let step = &log.history(actor).unwrap().undo_steps()[0];
    let tile = &step.tiles[0];
    let bpp = tile.format.bytes_per_pixel();
    assert_eq!(tile.before.len(), tile.indices.len() * bpp);
    assert_eq!(tile.after.len(), tile.indices.len() * bpp);
    assert!(tile.before.len() < (TILE_SIZE as usize) * (TILE_SIZE as usize) * bpp, "a sparse stroke does not retain a whole tile");
}
