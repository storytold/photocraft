//! #28758: RAW Develop Filter develops the selection's bounding rectangle as its picture on pixel
//! layers (and targeted channels), so post-crop vignette (and future masks, spots and geometry)
//! centres on the selection rather than the whole canvas. Without a selection, and on a Smart
//! Object, the whole picture still counts and a selection on a Smart Object becomes its filter
//! mask.

use photocraft_doc::LayerContent;
use photocraft_raster::Surface;
use serde_json::json;

use crate::Session;

const RAW: &str = "filter.cameraRaw";
const W: i32 = 800;
const H: i32 = 600;
// Selection rectangle from the issue measurement (x 300..600, y 260..400): its upper-left corner
// (300, 260) lies near the 800×600 canvas centre (400, 300), so whole-canvas vignetting leaves it
// bright while selection-centred vignetting darkens it strongly.
const SX: i32 = 300;
const SY: i32 = 260;
const SW: i32 = 300;
const SH: i32 = 140;

fn grey_session(depth: u8, background_only: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": H, "depth": depth, "background": "white"})).unwrap();
    if !background_only {
        s.execute("layer.new.layer", json!({})).unwrap();
    }
    let grey = 128.0 / 255.0;
    s.edit("fill grey", move |doc, active| {
        let bounds = doc.bounds();
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let px = photocraft_raster::from_rgba(&fmt, [grey, grey, grey, 1.0]);
        let mut data = Vec::with_capacity((W * H) as usize * px.len());
        for _ in 0..(W * H) {
            data.extend_from_slice(&px);
        }
        surf.write_region(bounds, &data);
        Ok(())
    })
    .unwrap();
    s
}

/// The RAW reservation for a develop area of `px` pixels that touches `tiles` whole 256×256 tiles:
/// `per_px` bytes for each pixel, plus `copies` sets of the tiles' pixels beyond the area at `bpp`.
fn reservation(px: u64, tiles: u64, per_px: u64, bpp: u64, copies: u64) -> u64 {
    px * per_px + (tiles * 256 * 256 - px) * bpp * copies
}

fn active_surface(s: &Session) -> Surface {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().clone()
}

fn luma(surf: &Surface, x: i32, y: i32) -> f32 {
    surf.rgba(x, y)[0]
}

#[test]
fn vignette_on_a_selected_pixel_layer_centres_on_the_selection_rectangle() {
    for background_only in [false, true] {
        let mut s = grey_session(8, background_only);
        let before = active_surface(&s);
        let mid_grey = luma(&before, SX + SW / 2, SY + SH / 2);

        s.execute("select.rect", json!({"x": SX, "y": SY, "width": SW, "height": SH})).unwrap();
        s.execute(RAW, json!({"vignetteAmount": -100})).unwrap();

        let after = active_surface(&s);
        let middle = luma(&after, SX + SW / 2, SY + SH / 2);
        let corners = [luma(&after, SX, SY), luma(&after, SX + SW - 1, SY), luma(&after, SX, SY + SH - 1), luma(&after, SX + SW - 1, SY + SH - 1)];

        assert!((middle - mid_grey).abs() < 0.02, "background_only={background_only}: selection middle should stay unchanged ({middle} vs {mid_grey})");
        for (i, corner) in corners.iter().enumerate() {
            assert!(*corner < mid_grey * 0.3, "background_only={background_only}: selection corner {i} should darken strongly ({corner} vs {mid_grey})");
            assert!((*corner - corners[0]).abs() < 0.02, "background_only={background_only}: selection corners should darken symmetrically ({corners:?})");
        }
        // Pixels outside the selection are untouched.
        for &(x, y) in &[(0, 0), (SX - 1, SY), (SX + SW, SY + SH / 2), (SX + SW / 2, SY - 1), (SX + SW / 2, SY + SH), (W - 1, H - 1)] {
            assert_eq!(after.rgba(x, y), before.rgba(x, y), "background_only={background_only}: outside pixel ({x}, {y}) must stay unchanged");
        }

        // Undo and redo round-trip cleanly.
        s.undo();
        assert!(active_surface(&s) == before, "background_only={background_only}: undo restores pixels");
        s.redo();
        assert!(active_surface(&s) == after, "background_only={background_only}: redo restores filtered pixels");
    }
}

#[test]
fn feathered_selection_centres_vignette_on_its_rectangle_and_fades_out() {
    let mut s = grey_session(8, false);
    let before = active_surface(&s);
    let mid_grey = luma(&before, SX + SW / 2, SY + SH / 2);

    s.execute("select.rect", json!({"x": SX, "y": SY, "width": SW, "height": SH, "feather": 16})).unwrap();
    let sel = s.active().unwrap().doc.selection.clone().expect("feathered selection");
    let bounds = sel.content_bounds();
    assert!(bounds.width() > SW as u32 && bounds.height() > SH as u32, "feather expands the selection's bounding rectangle: {bounds:?}");

    s.execute(RAW, json!({"vignetteAmount": -100})).unwrap();
    let feathered = active_surface(&s);

    // Compare against an unfeathered selection with the exact same bounding rectangle: the
    // developed picture is identical, and the feathered result fades smoothly with the coverage.
    let mut hard = grey_session(8, false);
    hard.execute("select.rect", json!({"x": bounds.x0, "y": bounds.y0, "width": bounds.width(), "height": bounds.height()})).unwrap();
    hard.execute(RAW, json!({"vignetteAmount": -100})).unwrap();
    let unfeathered = active_surface(&hard);

    let cx = bounds.x0 + bounds.width() as i32 / 2;
    let cy = bounds.y0 + bounds.height() as i32 / 2;
    assert!((luma(&feathered, cx, cy) - mid_grey).abs() < 0.02, "feathered middle stays unchanged: {} vs {mid_grey}", luma(&feathered, cx, cy));

    // Near the inner corner of the original selection (high coverage, far from middle): darkened.
    let inner_x = SX + 16;
    let inner_y = SY + 16;
    assert!(luma(&feathered, inner_x, inner_y) < mid_grey * 0.7, "feathered corner region darkens: {} vs {mid_grey}", luma(&feathered, inner_x, inner_y));

    // Along the feathered margin (partial coverage 0 < k < 1), the pixel equals the blend of
    // original grey and the unfeathered develop of the same bounding rectangle.
    let mut checked_partial = 0usize;
    for offset in 0..40 {
        let x = bounds.x0 + offset;
        let y = bounds.y0 + offset;
        let k = sel.sample_channel(x, y, 0);
        if (0.15..=0.85).contains(&k) {
            let expected = mid_grey + (luma(&unfeathered, x, y) - mid_grey) * k;
            let actual = luma(&feathered, x, y);
            assert!((actual - expected).abs() < 0.02, "feathered fade at ({x}, {y}) k={k:.3}: actual {actual:.4} vs expected {expected:.4}");
            assert!(actual > luma(&unfeathered, x, y) && actual < mid_grey, "fades strictly between developed and original at ({x}, {y})");
            checked_partial += 1;
        }
    }
    assert!(checked_partial > 0, "expected partial-coverage samples along the feathered corner");

    // Outside the feathered bounding rectangle, pixels are untouched.
    assert_eq!(feathered.rgba(bounds.x0 - 1, cy), before.rgba(bounds.x0 - 1, cy));
    assert_eq!(feathered.rgba(bounds.x1, cy), before.rgba(bounds.x1, cy));
}

#[test]
fn disjoint_selected_areas_use_the_bounding_rectangle_around_all_of_them() {
    let mut s = grey_session(8, false);
    let before = active_surface(&s);

    // Two disjoint rectangles: combined bounding box is x 100..500, y 100..360 (centre 300, 230).
    s.execute("select.rect", json!({"x": 100, "y": 100, "width": 160, "height": 120})).unwrap();
    s.execute("select.rect", json!({"x": 340, "y": 240, "width": 160, "height": 120, "mode": "add"})).unwrap();
    s.execute(RAW, json!({"vignetteAmount": -100})).unwrap();

    // A single selection covering the exact bounding box around both areas should develop identically
    // inside both disjoint rectangles.
    let mut union_s = grey_session(8, false);
    union_s.execute("select.rect", json!({"x": 100, "y": 100, "width": 400, "height": 260})).unwrap();
    union_s.execute(RAW, json!({"vignetteAmount": -100})).unwrap();
    let union_after = active_surface(&union_s);

    let after = active_surface(&s);
    let outer_tl = luma(&after, 100, 100);
    let outer_br = luma(&after, 499, 359);
    let inner_tl = luma(&after, 259, 219);
    let inner_br = luma(&after, 340, 240);
    let mid_grey = luma(&before, 300, 230);

    // Outer corners of the union bounding rectangle darken strongly and symmetrically.
    assert!(outer_tl < mid_grey * 0.3, "outer top-left corner darkens: {outer_tl} vs {mid_grey}");
    assert!(outer_br < mid_grey * 0.3, "outer bottom-right corner darkens: {outer_br} vs {mid_grey}");
    assert!((outer_tl - outer_br).abs() < 0.02, "outer corners darken symmetrically: {outer_tl} vs {outer_br}");

    // Inner corners sit near the combined centre (300, 230), so they stay much brighter than the
    // outer corners and match developing the union bounding rectangle.
    assert!(inner_tl > outer_tl + 0.2, "inner corner of first area ({inner_tl}) is brighter than its outer corner ({outer_tl})");
    assert!(inner_br > outer_br + 0.2, "inner corner of second area ({inner_br}) is brighter than its outer corner ({outer_br})");
    for &(x, y) in &[(100, 100), (259, 219), (180, 160), (340, 240), (499, 359), (420, 300)] {
        assert_eq!(after.rgba(x, y), union_after.rgba(x, y), "selected pixel ({x}, {y}) matches union bounding-box develop");
    }

    // The unselected gap between them and pixels outside stay untouched.
    assert_eq!(after.rgba(300, 230), before.rgba(300, 230));
    assert_eq!(after.rgba(0, 0), before.rgba(0, 0));
}

#[test]
fn without_selection_and_on_smart_object_vignette_stays_centred_on_the_whole_picture() {
    // Without a selection: vignette centres on the whole 800×600 canvas.
    let mut whole = grey_session(8, false);
    let before = active_surface(&whole);
    let mid_grey = luma(&before, W / 2, H / 2);
    whole.execute(RAW, json!({"vignetteAmount": -100})).unwrap();
    let whole_after = active_surface(&whole);

    assert!(luma(&whole_after, 0, 0) < mid_grey * 0.3, "canvas corner darkens without selection");
    assert!((luma(&whole_after, W / 2, H / 2) - mid_grey).abs() < 0.02, "canvas centre stays unchanged");
    // (SX, SY) = (300, 260) is close to the canvas centre (400, 300), so it stays bright.
    assert!(luma(&whole_after, SX, SY) > mid_grey * 0.85, "near-centre pixel stays bright in whole-canvas vignette");

    // On a Smart Object with the selection: the whole picture still counts and the selection
    // becomes the smart filter's mask.
    let mut smart = grey_session(8, false);
    smart.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let smart_before = active_surface(&smart);
    smart.execute("select.rect", json!({"x": SX, "y": SY, "width": SW, "height": SH})).unwrap();
    smart.execute(RAW, json!({"vignetteAmount": -100})).unwrap();

    let st = smart.active().unwrap();
    let LayerContent::Smart(so) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else {
        panic!("expected smart object");
    };
    let mask = &so.filter_mask.as_ref().expect("selection becomes smart filter mask").surface;
    assert_eq!(mask.sample_channel(SX + 10, SY + 10, 0), 1.0);
    assert_eq!(mask.sample_channel(SX - 10, SY + 10, 0), 0.0);

    let smart_after = active_surface(&smart);
    // Inside the selection, pixels match the whole-canvas vignette, NOT a selection-centred one.
    for &(x, y) in &[(SX, SY), (SX + SW / 2, SY + SH / 2), (SX + SW - 1, SY + SH - 1)] {
        assert!(
            (luma(&smart_after, x, y) - luma(&whole_after, x, y)).abs() < 0.02,
            "smart object pixel ({x}, {y}) should match whole-canvas develop: {} vs {}",
            luma(&smart_after, x, y),
            luma(&whole_after, x, y)
        );
    }
    assert!(luma(&smart_after, SX, SY) > mid_grey * 0.85, "smart object upper-left of selection stays bright");
    // Outside the selection, the filter mask keeps the smart object untouched.
    assert_eq!(smart_after.rgba(0, 0), smart_before.rgba(0, 0));
    assert_eq!(smart_after.rgba(SX - 1, SY), smart_before.rgba(SX - 1, SY));
}

#[test]
fn selection_centred_vignette_works_at_16_and_32_bit_and_with_edge_selections() {
    for depth in [16u8, 32] {
        let mut s = grey_session(depth, false);
        let before = active_surface(&s);
        let mid_grey = luma(&before, SX + SW / 2, SY + SH / 2);
        s.execute("select.rect", json!({"x": SX, "y": SY, "width": SW, "height": SH})).unwrap();
        s.execute(RAW, json!({"vignetteAmount": -100})).unwrap();

        let after = active_surface(&s);
        assert!((luma(&after, SX + SW / 2, SY + SH / 2) - mid_grey).abs() < 0.02, "depth {depth}: selection middle stays unchanged");
        assert!(luma(&after, SX, SY) < mid_grey * 0.35, "depth {depth}: selection corner darkens");
        assert_eq!(after.rgba(SX - 1, SY), before.rgba(SX - 1, SY), "depth {depth}: outside untouched");
    }

    // Single-pixel selection runs cleanly without panicking and touches only that pixel.
    let mut single = grey_session(8, false);
    let before = active_surface(&single);
    single.execute("select.rect", json!({"x": SX, "y": SY, "width": 1, "height": 1})).unwrap();
    single.execute(RAW, json!({"vignetteAmount": -100})).unwrap();
    assert_eq!(active_surface(&single).rgba(SX - 1, SY), before.rgba(SX - 1, SY));

    // A targeted layer mask with a selection also centres the vignette on the selection rectangle.
    let mut masked = grey_session(8, false);
    masked.execute("layer.layerMask.revealAll", json!({})).unwrap();
    masked
        .edit("fill mask grey", |doc, active| {
            let bounds = doc.bounds();
            let mask = &mut doc.layer_mut(active.unwrap()).unwrap().mask.as_mut().unwrap().surface;
            let data = vec![128.0 / 255.0; (W * H) as usize];
            mask.write_region(bounds, &data);
            Ok(())
        })
        .unwrap();
    masked.execute("select.rect", json!({"x": SX, "y": SY, "width": SW, "height": SH})).unwrap();
    masked.execute(RAW, json!({"vignetteAmount": -100, "target": "mask"})).unwrap();
    let st = masked.active().unwrap();
    let mask_surf = &st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap().surface;
    let mask_mid = mask_surf.sample_channel(SX + SW / 2, SY + SH / 2, 0);
    let mask_corner = mask_surf.sample_channel(SX, SY, 0);
    assert!((mask_mid - 0.5).abs() < 0.02, "mask selection middle stays mid-grey: {mask_mid}");
    assert!(mask_corner < 0.2, "mask selection corner darkens strongly: {mask_corner}");
}

#[test]
fn small_selection_on_sparse_layer_and_mask_with_distant_off_canvas_content_does_not_blend_full_bounds() {
    // A small 100×100 canvas with a distant sparse off-canvas pixel at (32767, 32767) spans
    // 32768×32768 content bounds (~1 billion pixels). Developing and blending a 10×10 selection
    // must touch only the 10×10 developed rectangle and leave the distant pixel untouched.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 100, "background": "transparent"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let far = (32767, 32767);
    let far_px = [0.25, 0.5, 0.75, 1.0];
    s.edit("seed sparse pixel layer", move |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let grey = photocraft_raster::from_rgba(&fmt, [0.5, 0.5, 0.5, 1.0]);
        for y in 10..30 {
            for x in 10..30 {
                surf.write_pixel(x, y, &grey);
            }
        }
        surf.write_pixel(far.0, far.1, &photocraft_raster::from_rgba(&fmt, far_px));
        Ok(())
    })
    .unwrap();
    let before = active_surface(&s);
    assert!(before.content_bounds().width() > 32_000 && before.content_bounds().height() > 32_000);

    s.execute("select.rect", json!({"x": 12, "y": 12, "width": 10, "height": 10})).unwrap();
    s.execute(RAW, json!({"exposure": -2.0})).unwrap();

    let after = active_surface(&s);
    assert!(luma(&after, 15, 15) < luma(&before, 15, 15) - 0.1, "selected pixels darken");
    assert_eq!(after.rgba(10, 10), before.rgba(10, 10), "unselected on-canvas pixel untouched");
    assert_eq!(after.rgba(far.0, far.1), before.rgba(far.0, far.1), "distant off-canvas pixel untouched");

    // Same sparse-content check for a targeted layer mask.
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.edit("seed sparse mask", move |doc, active| {
        let mask = &mut doc.layer_mut(active.unwrap()).unwrap().mask.as_mut().unwrap().surface;
        for y in 10..30 {
            for x in 10..30 {
                mask.write_pixel(x, y, &[0.5]);
            }
        }
        mask.write_pixel(far.0, far.1, &[0.25]);
        Ok(())
    })
    .unwrap();
    let mask_before = s.active().unwrap().doc.layer(s.active().unwrap().active_layer.unwrap()).unwrap().mask.as_ref().unwrap().surface.clone();
    assert!(mask_before.content_bounds().width() > 32_000 && mask_before.content_bounds().height() > 32_000);

    s.execute(RAW, json!({"exposure": -2.0, "target": "mask"})).unwrap();
    let mask_after = &s.active().unwrap().doc.layer(s.active().unwrap().active_layer.unwrap()).unwrap().mask.as_ref().unwrap().surface;
    assert!(mask_after.sample_channel(15, 15, 0) < mask_before.sample_channel(15, 15, 0) - 0.1, "selected mask pixels darken");
    assert_eq!(mask_after.sample_channel(10, 10, 0), mask_before.sample_channel(10, 10, 0), "unselected on-canvas mask pixel untouched");
    assert_eq!(mask_after.sample_channel(far.0, far.1, 0), mask_before.sample_channel(far.0, far.1, 0), "distant off-canvas mask pixel untouched");
}

#[test]
fn off_canvas_disjoint_selection_on_small_document_reserves_actual_develop_area() {
    // A 64×64 document with selected pixels at (0, 0) and (16384, 16384) produces a 16385×16385
    // develop rectangle (268 MP): it passes MAX_RAW_PIXELS on 64-bit, but requires ~16 GiB (8-bit)
    // or ~20 GiB (RGBA f32 float blend peak) of working memory and exceeds a 32-bit allocation.
    for (depth, expected_bytes_per_px) in [(8u8, 64u64), (16, 64), (32, 80)] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 64, "height": 64, "depth": depth, "background": "white"})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();

        // Without a selection, RGBA f32 does not run `blend_selection_area`, so it reserves 64 B/px;
        // an identity run on a pixel layer reserves 0 bytes.
        {
            let st = s.active().unwrap();
            let layer = st.active_layer.unwrap();
            let no_sel = crate::lens_cmds::raw_working_bytes(&st.doc, layer, &json!({}), false, false).unwrap();
            let bpp = st.doc.pixel_format().bytes_per_pixel() as u64;
            assert_eq!(no_sel, reservation(64 * 64, 1, 64, bpp, 1), "depth {depth}: unselected canvas reserves 64 B/px plus its whole tile");
            let ident = crate::lens_cmds::raw_working_bytes(&st.doc, layer, &json!({}), false, true).unwrap();
            assert_eq!(ident, 0, "depth {depth}: identity run on a pixel layer reserves 0 bytes");
        }

        s.edit("seed disjoint off-canvas selection", |doc, _| {
            let mut sel = Surface::new(photocraft_color::PixelFormat::GRAY8);
            sel.write_pixel(0, 0, &[1.0]);
            sel.write_pixel(16384, 16384, &[1.0]);
            doc.selection = Some(sel);
            Ok(())
        })
        .unwrap();

        let st = s.active().unwrap();
        let layer = st.active_layer.unwrap();
        // 16385 px span 65 tiles per axis; the selection blend keeps two sets of them.
        let bpp = st.doc.pixel_format().bytes_per_pixel() as u64;
        let expected_bytes = reservation(16385 * 16385, 65 * 65, expected_bytes_per_px, bpp, 2);
        let reserved = crate::lens_cmds::raw_working_bytes(&st.doc, layer, &json!({}), false, false).unwrap();
        assert_eq!(reserved, expected_bytes, "depth {depth}: working reservation must reflect the 16385×16385 develop area");

        // Under a 32-bit (wasm32) single-allocation cap (i32::MAX), 16385×16385 RGBA f32 (>4 GiB)
        // must be rejected before allocating any buffer.
        let wasm_err = crate::lens_cmds::raw_working_bytes_with_limit(&st.doc, layer, &json!({}), false, false, i32::MAX as usize).unwrap_err();
        assert!(wasm_err.to_string().contains("too large"), "depth {depth}: 32-bit limit rejects >2 GiB RGBA buffer: {wasm_err}");
    }

    // End-to-end refusal that does not depend on process-wide memory policy or host RAM: a
    // disjoint selection spanning > MAX_RAW_PIXELS (20002×20002 > 400 MP) is rejected before
    // allocating or touching the memory budget.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("seed oversized disjoint selection", |doc, _| {
        let mut sel = Surface::new(photocraft_color::PixelFormat::GRAY8);
        sel.write_pixel(0, 0, &[1.0]);
        sel.write_pixel(20001, 20001, &[1.0]);
        doc.selection = Some(sel);
        Ok(())
    })
    .unwrap();
    let err = s.execute(RAW, json!({"exposure": 1.0})).unwrap_err();
    assert!(err.to_string().contains("too large"), "expected deterministic size refusal, got: {err}");

    // On a Smart Object, even an identity RAW filter still re-renders the smart filter stack, so
    // it retains the canvas working-memory reservation rather than shortcutting to 0.
    let mut smart = crate::session();
    smart.execute("file.new", json!({"width": 64, "height": 64, "depth": 32, "background": "white"})).unwrap();
    smart.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    smart.execute("select.rect", json!({"x": 8, "y": 8, "width": 16, "height": 16})).unwrap();
    let st = smart.active().unwrap();
    let layer = st.active_layer.unwrap();
    let smart_ident = crate::lens_cmds::raw_working_bytes(&st.doc, layer, &json!({}), false, true).unwrap();
    assert_eq!(smart_ident, 64u64 * 64u64 * 64u64, "identity RAW on a Smart Object keeps its canvas reservation");
}

#[test]
fn large_sparse_canvas_with_small_selection_reserves_only_selection_area_for_pixels_and_guards_channels() {
    // A sparse 65536×65536 canvas would require 256 GiB if reserved by canvas area, falsely
    // rejecting a small 64×64 selection on a pixel layer that preview already accepts.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 64, "background": "transparent"})).unwrap();
    s.execute("image.canvasSize", json!({"width": 65536, "height": 65536, "anchor": "topLeft", "extensionColor": "transparent"})).unwrap();
    s.edit("seed small on-canvas patch", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let grey = photocraft_raster::from_rgba(&fmt, [0.5, 0.5, 0.5, 1.0]);
        for y in 0..64 {
            for x in 0..64 {
                surf.write_pixel(x, y, &grey);
            }
        }
        Ok(())
    })
    .unwrap();
    let before = active_surface(&s);

    s.execute("select.rect", json!({"x": 8, "y": 8, "width": 48, "height": 48})).unwrap();
    {
        let st = s.active().unwrap();
        let layer = st.active_layer.unwrap();
        let bytes = crate::lens_cmds::raw_working_bytes(&st.doc, layer, &json!({}), false, false).unwrap();
        let bpp = st.doc.pixel_format().bytes_per_pixel() as u64;
        assert_eq!(bytes, reservation(48 * 48, 1, 64, bpp, 2), "pixel layer reserves only the 48×48 selection and its one tile, twice");
    }

    s.execute(RAW, json!({"vignetteAmount": -100})).unwrap();
    let after = active_surface(&s);
    assert!(luma(&after, 8, 8) < luma(&before, 8, 8) * 0.4, "selection corner darkens on 65536×65536 sparse canvas");
    assert!((luma(&after, 32, 32) - luma(&before, 32, 32)).abs() < 0.02, "selection middle stays unchanged");
    assert_eq!(after.rgba(0, 0), before.rgba(0, 0), "outside selection untouched");

    // Targeted channel/mask path still materialises doc.bounds() in channel_surface_for_filter, so
    // its reservation accounts for full-canvas channel materialisation (independent of host RAM).
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    let st = s.active().unwrap();
    let layer = st.active_layer.unwrap();
    let mask_fmt = st.doc.layer(layer).unwrap().mask.as_ref().unwrap().surface.format();
    let expected_channel = 65536u64 * 65536u64 * (mask_fmt.channels() as u64 * 4 + mask_fmt.bytes_per_pixel() as u64);
    let mask_params = json!({"target": "mask"});
    let reserved = crate::lens_cmds::raw_working_bytes(&st.doc, layer, &mask_params, true, false).unwrap();
    let mask_bpp = mask_fmt.bytes_per_pixel() as u64;
    assert_eq!(
        reserved,
        expected_channel + reservation(48 * 48, 1, 64, mask_bpp, 2),
        "channel path reserves full-canvas materialisation plus selection develop"
    );
    let mask_err = crate::lens_cmds::raw_working_bytes_with_limit(&st.doc, layer, &mask_params, true, false, i32::MAX as usize).unwrap_err();
    assert!(mask_err.to_string().contains("working memory"), "full-canvas channel materialisation exceeds 32-bit allocation cap: {mask_err}");
}

#[test]
fn smart_object_with_large_off_canvas_cache_allows_identity_raw_and_reserves_canvas() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 64, "depth": 32, "background": "white"})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.edit("seed oversized off-canvas smart object cache", |doc, active| {
        let fmt = doc.pixel_format();
        let layer = doc.layer_mut(active.unwrap()).unwrap();
        let photocraft_doc::LayerContent::Smart(sm) = &mut layer.content else {
            panic!("expected smart object layer");
        };
        let cache = sm.cache.get_or_insert_with(|| Surface::new(fmt));
        let white = photocraft_raster::from_rgba(&cache.format(), [1.0, 1.0, 1.0, 1.0]);
        cache.write_pixel(25000, 25000, &white);
        Ok(())
    })
    .unwrap();

    {
        let st = s.active().unwrap();
        let layer = st.active_layer.unwrap();
        let expected_canvas = 64u64 * 64u64 * 64u64;
        let ident = crate::lens_cmds::raw_working_bytes(&st.doc, layer, &json!({}), false, true).unwrap();
        assert_eq!(ident, expected_canvas, "identity RAW on a Smart Object reserves canvas area * 64");
        let ident_32 = crate::lens_cmds::raw_working_bytes_with_limit(&st.doc, layer, &json!({}), false, true, i32::MAX as usize).unwrap();
        assert_eq!(ident_32, expected_canvas, "identity RAW on a Smart Object skips develop-area size refusal");

        // Confirm the cached extent genuinely exceeds MAX_RAW_PIXELS for a non-identity develop run.
        let non_ident_err = crate::lens_cmds::raw_working_bytes(&st.doc, layer, &json!({}), false, false).unwrap_err();
        assert!(non_ident_err.to_string().contains("too large"), "non-identity run still guards oversized smart object cache: {non_ident_err}");
    }

    // End-to-end: default/identity RAW Develop Filter still succeeds on the Smart Object.
    s.execute(RAW, json!({})).unwrap();
}

#[test]
fn empty_bounds_some_selection_reserves_rgba_f32_blend_peak() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 64, "depth": 32, "background": "white"})).unwrap();
    s.edit("seed empty-bounds Some selection", |doc, _| {
        doc.selection = Some(Surface::new(photocraft_color::PixelFormat::GRAY8));
        Ok(())
    })
    .unwrap();

    {
        let st = s.active().unwrap();
        let layer = st.active_layer.unwrap();
        let reserved = crate::lens_cmds::raw_working_bytes(&st.doc, layer, &json!({}), false, false).unwrap();
        assert_eq!(reserved, reservation(64 * 64, 1, 80, 16, 2), "Some empty-bounds selection on RGBA f32 reserves 80 B/px for selection blend");
    }

    // Smart Objects do not blend via `blend_selection_area`, so they stay at 64 B/px.
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let st = s.active().unwrap();
    let layer = st.active_layer.unwrap();
    let smart_reserved = crate::lens_cmds::raw_working_bytes(&st.doc, layer, &json!({}), false, false).unwrap();
    assert_eq!(smart_reserved, reservation(64 * 64, 1, 64, 16, 1), "Smart Object with Some empty-bounds selection stays at 64 B/px and one set of tiles");
}

#[test]
fn thin_selection_reserves_every_intersected_whole_tile_for_the_float_blend() {
    // A 1×65536 selection over RGBA f32 pixels touches 256 tiles of 256×256 pixels: the developed
    // surface and the blended output each hold them in full (~512 MiB), far more than the
    // selection's 65536 pixels suggest.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 64, "depth": 32, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("seed 1×65536 selection", |doc, _| {
        let mut sel = Surface::new(photocraft_color::PixelFormat::GRAY8);
        sel.write_pixel(0, 0, &[1.0]);
        sel.write_pixel(0, 65535, &[1.0]);
        doc.selection = Some(sel);
        Ok(())
    })
    .unwrap();
    let st = s.active().unwrap();
    let layer = st.active_layer.unwrap();
    let reserved = crate::lens_cmds::raw_working_bytes(&st.doc, layer, &json!({}), false, false).unwrap();
    assert_eq!(reserved, reservation(65536, 256, 80, 16, 2));
    assert!(reserved >= 512 << 20, "both sets of 256 whole tiles are reserved: {reserved}");
}
