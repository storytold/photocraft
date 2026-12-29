//! #14613: `layer.copyToDocument` with `artboard` puts the copy inside that artboard of the destination, at its
//! source position offset by the board's origin, and centres it in the board when that puts it wholly off the board.
use photocraft_doc::{Document, LayerId};
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

/// A source document (index 0) with a 50 x 50 layer "Top" at 175,125, a 20 x 20 layer "Edge" at 190,40 and a 10 x 10
/// layer "Low" at 10,270; and a destination "ab" (index 1, active) with the artboards "AB One" at 0,0 and "AB Two" at
/// 300,100, both 200 x 150, and a layer "Inside" on AB Two.
fn session() -> (Session, [LayerId; 3]) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "name": "source"})).unwrap();
    let mut ids = [LayerId(0); 3];
    for (slot, (name, x, y, side)) in ids.iter_mut().zip([("Top", 175, 125, 50), ("Edge", 190, 40, 20), ("Low", 10, 270, 10)]) {
        *slot = LayerId(s.execute("layer.new.layer", json!({"name": name})).unwrap()["layer"].as_u64().unwrap());
        paint(&mut s, *slot, Rect::from_xywh(x, y, side, side));
    }
    s.execute("file.new", json!({"width": 600, "height": 400, "name": "ab"})).unwrap();
    s.execute("layer.new.artboard", json!({"name": "AB One", "rect": [0, 0, 200, 150]})).unwrap();
    s.execute("layer.new.artboard", json!({"name": "AB Two", "rect": [300, 100, 200, 150]})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Inside"})).unwrap();
    (s, ids)
}

/// Paints `rect` of layer `id` opaque red.
fn paint(s: &mut Session, id: LayerId, rect: Rect) {
    s.edit("paint", |doc, _| {
        let surf = doc.layer_mut(id).and_then(photocraft_doc::Layer::surface_mut).ok_or_else(|| crate::EngineError::Other("no surface".into()))?;
        let n = surf.channels();
        let px: Vec<f32> = [1.0, 0.0, 0.0, 1.0].into_iter().take(n).collect();
        let data: Vec<f32> = std::iter::repeat_n(px, (rect.width() * rect.height()) as usize).flatten().collect();
        surf.write_region(rect, &data);
        Ok(())
    })
    .unwrap();
}

/// Copies the source's `layer` into "ab" with `params` added, and returns the copy's id.
fn copy(s: &mut Session, layer: LayerId, params: serde_json::Value) -> LayerId {
    s.set_active(0);
    let mut p = json!({"document": 1, "layers": [layer.0]});
    p.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
    let out = s.execute("layer.copyToDocument", p).unwrap();
    LayerId(out["layers"][0].as_u64().unwrap())
}

fn ab(s: &Session) -> &Document {
    &s.documents()[1].doc
}

fn board(s: &Session, name: &str) -> (LayerId, Rect) {
    ab(s).artboards().into_iter().find(|(_, n, _)| *n == name).map(|(id, _, b)| (id, b.rect)).unwrap()
}

fn bounds(s: &Session, id: LayerId) -> Rect {
    super::layer_copy_cmds::shown_bounds(ab(s).layer(id).unwrap()).unwrap()
}

#[test]
fn a_copy_into_an_artboard_keeps_its_place_relative_to_the_board() {
    let (mut s, [top, edge, _]) = session();
    let source = |s: &Session, id: LayerId| super::layer_copy_cmds::shown_bounds(s.documents()[0].doc.layer(id).unwrap()).unwrap();
    for (layer, name) in [(top, "AB One"), (edge, "AB Two")] {
        let id = copy(&mut s, layer, json!({"artboard": name}));
        let (board_id, rect) = board(&s, name);
        assert_eq!(ab(&s).artboard_of(id), Some(board_id), "{name}: the copy is inside the board");
        let (from, to) = (source(&s, layer), bounds(&s, id));
        assert_eq!((to.x0 - from.x0, to.y0 - from.y0), (rect.x0, rect.y0), "{name}: offset by the board's origin");
        assert_eq!(to.size(), from.size());
    }
}

#[test]
fn a_copy_that_would_land_off_the_board_is_centred_in_it() {
    let (mut s, [_, _, low]) = session();
    let id = copy(&mut s, low, json!({"artboard": "AB Two"}));
    let (board_id, rect) = board(&s, "AB Two");
    let to = bounds(&s, id);
    assert_eq!(ab(&s).artboard_of(id), Some(board_id));
    assert!(rect.contains_rect(&to), "{to:?} inside {rect:?}");
    let gap = |a: i32, b: i32| (a - b).abs();
    assert!(gap(to.x0 - rect.x0, rect.x1 - to.x1) <= 1 && gap(to.y0 - rect.y0, rect.y1 - to.y1) <= 1, "centred: {to:?} in {rect:?}");
}

#[test]
fn the_copy_goes_above_the_active_layer_on_the_board_or_on_top_of_the_board() {
    let (mut s, [top, _, _]) = session();
    let inside = ab(&s).walk().into_iter().find(|(_, _, l)| l.name == "Inside").map(|(_, _, l)| l.id).unwrap();
    let on_two = copy(&mut s, top, json!({"artboard": "AB Two"}));
    let (two, _) = board(&s, "AB Two");
    let children: Vec<LayerId> = ab(&s).layer(two).unwrap().children().unwrap().iter().map(|l| l.id).collect();
    let at = |id: LayerId| children.iter().position(|c| *c == id).unwrap();
    assert!(at(on_two) > at(inside), "above the active layer on that board: {children:?}");
    // The active layer is now the copy on AB Two: a copy into AB One goes on top of AB One's own layers.
    let on_one = copy(&mut s, top, json!({"artboard": "AB One"}));
    let (one, _) = board(&s, "AB One");
    assert_eq!(ab(&s).layer(one).unwrap().children().unwrap().last().map(|l| l.id), Some(on_one));
}

/// Two artboards "Same", the lower at 0,0 and the upper at 300,100. `artboardId` picks either one; the name alone
/// means the upper one, also in the step journaled for a pick by id, which holds no id.
#[test]
fn an_id_picks_one_of_several_artboards_of_a_name_and_the_name_means_the_topmost() {
    let (mut s, [top, _, _]) = session();
    let boards: Vec<(LayerId, Rect)> = ab(&s).artboards().into_iter().map(|(id, _, b)| (id, b.rect)).collect();
    s.edit("rename", |doc, _| {
        for (id, _) in &boards {
            doc.layer_mut(*id).ok_or_else(|| crate::EngineError::Other("no board".into()))?.name = "Same".into();
        }
        Ok(())
    })
    .unwrap();
    let [lower, upper] = boards[..] else { panic!("two boards") };
    let source = super::layer_copy_cmds::shown_bounds(s.documents()[0].doc.layer(top).unwrap()).unwrap();
    for (params, (id, rect)) in [(json!({"artboardId": lower.0.0}), lower), (json!({"artboardId": upper.0.0}), upper), (json!({"artboard": "Same"}), upper)] {
        let copy = copy(&mut s, top, params.clone());
        assert_eq!(ab(&s).artboard_of(copy), Some(id), "{params}");
        let to = bounds(&s, copy);
        assert_eq!((to.x0 - source.x0, to.y0 - source.y0), (rect.x0, rect.y0), "{params}: offset by that board's origin");
        let step = &s.journal.last().unwrap().1;
        assert_eq!((step.get("artboard"), step.get("artboardId")), (Some(&json!("Same")), None), "{params}");
    }
}

/// The destination's tab moves while the copy runs as a job: the step still names the artboard picked by id.
#[test]
fn a_tab_moved_during_the_copy_keeps_the_artboards_name_in_the_step() {
    let (mut s, [top, _, _]) = session();
    s.execute("file.new", json!({"width": 20, "height": 20, "name": "spare"})).unwrap();
    let (one, _) = board(&s, "AB One");
    s.set_active(0);
    let job = match s.start("layer.copyToDocument", json!({"document": 1, "layers": [top.0], "artboardId": one.0})).unwrap() {
        crate::jobs::Started::Job(id) => id,
        crate::jobs::Started::Done(v) => panic!("expected a background job, ran inline: {v}"),
    };
    assert_eq!(s.move_document(1, 2), Some(2));
    let began = std::time::Instant::now();
    let event = loop {
        if let Some(e) = s.poll_jobs().into_iter().find(|e| e.id == job) {
            break e;
        }
        assert!(began.elapsed() < std::time::Duration::from_secs(60), "the copy job did not finish");
        std::thread::sleep(std::time::Duration::from_millis(2));
    };
    assert!(matches!(event.outcome, crate::jobs::JobOutcome::Done(_)), "{:?}", event.outcome);
    let (id, step) = s.journal.last().unwrap();
    assert_eq!(id, "layer.copyToDocument");
    assert_eq!((step.get("artboard"), step.get("artboardId")), (Some(&json!("AB One")), None));
}

#[test]
fn a_name_that_is_not_an_artboard_of_the_destination_is_an_error() {
    let (mut s, [top, _, _]) = session();
    let count = ab(&s).layer_count();
    s.set_active(0);
    for artboard in [json!("Nope"), json!("Top"), json!(3), json!(["AB One"])] {
        let err = s.execute("layer.copyToDocument", json!({"document": 1, "layers": [top.0], "artboard": artboard}));
        assert!(err.is_err(), "{artboard}");
    }
    let inside = ab(&s).walk().into_iter().find(|(_, _, l)| l.name == "Inside").map(|(_, _, l)| l.id.0).unwrap();
    for id in [json!(inside), json!(u64::MAX), json!(-1), json!("AB One")] {
        let err = s.execute("layer.copyToDocument", json!({"document": 1, "layers": [top.0], "artboardId": id}));
        assert!(err.is_err(), "{id}");
    }
    assert_eq!(ab(&s).layer_count(), count, "nothing is copied");
}

/// A board far out on the destination: measuring the copy against it in place would overflow; the copy is centred in it.
#[test]
fn a_board_near_the_coordinate_limit_still_takes_the_copy() {
    let (mut s, [top, _, _]) = session();
    s.execute("layer.new.artboard", json!({"name": "Far", "rect": [2_147_483_500_i64, 0, 100, 100], "exactFit": true})).unwrap();
    let id = copy(&mut s, top, json!({"artboard": "Far"}));
    let (board_id, rect) = board(&s, "Far");
    assert_eq!(ab(&s).artboard_of(id), Some(board_id));
    assert!(rect.contains_rect(&bounds(&s, id)), "{:?} inside {rect:?}", bounds(&s, id));
}

/// Two clipped layers copied without their base onto an empty board: the lower copy becomes the base, the upper one
/// still clips to it.
#[test]
fn clipped_copies_on_an_empty_board_clip_to_the_lowest_copy() {
    let (mut s, [top, edge, _]) = session();
    s.set_active(0);
    s.edit("clip", |doc, _| {
        for id in [top, edge] {
            doc.layer_mut(id).ok_or_else(|| crate::EngineError::Other("no layer".into()))?.clipped = true;
        }
        Ok(())
    })
    .unwrap();
    let out = s.execute("layer.copyToDocument", json!({"document": 1, "layers": [top.0, edge.0], "artboard": "AB One"})).unwrap();
    let (one, _) = board(&s, "AB One");
    let clipped: Vec<bool> = ab(&s).layer(one).unwrap().children().unwrap().iter().map(|l| l.clipped).collect();
    assert_eq!(out["layers"].as_array().map(Vec::len), Some(2));
    assert_eq!(clipped, [false, true], "the lowest copy is the base, the next clips to it");
}

/// An artboard can't go inside another: copying one into a board is refused and copies nothing.
#[test]
fn an_artboard_is_not_copied_into_an_artboard() {
    let (mut s, _) = session();
    s.set_active(0);
    let src_board = s.execute("layer.new.artboard", json!({"name": "Source board", "rect": [0, 0, 100, 100]})).unwrap()["layer"].as_u64().unwrap();
    let count = ab(&s).layer_count();
    assert!(s.execute("layer.copyToDocument", json!({"document": 1, "layers": [src_board], "artboard": "AB One"})).is_err());
    assert_eq!(ab(&s).layer_count(), count, "nothing is copied");
    assert_eq!(ab(&s).artboards().len(), 2);
}

/// A copy with no pixel bounds (type with no ink) keeps its place relative to the board: with nothing measured it is not
/// taken to be wholly off the board and centred.
#[test]
fn a_copy_without_pixel_bounds_keeps_its_place_on_the_board() {
    let (mut s, _) = session();
    s.set_active(0);
    let blank = s
        .edit("blank type", |doc, _| {
            let text = photocraft_doc::TextLayer { text: " ".into(), transform: photocraft_geom::Affine::translate(30.0, 20.0), ..Default::default() };
            let layer = photocraft_doc::Layer::new("Blank", photocraft_doc::LayerContent::Text(text));
            let id = layer.id;
            doc.layers.push(layer);
            Ok(id)
        })
        .unwrap();
    assert!(super::layer_copy_cmds::shown_bounds(s.documents()[0].doc.layer(blank).unwrap()).is_none(), "the type has no pixel bounds");
    let id = copy(&mut s, blank, json!({"artboard": "AB Two"}));
    let (_, rect) = board(&s, "AB Two");
    let photocraft_doc::LayerContent::Text(t) = &ab(&s).layer(id).unwrap().content else { panic!("a type copy") };
    assert_eq!((t.transform.m[4], t.transform.m[5]), (30.0 + f64::from(rect.x0), 20.0 + f64::from(rect.y0)), "offset by the board's origin only");
}

/// A mask that reaches past the layer's pixels moves with the copy, linked or not: a board that would push it past the
/// coordinates a layer can have refuses the copy, and nothing is copied.
#[test]
fn a_mask_past_the_coordinate_limit_refuses_the_copy() {
    for linked in [true, false] {
        let (mut s, [top, _, _]) = session();
        s.set_active(0);
        s.edit("mask", |doc, _| {
            let mut mask = photocraft_doc::LayerMask::reveal_all();
            mask.linked = linked;
            mask.surface.write_region(Rect::from_xywh(300, 130, 10, 10), &[0.0; 100]);
            doc.layer_mut(top).ok_or_else(|| crate::EngineError::Other("no layer".into()))?.mask = Some(mask);
            Ok(())
        })
        .unwrap();
        s.set_active(1);
        s.execute("layer.new.artboard", json!({"name": "Far", "rect": [2_147_483_500_i64, 0, 100, 100], "exactFit": true})).unwrap();
        let count = ab(&s).layer_count();
        s.set_active(0);
        assert!(s.execute("layer.copyToDocument", json!({"document": 1, "layers": [top.0], "artboard": "Far"})).is_err(), "linked {linked}");
        assert_eq!(ab(&s).layer_count(), count, "nothing is copied");
    }
}

/// A copy with no pixel bounds measures nothing that could pass the coordinate limit: the source canvas it is placed by
/// does not move with it, so a board near the limit still takes it.
#[test]
fn a_copy_without_pixel_bounds_goes_into_a_board_near_the_coordinate_limit() {
    let (mut s, _) = session();
    s.set_active(0);
    let blank = s
        .edit("blank type", |doc, _| {
            let text = photocraft_doc::TextLayer { text: " ".into(), transform: photocraft_geom::Affine::translate(30.0, 20.0), ..Default::default() };
            let layer = photocraft_doc::Layer::new("Blank", photocraft_doc::LayerContent::Text(text));
            let id = layer.id;
            doc.layers.push(layer);
            Ok(id)
        })
        .unwrap();
    s.set_active(1);
    s.execute("layer.new.artboard", json!({"name": "Far", "rect": [2_147_483_500_i64, 0, 100, 100], "exactFit": true})).unwrap();
    let id = copy(&mut s, blank, json!({"artboard": "Far"}));
    let (board_id, rect) = board(&s, "Far");
    assert_eq!(ab(&s).artboard_of(id), Some(board_id));
    let photocraft_doc::LayerContent::Text(t) = &ab(&s).layer(id).unwrap().content else { panic!("a type copy") };
    assert_eq!(t.transform.m[4], 30.0 + f64::from(rect.x0), "offset by the board's origin");
}

/// Duplicate Layer with Artboard = Canvas (`centerOutside`, no `artboard`) while ab's active layer is on AB Two: the
/// same as picking AB Two. Top (175,125) keeps its place relative to AB Two's origin (475,225, spec 4.3) above the
/// active layer; Low (10,270), wholly off AB Two that way, is centred in AB Two.
#[test]
fn canvas_with_the_active_layer_on_a_board_copies_into_that_board() {
    let (mut s, [top, _, low]) = session();
    let inside = ab(&s).walk().into_iter().find(|(_, _, l)| l.name == "Inside").map(|(_, _, l)| l.id).unwrap();
    let (two, rect) = board(&s, "AB Two");
    let id = copy(&mut s, top, json!({"centerOutside": true, "activate": false}));
    assert_eq!(ab(&s).artboard_of(id), Some(two), "the copy is inside the active layer's board");
    let to = bounds(&s, id);
    assert_eq!((to.x0, to.y0), (475, 225), "offset by the board's origin");
    let children: Vec<LayerId> = ab(&s).layer(two).unwrap().children().unwrap().iter().map(|l| l.id).collect();
    let at = |id: LayerId| children.iter().position(|c| *c == id).unwrap();
    assert_eq!(at(id), at(inside) + 1, "directly above the active layer: {children:?}");
    let id = copy(&mut s, low, json!({"centerOutside": true}));
    let to = bounds(&s, id);
    assert_eq!(ab(&s).artboard_of(id), Some(two));
    assert_eq!(to, Rect::from_xywh(394, 170, 10, 10), "centred in {rect:?}, a pixel short to the right (#27139)");
}

/// The neighbours keep today's placement: a plain copy (a drag, no `centerOutside`) keeps its canvas coordinates, and
/// with the artboard itself active (not measured) the copy is not moved by the board's origin.
#[test]
fn canvas_without_an_active_layer_on_a_board_keeps_the_canvas_place() {
    let (mut s, [top, _, _]) = session();
    let id = copy(&mut s, top, json!({}));
    assert_eq!((bounds(&s, id).x0, bounds(&s, id).y0), (175, 125), "a drag keeps the canvas coordinates");
    let (two, _) = board(&s, "AB Two");
    s.set_active(1);
    s.execute("layer.select", json!({"layer": two.0})).unwrap();
    let id = copy(&mut s, top, json!({"centerOutside": true}));
    assert_eq!((bounds(&s, id).x0, bounds(&s, id).y0), (175, 125), "the board itself active: canvas coordinates");
}

#[test]
fn a_group_mask_cannot_hide_pixels_that_would_overflow_the_board_offset() {
    let (mut s, [top, _, _]) = session();
    s.set_active(0);
    // Only the near patch shows. The original pixels at x = 175 still move with it.
    let near = Rect::from_xywh(10, 10, 10, 10);
    paint(&mut s, top, near);
    let group = LayerId(s.execute("layer.groupLayers", json!({"layer": top.0})).unwrap()["layer"].as_u64().unwrap());
    s.edit("Clip group", |doc, _| {
        let mut mask = photocraft_doc::LayerMask::hide_all();
        mask.surface.fill_rect(near, &[1.0]);
        doc.layer_mut(group).unwrap().mask = Some(mask);
        Ok(())
    })
    .unwrap();
    s.set_active(1);
    s.execute("layer.new.artboard", json!({"name": "Far", "rect": [2_147_483_500_i64, 0, 100, 100], "exactFit": true})).unwrap();
    let count = ab(&s).layer_count();
    s.set_active(0);
    let err = s.execute("layer.copyToDocument", json!({"document": 1, "layers": [group.0], "artboard": "Far", "centerOutside": true})).unwrap_err();
    assert!(err.to_string().contains("outside the coordinates"), "{err}");
    assert_eq!(ab(&s).layer_count(), count);
}

#[test]
fn a_masked_fill_is_centred_on_the_destination_board_and_keeps_the_source_active() {
    let (mut s, _) = session();
    let (two, rect) = board(&s, "AB Two");
    s.set_active(0);
    s.execute("select.rect", json!({"x":250, "y":180, "width":40, "height":20})).unwrap();
    let fill = LayerId(s.execute("layer.newFillLayer.solidColor", json!({"color":"#3366cc"})).unwrap()["layer"].as_u64().unwrap());
    let id = copy(&mut s, fill, json!({"centerOutside":true, "activate":false, "artboard":"AB Two"}));
    assert_eq!(s.active_index(), Some(0));
    assert_eq!(ab(&s).artboard_of(id), Some(two));
    let mask = ab(&s).layer(id).unwrap().mask.as_ref().unwrap().surface.content_bounds();
    assert_eq!(mask.x0 - rect.x0, rect.x1 - mask.x1);
    assert_eq!(mask.y0 - rect.y0, rect.y1 - mask.y1);
}

/// Clear pixels that keep a colour are not part of what shows, but the copy moves them: a board or an offset that would
/// push them past the coordinates a layer can have refuses the copy, though the visible pixels would fit. The offset is
/// one `point` accepts (within 10⁷ pixels), so the clear pixels lie near the limit.
#[test]
fn clear_pixels_with_a_colour_past_the_coordinate_limit_refuse_the_copy() {
    let (mut s, _) = session();
    s.set_active(1);
    s.execute("layer.new.artboard", json!({"name": "Far", "rect": [2_147_483_500_i64, 0, 100, 100], "exactFit": true})).unwrap();
    let count = ab(&s).layer_count();
    for (clear, place) in
        [(Rect::from_xywh(380, 40, 20, 20), json!({"artboard": "Far"})), (Rect::from_xywh(2_140_000_000, 40, 20, 20), json!({"offset": [10_000_000, 0]}))]
    {
        s.set_active(0);
        let id = LayerId(s.execute("layer.new.layer", json!({"name": "Clear"})).unwrap()["layer"].as_u64().unwrap());
        paint(&mut s, id, Rect::from_xywh(10, 10, 10, 10));
        s.edit("clear colour", |doc, _| {
            let surf = doc.layer_mut(id).and_then(photocraft_doc::Layer::surface_mut).ok_or_else(|| crate::EngineError::Other("no surface".into()))?;
            let px: Vec<f32> = [1.0, 0.0, 0.0, 0.0].into_iter().take(surf.channels()).cycle().take(surf.channels() * 400).collect();
            surf.write_region(clear, &px);
            Ok(())
        })
        .unwrap();
        let shown = super::layer_copy_cmds::shown_bounds(s.documents()[0].doc.layer(id).unwrap()).unwrap();
        assert_eq!(shown, Rect::from_xywh(10, 10, 10, 10), "{place}: only the opaque pixels show");
        let mut p = json!({"document": 1, "layers": [id.0]});
        p.as_object_mut().unwrap().extend(place.as_object().unwrap().clone());
        let err = s.execute("layer.copyToDocument", p).unwrap_err();
        assert!(err.to_string().contains("outside the coordinates"), "{place}: {err}");
        assert_eq!(ab(&s).layer_count(), count, "{place}: nothing is copied");
    }
}

/// The same for `layer.duplicate` into an artboard of the layer's own document: without the clear pixels the board takes
/// the copy.
#[test]
fn clear_pixels_with_a_colour_past_the_coordinate_limit_refuse_the_duplicate() {
    let (mut s, [_, _, low]) = session();
    s.set_active(0);
    s.execute("layer.new.artboard", json!({"name": "Far", "rect": [2_147_483_500_i64, 0, 100, 400], "exactFit": true})).unwrap();
    s.execute("layer.select", json!({"layers": [low.0]})).unwrap();
    s.execute("layer.duplicate", json!({"artboard": "Far"})).unwrap();
    s.edit("clear colour", |doc, _| {
        let surf = doc.layer_mut(low).and_then(photocraft_doc::Layer::surface_mut).ok_or_else(|| crate::EngineError::Other("no surface".into()))?;
        let px: Vec<f32> = [1.0, 0.0, 0.0, 0.0].into_iter().take(surf.channels()).cycle().take(surf.channels() * 400).collect();
        surf.write_region(Rect::from_xywh(380, 40, 20, 20), &px);
        Ok(())
    })
    .unwrap();
    let count = s.documents()[0].doc.layer_count();
    s.execute("layer.select", json!({"layers": [low.0]})).unwrap();
    let err = s.execute("layer.duplicate", json!({"artboard": "Far"})).unwrap_err();
    assert!(err.to_string().contains("outside the coordinates"), "{err}");
    assert_eq!(s.documents()[0].doc.layer_count(), count, "nothing is copied");
}

/// A hidden layer in a group has no say in where the group lands, but it moves with it: a board that would push it past
/// the coordinates a layer can have refuses the copy.
#[test]
fn a_hidden_layer_past_the_coordinate_limit_refuses_its_groups_copy() {
    let (mut s, [top, edge, _]) = session();
    s.set_active(0);
    paint(&mut s, edge, Rect::from_xywh(380, 40, 20, 20));
    s.execute("layer.select", json!({"layers": [top.0, edge.0]})).unwrap();
    let group = LayerId(s.execute("layer.groupLayers", json!({})).unwrap()["layer"].as_u64().unwrap());
    s.edit("hide", |doc, _| {
        doc.layer_mut(edge).ok_or_else(|| crate::EngineError::Other("no layer".into()))?.visible = false;
        Ok(())
    })
    .unwrap();
    s.set_active(1);
    s.execute("layer.new.artboard", json!({"name": "Far", "rect": [2_147_483_500_i64, 0, 100, 100], "exactFit": true})).unwrap();
    let count = ab(&s).layer_count();
    s.set_active(0);
    assert!(s.execute("layer.copyToDocument", json!({"document": 1, "layers": [group.0], "artboard": "Far"})).is_err());
    assert_eq!(ab(&s).layer_count(), count, "nothing is copied");
}

/// #27140: `layer.duplicate` into one of several same-named artboards of its own document by id journals that id, since
/// the name alone would mean the topmost one; a pick of the topmost one, or by name, journals the name.
#[test]
fn a_duplicate_into_a_lower_artboard_of_a_shared_name_keeps_its_id_in_the_step() {
    let (mut s, [..]) = session();
    s.edit("rename", |doc, _| {
        for (id, _, _) in doc.artboards().into_iter().map(|(id, n, b)| (id, n.to_string(), b.rect)).collect::<Vec<_>>() {
            doc.layer_mut(id).ok_or_else(|| crate::EngineError::Other("no board".into()))?.name = "Same".into();
        }
        Ok(())
    })
    .unwrap();
    let boards: Vec<LayerId> = ab(&s).artboards().into_iter().map(|(id, ..)| id).collect();
    let [lower, upper] = boards[..] else { panic!("two boards") };
    let inside = ab(&s).layers.iter().flat_map(|l| l.children().unwrap_or_default()).last().map(|l| l.id).unwrap();
    for (params, step) in [
        (json!({"artboardId": lower.0}), json!({"artboardId": lower.0})),
        (json!({"artboardId": upper.0}), json!({"artboard": "Same"})),
        (json!({"artboard": "Same"}), json!({"artboard": "Same"})),
    ] {
        s.set_active(1);
        s.execute("layer.select", json!({"layers": [inside.0]})).unwrap();
        s.execute("layer.duplicate", params.clone()).unwrap();
        let (id, recorded) = s.journal.last().unwrap();
        assert_eq!(id, "layer.duplicate");
        assert_eq!(recorded.get("artboard"), step.get("artboard"), "{params}");
        assert_eq!(recorded.get("artboardId"), step.get("artboardId"), "{params}");
    }
}
