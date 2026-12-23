//! #28103: an artboard duplicated into another document (`layer.copyToDocument` with `centerOutside`) lands beside what
//! is there and grows the canvas to hold it. The places and sizes were measured in the reference application.
use photocraft_doc::{Layer, LayerContent, LayerId};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::Session;

fn board(s: &mut Session, rect: [i64; 4]) -> LayerId {
    LayerId(s.execute("layer.new.artboard", json!({"rect": rect, "exactFit": true})).unwrap()["layer"].as_u64().unwrap())
}

fn pixels(s: &mut Session, parent: Option<LayerId>, rect: Rect) -> LayerId {
    s.edit("pixels", |doc, _| {
        let mut surface = Surface::new(doc.pixel_format());
        surface.fill_rect(rect, &[1.0, 0.0, 0.0, 1.0]);
        let l = Layer::new("Pixels", LayerContent::Raster(surface));
        let id = l.id;
        match parent {
            Some(p) => doc.layer_mut(p).and_then(Layer::children_mut).unwrap().push(l),
            None => doc.layers.push(l),
        }
        Ok(id)
    })
    .unwrap()
}

/// A source (index 0) with `boards`, each holding a 30 x 30 layer 10 px in from its top left, and an empty, active
/// `width` x `height` destination (index 1).
fn session(boards: &[[i64; 4]], (width, height): (u32, u32)) -> (Session, Vec<LayerId>) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 700, "height": 700, "background": "transparent"})).unwrap();
    let ids = boards
        .iter()
        .map(|r| {
            let id = board(&mut s, *r);
            pixels(&mut s, Some(id), Rect::from_xywh(r[0] as i32 + 10, r[1] as i32 + 10, 30, 30));
            id
        })
        .collect();
    s.execute("file.new", json!({"width": width, "height": height, "background": "transparent"})).unwrap();
    (s, ids)
}

/// Duplicates `layers` and returns the canvas size and the copies' artboard rectangles as `[x, y, w, h]`.
fn duplicate(s: &mut Session, layers: &[LayerId], more: Value) -> ((u32, u32), Vec<[i64; 4]>) {
    let mut p = json!({"source": 0, "document": 1, "layers": layers.iter().map(|l| l.0).collect::<Vec<_>>(), "centerOutside": true, "activate": false});
    p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    let out = s.execute("layer.copyToDocument", p).unwrap();
    let doc = &s.documents()[1].doc;
    let rects = out["layers"].as_array().unwrap().iter().map(|id| {
        let copy = doc.layer(LayerId(id.as_u64().unwrap())).unwrap();
        let r = copy.artboard().unwrap().rect;
        let inside = super::layer_copy_cmds::shown_bounds(&copy.children().unwrap()[0]).unwrap();
        assert_eq!(inside, Rect::from_xywh(r.x0 + 10, r.y0 + 10, 30, 30), "the layer moves with its artboard");
        [r.x0.into(), r.y0.into(), r.width().into(), r.height().into()]
    });
    ((doc.size.width, doc.size.height), rects.collect())
}

#[test]
fn into_a_document_without_artboards_it_lands_right_of_its_source_place() {
    for (source, canvas, x, grown) in [
        ([300, 100, 200, 150], (400, 300), 600, (1200, 300)),
        ([300, 100, 200, 150], (800, 600), 600, (800, 600)),
        ([210, 100, 200, 150], (400, 300), 510, (800, 300)),
        ([1000, 100, 200, 150], (400, 300), 1300, (1600, 300)),
        ([350, 250, 200, 150], (400, 300), 650, (1200, 600)),
        ([0, 500, 100, 100], (400, 300), 200, (400, 900)),
    ] {
        let (mut s, ids) = session(&[source], canvas);
        let [_, y, w, h] = source;
        assert_eq!(duplicate(&mut s, &ids, json!({})), (grown, vec![[x, y, w, h]]), "{source:?} into {canvas:?}");
    }
}

#[test]
fn beside_artboards_it_lands_right_of_everything_shown_there() {
    let source = [40, 220, 80, 60];
    let (mut s, ids) = session(&[source], (1000, 600));
    board(&mut s, [0, 0, 200, 150]);
    let loose = pixels(&mut s, None, Rect::from_xywh(980, 580, 10, 10));
    s.execute("layer.hideLayers", json!({"layer": loose.0})).unwrap();
    assert_eq!(duplicate(&mut s, &ids, json!({})), ((1000, 600), vec![[300, 45, 80, 60]]), "a hidden layer doesn't count");

    let (mut s, ids) = session(&[source], (1000, 600));
    board(&mut s, [0, 0, 200, 150]);
    pixels(&mut s, None, Rect::from_xywh(980, 580, 10, 10));
    assert_eq!(duplicate(&mut s, &ids, json!({})), ((2000, 600), vec![[1090, 265, 80, 60]]));
}

#[test]
fn several_artboards_keep_together_beside_others_only() {
    let sources = [[0, 0, 100, 100], [150, 20, 60, 80]];
    let (mut s, ids) = session(&sources, (1000, 600));
    assert_eq!(duplicate(&mut s, &ids, json!({})), ((1000, 600), vec![[200, 0, 100, 100], [310, 20, 60, 80]]));
    let (mut s, ids) = session(&sources, (1000, 600));
    board(&mut s, [0, 0, 200, 150]);
    pixels(&mut s, None, Rect::from_xywh(980, 580, 10, 10));
    assert_eq!(duplicate(&mut s, &ids, json!({})), ((2000, 600), vec![[1090, 245, 100, 100], [1240, 265, 60, 80]]));
}

#[test]
fn one_undo_removes_the_artboard_and_the_growth() {
    let (mut s, ids) = session(&[[300, 100, 200, 150]], (400, 300));
    let top = pixels(&mut s, None, Rect::from_xywh(175, 125, 50, 50));
    assert_eq!(duplicate(&mut s, &ids, json!({})).0, (1200, 300));
    let shown = |s: &Session| super::layer_copy_cmds::shown_bounds(s.documents()[1].doc.layer(top).unwrap());
    assert_eq!(shown(&s), Some(Rect::from_xywh(175, 125, 50, 50)), "the layer there keeps its place");
    s.set_active(1);
    s.execute("edit.undo", json!({})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert_eq!((doc.size.width, doc.size.height, doc.artboards().len()), (400, 300, 0));
}

/// A drag keeps its drop place; the canvas grows just enough to show the board, also to the left.
#[test]
fn a_dragged_artboard_is_on_the_canvas_too() {
    let (mut s, ids) = session(&[[300, 100, 200, 150]], (400, 300));
    assert_eq!(duplicate(&mut s, &ids, json!({"centerOutside": false})), ((500, 300), vec![[300, 100, 200, 150]]));
    let (mut s, ids) = session(&[[300, 100, 200, 150]], (400, 300));
    s.active_mut().unwrap().color_samplers.push([10.5, 20.5]);
    assert_eq!(duplicate(&mut s, &ids, json!({"centerOutside": false, "offset": [-350, 0]})), ((450, 300), vec![[0, 100, 200, 150]]));
    assert_eq!(s.documents()[1].color_samplers, [[60.5, 20.5]], "the points follow the shift");
}

/// An unlinked mask on the board's layer goes along, so the copy shows what the source shows, and stays unlinked.
#[test]
fn an_unlinked_mask_moves_with_the_artboard() {
    let (mut s, ids) = session(&[[300, 100, 200, 150]], (400, 300));
    s.set_active(0);
    s.edit("mask", |doc, _| {
        let mut mask = photocraft_doc::LayerMask::hide_all();
        mask.surface.fill_rect(Rect::from_xywh(310, 110, 30, 30), &[1.0]);
        mask.linked = false;
        doc.layer_mut(ids[0]).and_then(Layer::children_mut).unwrap()[0].mask = Some(mask);
        Ok(())
    })
    .unwrap();
    // `duplicate` checks that the layer still shows at its place on the board.
    duplicate(&mut s, &ids, json!({}));
    let doc = &s.documents()[1].doc;
    let copy = doc.layer(doc.artboards()[0].0).unwrap();
    assert!(!copy.children().unwrap()[0].mask.as_ref().unwrap().linked);
}

/// Near the end of the coordinate range there is no room beside the board: refused, and nothing is copied.
#[test]
fn a_board_without_room_is_refused() {
    let (mut s, ids) = session(&[[2_147_483_400, 0, 100, 100]], (400, 300));
    let state = |s: &Session| (s.documents()[1].doc.size, s.documents()[1].doc.layer_count(), s.documents()[1].doc.artboards().len());
    let before = state(&s);
    let p = json!({"source": 0, "document": 1, "layers": [ids[0].0], "centerOutside": true});
    assert!(s.execute("layer.copyToDocument", p).is_err());
    assert_eq!(state(&s), before);
}

/// A hidden layer inside a visible group beside the board shows nothing, so it doesn't count either.
#[test]
fn a_hidden_layer_in_a_group_there_does_not_count() {
    let (mut s, ids) = session(&[[40, 220, 80, 60]], (1000, 600));
    board(&mut s, [0, 0, 200, 150]);
    let loose = pixels(&mut s, None, Rect::from_xywh(980, 580, 10, 10));
    s.edit("group", |doc, _| {
        let mut hidden = doc.remove(loose).unwrap();
        hidden.visible = false;
        doc.layers.push(Layer::group("Group", vec![hidden]));
        Ok(())
    })
    .unwrap();
    assert_eq!(duplicate(&mut s, &ids, json!({})), ((1000, 600), vec![[300, 45, 80, 60]]));
}

/// The type record a PSD export writes keeps the size the copy has at the destination's resolution.
#[test]
fn type_on_the_artboard_is_stored_at_the_destinations_resolution() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 700, "height": 700, "resolution": 72, "background": "transparent"})).unwrap();
    let source = board(&mut s, [300, 100, 200, 150]);
    let text = LayerId(s.execute("type.create", json!({"text": "H", "size": 24, "x": 320, "y": 150})).unwrap()["layer"].as_u64().unwrap());
    s.edit("onto the board", |doc, _| {
        let layer = doc.remove(text).unwrap();
        doc.layer_mut(source).and_then(Layer::children_mut).unwrap().push(layer);
        Ok(())
    })
    .unwrap();
    s.execute("file.new", json!({"width": 400, "height": 300, "resolution": 300, "background": "transparent"})).unwrap();
    s.execute("layer.copyToDocument", json!({"source": 0, "document": 1, "layers": [source.0], "centerOutside": true})).unwrap();
    let doc = &s.documents()[1].doc;
    let copy = doc.layer(doc.artboards()[0].0).unwrap().children().unwrap().iter().find_map(|l| match &l.content {
        LayerContent::Text(t) => Some(t),
        _ => None,
    });
    let copy = copy.unwrap();
    let stored = photocraft_text::psd::text_layer_from_tysh(copy.psd_raw.as_deref().unwrap(), 300.0).unwrap();
    assert!(
        (stored.runs[0].style.size_pt - copy.runs[0].style.size_pt).abs() < 0.01,
        "{} pt, not {}",
        stored.runs[0].style.size_pt,
        copy.runs[0].style.size_pt
    );
}

/// Past the largest canvas or the coordinates a board can move in there is no place that shows it: refused, and the
/// destination stays as it is.
#[test]
fn an_artboard_the_canvas_can_not_reach_is_refused() {
    for x in [299_800, 1_073_741_700] {
        let (mut s, ids) = session(&[[x, 0, 100, 100]], (400, 300));
        let p = json!({"source": 0, "document": 1, "layers": [ids[0].0], "centerOutside": true});
        assert!(s.execute("layer.copyToDocument", p).is_err(), "{x}");
        let doc = &s.documents()[1].doc;
        assert_eq!((doc.size.width, doc.size.height, doc.artboards().len()), (400, 300, 0), "{x}");
    }
}

/// The place was chosen beside what the destination held as the copy began: with an artboard there by the time it lands,
/// the copy fails instead of landing on top of it.
#[test]
fn a_copy_does_not_land_on_an_artboard_added_meanwhile() {
    let (mut s, ids) = session(&[[300, 100, 200, 150]], (400, 300));
    s.set_active(0);
    let p = json!({"source": 0, "document": 1, "layers": [ids[0].0], "centerOutside": true});
    let crate::jobs::Started::Job(id) = s.start("layer.copyToDocument", p).unwrap() else { panic!("expected a background job") };
    s.set_active(1);
    board(&mut s, [600, 100, 200, 150]);
    let started = std::time::Instant::now();
    let event = loop {
        if let Some(e) = s.poll_jobs().into_iter().find(|e| e.id == id) {
            break e;
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(60), "the copy job did not finish");
        std::thread::sleep(std::time::Duration::from_millis(2));
    };
    let crate::jobs::JobOutcome::Failed(why) = &event.outcome else { panic!("the copy landed: {:?}", event.outcome) };
    assert!(why.contains("changed while the layers were copied"), "{why}");
    assert_eq!(s.documents()[1].doc.artboards().len(), 1);
}

/// A shape there counts with its part past the canvas, which the growth brings into view.
#[test]
fn a_shape_past_the_canvas_there_counts_in_full() {
    let (mut s, ids) = session(&[[40, 220, 80, 60]], (1000, 600));
    board(&mut s, [0, 0, 200, 150]);
    let shape = s.execute("shape.create", json!({"kind": "rect", "rect": [980, 0, 300, 150], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
    s.edit("off the board", |doc, _| {
        let layer = doc.remove(LayerId(shape)).unwrap();
        doc.layers.push(layer);
        Ok(())
    })
    .unwrap();
    assert_eq!(duplicate(&mut s, &ids, json!({})), ((2000, 600), vec![[1380, 45, 80, 60]]));
}
