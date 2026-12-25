//! #27163: a Classic gradient in a Multichannel document prints its dark end: the ink channels store density, so the
//! black end holds full ink and the white end none, and the step is named like a drag on a layer's pixels.

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

/// The reference's ink % at x = 100, 250, 400, 550 and 700 of a black to white drag between the outer two.
const INK: [(i32, f32); 5] = [(100, 100.0), (250, 86.0), (400, 61.0), (550, 30.0), (700, 0.0)];

/// A white 800x20 RGB document, converted to Multichannel (Cyan, Magenta, Yellow) when `inks`.
fn session(inks: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 20, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
    if inks {
        s.execute("image.mode.multichannel", json!({})).unwrap();
    }
    s
}

/// The Classic gradient tool's drag from (100, 10) to (700, 10), black to white.
fn drag(s: &mut Session, extra: Value) {
    let mut p = json!({"from": [100, 10], "to": [700, 10], "colors": ["#000000", "#ffffff"], "method": "smooth", "classic": true, "dither": false});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    s.execute("paint.gradient", p).unwrap();
}

/// What channel `k` stores at (x, 10), in %.
fn stored(s: &Session, k: usize, x: i32) -> f32 {
    s.active().unwrap().doc.channels[k].surface.pixel(x, 10)[0] * 100.0
}

fn last_step(s: &Session) -> String {
    s.active().unwrap().history.entries().last().unwrap().clone()
}

#[test]
fn every_ink_channel_holds_the_measured_ink() {
    let mut s = session(true);
    drag(&mut s, json!({}));
    for k in 0..3 {
        for (x, want) in INK {
            let got = stored(&s, k, x);
            assert!((got - want).abs() <= 3.0, "channel {k} at x {x}: {got:.1} % ink, measured {want}");
        }
    }
}

#[test]
fn the_black_end_is_the_dark_one_in_the_composite() {
    let mut s = session(true);
    drag(&mut s, json!({}));
    let image = photocraft_compose::flatten(&s.active().unwrap().doc);
    let luma = |x: i32| image.get(x, 10)[..3].iter().sum::<f32>();
    assert!(luma(100) < luma(400) && luma(400) < luma(700), "{} {} {}", luma(100), luma(400), luma(700));
}

#[test]
fn a_blend_mode_works_on_the_tone_the_channel_shows() {
    // Multiply with white changes nothing and with black prints solid ink.
    let mut s = session(true);
    s.execute("edit.fill", json!({"contents": "color", "color": "#808080"})).unwrap();
    let before = stored(&s, 0, 750);
    drag(&mut s, json!({"mode": "multiply"}));
    assert!((stored(&s, 0, 750) - before).abs() < 0.5, "white: {before} -> {}", stored(&s, 0, 750));
    assert!(stored(&s, 0, 50) > 99.5, "black: {}", stored(&s, 0, 50));
}

#[test]
fn a_selection_keeps_the_inks_outside_it() {
    let mut s = session(true);
    s.execute("edit.fill", json!({"contents": "color", "color": "#808080"})).unwrap();
    let before = stored(&s, 1, 50);
    s.execute("select.rect", json!({"x": 100, "y": 0, "width": 600, "height": 20})).unwrap();
    drag(&mut s, json!({}));
    assert_eq!(stored(&s, 1, 50), before);
    assert!(stored(&s, 1, 101) > 99.0);
}

#[test]
fn tiles_between_two_selected_parts_are_not_stored() {
    let mut s = session(true);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 50, "height": 20})).unwrap();
    s.execute("select.rect", json!({"x": 770, "y": 0, "width": 30, "height": 20, "mode": "add"})).unwrap();
    drag(&mut s, json!({"colors": ["#000000", "#808080"]}));
    assert!(stored(&s, 0, 10) > 99.0 && stored(&s, 0, 780) > 10.0, "both parts have ink");
    let stored: Vec<i32> = s.active().unwrap().doc.channels[0].surface.tiles().map(|(tile, _)| tile.rect().x0).collect();
    assert_eq!(stored, [0, 768], "the two tiles without ink between them hold nothing");
}

#[test]
fn a_selection_hole_keeps_the_stored_32_bit_samples() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 20, "mode": "rgb", "depth": 32, "background": "white"})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    // 0.1 is a value that does not survive turning it over twice in 32-bit floats (1 - (1 - 0.1) = 0.10000002).
    let doc = std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut());
    let area = doc.bounds();
    for channel in &mut doc.channels {
        channel.surface.try_write_region(area, &vec![0.1; 800 * 20]).unwrap();
    }
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 800, "height": 20})).unwrap();
    s.execute("select.rect", json!({"x": 300, "y": 0, "width": 200, "height": 20, "mode": "subtract"})).unwrap();
    let hole = |s: &Session| -> Vec<u32> {
        let doc = &s.active().unwrap().doc;
        (0..3).flat_map(|k| (300..500).map(move |x| (k, x))).map(|(k, x)| doc.channels[k].surface.pixel(x, 10)[0].to_bits()).collect()
    };
    let before = hole(&s);
    drag(&mut s, json!({}));
    assert_eq!(hole(&s), before, "the samples of the hole are stored as they were, bit for bit");
    assert!(stored(&s, 0, 101) > 99.0, "the selected part has ink");
}

#[test]
fn only_tiles_of_the_area_are_pruned() {
    // A tile outside the selection that holds nothing but the default ink stays as it was stored.
    let mut s = session(true);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 50, "height": 20})).unwrap();
    std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut()).channels[0].surface.tile_mut(photocraft_geom::TileCoord { tx: 3, ty: 0 });
    drag(&mut s, json!({"colors": ["#000000", "#808080"]}));
    let stored: Vec<i32> = s.active().unwrap().doc.channels[0].surface.tiles().map(|(tile, _)| tile.rect().x0).collect();
    assert_eq!(stored, [0, 768]);
}

/// An area is painted in pieces of one row of tiles, up to 16 tiles wide: a drag across three of them, off their grid, is
/// the drag down over 34 rows.
#[test]
fn a_drag_over_several_rows_of_tiles_is_the_drag_across() {
    let mut across = crate::session();
    across.execute("file.new", json!({"width": 9000, "height": 20, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
    across.execute("image.mode.multichannel", json!({})).unwrap();
    across.execute("select.rect", json!({"x": 100, "y": 0, "width": 8601, "height": 20})).unwrap();
    drag(&mut across, json!({"to": [8700, 10]}));

    let mut down = crate::session();
    down.execute("file.new", json!({"width": 20, "height": 9000, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
    down.execute("image.mode.multichannel", json!({})).unwrap();
    down.execute("select.rect", json!({"x": 0, "y": 100, "width": 20, "height": 8601})).unwrap();
    drag(&mut down, json!({"from": [10, 100], "to": [10, 8700]}));

    for k in 0..3 {
        let inks = |s: &Session, at: fn(i32) -> (i32, i32)| -> Vec<f32> {
            let surface = &s.active().unwrap().doc.channels[k].surface;
            (0..9000).map(|n| surface.pixel(at(n).0, at(n).1)[0]).collect()
        };
        assert_eq!(inks(&down, |y| (10, y)), inks(&across, |x| (x, 10)), "channel {k}");
    }
}

/// The copies that turn the ink over hold one piece: a wide canvas needs none of its own width.
#[test]
fn the_pieces_of_a_wide_area_cover_it_once_and_stay_small() {
    let area = Rect::new(-300, 10, 100_000, 600);
    let pieces: Vec<Rect> = super::pieces(area).collect();
    assert!(pieces.iter().all(|p| p.width() <= 16 * 256 && p.height() <= 256 && p.intersect(&area) == *p), "{pieces:?}");
    let size = |r: &Rect| u64::from(r.width()) * u64::from(r.height());
    assert_eq!(pieces.iter().map(size).sum::<u64>(), size(&area));
    assert!(pieces.iter().enumerate().all(|(i, a)| pieces.iter().skip(i + 1).all(|b| a.intersect(b).is_empty())));
    assert_eq!(super::pieces(Rect::new(0, 0, 0, 0)).count(), 0);
}

#[test]
fn the_step_is_draw_classic_gradient_and_undo_restores_every_ink() {
    let mut s = session(true);
    s.execute("edit.fill", json!({"contents": "color", "color": "#336699"})).unwrap();
    let inks = |s: &Session| -> Vec<f32> { (0..3).flat_map(|k| INK.map(|(x, _)| stored(s, k, x))).collect() };
    let (before, steps) = (inks(&s), s.active().unwrap().history.past_len());
    drag(&mut s, json!({}));
    assert_eq!(last_step(&s), "Draw classic gradient");
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(inks(&s), before);
}

#[test]
fn an_alpha_channel_and_the_quick_mask_keep_their_polarity() {
    let mut s = session(false);
    s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
    drag(&mut s, json!({"target": {"channel": 0}}));
    assert!(stored(&s, 0, 100) < 1.0 && stored(&s, 0, 700) > 99.0, "black hides, white reveals");
    assert_eq!(last_step(&s), "Gradient");

    let mut s = session(false);
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    drag(&mut s, json!({"target": "quickMask"}));
    let mask = &s.active().unwrap().doc.quick_mask.as_ref().unwrap().surface;
    assert!(mask.pixel(100, 10)[0] < 0.01 && mask.pixel(700, 10)[0] > 0.99);
}
