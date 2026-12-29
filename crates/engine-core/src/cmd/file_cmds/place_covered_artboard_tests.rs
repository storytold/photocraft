//! File › Place Embedded beside one artboard with the image centred on another board higher in the
//! stack (#22471). The placed layer used to go to the top level directly above the first board,
//! under the second, whose background then hid it: the image went behind the board it was on.

use super::*;

/// A 400×200 document with board `A` at (10, 10)-(160, 160) and board `B` above it in the stack
/// at (200, 10)-(350, 160), and an empty layer on `A`. Returns the session and the ids of `A`,
/// `B` and the layer.
fn two_boards() -> (Session, LayerId, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 200})).unwrap();
    let id = |v: Value| LayerId(v["layer"].as_u64().unwrap());
    let a = id(s.execute("layer.new.artboard", json!({"rect": [10, 10, 150, 150], "name": "A"})).unwrap());
    let b = id(s.execute("layer.new.artboard", json!({"rect": [200, 10, 150, 150], "name": "B"})).unwrap());
    let on_a = id(s.execute("layer.new.layer", json!({"name": "On A"})).unwrap());
    s.execute("layer.moveTo", json!({"layer": on_a.0, "target": a.0, "position": "into"})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.doc.artboard_of(on_a), Some(a), "the test document: the layer is on A");
    let top: Vec<LayerId> = st.doc.layers.iter().map(|l| l.id).collect();
    let at = |id: LayerId| top.iter().position(|x| *x == id).unwrap();
    assert!(at(b) > at(a), "the test document: B is above A");
    (s, a, b, on_a)
}

/// Makes `layer` the active one, then places a red 10×6 PNG centred at (275, 85), on `B`; the
/// placed layer. `smart`: as a smart object (the default) or as pixels.
fn place_on_b(s: &mut Session, layer: LayerId, smart: bool) -> LayerId {
    s.execute("layer.select", json!({"layer": layer.0})).unwrap();
    let rgb: Vec<u8> = [255u8, 0, 0].repeat(10 * 6);
    let img = photocraft_codecs::Image::from_u8(10, 6, photocraft_codecs::ChannelLayout::Rgb, rgb).unwrap();
    let bytes = photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap();
    let r = place_bytes(s, "red.png", bytes, None, &json!({"center": [275, 85], "smartObject": smart})).unwrap();
    LayerId(r["layer"].as_u64().unwrap())
}

/// Whether the composite shows the placed red image at (275, 85), not `B`'s background over it.
fn red_shows_on_b(s: &Session) -> bool {
    let doc = &s.active().unwrap().doc;
    let px = photocraft_compose::render(doc, photocraft_geom::Rect::new(275, 85, 276, 86)).px[0];
    px[0] > 0.9 && px[1] < 0.1 && px[2] < 0.1
}

/// The image is centred on `B`: it shows there, on `B`, whether a layer on `A` or `A` itself was
/// selected, as a smart object or as pixels.
#[test]
fn an_image_placed_beside_one_board_onto_a_higher_board_shows_on_it() {
    for smart in [true, false] {
        for anchor in ["layer on A", "A itself"] {
            let (mut s, a, b, on_a) = two_boards();
            let placed = place_on_b(&mut s, if anchor == "A itself" { a } else { on_a }, smart);
            assert_eq!(s.active().unwrap().doc.artboard_of(placed), Some(b), "{anchor}, smart {smart}: the image is on B");
            assert!(red_shows_on_b(&s), "{anchor}, smart {smart}: B's background doesn't hide the image");
        }
    }
}

/// A board locked with Lock All takes no new layer: the image goes directly above it at the top
/// level, where it still shows, not under it.
#[test]
fn an_image_placed_onto_a_locked_higher_board_goes_above_it() {
    let (mut s, _a, b, on_a) = two_boards();
    s.execute("layer.select", json!({"layer": b.0})).unwrap();
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    let placed = place_on_b(&mut s, on_a, true);
    let doc = &s.active().unwrap().doc;
    assert_eq!(doc.artboard_of(placed), None, "not inside the locked board");
    let top: Vec<LayerId> = doc.layers.iter().map(|l| l.id).collect();
    let at = |id: LayerId| top.iter().position(|x| *x == id);
    assert!(at(placed) > at(b), "above B in the stack");
    assert!(red_shows_on_b(&s), "B's background doesn't hide the image");
}

/// A file dropped with a locked board active can't go on that board. Where a higher board covers the drop, it
/// shows on that one instead of going between the two, hidden.
#[test]
fn an_image_dropped_on_a_locked_board_is_not_hidden_by_the_board_over_it() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 200})).unwrap();
    let id = |v: Value| LayerId(v["layer"].as_u64().unwrap());
    let a = id(s.execute("layer.new.artboard", json!({"rect": [10, 10, 150, 150], "name": "A"})).unwrap());
    let b = id(s.execute("layer.new.artboard", json!({"rect": [60, 10, 150, 150], "name": "B"})).unwrap());
    s.execute("layer.select", json!({"layer": a.0})).unwrap();
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    let img = photocraft_codecs::Image::from_u8(10, 6, photocraft_codecs::ChannelLayout::Rgb, [255u8, 0, 0].repeat(60)).unwrap();
    let bytes = photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap();
    let r = place_bytes(&mut s, "red.png", bytes, None, &json!({"frame": false, "artboard": a.0})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert!(doc.layer(a).unwrap().locks.all, "the test document: A is locked");
    assert_eq!(doc.artboard_of(id(r)), Some(b), "on the board that covers the drop");
}
