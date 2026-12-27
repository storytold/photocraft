//! #30481: Layer › Distribute is greyed when a selected layer has Lock Position, and the command refuses a selected
//! layer with Lock Position or Lock All by name, also when that layer would not move. Lock Transparent Pixels and
//! Lock Image Pixels do not block it. Not measured, so held as they were: the menu state with Lock All, a group
//! with a position-locked child, a locked layer that is neither selected nor linked, and one with a pixel selection.

use photocraft_doc::{ColorMode, Document, Layer, LayerId, Locks, PixelFormat, SampleType, Size};
use photocraft_geom::Rect;
use serde_json::json;

use super::super::move_board_test_util::{add_rect, board, into, lock};
use crate::Session;

const ENTRIES: [&str; 8] = [
    "layer.distribute.topEdges",
    "layer.distribute.verticalCenters",
    "layer.distribute.bottomEdges",
    "layer.distribute.leftEdges",
    "layer.distribute.horizontalCenters",
    "layer.distribute.rightEdges",
    "layer.distribute.horizontally",
    "layer.distribute.vertically",
];

const POSITION: Locks = Locks { transparency: false, pixels: false, position: true, artboard: false, all: false };
const ALL: Locks = Locks { transparency: false, pixels: false, position: false, artboard: false, all: true };
const PIXELS: Locks = Locks { transparency: false, pixels: true, position: false, artboard: false, all: false };
const TRANSPARENCY: Locks = Locks { transparency: true, pixels: false, position: false, artboard: false, all: false };

const HELD: &str = "Held in place";

fn paint(name: &str, bounds: Rect) -> Layer {
    let mut layer = Layer::raster(name, PixelFormat::RGBA8);
    layer.surface_mut().unwrap().fill_rect(bounds, &[1.0, 0.0, 0.0, 1.0]);
    layer
}

struct Fixture {
    s: Session,
    a: LayerId,
    b: LayerId,
    c: LayerId,
    held: LayerId,
}

/// A 400 x 300 document: A, B and C in a row, and a fourth layer to the right (the one the tests lock).
fn fixture(held_locks: Locks) -> Fixture {
    let (a, b, c) = (paint("A", Rect::new(20, 30, 60, 70)), paint("B", Rect::new(150, 100, 211, 131)), paint("C", Rect::new(250, 150, 280, 230)));
    let mut held = paint(HELD, Rect::new(320, 200, 360, 240));
    held.locks = held_locks;
    let ids = (a.id, b.id, c.id, held.id);
    let mut doc = Document::new("Distribute", Size::new(400, 300), ColorMode::Rgb, SampleType::U8);
    for l in [a, b, c, held] {
        doc.layers.push(l);
    }
    let mut s = crate::session();
    s.add_document(doc, None);
    Fixture { s, a: ids.0, b: ids.1, c: ids.2, held: ids.3 }
}

fn select(s: &mut Session, ids: &[LayerId]) {
    let ids: Vec<u64> = ids.iter().map(|i| i.0).collect();
    s.execute("layer.select", json!({"layers": ids})).unwrap();
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn states(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn bounds(s: &Session, id: LayerId) -> Rect {
    crate::damage::layer_bounds(doc(s).layer(id).unwrap()).unwrap()
}

#[test]
fn lock_position_on_a_selected_layer_greys_the_eight_entries() {
    // Three and four selected layers; the locked one is active or not.
    for selection in [[0usize, 1, 3, 9], [0, 1, 2, 3], [3, 0, 1, 9], [3, 0, 1, 2]] {
        let mut f = fixture(Locks::default());
        let all = [f.a, f.b, f.c, f.held];
        let ids: Vec<LayerId> = selection.iter().filter(|i| **i < 4).map(|i| all[*i]).collect();
        select(&mut f.s, &ids);
        for entry in ENTRIES {
            assert!(f.s.is_enabled(entry), "{entry}: enabled without a lock, {selection:?}");
        }
        let held = f.held;
        f.s.edit("lock", |doc, _| {
            doc.layer_mut(held).unwrap().locks = POSITION;
            Ok(())
        })
        .unwrap();
        for entry in ENTRIES {
            let reason = f.s.disabled_reason(entry).unwrap_or_else(|| panic!("{entry} stays enabled, {selection:?}"));
            assert!(reason.contains(HELD), "{entry}: {reason}");
        }
    }
}

#[test]
fn a_selected_layer_with_lock_position_or_lock_all_refuses_the_distribution_by_name() {
    for (locks, case) in [(POSITION, "Lock Position"), (ALL, "Lock All")] {
        for entry in ENTRIES {
            for ids in [[0usize, 1, 3], [0, 1, 2]] {
                let mut f = fixture(locks);
                let all = [f.a, f.b, f.c, f.held];
                // The second set holds the locked layer as a fourth selected one.
                let mut picked: Vec<LayerId> = ids.iter().map(|i| all[*i]).collect();
                if ids == [0, 1, 2] {
                    picked.push(f.held);
                }
                select(&mut f.s, &picked);
                let (before, history) = (doc(&f.s).clone(), states(&f.s));
                let error = f.s.execute(entry, json!({})).expect_err(&format!("{entry}, {case}: refused"));
                assert!(error.to_string().contains(HELD), "{entry}, {case}: {error}");
                assert!(*doc(&f.s) == before, "{entry}, {case}: nothing moved");
                assert_eq!(states(&f.s), history, "{entry}, {case}: no History state");
            }
        }
    }
}

/// The locked layer is the leftmost and would stay where it is: still refused.
#[test]
fn the_locked_layer_staying_in_place_is_refused_too() {
    let mut f = fixture(POSITION);
    let held = f.held;
    f.s.edit("move", |doc, _| {
        let layer = doc.layer_mut(held).unwrap();
        let mut moved = paint(HELD, Rect::new(0, 100, 10, 110));
        moved.id = layer.id;
        moved.locks = POSITION;
        *layer = moved;
        Ok(())
    })
    .unwrap();
    select(&mut f.s, &[f.held, f.a, f.b]);
    let (before, history) = (doc(&f.s).clone(), states(&f.s));
    let error = f.s.execute("layer.distribute.leftEdges", json!({})).expect_err("refused");
    assert!(error.to_string().contains(HELD), "{error}");
    assert!(*doc(&f.s) == before);
    assert_eq!(states(&f.s), history);
}

#[test]
fn lock_transparent_pixels_and_lock_image_pixels_do_not_block() {
    for (locks, case) in [(TRANSPARENCY, "Lock Transparent Pixels"), (PIXELS, "Lock Image Pixels")] {
        let mut f = fixture(locks);
        select(&mut f.s, &[f.a, f.b, f.c]);
        let held = f.b;
        f.s.edit("lock", |doc, _| {
            doc.layer_mut(held).unwrap().locks = locks;
            Ok(())
        })
        .unwrap();
        for entry in ENTRIES {
            assert!(f.s.is_enabled(entry), "{entry}, {case}");
        }
        f.s.execute("layer.distribute.leftEdges", json!({})).unwrap();
        assert_eq!(bounds(&f.s, f.b).x0, 135, "{case}: B moved to the even spacing");
    }
}

/// Not measured, so as before.
#[test]
fn the_unmeasured_cases_keep_todays_behaviour() {
    // The menu state with Lock All stays enabled.
    let mut f = fixture(ALL);
    select(&mut f.s, &[f.a, f.b, f.held]);
    for entry in ENTRIES {
        assert!(f.s.is_enabled(entry), "{entry}: Lock All");
    }

    // A locked layer that is not selected does not matter.
    for locks in [POSITION, ALL] {
        let mut f = fixture(locks);
        select(&mut f.s, &[f.a, f.b, f.c]);
        for entry in ENTRIES {
            assert!(f.s.is_enabled(entry), "{entry}: locked layer not selected");
        }
        f.s.execute("layer.distribute.leftEdges", json!({})).unwrap();
        assert_eq!(bounds(&f.s, f.b).x0, 135);
        assert_eq!(bounds(&f.s, f.held), Rect::new(320, 200, 360, 240));
    }

    // With a pixel selection the locked layer is not looked at (as for Align): the command runs.
    let mut f = fixture(POSITION);
    select(&mut f.s, &[f.a, f.b, f.held]);
    f.s.execute("select.rect", json!({"x": 0, "y": 0, "width": 400, "height": 300})).unwrap();
    for entry in ENTRIES {
        assert!(f.s.is_enabled(entry), "{entry}: Lock Position with a pixel selection");
    }
    // Left Edges leaves A and the locked layer (the right-most left edge) where they are and moves B.
    f.s.execute("layer.distribute.leftEdges", json!({})).unwrap();
    assert_eq!(bounds(&f.s, f.held), Rect::new(320, 200, 360, 240));
    assert_eq!(bounds(&f.s, f.b).x0, 170, "B moved to the even spacing");
}

/// Not measured: a group whose child is position-locked is not itself locked, so it keeps distributing, also with that
/// child selected next to it.
#[test]
fn a_group_with_a_position_locked_child_keeps_todays_behaviour() {
    for child_selected in [false, true] {
        let mut f = fixture(Locks::default());
        let child = paint("Child", Rect::new(40, 200, 60, 220));
        let child_id = child.id;
        let mut child = child;
        child.locks = POSITION;
        let group = Layer::group("Group", vec![child]);
        let group_id = group.id;
        f.s.edit("add", |doc, _| {
            doc.layers.push(group);
            Ok(())
        })
        .unwrap();
        let mut picked = vec![f.a, f.b, group_id];
        if child_selected {
            picked.push(child_id);
        }
        select(&mut f.s, &picked);
        assert!(doc(&f.s).effective_locks(child_id).position && !doc(&f.s).effective_locks(group_id).position);
        for entry in ENTRIES {
            assert!(f.s.is_enabled(entry), "{entry}: group with a locked child");
        }
        // The group is the middle one and moves, its locked child with it.
        let result = f.s.execute("layer.distribute.leftEdges", json!({})).unwrap();
        assert_eq!(result["moved"], 1);
        assert_eq!(bounds(&f.s, child_id).x0, 85);
    }
}

/// Three unlocked layers on an artboard, all selected, with `key` locked on the board.
fn on_a_locked_board(key: &str) -> (Session, [LayerId; 3]) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 1000, "height": 700})).unwrap();
    let on = board(&mut s, [50, 50, 400, 400], "Board");
    let ids = [(100, 110), (150, 120), (300, 130)].map(|(x, y)| {
        let id = add_rect(&mut s, Rect::new(x, y, x + 40, y + 40));
        into(&mut s, id, on);
        id
    });
    lock(&mut s, on, key);
    select(&mut s, &ids);
    (s, ids)
}

/// Lock Position on an artboard holds only the board (#18157): its layers still distribute and align.
#[test]
fn layers_on_a_position_locked_board_still_distribute_and_align() {
    let (mut s, ids) = on_a_locked_board("position");
    for entry in ENTRIES.into_iter().chain(["layer.align.leftEdges", "layer.align.topEdges"]) {
        assert!(s.is_enabled(entry), "{entry}");
    }
    let [first, middle, last] = ids.map(|id| bounds(&s, id));
    s.execute("layer.distribute.leftEdges", json!({})).unwrap();
    let after = ids.map(|id| bounds(&s, id));
    assert_eq!((after[0], after[2]), (first, last), "the outer layers stay");
    assert!(after[1].x0 > middle.x0);
    assert_eq!(after[1].x0 - first.x0, last.x0 - after[1].x0, "even spacing");

    s.execute("layer.align.leftEdges", json!({})).unwrap();
    assert!(ids.iter().all(|id| bounds(&s, *id).x0 == first.x0), "aligned");
}

#[test]
fn lock_all_on_a_board_still_refuses_its_layers() {
    let (mut s, _) = on_a_locked_board("all");
    let (before, history) = (doc(&s).clone(), states(&s));
    for entry in ENTRIES.into_iter().chain(["layer.align.leftEdges"]) {
        let error = s.execute(entry, json!({})).expect_err(entry);
        assert!(error.to_string().contains("position-locked"), "{entry}: {error}");
        assert!(*doc(&s) == before, "{entry}: nothing moved");
        assert_eq!(states(&s), history, "{entry}: no History state");
    }
}

/// A plain group is not an artboard: its Lock Position holds what is in it.
#[test]
fn lock_position_on_a_plain_group_greys_and_refuses_its_layers() {
    let mut f = fixture(Locks::default());
    let child = paint(HELD, Rect::new(90, 200, 110, 220));
    let child_id = child.id;
    let mut group = Layer::group("Group", vec![child]);
    group.locks = POSITION;
    f.s.edit("add", |doc, _| {
        doc.layers.push(group);
        Ok(())
    })
    .unwrap();
    select(&mut f.s, &[f.a, f.b, child_id]);
    let (before, history) = (doc(&f.s).clone(), states(&f.s));
    for entry in ENTRIES {
        assert!(!f.s.is_enabled(entry), "{entry}");
        let error = f.s.execute(entry, json!({})).expect_err(entry);
        assert!(error.to_string().contains(HELD), "{entry}: {error}");
        assert!(*doc(&f.s) == before, "{entry}: nothing moved");
        assert_eq!(states(&f.s), history, "{entry}: no History state");
    }
}
