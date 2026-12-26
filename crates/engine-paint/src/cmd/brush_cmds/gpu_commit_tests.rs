//! A live stroke whose coverage a GPU draws (`LiveStroke::begin_gpu`) commits through the code a
//! CPU stroke's coverage goes through. Here a CPU-built stroke stands in for the GPU: its coverage
//! of each tile the dabs touched is fed back at the end, in any order and more than once, and the
//! commit must be the pixels `paint.stroke` writes, bit for bit. That guards the bookkeeping
//! (which tiles are touched, the bounds, refusing a tile left unfed), not the GPU.

use super::overlay_tests::{PTS, brush, points, same_pixels, scene, surface};
use super::*;
use crate::brush_cmds::LiveStrokeExt;

const W: i32 = 120;
const H: i32 = 80;

/// The stroke on a scene, its dabs generated as the canvas would, and the CPU stroke that stands
/// in for the GPU's coverage.
fn strokes(p: &mut Value) -> (Session, LiveStroke, LiveStroke) {
    let s = scene(8, &|_| ());
    p["points"] = json!([PTS[0]]);
    let (mut gpu, _) = LiveStroke::begin_gpu(&s, "paint.stroke", p).unwrap();
    let mut cpu = LiveStroke::begin_overlay(&s, "paint.stroke", p).unwrap();
    for c in PTS[1..].chunks(2) {
        gpu.push_dabs(&points(c)).unwrap();
        cpu.push(&points(c)).unwrap();
    }
    gpu.finish_dabs().unwrap();
    cpu.renderer.finish();
    (s, gpu, cpu)
}

/// The stand-in GPU's coverage of tile `key` as the CPU stroke has it now.
fn tile_of(cpu: &LiveStroke, key: (i32, i32)) -> Vec<f32> {
    cpu.renderer.coverage_in(Rect::new(key.0 * 64, key.1 * 64, key.0 * 64 + 64, key.1 * 64 + 64))
}

/// Feed `keys` as of `as_of`.
fn feed(gpu: &mut LiveStroke, cpu: &LiveStroke, keys: &[(i32, i32)], as_of: u64) {
    for &k in keys {
        gpu.feed_coverage(k, &tile_of(cpu, k), as_of);
    }
}

#[test]
fn fed_coverage_commits_what_paint_stroke_writes() {
    for (name, order) in [("in order", 0), ("reversed", 1), ("stale first, then current", 2)] {
        let mut p = brush(json!({}));
        let (mut s, mut gpu, cpu) = strokes(&mut p);
        let (keys, e) = gpu.unfed_keys();
        assert!(keys.len() > 1, "{name}: the stroke spans several coverage tiles");
        match order {
            1 => feed(&mut gpu, &cpu, &keys.iter().rev().copied().collect::<Vec<_>>(), e),
            2 => {
                // A tile fed once with something else, as a read-back of an earlier state would
                // be, is replaced by the next feed.
                for &k in &keys {
                    gpu.feed_coverage(k, &vec![0.25; 64 * 64], e);
                }
                feed(&mut gpu, &cpu, &keys, e);
            }
            _ => feed(&mut gpu, &cpu, &keys, e),
        }
        let seed = gpu.seed;
        s.offer_live_stroke(gpu).unwrap();
        p["points"] = json!(PTS);
        p["seed"] = json!(seed);
        let taken = s.execute("paint.stroke", p.clone()).unwrap();
        assert!(taken.get("fromLive").is_some(), "{name}: the commit took the live pixels");
        let mut plain = scene(8, &|_| ());
        plain.execute("paint.stroke", p).unwrap();
        assert!(same_pixels(&surface(&s), &surface(&plain), Rect::new(0, 0, W, H)), "{name}: the commit is paint.stroke's pixels");
    }
}

#[test]
fn a_commit_with_coverage_still_to_read_back_is_refused() {
    let mut p = brush(json!({}));
    let (_, mut gpu, cpu) = strokes(&mut p);
    let (keys, e) = gpu.unfed_keys();
    feed(&mut gpu, &cpu, &keys[1..], e);
    assert!(gpu.into_commit().is_err(), "a tile was never fed");
}

/// A single point's dab is made when the stroke ends: before that no tile is unfed, and
/// committing would lose the dab.
#[test]
fn a_gpu_stroke_cannot_commit_before_its_last_dabs() {
    let s = scene(8, &|_| ());
    let mut p = brush(json!({}));
    p["points"] = json!([PTS[0]]);
    let (early, _) = LiveStroke::begin_gpu(&s, "paint.stroke", &p).unwrap();
    assert!(early.into_commit().is_err(), "the last dabs were not made");
    let (mut gpu, _) = LiveStroke::begin_gpu(&s, "paint.stroke", &p).unwrap();
    gpu.finish_dabs().unwrap();
    let (keys, e) = gpu.unfed_keys();
    for k in keys {
        gpu.feed_coverage(k, &vec![0.0; 64 * 64], e);
    }
    assert!(gpu.into_commit().is_ok());
}

/// A GPU stroke that has made its last dabs takes no more points: the end-of-stroke step would not
/// run again for them.
#[test]
fn a_gpu_stroke_takes_no_points_after_its_last_dabs() {
    let s = scene(8, &|_| ());
    let mut p = brush(json!({}));
    p["points"] = json!([PTS[0]]);
    let (mut gpu, _) = LiveStroke::begin_gpu(&s, "paint.stroke", &p).unwrap();
    gpu.finish_dabs().unwrap();
    let (points_before, touched_before) = (gpu.points.len(), gpu.touched_keys());
    assert!(gpu.push_dabs(&points(&PTS[1..])).is_err());
    assert_eq!(gpu.points.len(), points_before);
    assert_eq!(gpu.touched_keys(), touched_before);
}

/// A rotation outside the f32 range reads as infinity: refused with the batch left out, rather than
/// a dab dropped from the geometry the caller stamps.
#[test]
fn a_pen_rotation_that_is_not_finite_is_refused() {
    let s = scene(8, &|_| ());
    let mut p = brush(json!({}));
    p["points"] = json!([PTS[0]]);
    let (mut gpu, _) = LiveStroke::begin_gpu(&s, "paint.stroke", &p).unwrap();
    let (points_before, touched_before) = (gpu.points.len(), gpu.touched_keys());
    let mut batch = points(&PTS[1..3]);
    batch[1].rotation = f32::INFINITY;
    assert!(gpu.push_dabs(&batch).is_err());
    assert_eq!(gpu.points.len(), points_before);
    assert_eq!(gpu.touched_keys(), touched_before);
    assert!(gpu.push_dabs(&points(&PTS[1..3])).is_ok(), "the stroke goes on with finite points");
}

/// Only a GPU stroke ends its dabs here: a CPU overlay stroke's pending tail stays with its commit.
#[test]
fn finish_dabs_on_a_stroke_the_gpu_does_not_draw_makes_none() {
    let s = scene(8, &|_| ());
    let mut p = brush(json!({"smoothing": 0.6}));
    p["points"] = json!([PTS[0]]);
    let mut cpu = LiveStroke::begin_overlay(&s, "paint.stroke", &p).unwrap();
    cpu.push(&points(&PTS[1..])).unwrap();
    assert!(cpu.finish_dabs().unwrap().is_empty());
    assert!(!cpu.gpu_finished);
}

#[test]
fn a_dab_without_stamp_geometry_cannot_be_committed() {
    let mut p = brush(json!({}));
    let (_, mut gpu, _) = strokes(&mut p);
    let invalid = photocraft_paint::Dab::round(photocraft_geom::Point { x: 60.0, y: 40.0 }, f32::NAN, 1.0);
    assert!(gpu.geometry(&[invalid]).is_err());
    assert!(matches!(gpu.into_commit(), Err(error) if error.to_string().contains("without stamp geometry")));
}

#[test]
fn push_is_refused_on_a_gpu_stroke() {
    let s = scene(8, &|_| ());
    let mut p = brush(json!({}));
    p["points"] = json!([PTS[0]]);
    let (mut gpu, _) = LiveStroke::begin_gpu(&s, "paint.stroke", &p).unwrap();
    let (points_before, touched_before) = (gpu.points.len(), gpu.touched_keys());
    assert!(gpu.push(&points(&PTS[1..])).is_err());
    assert_eq!(gpu.points.len(), points_before);
    assert_eq!(gpu.touched_keys(), touched_before);
}

#[test]
fn a_gpu_stroke_draws_no_coverage_itself() {
    let mut p = brush(json!({}));
    let (_, gpu, _) = strokes(&mut p);
    assert!(gpu.bounds().width() > 0, "the dabs' rectangles are the stroke's bounds");
    assert_eq!(gpu.renderer.coverage_at(60, 40), 0.0, "nothing was rasterised");
}

#[test]
fn a_stroke_the_gpu_cannot_draw_is_refused_with_a_reason() {
    let s = scene(8, &|_| ());
    let mut p = brush(json!({"erase": true}));
    p["points"] = json!(PTS);
    assert!(LiveStroke::begin_gpu(&s, "paint.stroke", &p).is_err());
}

/// A symmetric stroke paints mirrored passes the GPU does not stamp: it is refused, so the caller
/// draws it on the CPU, and a CPU overlay stroke of the same session reports the same refusal.
#[test]
fn a_symmetric_stroke_is_refused() {
    let mut s = scene(8, &|_| ());
    s.execute("paint.setSymmetry", json!({"mode": "vertical"})).unwrap();
    let mut p = brush(json!({}));
    p["points"] = json!(PTS);
    assert!(LiveStroke::begin_gpu(&s, "paint.stroke", &p).is_err());
    let cpu = LiveStroke::begin_overlay(&s, "paint.stroke", &p).unwrap();
    assert!(cpu.gpu_preview().is_err(), "no GPU preview of a symmetric stroke");
}

/// A read-back asked for: the tiles' coverage as it was, and the epoch it was asked at.
type AskedFor = (Vec<((i32, i32), Vec<f32>)>, u64);

/// The strokes of `PTS` one point at a time with a small brush, so most tiles go calm while the
/// stroke is still drawn; `deliver` decides when the calm tiles' coverage arrives. Returns the
/// session, the GPU stroke after its last read-back and the tiles that were asked for mid-stroke.
fn drawn_with_calm_reads(p: &mut Value, delayed: bool) -> (Session, LiveStroke, Vec<(i32, i32)>) {
    let s = scene(8, &|_| ());
    p["points"] = json!([PTS[0]]);
    let (mut gpu, _) = LiveStroke::begin_gpu(&s, "paint.stroke", p).unwrap();
    let mut cpu = LiveStroke::begin_overlay(&s, "paint.stroke", p).unwrap();
    let mut asked: Vec<(i32, i32)> = Vec::new();
    // Read-backs asked for and not yet delivered: the tiles' coverage as it was, and when.
    let mut in_flight: Vec<AskedFor> = Vec::new();
    for c in PTS[1..].chunks(1) {
        gpu.push_dabs(&points(c)).unwrap();
        cpu.push(&points(c)).unwrap();
        let (keys, e) = gpu.calm_keys(1);
        asked.extend(&keys);
        let tiles: Vec<_> = keys.iter().map(|k| (*k, tile_of(&cpu, *k))).collect();
        if delayed {
            in_flight.push((tiles, e));
        } else {
            for (k, v) in &tiles {
                gpu.feed_coverage(*k, v, e);
            }
        }
    }
    gpu.finish_dabs().unwrap();
    cpu.renderer.finish();
    // Delayed read-backs arrive after the dabs that came since.
    for (tiles, e) in &in_flight {
        for (k, v) in tiles {
            gpu.feed_coverage(*k, v, *e);
        }
    }
    let (rest, e) = gpu.unfed_keys();
    // A tile asked for during the stroke and touched again afterwards is still to read: what was
    // fed for it, current when it was asked for, no longer includes every dab.
    assert!(rest.iter().any(|k| asked.contains(k)), "a tile read back mid-stroke was touched again and is unfed (asked {asked:?}, left {rest:?})");
    assert!(!asked.is_empty(), "some tiles went calm and were asked for during the stroke");
    feed(&mut gpu, &cpu, &rest, e);
    (s, gpu, asked)
}

fn small_brush() -> Value {
    brush(json!({"brush": {"size": 14, "hardness": 0.3, "flow": 0.6}}))
}

#[test]
fn coverage_read_back_during_the_stroke_commits_what_paint_stroke_writes() {
    for (name, delayed) in [("fed as asked for", false), ("fed late, after later dabs", true)] {
        let mut p = small_brush();
        let (mut s, gpu, _) = drawn_with_calm_reads(&mut p, delayed);
        let seed = gpu.seed;
        s.offer_live_stroke(gpu).unwrap();
        p["points"] = json!(PTS);
        p["seed"] = json!(seed);
        assert!(s.execute("paint.stroke", p.clone()).unwrap().get("fromLive").is_some());
        let mut plain = scene(8, &|_| ());
        plain.execute("paint.stroke", p).unwrap();
        assert!(same_pixels(&surface(&s), &surface(&plain), Rect::new(0, 0, W, H)), "{name}: the commit is paint.stroke's pixels");
    }
}

/// A feed that predates a touch of its tile does not make the tile current, whatever the order
/// the tiles arrive in.
#[test]
fn a_feed_older_than_a_touch_does_not_count() {
    // Corner rounding holds a segment until it has the next point. Feed enough of a straight
    // stroke for both updates to generate settled dabs on the same tile.
    let pts = [[16.0, 32.0, 1.0], [22.0, 32.0, 1.0], [28.0, 32.0, 1.0], [34.0, 32.0, 1.0], [40.0, 32.0, 1.0]];
    let mut p = small_brush();
    p["points"] = json!([pts[0]]);
    let s = scene(8, &|_| ());
    let (mut gpu, _) = LiveStroke::begin_gpu(&s, "paint.stroke", &p).unwrap();
    let mut cpu = LiveStroke::begin_overlay(&s, "paint.stroke", &p).unwrap();
    let first = points(&pts[1..3]);
    gpu.push_dabs(&first).unwrap();
    cpu.push(&first).unwrap();
    let (keys, early) = gpu.unfed_keys();
    feed(&mut gpu, &cpu, &keys, early);
    assert!(gpu.unfed_keys().0.is_empty(), "every tile is current when nothing touched it since");

    let next = points(&pts[3..]);
    gpu.push_dabs(&next).unwrap();
    let (now, late) = gpu.unfed_keys();
    let retouched = *now.iter().find(|key| keys.contains(key)).expect("the new dabs touched a tile that was already fed");
    feed(&mut gpu, &cpu, &[retouched], early);
    assert_eq!(gpu.unfed_keys().0, now, "a read-back as of before the touch leaves the tile unfed");

    cpu.push(&next).unwrap();
    feed(&mut gpu, &cpu, &now, late);
    assert!(gpu.unfed_keys().0.is_empty(), "a read-back as of after it makes it current");
}

/// A smoothed GPU stroke's tail is what ending it makes, as a preview: it touches no coverage tile
/// and grows no coverage bounds (so no read-back is ever asked for it), and the `redraw` rectangle
/// holds it. `finish_dabs` then makes the same dabs for real.
#[test]
fn a_smoothed_gpu_strokes_tail_is_what_finishing_makes_and_touches_nothing() {
    // The smoothing tail is there only with `catchUpOnEnd`.
    let mut p = brush(json!({"smoothing": 0.7, "brush": {"size": 22, "hardness": 0.3, "flow": 0.6, "smoothing": {"catchUpOnEnd": true}}}));
    let s = scene(8, &|_| ());
    p["points"] = json!([PTS[0]]);
    let (mut gpu, _) = LiveStroke::begin_gpu(&s, "paint.stroke", &p).unwrap();
    for c in PTS[1..].chunks(2) {
        gpu.push_dabs(&points(c)).unwrap();
    }
    let (touched, bounds) = (gpu.touched_keys(), gpu.renderer.bounds());
    let (tail, redraw) = gpu.tail_dabs().unwrap();
    assert!(!tail.is_empty(), "a smoothed stroke lags its pen");
    assert_eq!((gpu.touched_keys(), gpu.renderer.bounds()), (touched, bounds), "the preview tail changes nothing of the stroke");
    assert!(tail.iter().all(|d| d.rect.intersect(&redraw) == d.rect), "the redraw rectangle holds the tail");
    // The pen goes back across the stroke: the tail moves, and its redraw also covers the old one.
    gpu.push_dabs(&points(&[[4.0, 4.0, 1.0]])).unwrap();
    let (newest, next) = gpu.tail_dabs().unwrap();
    let area = newest.iter().fold(Rect::EMPTY, |r, d| r.union(&d.rect));
    assert!(tail.iter().any(|d| d.rect.intersect(&area) != d.rect), "part of the old tail is outside the new one");
    assert!(tail.iter().all(|d| d.rect.intersect(&next) == d.rect), "the old tail is redrawn too");
    let finish = gpu.finish_dabs().unwrap();
    assert_eq!(newest.iter().map(|d| d.rect).collect::<Vec<_>>(), finish.iter().map(|d| d.rect).collect::<Vec<_>>(), "finishing makes the tail's dabs");
}
