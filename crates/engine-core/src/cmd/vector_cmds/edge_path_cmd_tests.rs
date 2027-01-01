//! Engine-level tests for `path.detectEdge` and `path.traceEdge` (#32222).

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Layer, LayerContent, Path};
use photocraft_geom::{Rect, Size};
use photocraft_raster::Surface;
use photocraft_vector as vector;
use serde_json::json;

use crate::Session;

fn fill_rgb_rect(surf: &mut Surface, rect: Rect, rgb: [f32; 3]) {
    let fmt = surf.format();
    let ch = fmt.channels();
    let n = rect.width() as usize * rect.height() as usize;
    let mut data = vec![0.0f32; n * ch];
    let mut px = vec![0.0f32; ch];
    photocraft_raster::from_rgba_into(&fmt, [rgb[0], rgb[1], rgb[2], 1.0], &mut px);
    for chunk in data.chunks_exact_mut(ch) {
        chunk.copy_from_slice(&px);
    }
    surf.write_region(rect, &data);
}

fn fill_rgb_ellipse(surf: &mut Surface, x0: f64, y0: f64, x1: f64, y1: f64, rgb: [f32; 3]) {
    let fmt = surf.format();
    let ch = fmt.channels();
    let rect = Rect::new(x0.floor() as i32, y0.floor() as i32, x1.ceil() as i32, y1.ceil() as i32);
    let mut data = surf.read_region(rect);
    let cx = 0.5 * (x0 + x1);
    let cy = 0.5 * (y0 + y1);
    let rx = 0.5 * (x1 - x0);
    let ry = 0.5 * (y1 - y0);
    let mut px = vec![0.0f32; ch];
    photocraft_raster::from_rgba_into(&fmt, [rgb[0], rgb[1], rgb[2], 1.0], &mut px);
    let w = rect.width() as usize;
    for y in 0..rect.height() as usize {
        let dy = (f64::from(rect.y0 + y as i32) + 0.5 - cy) / ry;
        for x in 0..w {
            let dx = (f64::from(rect.x0 + x as i32) + 0.5 - cx) / rx;
            if dx * dx + dy * dy <= 1.0 {
                let at = (y * w + x) * ch;
                data[at..at + ch].copy_from_slice(&px);
            }
        }
    }
    surf.write_region(rect, &data);
}

fn session_with_doc(doc: Document) -> Session {
    let mut s = crate::session();
    s.add_document(doc, None);
    s
}

fn shapes_doc() -> Document {
    let mut doc = Document::new("shapes", Size::new(800, 600), ColorMode::Rgb, SampleType::U8);
    let mut surf = Surface::new(PixelFormat::RGBA8);
    fill_rgb_rect(&mut surf, doc.bounds(), [1.0, 1.0, 1.0]);
    fill_rgb_rect(&mut surf, Rect::new(100, 100, 300, 250), [1.0, 0.0, 0.0]);
    fill_rgb_ellipse(&mut surf, 400.0, 100.0, 600.0, 250.0, [0.0, 0.0, 1.0]);
    doc.layers.push(Layer::new("Background", LayerContent::Raster(surf)));
    doc
}

fn max_dist_to_rect(path: &Path, x0: f64, y0: f64, x1: f64, y1: f64) -> f64 {
    let lines = vector::flatten_path(path, 0.2);
    let mut worst = 0.0f64;
    for pl in &lines {
        for &(px, py) in &pl.pts {
            let in_x = px >= x0 - 1.0 && px <= x1 + 1.0;
            let in_y = py >= y0 - 1.0 && py <= y1 + 1.0;
            let mut d = f64::INFINITY;
            if in_y {
                d = d.min((px - x0).abs()).min((px - x1).abs());
            }
            if in_x {
                d = d.min((py - y0).abs()).min((py - y1).abs());
            }
            for (cx, cy) in [(x0, y0), (x1, y0), (x0, y1), (x1, y1)] {
                d = d.min((px - cx).hypot(py - cy));
            }
            worst = worst.max(d);
        }
    }
    worst
}

#[test]
fn detect_edge_is_read_only_and_trace_edge_records_one_history_step() {
    let mut s = session_with_doc(shapes_doc());
    let past_before = s.active().unwrap().history.past_len();

    // Read-only query finds the red rectangle without modifying document or history.
    let q = s.execute("path.detectEdge", json!({ "point": [100, 175], "detail": 50, "tracing": "normal", "tolerance": 8 })).unwrap();
    assert_eq!(q["found"], json!(true));
    assert_eq!(q["closed"], json!(true));
    let rect_knots = q["knots"].as_u64().unwrap();
    assert!(rect_knots >= 4, "expected at least 4 anchors, got {rect_knots}");
    assert!(s.active().unwrap().doc.work_path.is_none(), "read-only query must not set work path");
    assert_eq!(s.active().unwrap().history.past_len(), past_before, "read-only query must not add history");

    // Crisp edges give the exact same number of anchors across Detailed, Normal, and Simplified.
    for setting in ["detailed", "simplified"] {
        let q2 = s.execute("path.detectEdge", json!({ "point": [100, 175], "detail": 50, "tracing": setting, "tolerance": 8 })).unwrap();
        assert_eq!(q2["knots"].as_u64().unwrap(), rect_knots, "setting {setting} changed anchor count on crisp edge");
    }

    // Read-only miss returns empty answer.
    let miss_q = s.execute("path.detectEdge", json!({ "point": [20, 20], "tolerance": 8 })).unwrap();
    assert_eq!(miss_q["found"], json!(false));
    assert!(miss_q["path"].is_null());

    // Trace miss changes nothing and adds no history step.
    let miss_t = s.execute("path.traceEdge", json!({ "point": [20, 20], "tolerance": 8 })).unwrap();
    assert_eq!(miss_t["found"], json!(false));
    assert!(s.active().unwrap().doc.work_path.is_none());
    assert_eq!(s.active().unwrap().history.past_len(), past_before);

    // Trace hit adds rectangle to Work Path in one History step "New Traced Path".
    let hit1 = s.execute("path.traceEdge", json!({ "point": [100, 175], "detail": 50, "tracing": "normal", "tolerance": 8 })).unwrap();
    assert_eq!(hit1["found"], json!(true));
    assert_eq!(hit1["closed"], json!(true));
    assert_eq!(hit1["subpaths"], json!(1));
    assert_eq!(s.active().unwrap().history.past_len(), past_before + 1);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("New Traced Path"));

    let wp = s.active().unwrap().doc.work_path.as_ref().unwrap();
    assert_eq!(wp.subpaths.len(), 1);
    assert!(wp.subpaths[0].closed);
    let worst = max_dist_to_rect(wp, 100.0, 100.0, 300.0, 250.0);
    assert!(worst <= 1.0, "fitted rectangle path deviated by {worst:.3} px (> 1 px)");

    // Second trace hit (ellipse) appends a second closed subpath in another "New Traced Path" step.
    let hit2 = s.execute("path.traceEdge", json!({ "point": [500, 100], "detail": 50, "tracing": "normal", "tolerance": 8 })).unwrap();
    assert_eq!(hit2["found"], json!(true));
    assert_eq!(hit2["closed"], json!(true));
    assert_eq!(hit2["subpaths"], json!(2));
    assert_eq!(s.active().unwrap().history.past_len(), past_before + 2);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("New Traced Path"));

    // Undo removes only the ellipse subpath.
    assert!(s.undo());
    assert_eq!(s.active().unwrap().doc.work_path.as_ref().unwrap().subpaths.len(), 1);
    // Second undo restores no work path.
    assert!(s.undo());
    assert!(s.active().unwrap().doc.work_path.is_none());
}

#[test]
fn three_colour_document_traces_two_separate_open_subpaths() {
    let mut doc = Document::new("three-colour", Size::new(800, 600), ColorMode::Rgb, SampleType::U8);
    let mut surf = Surface::new(PixelFormat::RGBA8);
    fill_rgb_rect(&mut surf, doc.bounds(), [1.0, 1.0, 1.0]);
    fill_rgb_rect(&mut surf, Rect::new(0, 0, 400, 300), [1.0, 0.0, 0.0]);
    fill_rgb_rect(&mut surf, Rect::new(400, 0, 800, 300), [0.0, 0.0, 1.0]);
    doc.layers.push(Layer::new("Background", LayerContent::Raster(surf)));

    let mut s = session_with_doc(doc);
    let h = s.execute("path.traceEdge", json!({ "point": [200, 300], "detail": 50, "tracing": "normal", "tolerance": 8 })).unwrap();
    assert_eq!(h["found"], json!(true));
    assert_eq!(h["closed"], json!(false));

    let v = s.execute("path.traceEdge", json!({ "point": [400, 150], "detail": 50, "tracing": "normal", "tolerance": 8 })).unwrap();
    assert_eq!(v["found"], json!(true));
    assert_eq!(v["closed"], json!(false));

    let wp = s.active().unwrap().doc.work_path.as_ref().unwrap();
    assert_eq!(wp.subpaths.len(), 2);
    assert!(!wp.subpaths[0].closed);
    assert!(!wp.subpaths[1].closed);

    // Horizontal subpath runs straight through x = 400 from left edge to right edge along y = 300.0.
    let h_lines = vector::flatten_path(&Path { subpaths: vec![wp.subpaths[0].clone()], ..Path::default() }, 0.2);
    let h_min_x = h_lines.iter().flat_map(|pl| &pl.pts).map(|p| p.0).fold(f64::INFINITY, f64::min);
    let h_max_x = h_lines.iter().flat_map(|pl| &pl.pts).map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
    assert!(h_min_x <= 5.0 && h_max_x >= 794.0, "horizontal range [{h_min_x}, {h_max_x}]");
}

#[test]
fn visible_composite_ignores_active_layer_and_selection_and_all_hidden_returns_none() {
    let mut s = session_with_doc(shapes_doc());
    // Add an empty layer on top and make it active; also add a small selection elsewhere.
    s.execute("layer.new.layer", json!({ "name": "Empty Top" })).unwrap();
    s.execute("select.rect", json!({ "x": 10, "y": 10, "width": 20, "height": 20 })).unwrap();

    // Still traces the visible composite rectangle even though active layer is empty and selection is elsewhere.
    let hit = s.execute("path.detectEdge", json!({ "point": [100, 175], "tolerance": 8 })).unwrap();
    assert_eq!(hit["found"], json!(true));

    // Hide every layer -> no edge.
    s.edit("Hide All", |doc, _| {
        for layer in &mut doc.layers {
            layer.visible = false;
        }
        Ok(())
    })
    .unwrap();
    let hidden = s.execute("path.detectEdge", json!({ "point": [100, 175], "tolerance": 8 })).unwrap();
    assert_eq!(hidden["found"], json!(false));
}

#[test]
fn works_across_all_colour_modes_and_depths() {
    let conversions: &[(&str, &[(&str, serde_json::Value)])] = &[
        ("rgb8", &[]),
        ("rgb16", &[("image.mode.bits16", json!({}))]),
        ("rgb32", &[("image.mode.bits32", json!({}))]),
        ("grayscale", &[("image.mode.grayscale", json!({}))]),
        ("cmyk", &[("image.mode.cmyk", json!({}))]),
        ("lab", &[("image.mode.lab", json!({}))]),
        ("multichannel", &[("image.mode.multichannel", json!({}))]),
        ("indexed", &[("image.mode.indexedColor", json!({}))]),
        ("bitmap", &[("image.mode.grayscale", json!({})), ("image.mode.bitmap", json!({}))]),
    ];

    for &(label, steps) in conversions {
        let mut doc = Document::new(label, Size::new(160, 160), ColorMode::Rgb, SampleType::U8);
        let mut surf = Surface::new(PixelFormat::RGBA8);
        fill_rgb_rect(&mut surf, doc.bounds(), [1.0, 1.0, 1.0]);
        fill_rgb_rect(&mut surf, Rect::new(40, 40, 120, 120), [0.0, 0.0, 0.0]);
        doc.layers.push(Layer::new("Background", LayerContent::Raster(surf)));
        let mut s = session_with_doc(doc);
        for (cmd, params) in steps {
            s.execute(cmd, params.clone()).unwrap_or_else(|e| panic!("{label}: {cmd} failed: {e:?}"));
        }

        let res = s.execute("path.detectEdge", json!({ "point": [40, 80], "detail": 50, "tracing": "normal", "tolerance": 8 })).unwrap();
        assert_eq!(res["found"], json!(true), "edge must be detected in colour mode {label}");
        assert_eq!(res["closed"], json!(true), "square edge must be closed in colour mode {label}");
    }
}

#[test]
fn huge_empty_and_transparent_documents_do_not_crash_or_hang() {
    // 1. Fully transparent document.
    {
        let mut doc = Document::new("transparent", Size::new(200, 200), ColorMode::Rgb, SampleType::U8);
        doc.layers.push(Layer::new("Layer 1", LayerContent::Raster(Surface::new(PixelFormat::RGBA8))));
        let mut s = session_with_doc(doc);
        let res = s.execute("path.detectEdge", json!({ "point": [100, 100] })).unwrap();
        assert_eq!(res["found"], json!(false));
    }

    // 2. Empty document (no layers).
    {
        let doc = Document::new("empty", Size::new(200, 200), ColorMode::Rgb, SampleType::U8);
        let mut s = session_with_doc(doc);
        let res = s.execute("path.detectEdge", json!({ "point": [100, 100] })).unwrap();
        assert_eq!(res["found"], json!(false));
    }

    // 3. Huge document (20,000 x 20,000 px) with a single solid fill layer.
    {
        let mut doc = Document::new("huge", Size::new(20_000, 20_000), ColorMode::Rgb, SampleType::U8);
        doc.layers.push(Layer::new("Fill", LayerContent::Fill(photocraft_doc::Fill::Solid(photocraft_color::Color::rgb(1.0, 1.0, 1.0)))));
        let mut s = session_with_doc(doc);
        let res = s.execute("path.detectEdge", json!({ "point": [10_000, 10_000] })).unwrap();
        assert_eq!(res["found"], json!(false));
    }
}

#[test]
fn invalid_params_are_refused_without_changing_state() {
    let mut s = session_with_doc(shapes_doc());
    let past = s.active().unwrap().history.past_len();
    for bad_params in [
        json!({}),
        json!({ "point": [100, 175], "detail": 0 }),
        json!({ "point": [100, 175], "detail": 101 }),
        json!({ "point": [100, 175], "tracing": "ultra" }),
        json!({ "point": [100, 175], "tolerance": 0.1 }),
        json!({ "point": [100, 175], "curveTolerance": 20.0 }),
        json!({ "point": [100, 175], "op": "bogus" }),
    ] {
        assert!(s.execute("path.traceEdge", bad_params).is_err());
    }
    assert!(s.active().unwrap().doc.work_path.is_none());
    assert_eq!(s.active().unwrap().history.past_len(), past);
}

#[test]
fn top_level_x_and_y_params_work_for_detect_and_trace_edge() {
    let mut s = session_with_doc(shapes_doc());
    let q = s.execute("path.detectEdge", json!({ "x": 100, "y": 175, "detail": 50, "tracing": "normal", "tolerance": 8 })).unwrap();
    assert_eq!(q["found"], json!(true));
    assert_eq!(q["closed"], json!(true));

    let t = s.execute("path.traceEdge", json!({ "x": 100, "y": 175, "detail": 50, "tracing": "normal", "tolerance": 8 })).unwrap();
    assert_eq!(t["found"], json!(true));
    assert_eq!(t["subpaths"], json!(1));
    assert_eq!(s.active().unwrap().history.undo_label(), Some("New Traced Path"));
}

#[test]
fn floating_selection_survives_detect_edge_invalid_params_and_trace_miss() {
    let mut s = session_with_doc(shapes_doc());
    s.execute("select.rect", json!({ "x": 110, "y": 110, "width": 30, "height": 30 })).unwrap();
    s.execute("select.float", json!({ "dx": 5, "dy": 5 })).unwrap();
    assert!(s.active().unwrap().floating.is_some(), "setup must have an active floating selection");
    let past = s.active().unwrap().history.past_len();

    // 1. Read-only `path.detectEdge` (hit and miss) must keep the floating selection and add no History step.
    let q_hit = s.execute("path.detectEdge", json!({ "point": [100, 175], "tolerance": 8 })).unwrap();
    assert_eq!(q_hit["found"], json!(true));
    assert!(s.active().unwrap().floating.is_some(), "detectEdge hit must not drop floating selection");
    assert_eq!(s.active().unwrap().history.past_len(), past);

    let q_miss = s.execute("path.detectEdge", json!({ "point": [20, 20], "tolerance": 8 })).unwrap();
    assert_eq!(q_miss["found"], json!(false));
    assert!(s.active().unwrap().floating.is_some(), "detectEdge miss must not drop floating selection");
    assert_eq!(s.active().unwrap().history.past_len(), past);

    // 2. Invalid params on `path.traceEdge` must refuse before dropping the floating selection.
    assert!(s.execute("path.traceEdge", json!({ "point": [100, 175], "detail": 0 })).is_err());
    assert!(s.active().unwrap().floating.is_some(), "invalid traceEdge params must not drop floating selection");
    assert_eq!(s.active().unwrap().history.past_len(), past);

    // 3. A `path.traceEdge` miss must change nothing, add no History step, and keep the floating selection.
    let t_miss = s.execute("path.traceEdge", json!({ "point": [20, 20], "tolerance": 8 })).unwrap();
    assert_eq!(t_miss["found"], json!(false));
    assert!(s.active().unwrap().floating.is_some(), "traceEdge miss must not drop floating selection");
    assert!(s.active().unwrap().doc.work_path.is_none());
    assert_eq!(s.active().unwrap().history.past_len(), past);
}

#[test]
fn downsampled_document_preserves_pixel_centre_mapping_and_document_tolerance() {
    // 16384 x 64 exceeds MAX_EDGE_DIM (8192) and stays within PROXY_EDGE_AREA_LIMIT,
    // so detection uses the 2048 x 8 area-averaged thumbnail (scale = 8.0).
    let mut doc = Document::new("wide", Size::new(16_384, 64), ColorMode::Rgb, SampleType::U8);
    let mut surf = Surface::new(PixelFormat::RGBA8);
    fill_rgb_rect(&mut surf, Rect::new(0, 0, 8_192, 64), [0.0, 0.0, 0.0]);
    fill_rgb_rect(&mut surf, Rect::new(8_192, 0, 16_384, 64), [1.0, 1.0, 1.0]);
    doc.layers.push(Layer::new("Background", LayerContent::Raster(surf)));
    let mut s = session_with_doc(doc);

    // Boundary between pixel 8191 and 8192 sits at x = 8191.5.
    // A query 11.5 doc px away with tolerance 0.5 must miss in both commands.
    let miss_q = s.execute("path.detectEdge", json!({ "point": [8180, 32], "tolerance": 0.5 })).unwrap();
    assert_eq!(miss_q["found"], json!(false), "downsampling must not widen tolerance in document pixels");
    let miss_t = s.execute("path.traceEdge", json!({ "point": [8180, 32], "tolerance": 0.5 })).unwrap();
    assert_eq!(miss_t["found"], json!(false), "traceEdge must reject downsampled edge outside document tolerance");
    assert!(s.active().unwrap().doc.work_path.is_none());

    // Querying right on the document pixel boundary (x = 8192.0) with tolerance 0.5 must hit and
    // place the edge at x = 8192.0 (not 8191.5 or 8188.0).
    let hit_t = s.execute("path.traceEdge", json!({ "point": [8192, 32], "tolerance": 0.5 })).unwrap();
    assert_eq!(hit_t["found"], json!(true));
    let wp = s.active().unwrap().doc.work_path.as_ref().unwrap();
    let lines = vector::flatten_path(wp, 0.2);
    assert!(!lines.is_empty());
    let max_x_err = lines.iter().flat_map(|pl| &pl.pts).map(|&(x, _)| (x - 8192.0).abs()).fold(0.0f64, f64::max);
    assert!(max_x_err <= 0.5, "mapped averaged-thumbnail edge deviated from 8192.0 by {max_x_err:.3} px");
}

#[test]
fn floating_piece_detect_and_trace_use_displayed_offset() {
    let mut doc = Document::new("float-move", Size::new(260, 220), ColorMode::Rgb, SampleType::U8);
    let mut bg = Surface::new(PixelFormat::RGBA8);
    fill_rgb_rect(&mut bg, doc.bounds(), [1.0, 1.0, 1.0]);
    doc.layers.push(Layer::new("Background", LayerContent::Raster(bg)));

    let mut fg = Surface::new(PixelFormat::RGBA8);
    fill_rgb_rect(&mut fg, Rect::new(40, 40, 120, 120), [0.0, 0.0, 0.0]);
    let fg_layer = Layer::new("Shape", LayerContent::Raster(fg));
    let fg_id = fg_layer.id;
    doc.layers.push(fg_layer);

    let mut s = session_with_doc(doc);
    s.select_layer(fg_id).unwrap();
    s.execute("select.rect", json!({ "x": 40, "y": 40, "width": 80, "height": 80 })).unwrap();
    s.execute("select.float", json!({ "dx": 60, "dy": 40 })).unwrap();
    assert!(s.active().unwrap().floating.is_some());

    // The rectangle is now displayed at [100..180, 80..160], so the old left edge at x=40 is gone.
    let old_q = s.execute("path.detectEdge", json!({ "point": [40, 80], "tolerance": 4 })).unwrap();
    assert_eq!(old_q["found"], json!(false), "detectEdge must not hit the old pre-move outline");
    assert!(s.active().unwrap().floating.is_some());

    // Read-only detectEdge hits the displayed moved edge and keeps the piece floating.
    let new_q = s.execute("path.detectEdge", json!({ "point": [100, 120], "tolerance": 4 })).unwrap();
    assert_eq!(new_q["found"], json!(true), "detectEdge must hit the displayed moved edge");
    assert!(s.active().unwrap().floating.is_some());

    // traceEdge traces the displayed moved edge, drops the piece at its new offset, and commits the moved outline.
    let hit = s.execute("path.traceEdge", json!({ "point": [100, 120], "tolerance": 4 })).unwrap();
    assert_eq!(hit["found"], json!(true));
    assert!(s.active().unwrap().floating.is_none(), "traceEdge hit must drop the floating piece");
    let wp = s.active().unwrap().doc.work_path.as_ref().unwrap();
    let worst = max_dist_to_rect(wp, 100.0, 80.0, 180.0, 160.0);
    assert!(worst <= 1.0, "traced path for moved floating piece deviated by {worst:.3} px from moved rect");
}

#[test]
fn reduced_coord_map_preserves_averaged_and_sampled_transforms() {
    use super::paths::ReducedCoordMap;
    use photocraft_geom::Point;

    // Exact factor (16384 -> 2048, factor 8): matches (x + 0.5) * 8 - 0.5.
    let avg = ReducedCoordMap::Averaged { src_w: 16_384, src_h: 64, buf_w: 2048, buf_h: 8 };
    assert!((avg.buf_to_doc([1023.5, 3.5])[0] - 8191.5).abs() < 1e-9);
    assert!((avg.doc_to_buf(Point::new(8191.5, 31.5))[0] - 1023.5).abs() < 1e-9);

    // Non-exact factor (16385 -> 2048): bin 1536 starts at floor(1536 * 16385 / 2048) = 12288,
    // so buffer boundary 1535.5 maps to document boundary 12287.5 (not 12288.25).
    let avg_odd = ReducedCoordMap::Averaged { src_w: 16_385, src_h: 64, buf_w: 2048, buf_h: 8 };
    assert!((avg_odd.buf_to_doc([1535.5, 3.5])[0] - 12_287.5).abs() < 1e-9);
    assert!((avg_odd.doc_to_buf(Point::new(12_287.5, 31.5))[0] - 1535.5).abs() < 1e-9);

    // Proxy-averaged reduction (32768 -> proxy 4096 by factor 8 -> averaged 2048 by factor 2):
    // buffer boundary 1023.5 -> proxy 2047.5 -> doc 16380.0.
    let proxy_avg = ReducedCoordMap::ProxyAveraged { proxy_factor: 8.0, proxy_w: 4096, proxy_h: 128, buf_w: 2048, buf_h: 64 };
    assert!((proxy_avg.buf_to_doc([1023.5, 31.5])[0] - 16_380.0).abs() < 1e-9);
    assert!((proxy_avg.doc_to_buf(Point::new(16_380.0, 252.0))[0] - 1023.5).abs() < 1e-9);

    // Sampled reduction uses integer-factor positions (t * factor), independent of rounded output dimensions.
    let sampled = ReducedCoordMap::Sampled { factor: 10.0 };
    assert!((sampled.buf_to_doc([2000.0, 15.0])[0] - 20_000.0).abs() < 1e-9);
    assert!((sampled.doc_to_buf(Point::new(20_000.0, 150.0))[0] - 2000.0).abs() < 1e-9);
}

#[test]
fn very_wide_thin_document_still_traces_edges() {
    // 20,000 x 20 exceeds MAX_EDGE_DIM (8192) and stays well under PROXY_EDGE_AREA_LIMIT,
    // so `thumbnail_size` alone would produce 2048 x 2 (< 3 rows). Clamping the short axis keeps
    // enough rows to trace both horizontal and vertical edges cleanly.
    let mut doc = Document::new("wide-thin", Size::new(20_000, 20), ColorMode::Rgb, SampleType::U8);
    let mut surf = Surface::new(PixelFormat::RGBA8);
    fill_rgb_rect(&mut surf, Rect::new(0, 0, 10_000, 20), [0.0, 0.0, 0.0]);
    fill_rgb_rect(&mut surf, Rect::new(10_000, 0, 20_000, 20), [1.0, 1.0, 1.0]);
    doc.layers.push(Layer::new("Background", LayerContent::Raster(surf)));
    let mut s = session_with_doc(doc);

    let hit = s.execute("path.traceEdge", json!({ "point": [10_000, 10], "tolerance": 4 })).unwrap();
    assert_eq!(hit["found"], json!(true), "wide thin document must still trace its vertical edge");
    let wp = s.active().unwrap().doc.work_path.as_ref().unwrap();
    let lines = vector::flatten_path(wp, 0.2);
    assert!(!lines.is_empty());
    let max_x_err = lines.iter().flat_map(|pl| &pl.pts).map(|&(x, _)| (x - 10_000.0).abs()).fold(0.0f64, f64::max);
    assert!(max_x_err <= 2.0, "wide-thin edge deviated from x=10000 by {max_x_err:.3} px");
}

#[test]
fn very_wide_thin_proxy_document_keeps_short_axis_samples() {
    // 300,000 x 60 (18 MP) reduces from a proxy. Capped only by the long side the proxy factor would
    // be 73 and leave a single row; the cap keeps at least 10 rows so the vertical edge is found.
    let mut doc = Document::new("proxy-thin", Size::new(300_000, 60), ColorMode::Rgb, SampleType::U8);
    let mut surf = Surface::new(PixelFormat::RGBA8);
    for x0 in (0..300_000).step_by(30_000) {
        let rgb = if x0 < 150_000 { [0.0, 0.0, 0.0] } else { [1.0, 1.0, 1.0] };
        fill_rgb_rect(&mut surf, Rect::new(x0, 0, x0 + 30_000, 60), rgb);
    }
    doc.layers.push(Layer::new("Background", LayerContent::Raster(surf)));
    let mut s = session_with_doc(doc);

    let q = s.execute("path.detectEdge", json!({ "point": [150_000, 30], "tolerance": 4 })).unwrap();
    assert_eq!(q["found"], json!(true), "proxy-reduced wide thin document must still detect its vertical edge");

    let hit = s.execute("path.traceEdge", json!({ "point": [150_000, 30], "tolerance": 4 })).unwrap();
    assert_eq!(hit["found"], json!(true));
    let wp = s.active().unwrap().doc.work_path.as_ref().unwrap();
    let lines = vector::flatten_path(wp, 0.2);
    assert!(!lines.is_empty());
    // The reduction bins are about 24 document pixels wide (proxy factor 6, 50,000 -> 2,048).
    let max_x_err = lines.iter().flat_map(|pl| &pl.pts).map(|&(x, _)| (x - 150_000.0).abs()).fold(0.0f64, f64::max);
    assert!(max_x_err <= 25.0, "wide-thin proxy edge deviated from x=150000 by {max_x_err:.3} px");

    // A miss far from the edge changes nothing.
    let miss = s.execute("path.detectEdge", json!({ "point": [100_000, 30], "tolerance": 4 })).unwrap();
    assert_eq!(miss["found"], json!(false));
}

#[test]
fn very_wide_thin_document_with_layer_effects_keeps_short_axis_samples() {
    // A drop shadow makes the proxy unfaithful, and the 300,000 x 60 document (18 MP) is above the
    // averaged-reduction area limit. Sampling by the long-side factor (147) would leave one row, so
    // the whole document is averaged to 2,048 x 10 samples instead (bins about 147 px wide).
    let mut doc = Document::new("sampled-thin", Size::new(300_000, 60), ColorMode::Rgb, SampleType::U8);
    let mut surf = Surface::new(PixelFormat::RGBA8);
    for x0 in (0..300_000).step_by(30_000) {
        let rgb = if x0 < 150_000 { [0.0, 0.0, 0.0] } else { [1.0, 1.0, 1.0] };
        fill_rgb_rect(&mut surf, Rect::new(x0, 0, x0 + 30_000, 60), rgb);
    }
    let mut layer = Layer::new("Background", LayerContent::Raster(surf));
    layer.effects.items.push(photocraft_doc::Effect::default_drop_shadow());
    layer.effects.enabled = true;
    doc.layers.push(layer);
    assert!(!photocraft_compose::proxy::proxy_faithful(&doc));
    let mut s = session_with_doc(doc);

    let hit = s.execute("path.traceEdge", json!({ "point": [150_000, 30], "tolerance": 4 })).unwrap();
    assert_eq!(hit["found"], json!(true), "sampled wide thin document must still trace its vertical edge");
    let wp = s.active().unwrap().doc.work_path.as_ref().unwrap();
    let lines = vector::flatten_path(wp, 0.2);
    assert!(!lines.is_empty());
    let max_x_err = lines.iter().flat_map(|pl| &pl.pts).map(|&(x, _)| (x - 150_000.0).abs()).fold(0.0f64, f64::max);
    assert!(max_x_err <= 150.0, "wide-thin edge deviated from x=150000 by {max_x_err:.3} px");

    let miss = s.execute("path.detectEdge", json!({ "point": [100_000, 30], "tolerance": 4 })).unwrap();
    assert_eq!(miss["found"], json!(false));
}

#[test]
fn very_wide_thin_document_with_layer_effects_traces_the_whole_long_edge() {
    // A horizontal edge along the long side of a 300,000 x 60 document with a drop shadow must be
    // traced across the whole width, not cut off at a window around the query.
    let mut doc = Document::new("long-edge", Size::new(300_000, 60), ColorMode::Rgb, SampleType::U8);
    let mut surf = Surface::new(PixelFormat::RGBA8);
    fill_rgb_rect(&mut surf, Rect::new(0, 0, 300_000, 30), [0.0, 0.0, 0.0]);
    fill_rgb_rect(&mut surf, Rect::new(0, 30, 300_000, 60), [1.0, 1.0, 1.0]);
    let mut layer = Layer::new("Background", LayerContent::Raster(surf));
    layer.effects.items.push(photocraft_doc::Effect::default_drop_shadow());
    layer.effects.enabled = true;
    doc.layers.push(layer);
    assert!(!photocraft_compose::proxy::proxy_faithful(&doc));
    let mut s = session_with_doc(doc);

    let q = s.execute("path.detectEdge", json!({ "point": [150_000, 30], "tolerance": 4 })).unwrap();
    assert_eq!(q["found"], json!(true));
    assert_eq!(q["closed"], json!(false));
    let hit = s.execute("path.traceEdge", json!({ "point": [150_000, 30], "tolerance": 4 })).unwrap();
    assert_eq!(hit["found"], json!(true));
    let wp = s.active().unwrap().doc.work_path.as_ref().unwrap();
    let lines = vector::flatten_path(wp, 0.2);
    let xs: Vec<f64> = lines.iter().flat_map(|pl| &pl.pts).map(|&(x, _)| x).collect();
    let (min_x, max_x) = (xs.iter().copied().fold(f64::MAX, f64::min), xs.iter().copied().fold(f64::MIN, f64::max));
    assert!(min_x <= 1_000.0 && max_x >= 299_000.0, "the trace must span the width, got x = {min_x:.0}..{max_x:.0}");
}

#[test]
fn trace_edge_on_moved_floating_piece_is_one_history_step() {
    let mut doc = Document::new("float-one-step", Size::new(260, 220), ColorMode::Rgb, SampleType::U8);
    let mut bg = Surface::new(PixelFormat::RGBA8);
    fill_rgb_rect(&mut bg, doc.bounds(), [1.0, 1.0, 1.0]);
    doc.layers.push(Layer::new("Background", LayerContent::Raster(bg)));

    let mut fg = Surface::new(PixelFormat::RGBA8);
    fill_rgb_rect(&mut fg, Rect::new(40, 40, 120, 120), [0.0, 0.0, 0.0]);
    let fg_layer = Layer::new("Shape", LayerContent::Raster(fg));
    let fg_id = fg_layer.id;
    doc.layers.push(fg_layer);

    let mut s = session_with_doc(doc);
    s.select_layer(fg_id).unwrap();
    s.execute("select.rect", json!({ "x": 40, "y": 40, "width": 80, "height": 80 })).unwrap();
    s.execute("select.float", json!({ "dx": 60, "dy": 40 })).unwrap();
    let past = s.active().unwrap().history.past_len();

    let hit = s.execute("path.traceEdge", json!({ "point": [100, 120], "tolerance": 4 })).unwrap();
    assert_eq!(hit["found"], json!(true));
    assert!(s.active().unwrap().floating.is_none());
    assert_eq!(s.active().unwrap().history.past_len(), past + 1, "the drop and the traced path are one History step");
    assert_eq!(s.active().unwrap().history.undo_label(), Some("New Traced Path"));

    // One Undo takes back the path and the move together.
    assert!(s.undo());
    assert!(s.active().unwrap().doc.work_path.is_none());
    assert_eq!(s.active().unwrap().history.past_len(), past);
    let probe = s.execute("path.detectEdge", json!({ "point": [40, 80], "tolerance": 4 })).unwrap();
    assert_eq!(probe["found"], json!(true), "Undo must put the piece back at its cut position");
}

#[test]
fn downsampled_two_nearby_edges_does_not_snap_to_wrong_edge() {
    // 16384 x 64 uses an 8x averaged thumbnail (2048 x 8). Place a thin 1-pixel vertical white
    // line at x = 8184 (which averages to 1/8 brightness and disappears in the reduced buffer)
    // beside a strong black/white boundary at x = 8192 (which survives at x = 8192.0).
    let mut doc = Document::new("two-edges", Size::new(16_384, 64), ColorMode::Rgb, SampleType::U8);
    let mut surf = Surface::new(PixelFormat::RGBA8);
    fill_rgb_rect(&mut surf, Rect::new(0, 0, 8_192, 64), [0.0, 0.0, 0.0]);
    fill_rgb_rect(&mut surf, Rect::new(8_184, 0, 8_185, 64), [1.0, 1.0, 1.0]);
    fill_rgb_rect(&mut surf, Rect::new(8_192, 0, 16_384, 64), [1.0, 1.0, 1.0]);
    doc.layers.push(Layer::new("Background", LayerContent::Raster(surf)));
    let mut s = session_with_doc(doc);

    // Clicking on the thin line at x = 8184 (tolerance 0.5) validates the thin line locally,
    // but must NOT accept the distinct surviving boundary at x = 8192 (7.5 px away).
    let miss_q = s.execute("path.detectEdge", json!({ "point": [8184, 32], "tolerance": 0.5 })).unwrap();
    assert_eq!(miss_q["found"], json!(false), "detectEdge must not substitute a different nearby reduced edge");
    let miss_t = s.execute("path.traceEdge", json!({ "point": [8184, 32], "tolerance": 0.5 })).unwrap();
    assert_eq!(miss_t["found"], json!(false), "traceEdge must not append a different nearby reduced edge");
    assert!(s.active().unwrap().doc.work_path.is_none());

    // Clicking on the surviving boundary at x = 8192 still traces it accurately at x = 8192.0.
    let hit_t = s.execute("path.traceEdge", json!({ "point": [8192, 32], "tolerance": 0.5 })).unwrap();
    assert_eq!(hit_t["found"], json!(true));
    let wp = s.active().unwrap().doc.work_path.as_ref().unwrap();
    let lines = vector::flatten_path(wp, 0.2);
    let max_x_err = lines.iter().flat_map(|pl| &pl.pts).map(|&(x, _)| (x - 8192.0).abs()).fold(0.0f64, f64::max);
    assert!(max_x_err <= 1.5, "surviving boundary deviated from 8192.0 by {max_x_err:.3} px");
}

#[test]
fn document_boundary_query_hits_at_minimum_tolerance() {
    let mut s = session_with_doc(shapes_doc());
    // Document-space boundary point [100, 175.5] sits directly on the vertical edge of the
    // [100..300, 100..250] rectangle and must hit even at the minimum tolerance of 0.5 px.
    let tight_q = s.execute("path.detectEdge", json!({ "point": [100, 175.5], "detail": 50, "tracing": "normal", "tolerance": 0.5 })).unwrap();
    assert_eq!(tight_q["found"], json!(true));
}
