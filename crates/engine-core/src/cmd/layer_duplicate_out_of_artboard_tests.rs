//! #28104: Duplicate Layer into another document (`layer.copyToDocument` with `centerOutside`) keeps the place a layer
//! has inside its artboard. The expected rectangles were measured in the reference application.
use photocraft_doc::{Layer, LayerContent, LayerId};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::Session;

struct Scene {
    s: Session,
    /// The source's artboard "Two" at 300,100.
    two: LayerId,
    in_one: LayerId,
    in_two: LayerId,
    /// Reaches past the top left of its artboard.
    part: LayerId,
    /// Inside "Two", past the right edge of the 400 x 300 destination.
    far: LayerId,
    /// On no artboard.
    loose: LayerId,
}

fn add(s: &mut Session, name: &str, parent: Option<LayerId>, rect: Rect) -> LayerId {
    s.edit("add", |doc, active| {
        let mut surface = Surface::new(doc.pixel_format());
        surface.fill_rect(rect, &[1.0, 0.0, 0.0, 1.0]);
        let l = Layer::new(name, LayerContent::Raster(surface));
        let id = l.id;
        match parent {
            Some(p) => doc.layer_mut(p).and_then(Layer::children_mut).unwrap().push(l),
            None => doc.layers.push(l),
        }
        *active = Some(id);
        Ok(id)
    })
    .unwrap()
}

fn artboard(s: &mut Session, name: &str, rect: [i64; 4]) -> LayerId {
    LayerId(s.execute("layer.new.artboard", json!({"name": name, "rect": rect, "exactFit": true})).unwrap()["layer"].as_u64().unwrap())
}

/// The source (index 0) with artboards One (0,0) and Two (300,100), both 200 x 150, and the destination (index 1).
fn scene(width: u32, height: u32) -> Scene {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 600, "height": 400})).unwrap();
    let one = artboard(&mut s, "One", [0, 0, 200, 150]);
    let two = artboard(&mut s, "Two", [300, 100, 200, 150]);
    let in_one = add(&mut s, "In One", Some(one), Rect::from_xywh(20, 20, 30, 30));
    let in_two = add(&mut s, "In Two", Some(two), Rect::from_xywh(310, 110, 30, 30));
    let part = add(&mut s, "Part", Some(two), Rect::from_xywh(280, 90, 30, 30));
    let far = add(&mut s, "Far", Some(two), Rect::from_xywh(450, 220, 20, 20));
    let loose = add(&mut s, "Loose", None, Rect::from_xywh(310, 110, 30, 30));
    s.execute("file.new", json!({"width": width, "height": height})).unwrap();
    s.set_active(0);
    Scene { s, two, in_one, in_two, part, far, loose }
}

fn duplicate(s: &mut Session, layers: &[LayerId], more: Value) -> Vec<Rect> {
    let mut p = json!({"source": 0, "document": 1, "layers": layers.iter().map(|l| l.0).collect::<Vec<_>>(), "centerOutside": true, "activate": false});
    p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    let r = s.execute("layer.copyToDocument", p).unwrap();
    let doc = &s.documents()[1].doc;
    r["layers"].as_array().unwrap().iter().map(|id| super::layer_copy_cmds::shown_bounds(doc.layer(LayerId(id.as_u64().unwrap())).unwrap()).unwrap()).collect()
}

fn at(x: i32, y: i32, side: u32) -> Rect {
    Rect::from_xywh(x, y, side, side)
}

#[test]
fn a_layer_out_of_an_artboard_keeps_its_place_inside_it() {
    let Scene { mut s, two, in_two, part, far, .. } = scene(400, 300);
    assert_eq!(duplicate(&mut s, &[in_two], json!({})), [at(10, 10, 30)]);
    assert_eq!(duplicate(&mut s, &[part], json!({})), [at(-20, -10, 30)], "partly outside its artboard");
    assert_eq!(duplicate(&mut s, &[far], json!({})), [at(150, 120, 20)], "on the canvas once moved, so not centred");
    assert_eq!(duplicate(&mut s, &[in_two, far], json!({})), [at(10, 10, 30), at(150, 120, 20)], "several from one artboard");
    let group = LayerId(s.execute("layer.groupLayers", json!({"layer": in_two.0})).unwrap()["layer"].as_u64().unwrap());
    assert_eq!(s.documents()[0].doc.artboard_of(group), Some(two));
    assert_eq!(duplicate(&mut s, &[group], json!({})), [at(10, 10, 30)], "a group");
    assert_eq!(duplicate(&mut s, &[in_two], json!({})), [at(10, 10, 30)], "a layer in a group");
}

#[test]
fn a_copy_off_the_canvas_after_the_move_is_centred() {
    let Scene { mut s, in_two, far, .. } = scene(100, 80);
    assert_eq!(duplicate(&mut s, &[far], json!({})), [at(40, 30, 20)]);
    assert_eq!(duplicate(&mut s, &[in_two], json!({})), [at(10, 10, 30)]);
}

#[test]
fn from_artboard_to_artboard_the_place_inside_stays_the_same() {
    let Scene { mut s, in_two, part, far, .. } = scene(600, 400);
    s.set_active(1);
    let board = artboard(&mut s, "Target", [200, 200, 200, 150]);
    let inside = add(&mut s, "Inside", Some(board), Rect::from_xywh(201, 201, 5, 5));
    s.execute("layer.select", json!({"layer": inside.0})).unwrap();
    s.set_active(0);
    // Picked by name, and through the destination's active layer.
    for more in [json!({"artboard": "Target"}), json!({})] {
        for (layer, want) in [(in_two, at(210, 210, 30)), (part, at(180, 190, 30)), (far, at(350, 320, 20))] {
            assert_eq!(duplicate(&mut s, &[layer], more.clone()), [want], "{more}");
        }
    }
}

#[test]
fn layers_of_no_shared_artboard_keep_their_canvas_place() {
    let Scene { mut s, in_one, in_two, loose, .. } = scene(400, 300);
    assert_eq!(duplicate(&mut s, &[loose], json!({})), [at(310, 110, 30)]);
    assert_eq!(duplicate(&mut s, &[in_one, in_two], json!({})), [at(20, 20, 30), at(310, 110, 30)], "two artboards");
    assert_eq!(duplicate(&mut s, &[in_two, loose], json!({})), [at(310, 110, 30); 2], "one on no artboard");
}

/// Drags and explicit placements count from the canvas as before, and so does a new document.
#[test]
fn drags_explicit_offsets_and_a_new_document_keep_the_canvas_place() {
    let Scene { mut s, in_two, .. } = scene(400, 300);
    assert_eq!(duplicate(&mut s, &[in_two], json!({"centerOutside": false})), [at(310, 110, 30)]);
    assert_eq!(duplicate(&mut s, &[in_two], json!({"offset": [5, 0]})), [at(315, 110, 30)]);
    s.set_active(1);
    artboard(&mut s, "Target", [50, 60, 200, 150]);
    s.set_active(0);
    let onto = duplicate(&mut s, &[in_two], json!({"artboard": "Target", "offset": [5, 0], "centerOutside": false}));
    // Counted from the canvas as before, 310,110 is off that board, so the copy is centred in it.
    assert_eq!(onto, [at(135, 120, 30)], "an artboard picked with an explicit offset");
    s.execute("layer.select", json!({"layer": in_two.0})).unwrap();
    s.execute("layer.duplicate", json!({"document": "new"})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert_eq!(super::layer_copy_cmds::shown_bounds(&doc.layers[0]), Some(at(310, 110, 30)));
}

/// The move from the artboard's origin takes unlinked masks along, on a layer, on a group and on a child of a copied
/// group, and leaves them unlinked: the copy shows what the source shows.
#[test]
fn unlinked_masks_keep_their_place_on_the_layer() {
    let Scene { mut s, in_two, .. } = scene(400, 300);
    let shown = Rect::from_xywh(315, 115, 10, 10);
    let group = LayerId(s.execute("layer.groupLayers", json!({"layer": in_two.0})).unwrap()["layer"].as_u64().unwrap());
    for (masked, copied) in [(in_two, in_two), (group, group), (in_two, group)] {
        s.edit("mask", |doc, _| {
            for id in [in_two, group] {
                doc.layer_mut(id).unwrap().mask = (id == masked).then(|| {
                    let mut mask = photocraft_doc::LayerMask::hide_all();
                    mask.surface.fill_rect(shown, &[1.0]);
                    mask.linked = false;
                    mask
                });
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(duplicate(&mut s, &[copied], json!({})), [at(15, 15, 10)]);
        let root = s.documents()[1].active_layer.unwrap();
        let copy = if masked == copied { root } else { s.documents()[1].doc.layer(root).unwrap().children().unwrap()[0].id };
        assert!(!s.documents()[1].doc.layer(copy).unwrap().mask.as_ref().unwrap().linked);
    }
}

/// A group whose unlinked mask holds it in place is not centred, also from an artboard past the largest canvas.
#[test]
fn a_group_with_an_unlinked_mask_out_of_an_artboard_past_the_canvas_stays_visible() {
    let Scene { mut s, .. } = scene(400, 300);
    let board = artboard(&mut s, "Off", [400_000, 100, 200, 150]);
    let layer = add(&mut s, "Off", Some(board), Rect::from_xywh(400_010, 110, 30, 30));
    let group = LayerId(s.execute("layer.groupLayers", json!({"layer": layer.0})).unwrap()["layer"].as_u64().unwrap());
    let origin = s.documents()[0].doc.layer(board).unwrap().artboard().unwrap().rect;
    assert_eq!((origin.x0, origin.y0), (400_000, 100));
    s.edit("mask", |doc, _| {
        let mut mask = photocraft_doc::LayerMask::hide_all();
        mask.surface.fill_rect(Rect::from_xywh(400_015, 115, 10, 10), &[1.0]);
        mask.linked = false;
        doc.layer_mut(group).unwrap().mask = Some(mask);
        Ok(())
    })
    .unwrap();
    assert_eq!(duplicate(&mut s, &[group], json!({})), [at(15, 15, 10)]);
}

/// A layer near one end of the coordinate range and a target near the other: the move does not fit, and nothing
/// is copied.
#[test]
fn a_move_past_the_coordinate_limit_is_refused() {
    let Scene { mut s, .. } = scene(400, 300);
    artboard(&mut s, "Low", [-2_147_483_600, 0, 100, 100]);
    let low = s.documents()[0].doc.artboards().into_iter().find(|(_, name, _)| *name == "Low").unwrap().0;
    let layer = add(&mut s, "Deep", Some(low), Rect::from_xywh(-2_147_483_590, 10, 10, 10));
    s.set_active(1);
    artboard(&mut s, "High", [2_147_483_500, 0, 100, 100]);
    let count = s.documents()[1].doc.layer_count();
    s.set_active(0);
    let r = s.execute("layer.copyToDocument", json!({"document": 1, "layers": [layer.0], "artboard": "High"}));
    assert!(r.unwrap_err().to_string().contains("outside the coordinates"));
    assert_eq!(s.documents()[1].doc.layer_count(), count);
}
