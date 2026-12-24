//! Grow and Similar work a few rows at a time on every core, and select what comparing every pixel
//! with every selected one, and spreading a pixel at a time, selects.

use photocraft_algo::selection as sel;
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{Document, Layer};
use photocraft_geom::{Rect, Size};
use serde_json::json;

use super::{Matching, SELECTED, Samples, UNSELECTED, sample_pixels, select_touching};

const SIZE: Size = Size { width: 211, height: 83 };

/// Two layers of scattered colours, the upper one partly transparent and off the canvas, with a
/// soft-edged selection.
fn session(mode: ColorMode, depth: SampleType) -> crate::Session {
    let mut doc = Document::new("scatter", SIZE, mode, depth);
    let fmt = doc.pixel_format();
    let mut seed = 5u32;
    let mut next = move |levels: u32| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        ((seed >> 16) % levels) as f32 / (levels - 1) as f32
    };
    for r in [doc.bounds(), Rect::new(-9, 20, 150, 90)] {
        let mut layer = Layer::raster("Scatter", fmt);
        let n = fmt.channels();
        let data: Vec<f32> = (0..r.width() as usize * r.height() as usize * n).map(|i| if i % n == n - 1 { next(3) } else { next(5) }).collect();
        layer.surface_mut().unwrap().write_region(r, &data);
        doc.layers.push(layer);
    }
    let area = Rect::new(60, 25, 75, 40);
    let mask: Vec<f32> = (0..225).map(|i| if i % 15 < 9 { 1.0 } else { (i % 5) as f32 / 5.0 }).collect();
    doc.selection = sel::combine(None, &mask, area, sel::SelectionMode::Replace);
    let mut s = crate::session();
    s.add_document(doc, None);
    s
}

/// The selection by comparing every pixel with every selected one.
fn by_hand(s: &crate::Session, all_layers: bool, tolerance: f32, contiguous: bool) -> Vec<bool> {
    let (area, px) = sample_pixels(s, all_layers, None).unwrap();
    let mask = sel::mask_from_surface(s.active().unwrap().doc.selection.as_ref(), area);
    let mut selected: Vec<[f32; 4]> = px.iter().zip(&mask).filter(|(_, v)| **v >= 0.5).map(|(q, _)| *q).collect();
    selected.sort_by(|a, b| a.partial_cmp(b).unwrap());
    selected.dedup();
    let tol = tolerance / 255.0 + 1e-6;
    let near: Vec<bool> = px.iter().map(|q| selected.iter().any(|p| (q[3] == 0.0 && p[3] == 0.0) || (0..4).all(|c| (q[c] - p[c]).abs() <= tol))).collect();
    let mut out: Vec<bool> = mask.iter().map(|v| *v >= 0.5).collect();
    let w = area.width() as usize;
    loop {
        let before = out.clone();
        for i in 0..out.len() {
            let touches =
                !contiguous || (i % w > 0 && out[i - 1]) || (i % w + 1 < w && out[i + 1]) || (i >= w && out[i - w]) || out.get(i + w).is_some_and(|v| *v);
            out[i] |= near[i] && touches;
        }
        if out == before {
            return out;
        }
    }
}

#[test]
fn every_mode_and_depth_selects_what_comparing_every_pixel_selects() {
    let mut spread = 0;
    for (mode, depth) in [
        (ColorMode::Rgb, SampleType::U8),
        (ColorMode::Rgb, SampleType::U16),
        (ColorMode::Rgb, SampleType::F32),
        (ColorMode::Grayscale, SampleType::U8),
        (ColorMode::Cmyk, SampleType::U8),
        (ColorMode::Lab, SampleType::U16),
    ] {
        for all_layers in [false, true] {
            for tolerance in [0.0, 32.0, 64.0] {
                for (cmd, contiguous) in [("select.grow", true), ("select.similar", false)] {
                    let mut s = session(mode, depth);
                    let want = by_hand(&s, all_layers, tolerance, contiguous);
                    s.execute(cmd, json!({"tolerance": tolerance, "sampleAllLayers": all_layers})).unwrap();
                    let doc = &s.active().unwrap().doc;
                    let got = sel::mask_from_surface(doc.selection.as_ref(), doc.bounds());
                    let want: Vec<f32> = want.into_iter().map(|v| f32::from(u8::from(v))).collect();
                    assert!(got == want, "{cmd} {mode:?} {depth:?}, all layers {all_layers}, tolerance {tolerance}");
                    spread += usize::from(contiguous && want.iter().sum::<f32>() > 400.0);
                }
            }
        }
    }
    assert!(spread > 0, "Grow never spread far enough to test the spreading");
}

#[test]
fn growing_follows_a_winding_path_and_not_a_corner() {
    // 0 unselected, 1 matching, 2 selected.
    let rows = ["2100000", "0111110", "0000010", "0111110", "0100000", "0111011", "0000100"];
    let mut state: Vec<u8> = rows.iter().flat_map(|r| r.bytes().map(|b| b - b'0')).collect();
    select_touching(&mut state, 7, |_, _| Ok(())).unwrap();
    let got: Vec<String> = state.chunks(7).map(|r| r.iter().map(|v| char::from(b'0' + v)).collect()).collect();
    assert_eq!(got, ["2200000", "0222220", "0000020", "0222220", "0200000", "0222011", "0000100"]);
}

#[test]
fn a_layer_read_by_rows_is_the_layer_read_whole() {
    let s = session(ColorMode::Rgb, SampleType::U8);
    let (area, px) = sample_pixels(&s, false, None).unwrap();
    let d = s.active().unwrap();
    let rows = Samples::Layer(d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap());
    let w = area.width() as usize;
    for (row, count) in [(0, 16), (16, 16), (80, 3)] {
        assert_eq!(*rows.rows(area, row, count * w).unwrap(), px[row * w..(row + count) * w]);
    }
}

/// An 8-bit document of one grey, `paint`ed on, with the top left 2 x 2 pixels selected.
fn painted(size: Size, paint: impl Fn(&mut photocraft_raster::Surface)) -> crate::Session {
    let mut doc = Document::new("painted", size, ColorMode::Rgb, SampleType::U8);
    let mut layer = Layer::raster("Paint", doc.pixel_format());
    paint(layer.surface_mut().unwrap());
    doc.layers.push(layer);
    let mut s = crate::session();
    s.add_document(doc, None);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 2, "height": 2})).unwrap();
    s
}

fn grey(v: u8) -> [f32; 4] {
    let v = f32::from(v) / 255.0;
    [v, v, v, 1.0]
}

#[test]
fn grow_follows_a_path_up_and_down_a_tall_canvas() {
    // Legs of 900 rows, joined at the bottom and the top in turn, so the growth reaches new rows
    // going down, comes back up over them, and leaves the last leg, which nothing joins, alone.
    let (size, legs) = (Size { width: 48, height: 900 }, 10);
    let mut path = vec![Rect::new(0, 0, 2, 900)];
    for leg in 1..legs {
        let x = leg * 4;
        path.push(Rect::new(x, 0, x + 2, 900));
        let y = if leg % 2 == 1 { 898 } else { 0 };
        path.push(Rect::new(x - 2, y, x, y + 2));
    }
    let apart = Rect::new(44, 0, 46, 900);
    let mut s = painted(size, |surf| {
        surf.fill_rect(Rect::new(0, 0, 48, 900), &grey(255));
        path.iter().chain([&apart]).for_each(|r| surf.fill_rect(*r, &grey(40)));
    });
    // From the top, new rows are first reached going down; from the bottom, going up.
    for start in [0, 898] {
        s.execute("select.rect", json!({"x": 0, "y": start, "width": 2, "height": 2})).unwrap();
        s.execute("select.grow", json!({"tolerance": 5})).unwrap();
        let doc = &s.active().unwrap().doc;
        let got = sel::mask_from_surface(doc.selection.as_ref(), doc.bounds());
        for (i, v) in got.iter().enumerate() {
            let (x, y) = ((i % 48) as i32, (i / 48) as i32);
            assert_eq!(*v == 1.0, path.iter().any(|r| r.contains(x, y)), "from {start}: {x}, {y}");
        }
    }
}

#[test]
fn parts_of_any_height_select_what_comparing_every_pixel_selects() {
    for all_layers in [false, true] {
        for tolerance in [0.0, 32.0, 64.0] {
            for rows in [1, 3, 16, 200] {
                for contiguous in [true, false] {
                    let s = session(ColorMode::Rgb, SampleType::U8);
                    let (area, px) = sample_pixels(&s, all_layers, None).unwrap();
                    let mask = sel::mask_from_surface(s.active().unwrap().doc.selection.as_ref(), area);
                    let mut state: Vec<u8> = mask.iter().map(|v| if *v >= 0.5 { SELECTED } else { UNSELECTED }).collect();
                    let selected = px.iter().zip(&state).filter(|(_, v)| **v == SELECTED).map(|(q, _)| *q);
                    let matcher = sel::ColorMatcher::new(selected, tolerance / 255.0).unwrap();
                    let samples = Samples::Composite(px);
                    let (w, h) = (area.width() as usize, area.height() as usize);
                    let mut matching = Matching { samples: &samples, matcher: &matcher, area, rows, done: vec![false; h.div_ceil(rows)], ahead: 1 };
                    if contiguous {
                        select_touching(&mut state, w, |state, row| matching.reach(state, row)).unwrap();
                    } else {
                        matching.compare(&mut state, 0..usize::MAX, SELECTED).unwrap();
                    }
                    let got: Vec<bool> = state.iter().map(|v| *v == SELECTED).collect();
                    let want = by_hand(&s, all_layers, tolerance, contiguous);
                    assert!(got == want, "{rows} rows, contiguous {contiguous}, all layers {all_layers}, tolerance {tolerance}");
                }
            }
        }
    }
}

#[test]
fn a_difference_equal_to_the_tolerance_matches_at_every_8_bit_level() {
    // One column for each level: the selected 100, then the levels from 0 to 255.
    for tolerance in [0u8, 1, 32, 77] {
        for (cmd, connected) in [("select.similar", false), ("select.grow", true)] {
            let mut s = painted(Size { width: 258, height: 4 }, |surf| {
                surf.fill_rect(Rect::new(0, 0, 258, 4), &grey(100));
                (0..=255u8).for_each(|v| surf.fill_rect(Rect::new(2 + i32::from(v), if connected { 2 } else { 0 }, 3 + i32::from(v), 4), &grey(v)));
            });
            s.execute(cmd, json!({"tolerance": tolerance})).unwrap();
            let doc = &s.active().unwrap().doc;
            let got = sel::mask_from_surface(doc.selection.as_ref(), Rect::new(2, 3, 258, 4));
            for (v, got) in (0..=255u8).zip(got) {
                assert_eq!(got == 1.0, v.abs_diff(100) <= tolerance, "{cmd}, tolerance {tolerance}: level {v}");
            }
        }
    }
}
