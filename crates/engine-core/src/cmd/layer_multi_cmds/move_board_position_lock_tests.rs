//! #18157: Lock position on an artboard pins only the board. Its unlocked layers still move by
//! drag and nudge; the board itself is still refused, Lock all on the board still reaches its
//! layers, and Lock position on a plain group still pins what it holds.

use super::*;

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn add_rect(s: &mut Session, r: Rect) -> LayerId {
    s.edit("rect", |doc, active| {
        let fmt = doc.pixel_format();
        let mut l = Layer::raster(doc.next_layer_name("Layer"), fmt);
        l.surface_mut().unwrap().fill_rect(r, &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
        let id = doc.insert_above(None, l);
        *active = Some(id);
        Ok(id)
    })
    .unwrap()
}

fn into(s: &mut Session, id: LayerId, parent: LayerId) {
    s.execute("layer.moveTo", json!({"layer": id.0, "target": parent.0, "position": "into"})).unwrap();
}

fn select(s: &mut Session, id: LayerId) {
    s.execute("layer.select", json!({"layer": id.0, "mode": "replace"})).unwrap();
}

/// Locks `id` with the Layers panel's lock command (`lock` is its key: "position" or "all").
fn lock(s: &mut Session, id: LayerId, lock: &str) {
    select(s, id);
    s.execute("layer.lockLayers", json!({ lock: true })).unwrap();
}

/// A Move-tool drag (with auto-nesting) or an arrow-key nudge of `id` alone.
fn moves(s: &mut Session, id: LayerId, dx: i32, dy: i32, nest: bool) -> Result<Value> {
    select(s, id);
    s.execute("layer.translate", json!({"dx": dx, "dy": dy, "nest": nest}))
}

fn bounds(s: &Session, id: LayerId) -> Rect {
    doc(s).layer(id).unwrap().surface().unwrap().content_bounds()
}

/// Board1 (50,50-450,450) holding A (red 100,100-200,200).
fn setup() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 1000, "height": 700})).unwrap();
    let b1 = LayerId(s.execute("layer.new.artboard", json!({"rect": [50, 50, 400, 400], "name": "Board1"})).unwrap()["layer"].as_u64().unwrap());
    let a = add_rect(&mut s, Rect::new(100, 100, 200, 200));
    into(&mut s, a, b1);
    (s, b1, a)
}

#[test]
fn a_layer_on_a_position_locked_board_moves_by_drag_and_nudge() {
    for (nest, how) in [(true, "drag"), (false, "nudge")] {
        let (mut s, b1, a) = setup();
        lock(&mut s, b1, "position");
        let before = bounds(&s, a);
        moves(&mut s, a, 60, 60, nest).unwrap_or_else(|e| panic!("{how}: {e}"));
        let after = bounds(&s, a);
        assert!(after.x0 > before.x0 && after.y0 > before.y0, "{how}: A moved right and down");
        assert_eq!(doc(&s).artboard_of(a), Some(b1), "{how}: A stays on Board1");
    }
}

#[test]
fn the_position_locked_board_itself_is_still_refused() {
    let (mut s, b1, a) = setup();
    lock(&mut s, b1, "position");
    let board = doc(&s).layer(b1).unwrap().artboard().unwrap().rect;
    let before = bounds(&s, a);
    assert!(moves(&mut s, b1, 60, 60, false).is_err());
    assert_eq!(doc(&s).layer(b1).unwrap().artboard().unwrap().rect, board);
    assert_eq!(bounds(&s, a), before);
}

#[test]
fn lock_all_on_a_board_still_pins_its_layers() {
    let (mut s, b1, a) = setup();
    lock(&mut s, b1, "all");
    let before = bounds(&s, a);
    assert!(moves(&mut s, a, 60, 60, false).is_err());
    assert_eq!(bounds(&s, a), before);
}

#[test]
fn lock_position_on_a_plain_group_still_pins_its_layers() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 400})).unwrap();
    let a = add_rect(&mut s, Rect::new(100, 100, 200, 200));
    let g = LayerId(s.execute("layer.new.group", json!({"name": "G"})).unwrap()["layer"].as_u64().unwrap());
    into(&mut s, a, g);
    lock(&mut s, g, "position");
    let before = bounds(&s, a);
    assert!(moves(&mut s, a, 60, 60, false).is_err());
    assert_eq!(bounds(&s, a), before);
}
