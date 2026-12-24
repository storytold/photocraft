//! #27139: where a layer centred by Duplicate Layer (`layer.copyToDocument` with `centerOutside`) lands to the pixel.
//! A move right or down ends one pixel before a whole-pixel centre. The places were measured in the reference
//! application.
use photocraft_doc::{Layer, LayerContent, LayerId};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::Session;

/// A 400 x 300 source (index 0) with one pixel layer per `[x, y, w, h]` of `rects`, and an empty, active destination
/// (index 1).
fn session(rects: &[[i32; 4]], (width, height): (u32, u32)) -> (Session, Vec<LayerId>) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "transparent"})).unwrap();
    let ids = s
        .edit("pixels", |doc, _| {
            let mut add = |&[x, y, w, h]: &[i32; 4]| {
                let mut surface = Surface::new(doc.pixel_format());
                surface.fill_rect(Rect::new(x, y, x + w, y + h), &[1.0, 0.0, 0.0, 1.0]);
                let layer = Layer::new("Pixels", LayerContent::Raster(surface));
                let id = layer.id;
                doc.layers.push(layer);
                id
            };
            Ok(rects.iter().map(&mut add).collect())
        })
        .unwrap();
    s.execute("file.new", json!({"width": width, "height": height, "background": "transparent"})).unwrap();
    (s, ids)
}

/// Copies `layers` with `how` added to the parameters, and returns the reply.
fn copy(s: &mut Session, layers: &[LayerId], how: Value) -> Value {
    let mut p = json!({"source": 0, "document": 1, "layers": layers.iter().map(|l| l.0).collect::<Vec<_>>(), "activate": false});
    p.as_object_mut().unwrap().extend(how.as_object().unwrap().clone());
    s.execute("layer.copyToDocument", p).unwrap()
}

/// Where the first copy of `reply` landed.
fn landed(s: &Session, reply: &Value) -> (i32, i32) {
    let id = LayerId(reply["layers"][0].as_u64().unwrap());
    let b = super::layer_copy_cmds::shown_bounds(s.documents()[1].doc.layer(id).unwrap()).unwrap();
    (b.x0, b.y0)
}

#[test]
fn a_centred_layer_lands_on_the_measured_pixel() {
    for (rect, canvas, place) in [
        ([20, 200, 40, 40], (200, 100), (79, 30)),
        ([79, 200, 40, 40], (200, 100), (79, 30)),
        ([80, 200, 40, 40], (200, 100), (80, 30)),
        ([300, 0, 40, 40], (200, 100), (80, 29)),
        ([300, 30, 40, 40], (200, 100), (80, 30)),
        ([20, 200, 41, 41], (200, 100), (79, 29)),
        ([20, 200, 39, 39], (200, 100), (80, 30)),
        ([300, 0, 40, 41], (200, 100), (80, 29)),
        ([20, 200, 40, 40], (202, 102), (80, 31)),
        ([0, 150, 7, 3], (201, 101), (96, 49)),
        ([300, 150, 7, 3], (201, 101), (97, 49)),
        // One that touches the canvas keeps its place.
        ([30, 99, 40, 40], (200, 100), (30, 99)),
    ] {
        let (mut s, ids) = session(&[rect], canvas);
        let reply = copy(&mut s, &ids, json!({"centerOutside": true}));
        assert_eq!(landed(&s, &reply), place, "{rect:?} into {canvas:?}");
    }
}

/// Joint bounds 20,150 to 80,190: 60 x 40, centred at 70,30 on 200 x 100.
#[test]
fn layers_centred_together_move_by_one_offset() {
    for grouped in [false, true] {
        let (mut s, mut ids) = session(&[[20, 150, 20, 20], [50, 160, 30, 30]], (200, 100));
        if grouped {
            s.set_active(0);
            s.execute("layer.select", json!({"layers": [ids[0].0, ids[1].0]})).unwrap();
            ids = vec![LayerId(s.execute("layer.groupLayers", json!({})).unwrap()["layer"].as_u64().unwrap())];
        }
        let reply = copy(&mut s, &ids, json!({"centerOutside": true}));
        assert_eq!(reply["offset"], json!([69 - 20, 30 - 150]), "grouped {grouped}");
    }
}

/// The active layer's artboard takes the copy. Which way it moves is judged from its place on the source's canvas, not
/// from that place relative to the artboard: 350,150 moves right and down to 390,165.
#[test]
fn a_copy_centred_in_the_active_layers_artboard_follows_the_same_rule() {
    for (board, rect, place) in [
        ([300, 100, 200, 150], [350, 150, 20, 20], (389, 164)),
        ([300, 100, 200, 150], [10, 260, 20, 20], (389, 165)),
        ([0, 0, 200, 150], [350, 150, 20, 20], (90, 65)),
        ([0, 0, 200, 150], [220, 10, 20, 20], (90, 64)),
        ([0, 0, 200, 150], [10, 260, 20, 20], (89, 65)),
    ] {
        let (mut s, ids) = session(&[rect], (600, 400));
        s.execute("layer.new.artboard", json!({"rect": board, "exactFit": true})).unwrap();
        s.execute("layer.new.layer", json!({"name": "Inside"})).unwrap();
        let reply = copy(&mut s, &ids, json!({"centerOutside": true}));
        assert_eq!(landed(&s, &reply), place, "{rect:?} into {board:?}");
    }
}

/// A drop on a point, a plain centred copy and an artboard picked by name land on the centre itself.
#[test]
fn the_other_placements_do_not_stop_a_pixel_short() {
    for (how, place) in
        [(json!({"center": true}), (280, 180)), (json!({"at": [100, 50]}), (80, 30)), (json!({"artboard": "Board", "centerOutside": true}), (380, 155))]
    {
        let (mut s, ids) = session(&[[20, 200, 40, 40]], (600, 400));
        s.execute("layer.new.artboard", json!({"name": "Board", "rect": [300, 100, 200, 150], "exactFit": true})).unwrap();
        let reply = copy(&mut s, &ids, how.clone());
        assert_eq!(landed(&s, &reply), place, "{how}");
    }
}
