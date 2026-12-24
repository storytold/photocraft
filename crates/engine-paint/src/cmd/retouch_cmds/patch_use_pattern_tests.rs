//! Use Pattern (#12126): `paint.patch` with a `pattern` heals the selection with the tiled
//! pattern as its texture — no drag offset — in one "Patch Selection" history step, and the
//! selection stays. The fixture is the issue's: a plain grey document with a black spot
//! selected.

use super::*;

const GREY: f32 = 128.0 / 255.0;
const SPOT: Rect = Rect::new(100, 100, 140, 140);

/// A grey document with a black spot at [`SPOT`], the spot selected, and one library pattern:
/// a smooth 24x24 photographic-style texture (a sine product about the fixture's grey, mean
/// grey, per-pixel gradient at most ~0.07) — the membrane solve preserves the source's
/// gradients, so a hard-edged checker could never blend to the grey at the ring, while a
/// smooth texture heals to it there and stays itself inside. Returns the session and id.
fn session() -> (Session, String) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 240, "height": 240, "depth": 8, "mode": "rgb"})).unwrap();
    s.edit("setup", |doc, active| {
        let bounds = doc.bounds();
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surf.fill_rect(bounds, &[GREY, GREY, GREY, 1.0]);
        surf.fill_rect(SPOT, &[0.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    let fmt = s.active().unwrap().doc.pixel_format();
    let mut tile = Surface::new(fmt);
    for y in 0..24 {
        for x in 0..24 {
            let level = 0.5 + 0.25 * (2.0 * std::f32::consts::PI * x as f32 / 24.0).sin() * (2.0 * std::f32::consts::PI * y as f32 / 24.0).sin();
            tile.fill_rect(Rect::new(x, y, x + 1, y + 1), &[level, level, level, 1.0]);
        }
    }
    let pat = Pattern::new("Patch texture", tile, 24, 24);
    let id = pat.id.clone();
    s.patterns.items.push(pat);
    s.execute("select.rect", json!({"x": 100, "y": 100, "width": 40, "height": 40})).unwrap();
    (s, id)
}

fn px(s: &Session, x: i32, y: i32) -> [f32; 4] {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)
}

fn bounds(s: &mut Session) -> Value {
    s.execute("document.inspect", json!({})).unwrap()["selectionBounds"].clone()
}

fn history_len(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

#[test]
fn use_pattern_heals_the_spot_with_the_pattern_texture() {
    let (mut s, id) = session();
    // The pattern lives only in the library until the patch copies it into the document.
    assert!(!s.active().unwrap().doc.patterns.iter().any(|p| p.id == id));
    let steps = history_len(&s);
    let r = s.execute("paint.patch", json!({"pattern": id.clone()})).unwrap();
    assert_eq!(r["pattern"], json!(id));
    assert_eq!(r["offset"], json!([0, 0]), "a pattern patch needs no drag offset");
    // One history step, named as a dragged patch; the selection stays, and the pattern joined
    // the document in that same step so the document renders on its own.
    assert_eq!(history_len(&s), steps + 1);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Patch Selection"));
    assert_eq!(bounds(&mut s), json!([100, 100, 40, 40]));
    assert!(s.active().unwrap().doc.patterns.iter().any(|p| p.id == id), "the pattern is copied into the document");
    // Outside the selection nothing changed.
    for (x, y) in [(99, 120), (141, 120), (120, 99), (120, 141)] {
        assert_eq!(px(&s, x, y), [GREY, GREY, GREY, 1.0], "({x},{y}) outside the spot");
    }
    // Just inside the edge the membrane has healed the colour to the surrounding grey…
    let mut ring_dev = 0.0f32;
    let ring: Vec<(i32, i32)> = (101..139).flat_map(|x| [(x, 101), (x, 138)]).chain((102..138).flat_map(|y| [(101, y), (138, y)])).collect();
    for (x, y) in ring {
        let p = px(&s, x, y);
        ring_dev = ring_dev.max(p[..3].iter().map(|c| (c - GREY).abs()).fold(0.0f32, f32::max));
    }
    // …while the inside carries the pattern: well inside the edge (where the boundary's
    // colour fit has decayed) the texture's own range survives, neither flat nor black.
    let (mut lo, mut hi) = (1.0f32, 0.0f32);
    for y in 106..134 {
        for x in 106..134 {
            let v = px(&s, x, y)[0];
            lo = lo.min(v);
            hi = hi.max(v);
        }
    }
    let range = hi - lo;
    assert!(ring_dev < 0.15, "the ring inside the edge matches the grey: +-{ring_dev}");
    assert!(range > 0.25, "the pattern texture survives inside: range {lo}..{hi}");
    assert!(ring_dev < range * 0.6, "texture inside, grey at the ring: range {range}, ring +-{ring_dev}");
    assert!(lo > 0.05 && hi < 0.95, "the inside is neither flat black nor white: {lo}..{hi}");
    // One undo brings the black spot back; redo re-applies the pattern.
    let patched = px(&s, 120, 120);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(px(&s, 120, 120), [0.0, 0.0, 0.0, 1.0]);
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(px(&s, 120, 120), patched);
}

#[test]
fn use_pattern_in_destination_mode_still_heals_in_place() {
    // Use Pattern in Destination mode was not measured in the reference application; a pattern
    // patch has no dragged-to place, so it heals the selection in place and the selection stays.
    let (mut s, id) = session();
    s.execute("paint.patch", json!({"pattern": id, "mode": "destination"})).unwrap();
    assert_eq!(bounds(&mut s), json!([100, 100, 40, 40]));
    assert_ne!(px(&s, 120, 120), [0.0, 0.0, 0.0, 1.0], "the spot was patched in place");
}

#[test]
fn a_bad_pattern_is_refused_without_a_step_or_a_pixel() {
    let (mut s, _id) = session();
    let steps = history_len(&s);
    for (params, why) in [
        (json!({"pattern": "no-such-pattern"}), "unknown id"),
        (json!({"pattern": 7}), "a number"),
        (json!({"pattern": ""}), "an empty id"),
        (json!({"pattern": null}), "null"),
    ] {
        let e = s.execute("paint.patch", params.clone()).unwrap_err();
        assert!(e.to_string().contains("pattern"), "{why}: {e}");
        assert_eq!(history_len(&s), steps, "{why}: no history step");
        assert_eq!(px(&s, 120, 120), [0.0, 0.0, 0.0, 1.0], "{why}: no pixel changed");
    }
}

#[test]
fn use_pattern_without_a_selection_and_with_content_aware_are_refused() {
    let (mut s, id) = session();
    s.execute("select.deselect", json!({})).unwrap();
    let steps = history_len(&s);
    let e = s.execute("paint.patch", json!({"pattern": id.clone()})).unwrap_err();
    assert!(e.to_string().contains("select"), "no selection: {e}");
    assert_eq!(history_len(&s), steps);
    // Content-Aware hides Use Pattern; the command refuses the combination rather than ignoring it.
    let (mut s, id) = session();
    let e = s.execute("paint.patch", json!({"pattern": id, "contentAware": true, "offset": [10, 0]})).unwrap_err();
    assert!(e.to_string().contains("pattern"), "content-aware with a pattern: {e}");
    assert_eq!(px(&s, 120, 120), [0.0, 0.0, 0.0, 1.0]);
}

#[test]
fn without_a_pattern_a_zero_offset_is_still_refused() {
    let (mut s, _id) = session();
    let steps = history_len(&s);
    assert!(s.execute("paint.patch", json!({"offset": [0, 0]})).is_err());
    assert_eq!(history_len(&s), steps);
}
