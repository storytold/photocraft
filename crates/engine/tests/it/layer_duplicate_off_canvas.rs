//! #14606: Duplicate Layer into another document (`layer.copyToDocument` with `centerOutside`) keeps the place of a
//! copy whose bounds meet the destination's canvas and centres one that would land wholly off it; several layers move
//! by one offset. Without `centerOutside` (dragging layers between documents) the copies keep their place as before.

use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use photocraft_engine::Session;

/// Document 0: 400×300 with pixel layers `(name, x, y, w, h)` above the Background. Document 1: 200×100. Document 0
/// is active.
fn docs(layers: &[(&str, i64, i64, i64, i64)]) -> (Session, Vec<LayerId>) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    let mut ids = Vec::new();
    for &(name, x, y, w, h) in layers {
        ids.push(LayerId(s.execute("layer.new.layer", json!({"name": name})).unwrap()["layer"].as_u64().unwrap()));
        s.execute("select.rect", json!({"x": x, "y": y, "width": w, "height": h})).unwrap();
        s.execute("edit.fill", json!({"color": "#3366cc"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
    }
    s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    s.set_active(0);
    (s, ids)
}

fn copy(s: &mut Session, ids: &[LayerId], centre_outside: bool) -> Value {
    let layers: Vec<u64> = ids.iter().map(|id| id.0).collect();
    s.execute("layer.copyToDocument", json!({"source": 0, "document": 1, "layers": layers, "centerOutside": centre_outside})).unwrap()
}

/// Where copy `k` of reply `r` landed in document 1.
fn landed(s: &Session, r: &Value, k: usize) -> (i32, i32) {
    let id = LayerId(r["layers"][k].as_u64().unwrap());
    let doc = &s.documents()[1].doc;
    let b: Rect = photocraft_engine::layer_multi_cmds::layer_bounds(doc.layer(id).unwrap()).unwrap();
    (b.x0, b.y0)
}

#[test]
fn a_copy_that_meets_the_canvas_keeps_its_place() {
    for (x, y, w, h) in [(30, 30, 20, 20), (190, 40, 20, 20), (0, 10, 250, 20), (50, 50, 300, 200)] {
        let (mut s, ids) = docs(&[("L", x, y, w, h)]);
        let r = copy(&mut s, &ids, true);
        assert_eq!(landed(&s, &r, 0), (x as i32, y as i32), "{w}×{h} at {x},{y}");
    }
}

#[test]
fn a_copy_wholly_off_the_canvas_is_centred_on_it() {
    let (mut s, ids) = docs(&[("Top", 175, 125, 50, 50)]);
    let r = copy(&mut s, &ids, true);
    assert_eq!(landed(&s, &r, 0), (75, 25));
    // An odd size: the half pixel goes to the top left.
    let (mut s, ids) = docs(&[("Small", 11, 271, 9, 9)]);
    let r = copy(&mut s, &ids, true);
    assert_eq!(landed(&s, &r, 0), (95, 45));
}

#[test]
fn several_layers_move_by_one_offset() {
    let (mut s, ids) = docs(&[("A", 220, 150, 20, 20), ("B", 260, 190, 30, 10)]);
    let r = copy(&mut s, &ids, true);
    let (a, b) = (landed(&s, &r, 0), landed(&s, &r, 1));
    assert_eq!((b.0 - a.0, b.1 - a.1), (40, 40), "the copies keep their layout");
    // Their joint bounds, 70×50, are centred on the 200×100 canvas.
    assert_eq!(a, (65, 25));
}

#[test]
fn without_the_rule_copies_keep_their_place_as_before() {
    let (mut s, ids) = docs(&[("Top", 175, 125, 50, 50)]);
    let r = copy(&mut s, &ids, false);
    assert_eq!(landed(&s, &r, 0), (175, 125), "a drag between documents keeps today's placement");
}

/// A shape wholly outside the source canvas has an empty cache; its geometry decides where it lands (CodeRabbit on
/// #16086).
#[test]
fn a_shape_wholly_outside_the_source_canvas_is_centred_too() {
    let (mut s, _) = docs(&[]);
    let shape = LayerId(s.execute("shape.create", json!({"kind": "rect", "rect": [500, 400, 40, 20], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap());
    let r = copy(&mut s, &[shape], true);
    let id = r["layers"][0].as_u64().unwrap();
    let info = s.execute("shape.info", json!({"layer": id})).unwrap();
    assert_eq!(info["live"]["rect"], json!([80.0, 40.0, 40.0, 20.0]), "{info}");
}

/// Review of #25214: a shape painted only with a pattern, wholly outside the source canvas, is centred by its pattern
/// and lands showing it, in a destination that does not hold the pattern yet.
#[test]
fn a_pattern_shape_wholly_outside_the_source_canvas_lands_painted() {
    let (mut s, _) = docs(&[]);
    let shape = LayerId(s.execute("shape.create", json!({"kind": "rect", "rect": [500, 400, 40, 20], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap());
    s.edit("pattern fill", |doc, _| {
        let mut tile = photocraft_raster::Surface::new(photocraft_color::PixelFormat::RGBA8);
        tile.fill_rect(Rect::new(0, 0, 4, 4), &[0.0, 0.0, 0.0, 1.0]);
        let mut pattern = photocraft_doc::Pattern::new("blocks", tile, 4, 4);
        pattern.id = "blocks".into();
        doc.patterns.push(pattern);
        if let Some(photocraft_doc::LayerContent::Shape(sh)) = doc.layer_mut(shape).map(|l| &mut l.content) {
            sh.fill = Some(photocraft_doc::Fill::Pattern { name: "blocks".into(), id: "blocks".into(), scale: 1.0, angle: 0.0, link: true, phase: (0.0, 0.0) });
        }
        Ok(())
    })
    .unwrap();
    assert!(!s.documents()[1].doc.patterns.iter().any(|p| p.id == "blocks"), "the destination lacks the pattern");
    let r = copy(&mut s, &[shape], true);
    let id = r["layers"][0].as_u64().unwrap();
    let info = s.execute("shape.info", json!({"layer": id})).unwrap();
    assert_eq!(info["live"]["rect"], json!([80.0, 40.0, 40.0, 20.0]), "centred by its pattern paint: {info}");
    let landed = s.documents()[1].doc.layer(LayerId(id)).and_then(photocraft_engine::layer_multi_cmds::layer_bounds);
    assert_eq!(landed, Some(Rect::new(80, 40, 120, 60)), "the copy shows its pattern on the destination's canvas");
}

/// Review of #25214: when the destination holds a different pattern under the same id, a copy the placement moves
/// renders with the destination's, which it keeps once it lands, not the source's.
#[test]
fn a_moved_pattern_shape_renders_with_the_destinations_pattern_of_its_id() {
    let (mut s, _) = docs(&[]);
    let pattern = |rgba: [f32; 4]| {
        let mut tile = photocraft_raster::Surface::new(photocraft_color::PixelFormat::RGBA8);
        tile.fill_rect(Rect::new(0, 0, 4, 4), &rgba);
        let mut pattern = photocraft_doc::Pattern::new("blocks", tile, 4, 4);
        pattern.id = "blocks".into();
        pattern
    };
    let shape = LayerId(s.execute("shape.create", json!({"kind": "rect", "rect": [500, 400, 40, 20], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap());
    s.edit("pattern fill", |doc, _| {
        doc.patterns.push(pattern([0.0, 0.0, 0.0, 1.0]));
        if let Some(photocraft_doc::LayerContent::Shape(sh)) = doc.layer_mut(shape).map(|l| &mut l.content) {
            sh.fill = Some(photocraft_doc::Fill::Pattern { name: "blocks".into(), id: "blocks".into(), scale: 1.0, angle: 0.0, link: true, phase: (0.0, 0.0) });
        }
        Ok(())
    })
    .unwrap();
    s.set_active(1);
    s.edit("pattern", |doc, _| {
        doc.patterns.push(pattern([0.0, 1.0, 0.0, 1.0]));
        Ok(())
    })
    .unwrap();
    s.set_active(0);
    let r = copy(&mut s, &[shape], true);
    let id = LayerId(r["layers"][0].as_u64().unwrap());
    let doc = &s.documents()[1].doc;
    assert_eq!(doc.patterns.iter().filter(|p| p.id == "blocks").count(), 1, "the destination keeps its own pattern of that id");
    let Some(photocraft_doc::LayerContent::Shape(sh)) = doc.layer(id).map(|l| &l.content) else { panic!("the copy is a shape") };
    let cache = sh.cache.as_ref().expect("a rendered shape");
    let at = Rect::new(100, 50, 101, 51);
    let mut px = [[0.0f32; 4]; 1];
    cache.read_rgba_into(at, &mut px);
    assert!(px[0][1] > 0.5 && px[0][3] > 0.5, "the copy shows the destination's green pattern, not the source's black: {:?}", px[0]);
}

/// Review of #25214: a pattern-painted shape copied in place (no move) into a canvas of another size lands showing a
/// pattern only the source holds, as it is rendered again for that canvas.
#[test]
fn a_pattern_shape_copied_in_place_to_another_canvas_size_lands_painted() {
    let (mut s, _) = docs(&[]);
    let shape = LayerId(s.execute("shape.create", json!({"kind": "rect", "rect": [20, 10, 40, 20], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap());
    s.edit("pattern fill", |doc, _| {
        let mut tile = photocraft_raster::Surface::new(photocraft_color::PixelFormat::RGBA8);
        tile.fill_rect(Rect::new(0, 0, 4, 4), &[0.0, 0.0, 0.0, 1.0]);
        let mut pattern = photocraft_doc::Pattern::new("blocks", tile, 4, 4);
        pattern.id = "blocks".into();
        doc.patterns.push(pattern);
        if let Some(photocraft_doc::LayerContent::Shape(sh)) = doc.layer_mut(shape).map(|l| &mut l.content) {
            sh.fill = Some(photocraft_doc::Fill::Pattern { name: "blocks".into(), id: "blocks".into(), scale: 1.0, angle: 0.0, link: true, phase: (0.0, 0.0) });
        }
        Ok(())
    })
    .unwrap();
    let r = copy(&mut s, &[shape], false);
    let id = r["layers"][0].as_u64().unwrap();
    let landed = s.documents()[1].doc.layer(LayerId(id)).and_then(photocraft_engine::layer_multi_cmds::layer_bounds);
    assert_eq!(landed, Some(Rect::new(20, 10, 60, 30)), "the copy shows its pattern where it was");
}

/// Review of #25214: a shape painted with an unlinked pattern (tiled from the document's origin) and pasted into a
/// canvas of another size keeps the pattern where the document puts it when Paste moves it, rather than carrying the
/// tile along with the shape.
#[test]
fn a_pasted_unlinked_pattern_shape_keeps_its_document_phase() {
    let (mut s, _) = docs(&[]);
    let shape = LayerId(s.execute("shape.create", json!({"kind": "rect", "rect": [20, 10, 20, 10], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap());
    s.edit("pattern fill", |doc, _| {
        // Columns alternate: black at even document x, green at odd.
        let mut tile = photocraft_raster::Surface::new(photocraft_color::PixelFormat::RGBA8);
        tile.fill_rect(Rect::new(0, 0, 1, 1), &[0.0, 0.0, 0.0, 1.0]);
        tile.fill_rect(Rect::new(1, 0, 2, 1), &[0.0, 1.0, 0.0, 1.0]);
        let mut pattern = photocraft_doc::Pattern::new("stripes", tile, 2, 1);
        pattern.id = "stripes".into();
        doc.patterns.push(pattern);
        if let Some(photocraft_doc::LayerContent::Shape(sh)) = doc.layer_mut(shape).map(|l| &mut l.content) {
            sh.fill =
                Some(photocraft_doc::Fill::Pattern { name: "stripes".into(), id: "stripes".into(), scale: 1.0, angle: 0.0, link: false, phase: (0.0, 0.0) });
        }
        Ok(())
    })
    .unwrap();
    s.execute("edit.copy", json!({})).unwrap();
    s.set_active(1);
    let r = s.execute("edit.paste", json!({"center": [41, 20]})).unwrap();
    let (dx, dy) = (r["offset"][0].as_i64().unwrap() as i32, r["offset"][1].as_i64().unwrap() as i32);
    assert!(dx % 2 != 0, "an odd move, so a tile carried along would show its other column: {r}");
    let id = LayerId(r["layer"].as_u64().unwrap());
    let doc = &s.documents()[1].doc;
    let Some(photocraft_doc::LayerContent::Shape(sh)) = doc.layer(id).map(|l| &l.content) else { panic!("the paste is a shape: {r}") };
    let cache = sh.cache.as_ref().expect("a rendered shape");
    let (x0, y) = (20 + dx, 14 + dy);
    for x in [x0, x0 + 1] {
        let mut px = [[0.0f32; 4]; 1];
        cache.read_rgba_into(Rect::new(x, y, x + 1, y + 1), &mut px);
        let green = px[0][1] > 0.5;
        assert!(px[0][3] > 0.5, "the paste shows its pattern at x {x}: {:?}", px[0]);
        assert_eq!(green, x % 2 != 0, "document x {x} shows the pattern's column {}: {:?}", x.rem_euclid(2), px[0]);
    }
}

/// Two copies that are each wholly off the destination can still have a joint hull that meets it; only a group whose
/// every copy is off is centred, by its joint bounds (CodeRabbit on #16086).
#[test]
fn a_group_whose_every_copy_is_off_the_canvas_is_centred_by_its_joint_bounds() {
    // Each 10x10 copy lies off the 200x100 destination (A right of it, B below it), but their 65x65 hull reaches in.
    let (mut s, ids) = docs(&[("A", 205, 50, 10, 10), ("B", 150, 105, 10, 10)]);
    let r = copy(&mut s, &ids, true);
    let (a, b) = (landed(&s, &r, 0), landed(&s, &r, 1));
    assert_eq!((b.0 - a.0, b.1 - a.1), (-55, 55), "the copies keep their layout");
    assert_eq!(a, (122, 17), "the hull is centred as one");
}

/// A group with one copy that meets the canvas keeps every place.
#[test]
fn a_group_with_a_copy_on_the_canvas_keeps_all_its_places() {
    let (mut s, ids) = docs(&[("A", 20, 20, 10, 10), ("B", 250, 150, 10, 10)]);
    let r = copy(&mut s, &ids, true);
    assert_eq!(landed(&s, &r, 0), (20, 20));
}

/// A fill whose mask meets the destination keeps its place.
#[test]
fn a_masked_fill_layer_keeps_its_place() {
    let (mut s, _) = docs(&[]);
    s.execute("select.rect", json!({"x": 20, "y": 20, "width": 50, "height": 50})).unwrap();
    let fill = s.execute("layer.newFillLayer.solidColor", json!({"color": "#3366cc"})).unwrap();
    let id = LayerId(fill["layer"].as_u64().unwrap());
    let r = copy(&mut s, &[id], true);
    let copied = LayerId(r["layers"][0].as_u64().unwrap());
    let mask = s.documents()[1].doc.layer(copied).unwrap().mask.as_ref().expect("the selection became its mask").surface.content_bounds();
    assert_eq!((mask.x0, mask.y0), (20, 20));
}

#[test]
fn an_off_canvas_fill_with_a_pixel_mask_is_centred() {
    let (mut s, _) = docs(&[]);
    s.execute("select.rect", json!({"x": 175, "y": 125, "width": 50, "height": 50})).unwrap();
    let fill = s.execute("layer.newFillLayer.solidColor", json!({"color": "#3366cc"})).unwrap();
    let id = LayerId(fill["layer"].as_u64().unwrap());
    let r = copy(&mut s, &[id], true);
    let copied = LayerId(r["layers"][0].as_u64().unwrap());
    let mask = s.documents()[1].doc.layer(copied).unwrap().mask.as_ref().unwrap();
    assert_eq!(mask.surface.content_bounds(), Rect::new(75, 25, 125, 75));
    assert_eq!(s.documents()[0].doc.layer(id).unwrap().mask.as_ref().unwrap().surface.content_bounds(), Rect::new(175, 125, 225, 175));
}

#[test]
fn an_off_canvas_adjustment_with_a_vector_mask_is_centred() {
    let (mut s, _) = docs(&[]);
    let adjustment = s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    let id = LayerId(adjustment["layer"].as_u64().unwrap());
    let path = json!({"subpaths": [{"closed": true, "knots": [[250, 150], [290, 150], [290, 170], [250, 170]]}]});
    s.execute("layer.vectorMask.add", json!({"layer": id.0, "path": path})).unwrap();
    let r = copy(&mut s, &[id], true);
    let copied = LayerId(r["layers"][0].as_u64().unwrap());
    let mask = s.documents()[1].doc.layer(copied).unwrap().vector_mask.as_ref().unwrap();
    assert_eq!(mask.path.control_bounds(), Some((80.0, 40.0, 120.0, 60.0)));
}

#[test]
fn a_mask_that_reveals_the_rest_of_the_canvas_or_is_unlinked_does_not_recentre_a_fill() {
    for (enabled, linked, density) in [(false, true, 1.0), (true, false, 1.0), (true, true, 0.5)] {
        let (mut s, _) = docs(&[]);
        s.execute("select.rect", json!({"x": 175, "y": 125, "width": 50, "height": 50})).unwrap();
        let fill = s.execute("layer.newFillLayer.solidColor", json!({"color": "#3366cc"})).unwrap();
        let id = LayerId(fill["layer"].as_u64().unwrap());
        s.edit("Set mask properties", |doc, _| {
            let mask = doc.layer_mut(id).unwrap().mask.as_mut().unwrap();
            (mask.enabled, mask.linked, mask.density) = (enabled, linked, density);
            Ok(())
        })
        .unwrap();
        let r = copy(&mut s, &[id], true);
        assert_eq!(r["offset"], json!([0, 0]));
    }
}

fn masked_fill(s: &mut Session, x: i32, y: i32) -> LayerId {
    s.execute("select.rect", json!({"x": x, "y": y, "width": 40, "height": 20})).unwrap();
    LayerId(s.execute("layer.newFillLayer.solidColor", json!({"color": "#3366cc"})).unwrap()["layer"].as_u64().unwrap())
}

#[test]
fn linked_group_masks_centre_only_the_visible_part_of_a_fill() {
    for vector in [false, true] {
        let (mut s, _) = docs(&[]);
        s.execute("select.rect", json!({"x":210, "y":110, "width":180, "height":180})).unwrap();
        let fill = s.execute("layer.newFillLayer.solidColor", json!({"color":"#3366cc"})).unwrap()["layer"].as_u64().unwrap();
        let group = LayerId(s.execute("layer.groupLayers", json!({"layer":fill})).unwrap()["layer"].as_u64().unwrap());
        if vector {
            let path = json!({"subpaths":[{"closed":true, "knots":[[350,250],[390,250],[390,290],[350,290]]}]});
            s.execute("layer.vectorMask.add", json!({"layer":group.0,"path":path})).unwrap();
        } else {
            s.edit("Mask group", |doc, _| {
                let mut mask = photocraft_doc::LayerMask::hide_all();
                mask.surface.fill_rect(Rect::new(350, 250, 390, 290), &[1.0]);
                doc.layer_mut(group).unwrap().mask = Some(mask);
                Ok(())
            })
            .unwrap();
        }
        assert_eq!(copy(&mut s, &[group], true)["offset"], json!([100 - 370, 50 - 270]));
    }
}

#[test]
fn linked_group_masks_respect_a_stationary_descendant() {
    for vector in [false, true] {
        let (mut s, _) = docs(&[]);
        let fill = masked_fill(&mut s, 250, 150);
        s.edit("Unlink", |doc, _| {
            doc.layer_mut(fill).unwrap().mask.as_mut().unwrap().linked = false;
            Ok(())
        })
        .unwrap();
        let inner = s.execute("layer.groupLayers", json!({"layer":fill.0})).unwrap()["layer"].as_u64().unwrap();
        let group = LayerId(s.execute("layer.groupLayers", json!({"layer":inner})).unwrap()["layer"].as_u64().unwrap());
        if vector {
            let path = json!({"subpaths":[{"closed":true,"knots":[[250,150],[290,150],[290,170],[250,170]]}]});
            s.execute("layer.vectorMask.add", json!({"layer":group.0,"path":path})).unwrap();
        } else {
            s.edit("Mask group", |doc, _| {
                let mut mask = photocraft_doc::LayerMask::hide_all();
                mask.surface.fill_rect(Rect::new(250, 150, 290, 170), &[1.0]);
                doc.layer_mut(group).unwrap().mask = Some(mask);
                Ok(())
            })
            .unwrap();
        }
        assert_eq!(copy(&mut s, &[group], true)["offset"], json!([0, 0]));
    }
}

#[test]
fn stationary_masks_prevent_recentring_into_a_hole_or_out_of_a_group() {
    for grouped in [true, false] {
        let (mut s, _) = docs(&[]);
        let fill = masked_fill(&mut s, 250, 150);
        let target = if grouped { LayerId(s.execute("layer.groupLayers", json!({"layer": fill.0})).unwrap()["layer"].as_u64().unwrap()) } else { fill };
        let path = json!({"subpaths": [{"closed": true, "knots": [[80,40], [120,40], [120,60], [80,60]]}]});
        s.execute("layer.vectorMask.add", json!({"layer":target.0, "path":path})).unwrap();
        s.edit("Keep the hole fixed", |doc, _| {
            let mask = doc.layer_mut(target).unwrap().vector_mask.as_mut().unwrap();
            mask.linked = false;
            mask.path.inverted = true;
            Ok(())
        })
        .unwrap();
        assert_eq!(copy(&mut s, &[target], true)["offset"], json!([0, 0]));
    }
}

#[test]
fn stationary_masks_keep_a_mixed_selection_together() {
    let (mut s, _) = docs(&[]);
    let fixed = masked_fill(&mut s, 20, 20);
    let movable = masked_fill(&mut s, 250, 150);
    s.edit("Unlink", |doc, _| {
        doc.layer_mut(fixed).unwrap().mask.as_mut().unwrap().linked = false;
        Ok(())
    })
    .unwrap();
    assert_eq!(copy(&mut s, &[fixed, movable], true)["offset"], json!([0, 0]));
}

#[test]
fn stationary_reveal_all_does_not_strand_a_group_off_canvas() {
    let (mut s, ids) = docs(&[("Off canvas", 250, 150, 40, 20)]);
    let group = LayerId(s.execute("layer.groupLayers", json!({"layer":ids[0].0})).unwrap()["layer"].as_u64().unwrap());
    s.edit("Unlink Reveal All", |doc, _| {
        doc.layer_mut(group).unwrap().mask = Some(photocraft_doc::LayerMask { linked: false, ..photocraft_doc::LayerMask::reveal_all() });
        Ok(())
    })
    .unwrap();
    let result = copy(&mut s, &[group], true);
    assert_eq!(result["offset"], json!([-170, -110]));
}

#[test]
fn stationary_vector_reveal_all_allows_centring_groups_and_masked_fills() {
    for grouped in [true, false] {
        let (mut s, ids) = docs(&[("Off canvas", 250, 150, 40, 20)]);
        let target = if grouped {
            LayerId(s.execute("layer.groupLayers", json!({"layer":ids[0].0})).unwrap()["layer"].as_u64().unwrap())
        } else {
            masked_fill(&mut s, 250, 150)
        };
        s.execute("layer.vectorMask.revealAll", json!({"layer":target.0})).unwrap();
        s.edit("Unlink Reveal All", |doc, _| {
            doc.layer_mut(target).unwrap().vector_mask.as_mut().unwrap().linked = false;
            Ok(())
        })
        .unwrap();
        assert_eq!(copy(&mut s, &[target], true)["offset"], json!([-170, -110]));
    }
}

#[test]
fn stationary_pixel_mask_only_blocks_centring_when_it_can_clip_the_destination() {
    for (x, y, offset) in [(255, 155, [-170, -110]), (90, 50, [0, 0])] {
        let (mut s, ids) = docs(&[("Off canvas", 250, 150, 40, 20)]);
        let group = LayerId(s.execute("layer.groupLayers", json!({"layer":ids[0].0})).unwrap()["layer"].as_u64().unwrap());
        s.edit("Stationary hole", |doc, _| {
            let mut mask = photocraft_doc::LayerMask::reveal_all();
            mask.linked = false;
            mask.surface.write_pixel(x, y, &[0.0]);
            doc.layer_mut(group).unwrap().mask = Some(mask);
            Ok(())
        })
        .unwrap();
        assert_eq!(copy(&mut s, &[group], true)["offset"], json!(offset));
    }
}

/// An Invert layer whose mask shows only a `w`×`h` rectangle at `x`,`y`.
fn masked_invert(s: &mut Session, x: i32, y: i32, w: i32, h: i32) -> LayerId {
    s.execute("select.rect", json!({"x": x, "y": y, "width": w, "height": h})).unwrap();
    let id = s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap()["layer"].as_u64().unwrap();
    LayerId(id)
}

/// Measured in the reference application: beside other layers, in a group or selected with them, an adjustment layer
/// has no say in the placement, whether its mask meets the destination, lies off it or is unlinked.
#[test]
fn a_masked_adjustment_beside_other_layers_only_follows_them() {
    for (x, y, w, h) in [(10, 10, 50, 50), (0, 0, 100, 100), (300, 200, 50, 50)] {
        for (grouped, linked) in [(true, true), (true, false), (false, true)] {
            let (mut s, ids) = docs(&[("Off canvas", 250, 150, 40, 20)]);
            let invert = masked_invert(&mut s, x, y, w, h);
            let layers = if grouped {
                s.execute("layer.select", json!({"layers": [ids[0].0, invert.0]})).unwrap();
                let r = s.execute("layer.groupLayers", json!({})).unwrap();
                vec![LayerId(r["layer"].as_u64().unwrap())]
            } else {
                vec![ids[0], invert]
            };
            s.edit("Link", |doc, _| {
                doc.layer_mut(invert).unwrap().mask.as_mut().unwrap().linked = linked;
                Ok(())
            })
            .unwrap();
            assert_eq!(s.documents()[0].doc.layer(layers[0]).unwrap().children().map_or(0, |c| c.len()), if grouped { 2 } else { 0 });
            assert_eq!(copy(&mut s, &layers, true)["offset"], json!([-170, -110]), "mask at {x},{y}, grouped {grouped}, linked {linked}");
        }
    }
}

/// Measured in the reference application: a masked adjustment layer is centred on its own, but not inside a group.
#[test]
fn a_group_of_only_a_masked_adjustment_keeps_its_place() {
    let (mut s, _) = docs(&[]);
    let invert = masked_invert(&mut s, 250, 150, 40, 20);
    assert_eq!(copy(&mut s, &[invert], true)["offset"], json!([-170, -110]));
    s.set_active(0);
    let group = LayerId(s.execute("layer.groupLayers", json!({"layer": invert.0})).unwrap()["layer"].as_u64().unwrap());
    assert_eq!(copy(&mut s, &[group], true)["offset"], json!([0, 0]));
}

/// An inverted path hides only its own area, so a fixed one matters only where it reaches the destination.
#[test]
fn stationary_inverted_vector_mask_only_blocks_centring_when_it_reaches_the_destination() {
    for (x, feather, offset) in [(250, 0.0, [-170, -110]), (80, 0.0, [0, 0]), (250, 40.0, [0, 0])] {
        let (mut s, ids) = docs(&[("Off canvas", 250, 150, 40, 20)]);
        let group = LayerId(s.execute("layer.groupLayers", json!({"layer": ids[0].0})).unwrap()["layer"].as_u64().unwrap());
        let path = json!({"subpaths": [{"closed": true, "knots": [[x, 40], [x + 40, 40], [x + 40, 60], [x, 60]]}]});
        s.execute("layer.vectorMask.add", json!({"layer": group.0, "path": path})).unwrap();
        s.edit("Fixed hole", |doc, _| {
            let mask = doc.layer_mut(group).unwrap().vector_mask.as_mut().unwrap();
            (mask.linked, mask.path.inverted, mask.feather) = (false, true, feather);
            Ok(())
        })
        .unwrap();
        assert_eq!(copy(&mut s, &[group], true)["offset"], json!(offset), "path at {x}, feather {feather}");
    }
}

/// A group whose content its masks clip away shows nothing: neither an outer group's mask nor a fixed one on it keeps
/// the other copies off the canvas.
#[test]
fn a_group_with_nothing_to_show_does_not_stop_the_others_from_being_centred() {
    let group = |s: &mut Session, id: LayerId, shows: Rect, linked: bool| {
        let g = LayerId(s.execute("layer.groupLayers", json!({"layer": id.0})).unwrap()["layer"].as_u64().unwrap());
        s.edit("Mask group", |doc, _| {
            let mut mask = photocraft_doc::LayerMask::hide_all();
            mask.surface.fill_rect(shows, &[1.0]);
            mask.linked = linked;
            doc.layer_mut(g).unwrap().mask = Some(mask);
            Ok(())
        })
        .unwrap();
        g
    };
    for linked in [true, false] {
        let (mut s, ids) = docs(&[("Clipped", 250, 150, 40, 20), ("Off canvas", 250, 150, 40, 20)]);
        let inner = group(&mut s, ids[0], Rect::new(350, 250, 390, 270), true);
        let outer = group(&mut s, inner, Rect::new(20, 20, 60, 40), linked);
        assert_eq!(copy(&mut s, &[outer, ids[1]], true)["offset"], json!([-170, -110]), "outer mask linked: {linked}");
    }
}

/// A fill without a mask of its own takes the place its group's mask gives it.
#[test]
fn a_group_mask_places_the_unmasked_fill_inside_it() {
    let (mut s, _) = docs(&[]);
    let fill = s.execute("layer.newFillLayer.solidColor", json!({"color": "#3366cc"})).unwrap()["layer"].as_u64().unwrap();
    let group = LayerId(s.execute("layer.groupLayers", json!({"layer": fill})).unwrap()["layer"].as_u64().unwrap());
    let path = json!({"subpaths": [{"closed": true, "knots": [[250, 150], [290, 150], [290, 170], [250, 170]]}]});
    s.execute("layer.vectorMask.add", json!({"layer": group.0, "path": path})).unwrap();
    assert_eq!(copy(&mut s, &[group], true)["offset"], json!([-170, -110]));
}

/// The same through a group without a mask, where the fill lies beside a layer the outer mask hides.
#[test]
fn a_group_mask_places_an_unmasked_fill_in_a_subgroup_beside_a_hidden_layer() {
    let (mut s, ids) = docs(&[("On canvas", 20, 20, 40, 20)]);
    let fill = s.execute("layer.newFillLayer.solidColor", json!({"color": "#3366cc"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.select", json!({"layers": [ids[0].0, fill]})).unwrap();
    let inner = s.execute("layer.groupLayers", json!({})).unwrap()["layer"].as_u64().unwrap();
    assert_eq!(s.documents()[0].doc.layer(LayerId(inner)).unwrap().children().map(|c| c.len()), Some(2));
    let outer = LayerId(s.execute("layer.groupLayers", json!({"layer": inner})).unwrap()["layer"].as_u64().unwrap());
    let path = json!({"subpaths": [{"closed": true, "knots": [[250, 150], [290, 150], [290, 170], [250, 170]]}]});
    s.execute("layer.vectorMask.add", json!({"layer": outer.0, "path": path})).unwrap();
    assert_eq!(copy(&mut s, &[outer], true)["offset"], json!([-170, -110]));
}

/// A filter layer draws nothing of its own either: a masked adjustment copied with one is placed as it is alone.
#[test]
fn a_filter_layer_does_not_stop_a_masked_adjustment_from_being_centred() {
    let (mut s, _) = docs(&[]);
    let filter = s.execute("layer.newFilterLayer.blur.gaussianBlur", json!({"radius": 2})).unwrap()["layer"].as_u64().unwrap();
    let invert = masked_invert(&mut s, 250, 150, 40, 20);
    assert_eq!(copy(&mut s, &[LayerId(filter), invert], true)["offset"], json!([-170, -110]));
}

/// Group "G" of P, at 300,200, and X above it, at 20,200, both 40×40. Returns the group, P and X.
fn group_of_two(p: (i64, i64), x: (i64, i64)) -> (Session, LayerId, LayerId, LayerId) {
    let (mut s, ids) = docs(&[("P", p.0, p.1, 40, 40), ("X", x.0, x.1, 40, 40)]);
    s.execute("layer.select", json!({"layers": [ids[0].0, ids[1].0]})).unwrap();
    let group = LayerId(s.execute("layer.groupLayers", json!({})).unwrap()["layer"].as_u64().unwrap());
    assert_eq!(s.documents()[0].doc.layer(group).unwrap().children().map(|c| c.len()), Some(2));
    (s, group, ids[0], ids[1])
}

fn change(s: &mut Session, id: LayerId, f: impl FnOnce(&mut photocraft_doc::Layer)) {
    s.edit("Change layer", |doc, _| {
        f(doc.layer_mut(id).unwrap());
        Ok(())
    })
    .unwrap();
}

fn mask_showing(r: Rect) -> photocraft_doc::LayerMask {
    let mut mask = photocraft_doc::LayerMask::hide_all();
    mask.surface.fill_rect(r, &[1.0]);
    mask
}

/// A 20 px stroke around the layer.
fn stroke(l: &mut photocraft_doc::Layer) {
    use photocraft_doc::{Effect, Effects, FxCommon, FxPaint, StrokeFx, StrokePosition};
    let stroke = StrokeFx {
        common: FxCommon::new(photocraft_color::BlendMode::Normal, 1.0),
        size: 20.0,
        position: StrokePosition::Outside,
        paint: FxPaint::Color(photocraft_color::Color::rgb(1.0, 1.0, 0.0)),
        overprint: false,
        fill: Default::default(),
    };
    l.effects = Effects { enabled: true, items: vec![Effect::Stroke(stroke)], ..Default::default() };
}

const BOTH: [i32; 2] = [-80, -170];
const P_ALONE: [i32; 2] = [-220, -170];

/// Measured in the reference application (#27850): in a group, only layers that show and are not clipped to another
/// decide where the copy is centred, whatever their opacity and effects.
#[test]
fn hidden_and_clipped_layers_in_a_group_only_follow_it() {
    type Change<'a> = &'a dyn Fn(&mut photocraft_doc::Layer);
    let cases: [(&str, Change<'_>, [i32; 2]); 5] = [
        ("visible", &|_| {}, BOTH),
        ("hidden", &|l| l.visible = false, P_ALONE),
        ("clipped", &|l| l.clipped = true, P_ALONE),
        ("0 % opacity", &|l| l.opacity = 0.0, BOTH),
        ("stroke", &stroke, BOTH),
    ];
    for (case, f, offset) in cases {
        let (mut s, group, _, x) = group_of_two((300, 200), (20, 200));
        change(&mut s, x, f);
        assert_eq!(copy(&mut s, &[group], true)["offset"], json!(offset), "{case}");
    }
    // A hidden layer on the destination's canvas does not keep the visible one off it.
    let (mut s, group, _, x) = group_of_two((300, 200), (20, 20));
    change(&mut s, x, |l| l.visible = false);
    assert_eq!(copy(&mut s, &[group], true)["offset"], json!(P_ALONE));
    // The lowest layer has nothing to clip to: it counts even when marked as clipped.
    let (mut s, group, p, _) = group_of_two((300, 200), (20, 200));
    change(&mut s, p, |l| l.clipped = true);
    assert_eq!(copy(&mut s, &[group], true)["offset"], json!(BOTH));
}

/// #28931: a fill or adjustment base has no pixels of its own, so the layer clipped to it places the group.
#[test]
fn a_layer_clipped_to_a_fill_or_adjustment_base_places_the_group() {
    use photocraft_doc::{Adjustment, Fill, LayerContent};
    let bases = [LayerContent::Adjustment(Adjustment::Invert), LayerContent::Fill(Fill::Solid(photocraft_color::Color::rgb(0.0, 1.0, 0.0)))];
    for base in bases {
        for (visible, offset) in [(true, [60, -170]), (false, [0, 0])] {
            let (mut s, group, p, x) = group_of_two((300, 200), (20, 200));
            change(&mut s, p, |l| (l.content, l.visible) = (base.clone(), visible));
            change(&mut s, x, |l| l.clipped = true);
            assert_eq!(copy(&mut s, &[group], true)["offset"], json!(offset), "{base:?}, visible {visible}");
        }
    }
}

/// #28931: a mask on the base also limits the layer clipped to it, so what that mask hides does not place the group.
#[test]
fn a_mask_on_a_fill_or_adjustment_base_limits_the_layer_clipped_to_it() {
    use photocraft_doc::{Adjustment, Fill, LayerContent};
    let cases = [
        (LayerContent::Fill(Fill::Solid(photocraft_color::Color::rgb(0.0, 1.0, 0.0))), [-170, -110]),
        // The pixel layer above the clipping group is placed together with the mask.
        (LayerContent::Adjustment(Adjustment::Invert), [-195, -145]),
    ];
    for (base, offset) in cases {
        let beside = matches!(base, LayerContent::Adjustment(_));
        let (mut s, ids) = docs(&[("Base", 0, 0, 40, 40), ("Clipped", 0, 0, 400, 300), ("Beside", 300, 200, 40, 40)]);
        let picked: Vec<u64> = ids.iter().take(if beside { 3 } else { 2 }).map(|id| id.0).collect();
        s.execute("layer.select", json!({"layers": picked})).unwrap();
        let group = LayerId(s.execute("layer.groupLayers", json!({})).unwrap()["layer"].as_u64().unwrap());
        change(&mut s, ids[0], |l| (l.content, l.mask) = (base.clone(), Some(mask_showing(Rect::new(250, 150, 290, 170)))));
        change(&mut s, ids[1], |l| l.clipped = true);
        assert_eq!(copy(&mut s, &[group], true)["offset"], json!(offset), "{base:?}");
    }
}

/// A smart object counts like the pixels it shows.
#[test]
fn a_smart_object_in_a_group_counts() {
    let (mut s, group, _, x) = group_of_two((300, 200), (20, 200));
    s.execute("layer.select", json!({"layer": x.0})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    assert_eq!(copy(&mut s, &[group], true)["offset"], json!(BOTH));
}

/// A masked layer in a group counts with the part its pixel or vector mask shows, also with an effect on it.
#[test]
fn a_masked_layer_in_a_group_counts_with_what_its_mask_shows() {
    for (vector, stroked) in [(false, false), (true, false), (false, true)] {
        let (mut s, group, _, x) = group_of_two((300, 200), (20, 200));
        if vector {
            let path = json!({"subpaths": [{"closed": true, "knots": [[50, 230], [60, 230], [60, 240], [50, 240]]}]});
            s.execute("layer.vectorMask.add", json!({"layer": x.0, "path": path})).unwrap();
        } else {
            change(&mut s, x, |l| l.mask = Some(mask_showing(Rect::new(50, 230, 60, 240))));
        }
        if stroked {
            change(&mut s, x, stroke);
        }
        assert_eq!(copy(&mut s, &[group], true)["offset"], json!([-95, -170]), "vector {vector}, stroke {stroked}");
    }
}

/// A hidden group has no place of its own, at any depth: alone it stays where it is, beside others it follows.
#[test]
fn a_hidden_group_does_not_decide_the_placement() {
    let (mut s, group, _, _) = group_of_two((300, 200), (20, 200));
    change(&mut s, group, |l| l.visible = false);
    assert_eq!(copy(&mut s, &[group], true)["offset"], json!([0, 0]));

    let (mut s, group, p, x) = group_of_two((300, 200), (20, 200));
    change(&mut s, p, |l| l.visible = false);
    change(&mut s, x, |l| l.visible = false);
    assert_eq!(copy(&mut s, &[group], true)["offset"], json!([0, 0]), "a group of hidden layers");

    for nested in [true, false] {
        let (mut s, ids) = docs(&[("P", 300, 200, 40, 40), ("X", 20, 200, 40, 40)]);
        let mut wrap = |ids: &[u64]| {
            s.execute("layer.select", json!({"layers": ids})).unwrap();
            LayerId(s.execute("layer.groupLayers", json!({})).unwrap()["layer"].as_u64().unwrap())
        };
        let hidden = wrap(&[ids[1].0]);
        let copied = if nested { vec![wrap(&[ids[0].0, hidden.0])] } else { vec![ids[0], hidden] };
        change(&mut s, hidden, |l| l.visible = false);
        assert_eq!(copy(&mut s, &copied, true)["offset"], json!(P_ALONE), "nested {nested}");
    }
}

/// A hidden or clipped layer that is copied itself, not as part of a group, counts.
#[test]
fn a_hidden_or_clipped_layer_copied_itself_counts() {
    for hidden in [true, false] {
        for alone in [true, false] {
            let (mut s, ids) = docs(&[("P", 300, 200, 40, 40), ("X", 20, 200, 40, 40)]);
            change(&mut s, ids[1], |l| if hidden { l.visible = false } else { l.clipped = true });
            let (layers, offset) = if alone { (&ids[1..], [59, -170]) } else { (&ids[..], BOTH) };
            assert_eq!(copy(&mut s, layers, true)["offset"], json!(offset), "hidden {hidden}, alone {alone}");
        }
    }
}

/// Measured in the reference application: a masked layer copied itself is placed by what its mask shows as well. A
/// disabled mask is ignored, and a layer whose mask hides all of it does not count.
#[test]
fn only_what_an_enabled_mask_shows_of_a_layer_is_placed() {
    let shows = Rect::new(50, 230, 60, 240);
    let hides_all = Rect::new(100, 100, 110, 110);
    for (case, grouped, shown, enabled, offset) in [
        ("group, disabled", true, shows, false, BOTH),
        ("group, hides all", true, hides_all, true, P_ALONE),
        ("selected", false, shows, true, [-95, -170]),
        ("selected, hides all", false, hides_all, true, P_ALONE),
    ] {
        let (mut s, group, p, x) = group_of_two((300, 200), (20, 200));
        change(&mut s, x, |l| l.mask = Some(photocraft_doc::LayerMask { enabled, ..mask_showing(shown) }));
        let layers = if grouped { vec![group] } else { vec![p, x] };
        assert_eq!(copy(&mut s, &layers, true)["offset"], json!(offset), "{case}");
    }
    // Pixels on the destination's canvas that the mask hides do not keep the layer there.
    let (mut s, ids) = docs(&[("X", 20, 20, 100, 200)]);
    change(&mut s, ids[0], |l| l.mask = Some(mask_showing(Rect::new(50, 200, 60, 210))));
    assert_eq!(copy(&mut s, &ids, true)["offset"], json!([44, -155]));
}

/// The mask of a fill that only follows its group (it is hidden, or clipped to a layer below) but is not linked would
/// stay behind when the copy moves (#27230): the copy keeps its place, as with a fill that counts. The same beside a
/// hidden group that holds it.
#[test]
fn a_fixed_mask_in_a_layer_that_only_follows_keeps_the_copy_in_place() {
    for (hidden, linked, offset) in [(false, true, [-170, -110]), (false, false, [0, 0]), (true, true, [-170, -110]), (true, false, [0, 0])] {
        let (mut s, ids) = docs(&[("P", 250, 150, 40, 20)]);
        let fill = masked_fill(&mut s, 260, 155);
        change(&mut s, fill, |l| {
            (l.visible, l.clipped) = (!hidden, !hidden);
            l.mask.as_mut().unwrap().linked = linked;
        });
        s.execute("layer.select", json!({"layers": [ids[0].0, fill.0]})).unwrap();
        let group = LayerId(s.execute("layer.groupLayers", json!({})).unwrap()["layer"].as_u64().unwrap());
        assert_eq!(s.documents()[0].doc.layer(group).unwrap().children().map(|c| c.len()), Some(2));
        assert_eq!(copy(&mut s, &[group], true)["offset"], json!(offset), "hidden {hidden}, linked {linked}");
    }
    for (linked, offset) in [(true, [-170, -110]), (false, [0, 0])] {
        let (mut s, ids) = docs(&[("P", 250, 150, 40, 20)]);
        let fill = masked_fill(&mut s, 260, 155);
        change(&mut s, fill, |l| l.mask.as_mut().unwrap().linked = linked);
        let group = LayerId(s.execute("layer.groupLayers", json!({"layer": fill.0})).unwrap()["layer"].as_u64().unwrap());
        change(&mut s, group, |l| l.visible = false);
        assert_eq!(copy(&mut s, &[ids[0], group], true)["offset"], json!(offset), "a hidden group beside P, linked {linked}");
    }
    // The hidden group's own mask, over pixels.
    for (linked, offset) in [(true, P_ALONE), (false, [0, 0])] {
        let (mut s, ids) = docs(&[("P", 300, 200, 40, 40), ("X", 20, 200, 40, 40)]);
        let group = LayerId(s.execute("layer.groupLayers", json!({"layer": ids[1].0})).unwrap()["layer"].as_u64().unwrap());
        change(&mut s, group, |l| {
            l.visible = false;
            l.mask = Some(photocraft_doc::LayerMask { linked, ..mask_showing(Rect::new(20, 200, 60, 240)) });
        });
        assert_eq!(copy(&mut s, &[ids[0], group], true)["offset"], json!(offset), "a hidden group's own mask, linked {linked}");
    }
}

/// A layer whose mask hides all of it does not count, so an adjustment layer copied with it is placed as on its own.
#[test]
fn a_masked_away_layer_does_not_stop_an_adjustment_from_being_centred() {
    let (mut s, ids) = docs(&[("P", 20, 20, 40, 20)]);
    change(&mut s, ids[0], |l| l.mask = Some(photocraft_doc::LayerMask::hide_all()));
    let invert = masked_invert(&mut s, 250, 150, 40, 20);
    assert_eq!(copy(&mut s, &[ids[0], invert], true)["offset"], json!([-170, -110]));
}
