//! #31041: Layer Cleanup (`layer.cleanup`) deletes empty layers and groups in document or selected
//! scope while leaving locked layers, locked groups (and their children), non-empty layers, and
//! non-pixel/special layers alone.

use std::sync::Arc;

use photocraft_color::PixelFormat;
use photocraft_doc::{Generative, Layer, LayerContent, LayerId, ShapeLayer, TextLayer, VideoData};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::json;

use crate::Session;

const CLEANUP: &str = "layer.cleanup";

fn doc_with_bg() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    let bg = s.active().unwrap().doc.background().unwrap().id;
    (s, bg)
}

fn new_empty(s: &mut Session, name: Option<&str>) -> LayerId {
    let params = match name {
        Some(n) => json!({"name": n}),
        None => json!({}),
    };
    s.execute("layer.new.layer", params).unwrap();
    s.active().unwrap().active_layer.unwrap()
}

fn new_group(s: &mut Session, name: &str) -> LayerId {
    s.execute("layer.new.group", json!({"name": name})).unwrap();
    s.active().unwrap().active_layer.unwrap()
}

fn has(s: &Session, id: LayerId) -> bool {
    s.active().unwrap().doc.layer(id).is_some()
}

fn past(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn last_history_label(s: &Session) -> Option<String> {
    s.active().unwrap().history.undo_label().map(str::to_string)
}

fn paint_rect(s: &mut Session, id: LayerId, rect: Rect, rgba: [f32; 4]) {
    s.edit("paint", |doc, _| {
        let LayerContent::Raster(surface) = &mut doc.layer_mut(id).unwrap().content else {
            panic!("expected raster layer");
        };
        surface.fill_rect(rect, &rgba);
        Ok(())
    })
    .unwrap();
}

fn add_type_layer(s: &mut Session, name: &str, text: &str) -> LayerId {
    let mut id = LayerId(0);
    s.edit("add type", |doc, active| {
        let t = TextLayer { text: text.into(), ..Default::default() };
        let layer = Layer::new(name, LayerContent::Text(t));
        id = layer.id;
        doc.layers.push(layer);
        *active = Some(id);
        Ok(())
    })
    .unwrap();
    id
}

fn lock(s: &mut Session, id: LayerId, kind: &str) {
    s.edit("lock", |doc, _| {
        assert!(doc.layer_mut(id).unwrap().locks.set(kind, true));
        Ok(())
    })
    .unwrap();
}

fn move_into(s: &mut Session, child: LayerId, group: LayerId) {
    s.edit("move into group", |doc, _| {
        let layer = doc.remove(child).unwrap();
        doc.layer_mut(group).and_then(Layer::children_mut).unwrap().push(layer);
        Ok(())
    })
    .unwrap();
}

fn select_layers(s: &mut Session, ids: &[LayerId]) {
    let Some((&first, rest)) = ids.split_first() else { return };
    s.execute("layer.select", json!({"layer": first.0})).unwrap();
    for id in rest {
        s.execute("layer.select", json!({"layer": id.0, "mode": "toggle"})).unwrap();
    }
}

#[test]
fn document_scope_deletes_empty_pixel_variants_type_layers_and_empty_groups() {
    let (mut s, bg) = doc_with_bg();

    let auto_named = new_empty(&mut s, None);
    let custom_named = new_empty(&mut s, Some("Custom"));

    let hidden = new_empty(&mut s, Some("Hidden"));
    s.execute("layer.setProps", json!({"layer": hidden.0, "visible": false})).unwrap();

    let masked = new_empty(&mut s, Some("Masked"));
    s.execute("layer.layerMask.revealAll", json!({"layer": masked.0})).unwrap();
    s.execute("layer.vectorMask.revealAll", json!({"layer": masked.0})).unwrap();

    let styled = new_empty(&mut s, Some("Styled"));
    s.execute("layer.layerStyle.stroke", json!({"layer": styled.0, "size": 3})).unwrap();

    // Erased pixels (non-zero RGB, zero alpha) are still transparent/empty.
    let erased = new_empty(&mut s, Some("Erased"));
    paint_rect(&mut s, erased, Rect::new(0, 0, 4, 4), [1.0, 0.0, 0.0, 0.0]);

    let empty_type = add_type_layer(&mut s, "EmptyType", "");
    let space_type = add_type_layer(&mut s, "SpaceType", "   \t\r\n ");
    let real_type = add_type_layer(&mut s, "RealType", "Hello");

    let empty_group = new_group(&mut s, "EmptyGroup");
    s.execute("layer.layerMask.revealAll", json!({"layer": empty_group.0})).unwrap();

    s.execute("layer.select", json!({"layer": bg.0})).unwrap();
    let outer = new_group(&mut s, "Outer");
    let inner = new_group(&mut s, "Inner");
    let deep_empty = new_empty(&mut s, Some("DeepEmpty"));
    move_into(&mut s, deep_empty, inner);
    move_into(&mut s, inner, outer);

    s.execute("layer.select", json!({"layer": bg.0})).unwrap();
    let mixed_group = new_group(&mut s, "Mixed");
    let mixed_content = new_empty(&mut s, Some("MixedContent"));
    paint_rect(&mut s, mixed_content, Rect::new(2, 2, 4, 4), [0.2, 0.4, 0.8, 1.0]);
    let mixed_empty = new_empty(&mut s, Some("MixedEmpty"));
    move_into(&mut s, mixed_content, mixed_group);
    move_into(&mut s, mixed_empty, mixed_group);

    let before_past = past(&s);
    let reply = s.execute(CLEANUP, json!({})).unwrap();
    for gone in [auto_named, custom_named, hidden, masked, styled, erased, empty_type, space_type, empty_group, outer, inner, deep_empty, mixed_empty] {
        assert!(!has(&s, gone), "expected layer {gone:?} to be deleted");
    }
    for kept in [bg, real_type, mixed_group, mixed_content] {
        assert!(has(&s, kept), "expected layer {kept:?} to stay");
    }
    // auto_named, custom_named, hidden, masked, styled, erased, empty_type, space_type,
    // empty_group, outer, inner, deep_empty, mixed_empty = 13
    assert_eq!(reply["deleted"], 13);
    assert_eq!(reply["changed"], true);
    assert_eq!(past(&s), before_past + 1);
    assert_eq!(last_history_label(&s).as_deref(), Some("Layer Cleanup"));

    // One Undo restores everything.
    s.undo();
    for restored in [auto_named, custom_named, hidden, masked, styled, erased, empty_type, space_type, empty_group, outer, inner, deep_empty, mixed_empty] {
        assert!(has(&s, restored), "expected layer {restored:?} to be restored on undo");
    }
}

#[test]
fn document_scope_deletes_empty_clipping_base_and_keeps_clipped_layer() {
    let (mut s, bg) = doc_with_bg();
    let base = new_empty(&mut s, Some("EmptyBase"));
    let top = new_empty(&mut s, Some("ClippedContent"));
    paint_rect(&mut s, top, Rect::new(0, 0, 8, 8), [1.0, 0.0, 0.0, 1.0]);
    s.execute("layer.select", json!({"layer": top.0})).unwrap();
    s.execute("layer.createClippingMask", json!({})).unwrap();
    assert!(s.active().unwrap().doc.layer(top).unwrap().clipped);

    let reply = s.execute(CLEANUP, json!({})).unwrap();
    assert_eq!(reply["deleted"], 1);
    assert!(!has(&s, base));
    assert!(has(&s, bg));
    assert!(has(&s, top));
    assert!(!s.active().unwrap().doc.layer(top).unwrap().clipped, "orphaned clipped layer is released");

    s.undo();
    assert!(has(&s, base));
    assert!(s.active().unwrap().doc.layer(top).unwrap().clipped);
}

#[test]
fn document_scope_deletes_empty_linked_layer_and_cleans_up_singleton_link_group() {
    let (mut s, _bg) = doc_with_bg();
    let empty_a = new_empty(&mut s, Some("EmptyLinked"));
    let content_b = new_empty(&mut s, Some("ContentPartner"));
    paint_rect(&mut s, content_b, Rect::new(0, 0, 4, 4), [0.0, 1.0, 0.0, 1.0]);

    select_layers(&mut s, &[empty_a, content_b]);
    s.execute("layer.linkLayers", json!({})).unwrap();
    assert!(s.active().unwrap().doc.layer(content_b).unwrap().link_group.is_some());

    // A second link group with 3 members (1 empty, 2 non-empty): the 2 survivors stay linked.
    let empty_c = new_empty(&mut s, Some("EmptyInTriple"));
    let content_d = new_empty(&mut s, Some("Triple1"));
    let content_e = new_empty(&mut s, Some("Triple2"));
    paint_rect(&mut s, content_d, Rect::new(0, 0, 4, 4), [0.0, 0.0, 1.0, 1.0]);
    paint_rect(&mut s, content_e, Rect::new(4, 4, 8, 8), [0.0, 0.0, 1.0, 1.0]);
    select_layers(&mut s, &[empty_c, content_d, content_e]);
    s.execute("layer.linkLayers", json!({})).unwrap();
    let triple_group = s.active().unwrap().doc.layer(content_d).unwrap().link_group;
    assert!(triple_group.is_some());

    let reply = s.execute(CLEANUP, json!({})).unwrap();
    assert_eq!(reply["deleted"], 2);
    assert!(!has(&s, empty_a) && !has(&s, empty_c));
    assert_eq!(s.active().unwrap().doc.layer(content_b).unwrap().link_group, None, "lone remaining partner is unlinked");
    assert_eq!(s.active().unwrap().doc.layer(content_d).unwrap().link_group, triple_group);
    assert_eq!(s.active().unwrap().doc.layer(content_e).unwrap().link_group, triple_group);
}

#[test]
fn document_scope_keeps_all_non_empty_and_special_layer_kinds() {
    let (mut s, bg) = doc_with_bg();

    // 10x10 at 1% alpha.
    let faint = new_empty(&mut s, Some("Faint"));
    paint_rect(&mut s, faint, Rect::new(0, 0, 10, 10), [1.0, 1.0, 1.0, 0.01]);

    // Zero layer opacity and zero fill opacity with pixels.
    let zero_op = new_empty(&mut s, Some("ZeroOpacity"));
    paint_rect(&mut s, zero_op, Rect::new(0, 0, 4, 4), [1.0, 0.0, 0.0, 1.0]);
    s.execute("layer.setProps", json!({"layer": zero_op.0, "opacity": 0.0})).unwrap();

    let zero_fill = new_empty(&mut s, Some("ZeroFill"));
    paint_rect(&mut s, zero_fill, Rect::new(0, 0, 4, 4), [1.0, 0.0, 0.0, 1.0]);
    s.execute("layer.setProps", json!({"layer": zero_fill.0, "fill": 0.0})).unwrap();

    // Pixels hidden by a black mask.
    let black_masked = new_empty(&mut s, Some("BlackMasked"));
    paint_rect(&mut s, black_masked, Rect::new(0, 0, 8, 8), [0.5, 0.5, 0.5, 1.0]);
    s.execute("layer.layerMask.hideAll", json!({"layer": black_masked.0})).unwrap();

    // Pixels entirely outside the 32x32 canvas.
    let off_canvas = new_empty(&mut s, Some("OffCanvas"));
    paint_rect(&mut s, off_canvas, Rect::new(-40, -40, -30, -30), [0.0, 1.0, 0.0, 1.0]);

    // Empty smart object (embedded with an empty rendered surface).
    let mut smart = LayerId(0);
    s.edit("add empty smart object", |doc, _| {
        let src = photocraft_doc::SmartSource::Embedded { file_name: "empty.png".into(), bytes: std::sync::Arc::new(vec![0]) };
        let so = photocraft_doc::SmartObject::new(src, photocraft_geom::Affine::IDENTITY, Some(photocraft_raster::Surface::new(PixelFormat::RGBA8)));
        let layer = Layer::new("EmptySO", LayerContent::Smart(so));
        smart = layer.id;
        doc.layers.push(layer);
        Ok(())
    })
    .unwrap();

    // Visible and hidden adjustment layers.
    s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    let adj_vis = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    let adj_hid = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.setProps", json!({"layer": adj_hid.0, "visible": false})).unwrap();

    // Solid color, gradient, and pattern fill layers.
    s.execute("layer.newFillLayer.solidColor", json!({"color": "#ff0000"})).unwrap();
    let solid = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.newFillLayer.gradient", json!({})).unwrap();
    let grad = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.newFillLayer.pattern", json!({})).unwrap();
    let pat = s.active().unwrap().active_layer.unwrap();

    // Empty shape layer, empty video layer, and empty frame layer.
    let mut shape = LayerId(0);
    let mut video = LayerId(0);
    s.edit("add shape and video", |doc, _| {
        let sh = Layer::new("EmptyShape", LayerContent::Shape(ShapeLayer::default()));
        shape = sh.id;
        doc.layers.push(sh);
        let mut vid = Layer::raster("EmptyVideo", PixelFormat::RGBA8);
        vid.video = Some(VideoData::new(Vec::new(), 24.0));
        video = vid.id;
        doc.layers.push(vid);
        Ok(())
    })
    .unwrap();

    s.execute("layer.new.frame", json!({"x": 0, "y": 0, "width": 16, "height": 16})).unwrap();
    let frame = s.active().unwrap().active_layer.unwrap();

    let before_past = past(&s);
    let reply = s.execute(CLEANUP, json!({})).unwrap();
    assert_eq!(reply["deleted"], 0);
    assert_eq!(reply["changed"], false);
    assert_eq!(past(&s), before_past, "no history state when nothing is deleted");

    for kept in [bg, faint, zero_op, zero_fill, black_masked, off_canvas, smart, adj_vis, adj_hid, solid, grad, pat, shape, video, frame] {
        assert!(has(&s, kept), "expected {kept:?} to stay");
    }
}

#[test]
fn document_scope_leaves_artboards_alone() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    s.execute("layer.new.artboard", json!({"name": "Board", "x": 0, "y": 0, "width": 32, "height": 32})).unwrap();
    let board = s.active().unwrap().active_layer.unwrap();
    let inside_empty = new_empty(&mut s, Some("InsideBoard"));
    move_into(&mut s, inside_empty, board);

    let reply = s.execute(CLEANUP, json!({})).unwrap();
    assert_eq!(reply["deleted"], 0);
    assert!(has(&s, board));
    assert!(has(&s, inside_empty));
}

#[test]
fn any_lock_protects_empty_pixel_type_group_and_locked_group_children() {
    for kind in ["all", "transparency", "pixels", "position", "artboard"] {
        let (mut s, _bg) = doc_with_bg();

        let locked_pixel = new_empty(&mut s, Some("LockedPixel"));
        lock(&mut s, locked_pixel, kind);

        let locked_type = add_type_layer(&mut s, "LockedType", "   ");
        lock(&mut s, locked_type, kind);

        let locked_empty_group = new_group(&mut s, "LockedEmptyGroup");
        lock(&mut s, locked_empty_group, kind);

        // Group holding a locked empty child AND an unlocked empty sibling:
        // group and locked child stay, unlocked sibling is deleted.
        let holder_group = new_group(&mut s, "HolderGroup");
        let locked_child = new_empty(&mut s, Some("LockedChild"));
        lock(&mut s, locked_child, kind);
        let unlocked_sibling = new_empty(&mut s, Some("UnlockedSibling"));
        move_into(&mut s, locked_child, holder_group);
        move_into(&mut s, unlocked_sibling, holder_group);

        // Locked group holding an unlocked empty child: BOTH stay.
        let locked_group = new_group(&mut s, "LockedGroup");
        let child_in_locked_group = new_empty(&mut s, Some("ChildInLockedGroup"));
        move_into(&mut s, child_in_locked_group, locked_group);
        lock(&mut s, locked_group, kind);

        let reply = s.execute(CLEANUP, json!({})).unwrap();
        assert_eq!(reply["deleted"], 1, "lock={kind}: only unlocked_sibling should go");
        assert!(!has(&s, unlocked_sibling), "lock={kind}");
        for kept in [locked_pixel, locked_type, locked_empty_group, holder_group, locked_child, locked_group, child_in_locked_group] {
            assert!(has(&s, kept), "lock={kind}: expected {kept:?} to stay");
        }
    }
}

#[test]
fn selected_scope_only_checks_selected_layers_and_respects_group_rules() {
    let (mut s, _bg) = doc_with_bg();

    // Unselected linked partner stays when its empty partner is selected and deleted.
    let sel_empty = new_empty(&mut s, Some("SelEmpty"));
    let partner_empty = new_empty(&mut s, Some("PartnerEmpty"));
    select_layers(&mut s, &[sel_empty, partner_empty]);
    s.execute("layer.linkLayers", json!({})).unwrap();

    s.execute("layer.select", json!({"layer": sel_empty.0})).unwrap();
    let r = s.execute(CLEANUP, json!({"scope": "selected"})).unwrap();
    assert_eq!(r["deleted"], 1);
    assert!(!has(&s, sel_empty));
    assert!(has(&s, partner_empty));
    assert_eq!(s.active().unwrap().doc.layer(partner_empty).unwrap().link_group, None);

    // Three nested empty groups, only innermost selected: only innermost goes, parents stay.
    let outer = new_group(&mut s, "Outer");
    let middle = new_group(&mut s, "Middle");
    let inner = new_group(&mut s, "Inner");
    move_into(&mut s, inner, middle);
    move_into(&mut s, middle, outer);

    s.execute("layer.select", json!({"layer": inner.0})).unwrap();
    let r = s.execute(CLEANUP, json!({"scope": "selected"})).unwrap();
    assert_eq!(r["deleted"], 1);
    assert!(!has(&s, inner));
    assert!(has(&s, middle) && has(&s, outer));

    // Selected group that is empty all the way down is deleted with everything in it.
    let full_empty_group = new_group(&mut s, "FullEmptyGroup");
    let sub_group = new_group(&mut s, "SubGroup");
    let leaf_empty = new_empty(&mut s, Some("LeafEmpty"));
    move_into(&mut s, leaf_empty, sub_group);
    move_into(&mut s, sub_group, full_empty_group);

    s.execute("layer.select", json!({"layer": full_empty_group.0})).unwrap();
    let r = s.execute(CLEANUP, json!({"scope": "selected"})).unwrap();
    assert_eq!(r["deleted"], 3);
    assert!(!has(&s, full_empty_group) && !has(&s, sub_group) && !has(&s, leaf_empty));

    // Selected group with some content is left alone, AND its unselected empty children stay.
    let mixed = new_group(&mut s, "Mixed");
    let content = new_empty(&mut s, Some("Content"));
    paint_rect(&mut s, content, Rect::new(0, 0, 4, 4), [1.0, 0.0, 0.0, 1.0]);
    let child_empty = new_empty(&mut s, Some("ChildEmpty"));
    move_into(&mut s, content, mixed);
    move_into(&mut s, child_empty, mixed);

    s.execute("layer.select", json!({"layer": mixed.0})).unwrap();
    let before = past(&s);
    let r = s.execute(CLEANUP, json!({"scope": "selected"})).unwrap();
    assert_eq!(r["deleted"], 0);
    assert_eq!(past(&s), before);
    assert!(has(&s, mixed) && has(&s, content) && has(&s, child_empty));

    // Selected empty child inside a locked group stays.
    let locked_g = new_group(&mut s, "LockedG");
    let inside = new_empty(&mut s, Some("InsideLocked"));
    move_into(&mut s, inside, locked_g);
    lock(&mut s, locked_g, "position");

    s.execute("layer.select", json!({"layer": inside.0})).unwrap();
    let r = s.execute(CLEANUP, json!({"scope": "selected"})).unwrap();
    assert_eq!(r["deleted"], 0);
    assert!(has(&s, locked_g) && has(&s, inside));
}

#[test]
fn active_layer_selection_and_delete_empty_false_and_param_validation() {
    let (mut s, bg) = doc_with_bg();
    let bottom = new_empty(&mut s, Some("BottomContent"));
    paint_rect(&mut s, bottom, Rect::new(0, 0, 4, 4), [1.0, 0.0, 0.0, 1.0]);
    let mid_empty = new_empty(&mut s, Some("MidEmpty"));
    let top_content = new_empty(&mut s, Some("TopContent"));
    paint_rect(&mut s, top_content, Rect::new(4, 4, 8, 8), [0.0, 1.0, 0.0, 1.0]);

    // Invalid params fail clearly, even with deleteEmpty: false.
    assert!(s.execute(CLEANUP, json!({"scope": "bogus"})).is_err());
    assert!(s.execute(CLEANUP, json!({"scope": "bogus", "deleteEmpty": false})).is_err());
    assert!(s.execute(CLEANUP, json!({"deleteEmpty": "yes"})).is_err());

    // deleteEmpty: false is a no-op with no history state.
    let before = past(&s);
    let r = s.execute(CLEANUP, json!({"deleteEmpty": false})).unwrap();
    assert_eq!(r["deleted"], 0);
    assert_eq!(r["changed"], false);
    assert_eq!(past(&s), before);
    assert!(has(&s, mid_empty));

    // Active surviving layer stays active.
    s.execute("layer.select", json!({"layer": top_content.0})).unwrap();
    let r = s.execute(CLEANUP, json!({})).unwrap();
    assert_eq!(r["deleted"], 1);
    assert_eq!(s.active().unwrap().active_layer, Some(top_content));

    // Undo, make the empty middle layer active: after cleanup, nearest layer below (bottom) becomes active.
    s.undo();
    s.execute("layer.select", json!({"layer": mid_empty.0})).unwrap();
    let r = s.execute(CLEANUP, json!({})).unwrap();
    assert_eq!(r["deleted"], 1);
    assert_eq!(s.active().unwrap().active_layer, Some(bottom));

    // Topmost empty layer active: after cleanup, topmost remaining layer (top_content) becomes active.
    s.execute("layer.select", json!({"layer": top_content.0})).unwrap();
    let topmost_empty = new_empty(&mut s, Some("TopmostEmpty"));
    s.execute("layer.select", json!({"layer": topmost_empty.0})).unwrap();
    let r = s.execute(CLEANUP, json!({})).unwrap();
    assert_eq!(r["deleted"], 1);
    assert_eq!(s.active().unwrap().active_layer, Some(top_content));
    assert!(has(&s, bg));
}

#[test]
fn never_deletes_the_last_layer_and_adds_no_history_when_only_one_remains() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "transparent"})).unwrap();
    let a = new_empty(&mut s, Some("A"));
    let b = new_empty(&mut s, Some("B"));
    s.edit("keep only A and B", |doc, active| {
        doc.layers.retain(|l| l.id == a || l.id == b);
        *active = Some(a);
        Ok(())
    })
    .unwrap();

    let before = past(&s);
    let r = s.execute(CLEANUP, json!({})).unwrap();
    assert_eq!(r["deleted"], 1);
    assert_eq!(r["changed"], true);
    assert_eq!(past(&s), before + 1);
    assert!(!has(&s, a) && has(&s, b));
    assert_eq!(s.active().unwrap().active_layer, Some(b));

    // Running again on the single remaining empty layer does nothing and adds no history state.
    let before2 = past(&s);
    let r2 = s.execute(CLEANUP, json!({})).unwrap();
    assert_eq!(r2["deleted"], 0);
    assert_eq!(r2["changed"], false);
    assert_eq!(past(&s), before2);
    assert!(has(&s, b));
}

#[test]
fn null_params_and_null_options_use_the_defaults() {
    let (mut s, bg) = doc_with_bg();
    let content = new_empty(&mut s, Some("Content"));
    paint_rect(&mut s, content, Rect::new(0, 0, 4, 4), [1.0, 0.0, 0.0, 1.0]);
    let empty_a = new_empty(&mut s, Some("EmptyA"));

    // No `params` member at all reaches the command as null.
    let r = s.execute(CLEANUP, serde_json::Value::Null).unwrap();
    assert_eq!(r["deleted"], 1);
    assert!(!has(&s, empty_a));

    // A null option is a left-out option: deleteEmpty true, scope document.
    let empty_b = new_empty(&mut s, Some("EmptyB"));
    let empty_c = new_empty(&mut s, Some("EmptyC"));
    select_layers(&mut s, &[content]);
    let r = s.execute(CLEANUP, json!({"deleteEmpty": null, "scope": null})).unwrap();
    assert_eq!(r["deleted"], 2);
    assert!(!has(&s, empty_b) && !has(&s, empty_c));
    assert!(has(&s, content) && has(&s, bg));

    // Other non-object params are still refused.
    assert!(s.execute(CLEANUP, json!([])).is_err());
}

#[test]
fn no_active_layer_stays_without_an_active_or_selected_layer() {
    let (mut s, _bg) = doc_with_bg();
    let content = new_empty(&mut s, Some("Content"));
    paint_rect(&mut s, content, Rect::new(0, 0, 4, 4), [1.0, 0.0, 0.0, 1.0]);
    let empty = new_empty(&mut s, Some("Empty"));
    s.execute("select.deselectLayers", json!({})).unwrap();
    assert_eq!(s.active().unwrap().active_layer, None);

    let r = s.execute(CLEANUP, json!({})).unwrap();
    assert_eq!(r["deleted"], 1);
    assert!(!has(&s, empty));
    let st = s.active().unwrap();
    assert_eq!(st.active_layer, None);
    assert!(st.selected_layers().is_empty());
}

#[test]
fn generative_layers_with_clear_pixels_are_kept_with_their_variations() {
    let (mut s, _bg) = doc_with_bg();
    let group = new_group(&mut s, "Group");
    let generative = new_empty(&mut s, Some("Generative"));
    // A later version's block, which this one keeps but can't read.
    let later = new_empty(&mut s, Some("Later"));
    move_into(&mut s, generative, group);
    move_into(&mut s, later, group);
    s.edit("make generative", |doc, _| {
        let layer = doc.layer_mut(generative).unwrap();
        let clear = layer.surface().unwrap().clone();
        let mut painted = clear.clone();
        painted.fill_rect(Rect::new(0, 0, 4, 4), &[1.0, 0.0, 0.0, 1.0]);
        layer.generative = Some(Arc::new(Generative::new("a cloud", vec![clear, painted])));
        doc.layer_mut(later).unwrap().psd_blocks.push((*b"pcGn", Arc::new(vec![0, 0, 0, 99])));
        Ok(())
    })
    .unwrap();

    let reply = s.execute(CLEANUP, json!({})).unwrap();
    assert_eq!(reply["deleted"], 0);

    select_layers(&mut s, &[group]);
    let reply = s.execute(CLEANUP, json!({"scope": "selected"})).unwrap();
    assert_eq!(reply["deleted"], 0);
    assert!(has(&s, group) && has(&s, generative) && has(&s, later));
}

#[test]
fn a_pixel_in_the_last_column_or_row_of_the_coordinate_range_is_content() {
    let (mut s, _bg) = doc_with_bg();
    let last_column = new_empty(&mut s, Some("LastColumn"));
    let last_row = new_empty(&mut s, Some("LastRow"));
    let empty = new_empty(&mut s, Some("Empty"));
    s.edit("paint at the limits", |doc, _| {
        for (id, x, y) in [(last_column, i32::MAX, 0), (last_row, 0, i32::MAX)] {
            let LayerContent::Raster(surface) = &mut doc.layer_mut(id).unwrap().content else {
                panic!("expected raster layer");
            };
            *surface = Surface::new(surface.format());
            surface.write_pixel(x, y, &[1.0, 0.0, 0.0, 1.0]);
        }
        Ok(())
    })
    .unwrap();

    let reply = s.execute(CLEANUP, json!({})).unwrap();
    assert_eq!(reply["deleted"], 1);
    assert!(!has(&s, empty));
    assert!(has(&s, last_column) && has(&s, last_row));
}

#[test]
fn the_nearest_layer_below_becomes_active_over_a_selected_layer_above() {
    let (mut s, _bg) = doc_with_bg();
    let below = new_empty(&mut s, Some("Below"));
    paint_rect(&mut s, below, Rect::new(0, 0, 4, 4), [1.0, 0.0, 0.0, 1.0]);
    let empty = new_empty(&mut s, Some("Empty"));
    let above = new_empty(&mut s, Some("Above"));
    paint_rect(&mut s, above, Rect::new(4, 4, 8, 8), [0.0, 1.0, 0.0, 1.0]);
    s.execute("layer.select", json!({"layers": [above.0, empty.0]})).unwrap();
    assert_eq!(s.active().unwrap().active_layer, Some(empty));

    let reply = s.execute(CLEANUP, json!({})).unwrap();
    assert_eq!(reply["deleted"], 1);
    assert_eq!(s.active().unwrap().active_layer, Some(below));
}
