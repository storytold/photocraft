//! #27138: Duplicate Layer into a document with artboards (`layer.copyToDocument` with `centerOutside` and no
//! `artboard`) while no artboard holds the active layer there: the copy keeps its canvas place and goes on top of the
//! topmost artboard that takes more than a tenth of its width and of its height, else directly above the active layer
//! (on top of the stack when none is active).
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
    for (active, more) in [(scene.outside, json!({})), (scene.one, json!({})), (scene.outside, json!({"artboard": null}))] {
        let id = duplicate(&mut scene.s, active, &[layer], more)[0];
        assert_eq!(bounds(&scene.s, id), rect, "never centred");
        assert_eq!(siblings(&scene.s, id).0, None);
    }
}

/// Not measured, so it goes as other new content does: past a hidden artboard, and not into a locked one.
#[test]
fn a_hidden_or_locked_artboard_does_not_get_the_copy() {
    let hidden: fn(&mut Layer) = |l| l.visible = false;
    let locked: [fn(&mut Layer); 5] =
        [|l| l.locks.all = true, |l| l.locks.pixels = true, |l| l.locks.transparency = true, |l| l.locks.position = true, |l| l.locks.artboard = true];
    // A copy only Two would take, and one both would, where Two is the topmost.
    let (on_two, on_both) = (Rect::from_xywh(350, 150, 20, 20), Rect::from_xywh(150, 100, 200, 100));
    let cases = [(hidden, on_two, Goes::TopLevel), (hidden, on_both, Goes::One)];
    let locked = locked.into_iter().flat_map(|lock| [(lock, on_two, Goes::TopLevel), (lock, on_both, Goes::TopLevel)]);
    for (n, (change, rect, goes)) in cases.into_iter().chain(locked).enumerate() {
        let mut scene = scene();
        let two = scene.two;
        scene
            .s
            .edit("change Two", |doc, _| {
                change(doc.layer_mut(two).unwrap());
                Ok(())
            })
            .unwrap();
        scene.s.set_active(0);
        let layer = add(&mut scene.s, "Copy", rect);
        let id = duplicate(&mut scene.s, scene.outside, &[layer], json!({}))[0];
        assert_eq!(bounds(&scene.s, id), rect, "case {n}");
        assert_eq!(siblings(&scene.s, id).0, (goes == Goes::One).then_some(scene.one), "case {n}");
    }
}

/// Waits for the copy that `job` makes; its layer in the destination.
fn landed(s: &mut Session, job: crate::jobs::JobId) -> LayerId {
    let started = std::time::Instant::now();
    let event = loop {
        if let Some(event) = s.poll_jobs().into_iter().find(|event| event.id == job) {
            break event;
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(60), "the copy did not land");
        std::thread::sleep(std::time::Duration::from_millis(2));
    };
    assert!(matches!(event.outcome, crate::jobs::JobOutcome::Done(_)), "{:?}", event.outcome);
    let id = s.documents()[1].active_layer.unwrap();
    assert_eq!(boards(s).layer(id).unwrap().name, "Copy");
    id
}

/// The destination can be edited while the copy is made as a job: its artboards count as they are when the copy lands.
#[test]
fn an_artboard_deleted_or_moved_while_the_copy_is_made_does_not_get_it() {
    for deleted in [true, false] {
        let mut scene = scene();
        let (one, two) = (scene.one, scene.two);
        scene.s.execute("layer.select", json!({"layer": scene.outside.0})).unwrap();
        scene.s.set_active(0);
        let layer = add(&mut scene.s, "Copy", Rect::from_xywh(350, 150, 20, 20));
        let started = scene.s.start("layer.copyToDocument", json!({"document": 1, "layers": [layer.0], "centerOutside": true, "activate": false}));
        let crate::jobs::Started::Job(job) = started.unwrap() else { panic!("the copy is made as a job") };
        scene.s.set_active(1);
        scene
            .s
            .edit("change the boards", |doc, _| {
                if deleted {
                    doc.layers.retain(|l| l.id != two);
                } else {
                    // The two change places.
                    for (board, x) in [(one, 300), (two, 0)] {
                        doc.layer_mut(board).and_then(Layer::artboard_mut).unwrap().rect = Rect::from_xywh(x, 100, 200, 150);
                    }
                }
                Ok(())
            })
            .unwrap();
        let id = landed(&mut scene.s, job);
        let (board, layers) = siblings(&scene.s, id);
        assert_eq!(board, (!deleted).then_some(one));
        if deleted {
            let at = |id: LayerId| layers.iter().position(|l| *l == id).unwrap();
            assert_eq!(at(id), at(scene.outside) + 1, "directly above the active layer");
        }
    }
}

/// The copy's place still decides when a layer on an artboard is activated while the copy is made: it goes on top of the
/// board that takes it, not above that layer, and directly above that layer's board when none does.
#[test]
fn a_layer_on_an_artboard_activated_while_the_copy_is_made_does_not_change_the_rule() {
    // On artboard Two; on no board; with a tenth of it on a small board that has its centre.
    let cases =
        [(Rect::from_xywh(350, 150, 20, 20), false, true), (Rect::from_xywh(220, 10, 20, 20), false, false), (Rect::from_xywh(55, 255, 100, 100), true, false)];
    for (rect, small, taken) in cases {
        let mut scene = scene();
        scene.s.set_active(1);
        let board = if small { artboard(&mut scene.s, "Small", [100, 300, 10, 10]) } else { scene.two };
        let lower = scene
            .s
            .edit("two layers on the board", |doc, _| {
                let layers = ["Lower", "Upper"].map(|name| painted(doc, name, Rect::from_xywh(101, 301, 5, 5)));
                let lower = layers[0].id;
                doc.layer_mut(board).and_then(Layer::children_mut).unwrap().extend(layers);
                Ok(lower)
            })
            .unwrap();
        scene.s.execute("layer.select", json!({"layer": scene.outside.0})).unwrap();
        scene.s.set_active(0);
        let layer = add(&mut scene.s, "Copy", rect);
        let started = scene.s.start("layer.copyToDocument", json!({"document": 1, "layers": [layer.0], "centerOutside": true, "activate": false}));
        let crate::jobs::Started::Job(job) = started.unwrap() else { panic!("the copy is made as a job") };
        scene.s.set_active(1);
        scene.s.execute("layer.select", json!({"layer": lower.0})).unwrap();
        let id = landed(&mut scene.s, job);
        let (on, layers) = siblings(&scene.s, id);
        let at = |id: LayerId| layers.iter().position(|l| *l == id).unwrap();
        assert_eq!(on, taken.then_some(board), "{rect:?}");
        assert_eq!(at(id), if taken { layers.len() - 1 } else { at(board) + 1 }, "{rect:?}");
    }
}

/// What a mask shows of the layer decides, linked or not: the whole layer is so wide, or so
/// high, that no board takes a tenth of it.
#[test]
fn the_part_a_mask_shows_picks_the_artboard() {
    let (wide, high) = (Rect::from_xywh(0, 0, 2100, 200), Rect::from_xywh(0, 0, 400, 2100));
    let masks = [(true, false), (false, false), (true, true), (false, true)];
    for ((linked, vector), whole) in masks.into_iter().flat_map(|m| [(m, wide), (m, high)]) {
        let mut scene = scene();
        scene.s.set_active(0);
        let layer = add(&mut scene.s, "Copy", whole);
        let shown = Rect::from_xywh(350, 150, 20, 20);
        scene
            .s
            .edit("mask", |doc, _| {
                let l = doc.layer_mut(layer).unwrap();
                if vector {
                    let mut mask = photocraft_doc::VectorMask::new(photocraft_vector::shapes::rect(350.0, 150.0, 20.0, 20.0));
                    mask.linked = linked;
                    l.vector_mask = Some(mask);
                } else {
                    let mut mask = photocraft_doc::LayerMask::hide_all();
                    mask.surface.fill_rect(shown, &[1.0]);
                    mask.linked = linked;
                    l.mask = Some(mask);
                }
                Ok(())
            })
            .unwrap();
        for (more, by) in [(json!({}), 0), (json!({"offset": [0, 0]}), 0), (json!({"offset": [7, 7]}), 7)] {
            let id = duplicate(&mut scene.s, scene.outside, &[layer], more)[0];
            assert_eq!(siblings(&scene.s, id).0, Some(scene.two), "linked {linked}, vector {vector}");
            assert_eq!(bounds(&scene.s, id), shown.translate(by, by), "linked {linked}, vector {vector}");
        }
    }
}

/// A layer too large for its vector mask to be rendered over all of it is still measured by the mask's path.
#[test]
fn an_unlinked_vector_mask_on_a_huge_layer_picks_the_artboard() {
    let mut scene = scene();
    scene.s.set_active(0);
    let layer = add(&mut scene.s, "Copy", Rect::from_xywh(350, 150, 20, 20));
    scene
        .s
        .edit("grow and mask", |doc, _| {
            let l = doc.layer_mut(layer).unwrap();
            // Few pixels, far apart: past the budget of a rendered mask.
            for x in [0, 6800] {
                l.surface_mut().unwrap().fill_rect(Rect::from_xywh(x, x, 1, 1), &[1.0, 0.0, 0.0, 1.0]);
            }
            let mut mask = photocraft_doc::VectorMask::new(photocraft_vector::shapes::rect(350.0, 150.0, 20.0, 20.0));
            mask.linked = false;
            l.vector_mask = Some(mask);
            Ok(())
        })
        .unwrap();
    let id = duplicate(&mut scene.s, scene.outside, &[layer], json!({}))[0];
    assert_eq!(siblings(&scene.s, id).0, Some(scene.two));
}

/// A layer its unlinked mask hides wholly was not measured: its hidden pixels pick no artboard, and off the canvas it is
/// still centred.
#[test]
fn a_wholly_hidden_layer_lands_as_before() {
    let mut scene = scene();
    for (rect, lands) in [([350, 150], [350, 150]), ([700, 500], [290, 190])] {
        scene.s.set_active(0);
        let layer = add(&mut scene.s, "Copy", Rect::from_xywh(rect[0], rect[1], 20, 20));
        scene
            .s
            .edit("mask", |doc, _| {
                let mut mask = photocraft_doc::LayerMask::hide_all();
                mask.linked = false;
                doc.layer_mut(layer).unwrap().mask = Some(mask);
                Ok(())
            })
            .unwrap();
        let id = duplicate(&mut scene.s, scene.outside, &[layer], json!({}))[0];
        assert_eq!(siblings(&scene.s, id).0, None, "{rect:?}");
        let pixels = crate::layer_multi_cmds::layer_bounds(boards(&scene.s).layer(id).unwrap()).unwrap();
        // Centring rounds to a whole pixel beside the exact middle.
        assert!((pixels.x0 - lands[0]).abs() <= 1 && (pixels.y0 - lands[1]).abs() <= 1, "{rect:?}: {pixels:?}");
    }
}

/// A shape wholly off its own canvas has no pixel bounds, so it is still centred.
#[test]
fn a_shape_off_its_canvas_is_still_centred() {
    let mut scene = scene();
    scene.s.set_active(0);
    let shape = scene.s.execute("shape.create", json!({"kind": "rect", "rect": [1200, 900, 40, 20], "fill": "#ff0000"})).unwrap();
    let shape = LayerId(shape["layer"].as_u64().unwrap());
    let id = duplicate(&mut scene.s, scene.outside, &[shape], json!({}))[0];
    assert!(Rect::new(0, 0, 600, 400).contains_rect(&bounds(&scene.s, id)), "{:?}", bounds(&scene.s, id));
}

/// A layer out of an artboard counts from that artboard's origin (#28104), also for the artboard it goes to.
#[test]
fn a_layer_out_of_an_artboard_picks_by_the_place_it_moves_to() {
    let mut scene = scene();
    scene.s.set_active(0);
    let board = artboard(&mut scene.s, "Source", [340, 140, 200, 150]);
    let layer = scene
        .s
        .edit("add", |doc, _| {
            let l = painted(doc, "Copy", Rect::from_xywh(350, 150, 20, 20));
            let id = l.id;
            doc.layer_mut(board).and_then(Layer::children_mut).unwrap().push(l);
            Ok(id)
        })
        .unwrap();
    let id = duplicate(&mut scene.s, scene.outside, &[layer], json!({}))[0];
    assert_eq!(bounds(&scene.s, id), Rect::from_xywh(10, 10, 20, 20));
    assert_eq!(siblings(&scene.s, id).0, Some(scene.one), "not Two, where it lay on the source's canvas");
}

/// A caller that centres the copy, on the canvas or a point, has given it its place: no artboard takes it.
#[test]
fn a_copy_centred_by_the_caller_stays_out_of_the_artboards() {
    for more in [json!({"center": true}), json!({"at": [360, 160]})] {
        let mut scene = scene();
        scene.s.set_active(0);
        // Large enough to reach artboard Two from the middle of the canvas.
        let layer = add(&mut scene.s, "Copy", Rect::from_xywh(0, 0, 100, 100));
        let id = duplicate(&mut scene.s, scene.outside, &[layer], more.clone())[0];
        assert!(!bounds(&scene.s, id).intersect(&Rect::from_xywh(300, 100, 200, 150)).is_empty(), "{more}: over the board");
        assert_eq!(siblings(&scene.s, id).0, None, "{more}");
    }
}

/// With no layer active in the destination (all deselected) the copy is placed as with a layer outside every board.
#[test]
fn with_no_active_layer_the_copy_goes_where_it_was_measured() {
    for ([x, y, w, h], goes) in [([350, 150, 20, 20], Goes::Two), ([220, 10, 20, 20], Goes::TopLevel), ([700, 500, 40, 20], Goes::TopLevel)] {
        let mut scene = scene();
        scene.s.set_active(1);
        scene
            .s
            .edit("deselect", |_, active| {
                *active = None;
                Ok(())
            })
            .unwrap();
        assert_eq!(scene.s.documents()[1].active_layer, None);
        scene.s.set_active(0);
        let rect = Rect::from_xywh(x, y, w as u32, h as u32);
        let layer = add(&mut scene.s, "Copy", rect);
        let p = json!({"document": 1, "layers": [layer.0], "centerOutside": true, "activate": false});
        let id = LayerId(scene.s.execute("layer.copyToDocument", p).unwrap()["layers"][0].as_u64().unwrap());
        assert_eq!(bounds(&scene.s, id), rect, "{rect:?} keeps its canvas place");
        let want = (goes == Goes::Two).then_some(scene.two);
        assert_eq!(siblings(&scene.s, id).0, want, "{rect:?}");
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
    let id = duplicate(&mut scene.s, on_two, &[off], json!({"artboard": null}))[0];
    assert!(centred(bounds(&scene.s, id), canvas), "{:?}", bounds(&scene.s, id));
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
