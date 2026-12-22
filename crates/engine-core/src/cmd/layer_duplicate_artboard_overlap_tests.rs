//! #27138: Duplicate Layer into a document with artboards (`layer.copyToDocument` with `centerOutside` and no
//! `artboard`) while no artboard holds the active layer there: the copy keeps its canvas place and goes on top of the
//! topmost artboard that takes more than a tenth of its width and of its height, else directly above the active layer.
use photocraft_doc::{Document, Layer, LayerContent, LayerId};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::Session;

fn painted(doc: &Document, name: &str, rect: Rect) -> Layer {
    let mut surface = Surface::new(doc.pixel_format());
    surface.fill_rect(rect, &[1.0, 0.0, 0.0, 1.0]);
    Layer::new(name, LayerContent::Raster(surface))
}

/// Adds a layer with `rect` painted at the top level of the active document, above everything.
fn add(s: &mut Session, name: &str, rect: Rect) -> LayerId {
    s.edit("add", |doc, active| {
        let l = painted(doc, name, rect);
        let id = l.id;
        doc.layers.push(l);
        *active = Some(id);
        Ok(id)
    })
    .unwrap()
}

/// The destination of the issue's table (index 1): 600 x 400 with artboard One at 0,0 and artboard Two above it at
/// 300,100, both 200 x 150 with a layer of their own, and the layers "Outside" and "Cap" above the boards, on neither.
/// The source (index 0) is larger, so a copy can lie off the destination's canvas.
struct Scene {
    s: Session,
    one: LayerId,
    two: LayerId,
    outside: LayerId,
}

fn scene() -> Scene {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 1000, "height": 700, "name": "source"})).unwrap();
    s.execute("file.new", json!({"width": 600, "height": 400, "name": "boards"})).unwrap();
    let one = artboard(&mut s, "One", [0, 0, 200, 150]);
    let two = artboard(&mut s, "Two", [300, 100, 200, 150]);
    for (board, rect) in [(one, Rect::from_xywh(5, 5, 9, 9)), (two, Rect::from_xywh(305, 105, 9, 9))] {
        s.edit("fill the board", |doc, _| {
            let l = painted(doc, "On the board", rect);
            doc.layer_mut(board).and_then(Layer::children_mut).unwrap().push(l);
            Ok(())
        })
        .unwrap();
    }
    let outside = add(&mut s, "Outside", Rect::from_xywh(20, 300, 30, 30));
    add(&mut s, "Cap", Rect::from_xywh(60, 300, 30, 30));
    Scene { s, one, two, outside }
}

fn artboard(s: &mut Session, name: &str, rect: [i32; 4]) -> LayerId {
    LayerId(s.execute("layer.new.artboard", json!({"name": name, "rect": rect})).unwrap()["layer"].as_u64().unwrap())
}

fn boards(s: &Session) -> &Document {
    &s.documents()[1].doc
}

fn bounds(s: &Session, id: LayerId) -> Rect {
    super::layer_copy_cmds::shown_bounds(boards(s).layer(id).unwrap()).unwrap()
}

/// Makes `active` the destination's active layer and duplicates the source's `layers` there with Artboard = Canvas.
fn duplicate(s: &mut Session, active: LayerId, layers: &[LayerId], more: Value) -> Vec<LayerId> {
    s.set_active(1);
    s.execute("layer.select", json!({"layer": active.0})).unwrap();
    s.set_active(0);
    let mut p = json!({"document": 1, "layers": layers.iter().map(|l| l.0).collect::<Vec<_>>(), "centerOutside": true, "activate": false});
    p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    let r = s.execute("layer.copyToDocument", p).unwrap();
    r["layers"].as_array().unwrap().iter().map(|l| LayerId(l.as_u64().unwrap())).collect()
}

/// The siblings of `id`, bottom to top, and the artboard they are on.
fn siblings(s: &Session, id: LayerId) -> (Option<LayerId>, Vec<LayerId>) {
    let doc = boards(s);
    let board = doc.artboard_of(id).filter(|b| *b != id);
    let layers = board.map_or(&doc.layers[..], |b| doc.layer(b).unwrap().children().unwrap());
    (board, layers.iter().map(|l| l.id).collect())
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Goes {
    One,
    Two,
    TopLevel,
}

/// The copy (x, y, width, height) and where it goes, as measured in the reference application.
const TABLE: [([i32; 4], Goes); 8] = [
    ([350, 150, 20, 20], Goes::Two),
    ([220, 10, 20, 20], Goes::TopLevel),
    ([189, 20, 100, 10], Goes::One),
    ([190, 20, 100, 10], Goes::TopLevel),
    ([180, 130, 100, 100], Goes::One),
    ([190, 140, 100, 100], Goes::TopLevel),
    ([150, 100, 200, 100], Goes::Two),
    ([120, 60, 220, 90], Goes::Two),
];

fn check_table(active: impl Fn(&Scene) -> LayerId) {
    for ([x, y, w, h], goes) in TABLE {
        let mut scene = scene();
        let active = active(&scene);
        let rect = Rect::from_xywh(x, y, w as u32, h as u32);
        scene.s.set_active(0);
        let layer = add(&mut scene.s, "Copy", rect);
        let id = duplicate(&mut scene.s, active, &[layer], json!({}))[0];
        assert_eq!(bounds(&scene.s, id), rect, "{rect:?} keeps its canvas place");
        let (board, layers) = siblings(&scene.s, id);
        let want = match goes {
            Goes::One => Some(scene.one),
            Goes::Two => Some(scene.two),
            Goes::TopLevel => None,
        };
        assert_eq!(board, want, "{rect:?} goes to {goes:?}");
        let at = |id: LayerId| layers.iter().position(|l| *l == id);
        match goes {
            Goes::TopLevel => assert_eq!(at(id), at(active).map(|i| i + 1), "{rect:?}: directly above the active layer"),
            _ => assert_eq!(at(id), Some(layers.len() - 1), "{rect:?}: on top of the board"),
        }
    }
}

#[test]
fn with_a_layer_outside_every_board_active_the_copy_goes_where_it_was_measured() {
    check_table(|scene| scene.outside);
}

#[test]
fn with_an_artboard_active_the_copy_goes_to_the_same_places() {
    check_table(|scene| scene.one);
    check_table(|scene| scene.two);
}

/// The copy covers a small board, whose centre is the copy's: a tenth of the copy at most is on it, so it stays out of
/// that board, also when it is the topmost one or the active one.
#[test]
fn a_board_that_takes_a_tenth_of_the_copy_or_less_does_not_get_it() {
    for small_is_active in [false, true] {
        let mut scene = scene();
        scene.s.set_active(1);
        let small = artboard(&mut scene.s, "Small", [100, 300, 10, 10]);
        scene.s.set_active(0);
        let layer = add(&mut scene.s, "Copy", Rect::from_xywh(55, 255, 100, 100));
        let active = if small_is_active { small } else { scene.two };
        let id = duplicate(&mut scene.s, active, &[layer], json!({}))[0];
        let (board, layers) = siblings(&scene.s, id);
        assert_eq!(board, None);
        let at = |id: LayerId| layers.iter().position(|l| *l == id).unwrap();
        assert_eq!(at(id), at(active) + 1, "directly above the active artboard");
    }
}

#[test]
fn a_copy_off_the_canvas_keeps_its_place() {
    let mut scene = scene();
    scene.s.set_active(0);
    let rect = Rect::from_xywh(700, 500, 40, 20);
    let layer = add(&mut scene.s, "Off", rect);
    for active in [scene.outside, scene.one] {
        let id = duplicate(&mut scene.s, active, &[layer], json!({}))[0];
        assert_eq!(bounds(&scene.s, id), rect, "never centred");
        assert_eq!(siblings(&scene.s, id).0, None);
    }
}

#[test]
fn undo_takes_the_copy_back_in_one_step() {
    let mut scene = scene();
    scene.s.set_active(0);
    let layer = add(&mut scene.s, "Copy", Rect::from_xywh(350, 150, 20, 20));
    scene.s.set_active(1);
    scene.s.execute("layer.select", json!({"layer": scene.outside.0})).unwrap();
    let before = (boards(&scene.s).layers.clone(), scene.s.documents()[1].history.entries().len());
    duplicate(&mut scene.s, scene.outside, &[layer], json!({}));
    assert_eq!(scene.s.documents()[1].history.entries().len(), before.1 + 1, "one history state");
    scene.s.set_active(1);
    scene.s.execute("edit.undo", json!({})).unwrap();
    assert!(boards(&scene.s).layers == before.0, "the layers are as they were");
}

/// What the measurement does not cover, or already worked, stays as it was: a copy off the canvas is centred on what
/// it goes to.
#[test]
fn the_other_destinations_and_copies_keep_their_placement() {
    let centred = |r: Rect, on: Rect| ((r.x0 - on.x0) - (on.x1 - r.x1)).abs() <= 1 && ((r.y0 - on.y0) - (on.y1 - r.y1)).abs() <= 1;
    let mut scene = scene();
    let canvas = Rect::new(0, 0, 600, 400);
    let two = Rect::from_xywh(300, 100, 200, 150);
    scene.s.set_active(0);
    let off = add(&mut scene.s, "Off", Rect::from_xywh(700, 500, 40, 20));
    let off_too = add(&mut scene.s, "Off too", Rect::from_xywh(760, 500, 40, 20));

    // An artboard picked by name, and an active layer inside one.
    let on_two = boards(&scene.s).layer(scene.two).unwrap().children().unwrap()[0].id;
    for (active, more) in [(scene.outside, json!({"artboard": "Two"})), (on_two, json!({}))] {
        let id = duplicate(&mut scene.s, active, &[off], more)[0];
        assert_eq!(siblings(&scene.s, id).0, Some(scene.two));
        assert!(centred(bounds(&scene.s, id), two), "{:?}", bounds(&scene.s, id));
    }
    // Several layers at once, and a group.
    let ids = duplicate(&mut scene.s, scene.outside, &[off, off_too], json!({}));
    let joint = bounds(&scene.s, ids[0]).union(&bounds(&scene.s, ids[1]));
    assert!(centred(joint, canvas), "{joint:?}");
    scene.s.set_active(0);
    let group = LayerId(scene.s.execute("layer.groupLayers", json!({"layer": off.0})).unwrap()["layer"].as_u64().unwrap());
    let id = duplicate(&mut scene.s, scene.outside, &[group], json!({}))[0];
    assert!(centred(bounds(&scene.s, id), canvas), "{:?}", bounds(&scene.s, id));

    // A destination without artboards.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 1000, "height": 700})).unwrap();
    let off = add(&mut s, "Off", Rect::from_xywh(700, 500, 40, 20));
    s.execute("file.new", json!({"width": 600, "height": 400})).unwrap();
    let active = add(&mut s, "Active", Rect::from_xywh(20, 300, 30, 30));
    let id = duplicate(&mut s, active, &[off], json!({}))[0];
    assert!(centred(bounds(&s, id), canvas), "{:?}", bounds(&s, id));
}
