//! Focus Area edge behaviour (#27011): hard binary cut at the sharp edge by default,
//! and narrow edge softening only when `softenEdge` is `true`.

use super::*;

const W: i32 = 600;
const H: i32 = 400;
/// The sharp 200 × 200 px checkerboard (10 px cells, 20 and 235) on blurred light grey noise.
const SQUARE: Rect = Rect::new(200, 100, 400, 300);

/// Builds the reference test document: `w × h` RGB 8-bit, smooth light grey background with a
/// sharp 10 px checkerboard (values 20 and 235) on `square`.
fn checkerboard_document(w: i32, h: i32, square: Rect) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": w, "height": h})).unwrap();
    s.edit("paint", |doc, _| {
        let surf = doc.layers[0].surface_mut().unwrap();
        let n = surf.channels();
        let mut data = Vec::with_capacity((w * h) as usize * n);
        for y in 0..h {
            for x in 0..w {
                let v = if square.contains(x, y) {
                    if (x / 10 + y / 10) % 2 == 0 { 20.0 / 255.0 } else { 235.0 / 255.0 }
                } else {
                    0.8 + 0.01 * (x as f32 / 30.0).sin() * (y as f32 / 25.0).cos()
                };
                data.extend_from_slice(&[v, v, v, 1.0][..n]);
            }
        }
        surf.write_region(Rect::new(0, 0, w, h), &data);
        Ok(())
    })
    .unwrap();
    s
}

/// 8-bit selection coverage at `(x, y)`.
fn at(s: &Session, x: i32, y: i32) -> u8 {
    s.active().unwrap().doc.selection.as_ref().map_or(0, |m| (m.sample_channel(x, y, 0) * 255.0).round() as u8)
}

/// Counts of `(fully_selected, partly_selected)` pixels and tight non-zero bounds over `w × h`.
fn measure(s: &Session, w: i32, h: i32) -> (Option<Rect>, usize, usize) {
    let Some(sel) = s.active().unwrap().doc.selection.as_ref() else {
        return (None, 0, 0);
    };
    let mut full = 0usize;
    let mut partial = 0usize;
    let mut bbox: Option<Rect> = None;
    for y in 0..h {
        for x in 0..w {
            let v = (sel.sample_channel(x, y, 0) * 255.0).round() as u8;
            if v == 255 {
                full += 1;
            } else if v > 0 {
                partial += 1;
            }
            if v > 0 {
                let p = Rect::new(x, y, x + 1, y + 1);
                bbox = Some(bbox.map_or(p, |r| r.union(&p)));
            }
        }
    }
    (bbox, full, partial)
}

#[test]
fn default_cuts_exactly_at_sharp_edge_with_binary_mask() {
    for params in [json!({}), json!({"softenEdge": false})] {
        let mut s = checkerboard_document(W, H, SQUARE);
        s.execute("select.focusArea", params.clone()).unwrap();
        let (bbox, full, partial) = measure(&s, W, H);
        assert_eq!(bbox, Some(SQUARE), "{params}: exact bounds");
        assert_eq!(full, 40_000, "{params}: whole 200x200 square selected");
        assert_eq!(partial, 0, "{params}: zero partly selected pixels");

        // Hard step at the edges and corners included.
        assert_eq!([at(&s, 199, 200), at(&s, 200, 200), at(&s, 399, 200), at(&s, 400, 200)], [0, 255, 255, 0], "{params}: horizontal step");
        assert_eq!([at(&s, 300, 99), at(&s, 300, 100), at(&s, 300, 299), at(&s, 300, 300)], [0, 255, 255, 0], "{params}: vertical step");
        for (x, y) in [(200, 100), (399, 100), (200, 299), (399, 299)] {
            assert_eq!(at(&s, x, y), 255, "{params}: corner ({x}, {y}) included");
        }
    }
}

#[test]
fn large_image_above_working_budget_stays_strictly_binary() {
    // 1200 × 1000 = 1,200,000 px > WORK_PX (1,000,000 px), exercising the step > 1 upsampling path.
    let (w, h) = (1200, 1000);
    let square = Rect::new(400, 300, 800, 700);
    let mut s = checkerboard_document(w, h, square);
    s.execute("select.focusArea", json!({})).unwrap();
    let (bbox, full, partial) = measure(&s, w, h);
    assert!(bbox.is_some(), "sharp square selected");
    assert!(full > 0, "has fully selected pixels");
    assert_eq!(partial, 0, "upsampled default Focus Area must have zero partly selected pixels");
}

#[test]
fn large_image_boundary_is_within_one_pixel_for_sides_off_the_working_grid() {
    // Sides that are not multiples of the working step (2): block replication would put them
    // up to `step - 1` px off, while full-resolution interpolation keeps them within 1 px.
    let (w, h) = (1200, 1000);
    let square = Rect::new(401, 301, 799, 699);
    let mut s = checkerboard_document(w, h, square);
    s.execute("select.focusArea", json!({})).unwrap();
    let (bbox, _, partial) = measure(&s, w, h);
    let bbox = bbox.expect("sharp square selected");
    assert_eq!(partial, 0, "default stays strictly binary");
    for (got, want, side) in [(bbox.x0, square.x0, "left"), (bbox.y0, square.y0, "top"), (bbox.x1, square.x1, "right"), (bbox.y1, square.y1, "bottom")] {
        assert!((got - want).abs() <= 1, "{side}: got {got}, want {want} ({bbox:?})");
    }
}

#[test]
fn large_image_curved_boundary_is_not_block_replicated() {
    // A sharp disc on a 1200 × 1000 image (step 2): block replication puts every left/right edge
    // on an even column, while a boundary that follows the curve below working-pixel scale
    // lands on odd columns about as often.
    let (w, h) = (1200, 1000);
    let (cx, cy, r) = (600i32, 500i32, 300i32);
    let mut s = crate::session();
    s.execute("file.new", json!({"width": w, "height": h})).unwrap();
    s.edit("paint", |doc, _| {
        let surf = doc.layers[0].surface_mut().unwrap();
        let n = surf.channels();
        let mut data = Vec::with_capacity((w * h) as usize * n);
        for y in 0..h {
            for x in 0..w {
                let v = if (x - cx).pow(2) + (y - cy).pow(2) <= r * r {
                    if (x / 10 + y / 10) % 2 == 0 { 20.0 / 255.0 } else { 235.0 / 255.0 }
                } else {
                    0.8 + 0.01 * (x as f32 / 30.0).sin() * (y as f32 / 25.0).cos()
                };
                data.extend_from_slice(&[v, v, v, 1.0][..n]);
            }
        }
        surf.write_region(Rect::new(0, 0, w, h), &data);
        Ok(())
    })
    .unwrap();
    s.execute("select.focusArea", json!({})).unwrap();
    let (bbox, _, partial) = measure(&s, w, h);
    assert!(bbox.is_some(), "sharp disc selected");
    assert_eq!(partial, 0, "default stays strictly binary");
    let (mut odd, mut total) = (0, 0);
    for y in (cy - 250)..(cy + 250) {
        let left = (0..w).find(|&x| at(&s, x, y) > 0).expect("row inside the disc is selected");
        total += 1;
        odd += left % 2;
    }
    assert!(odd * 4 >= total, "left edge sits on odd columns in {odd} of {total} rows: block-replicated staircase");
}

#[test]
fn soften_edge_grows_bounds_with_narrow_partial_band() {
    let mut s = checkerboard_document(W, H, SQUARE);
    s.execute("select.focusArea", json!({"softenEdge": true})).unwrap();
    let (bbox, full, partial) = measure(&s, W, H);
    let bbox = bbox.expect("selection exists");
    // Bounds grow by ~2 px on each side (198,98 to 402,302).
    assert!(bbox.x0 < SQUARE.x0 && SQUARE.x0 - bbox.x0 <= 3, "left growth: {bbox:?}");
    assert!(bbox.y0 < SQUARE.y0 && SQUARE.y0 - bbox.y0 <= 3, "top growth: {bbox:?}");
    assert!(bbox.x1 > SQUARE.x1 && bbox.x1 - SQUARE.x1 <= 3, "right growth: {bbox:?}");
    assert!(bbox.y1 > SQUARE.y1 && bbox.y1 - SQUARE.y1 <= 3, "bottom growth: {bbox:?}");
    assert!(partial > 0 && partial < full / 4, "narrow partly selected band along the edge: full={full}, partial={partial}");
    // Full selection remains inside the square, and pixels just outside the soft band are unselected.
    assert_eq!(at(&s, 300, 200), 255, "interior fully selected");
    assert_eq!(at(&s, 195, 200), 0, "outside soft band unselected");
    assert!((1..=254).contains(&at(&s, 199, 200)), "edge pixel partly selected: {}", at(&s, 199, 200));
}

#[test]
fn non_boolean_soften_edge_uses_default_hard_edge() {
    let mut s = checkerboard_document(W, H, SQUARE);
    s.execute("select.focusArea", json!({"softenEdge": "true"})).unwrap();
    let (bbox, full, partial) = measure(&s, W, H);
    assert_eq!((bbox, full, partial), (Some(SQUARE), 40_000, 0));
}

#[test]
fn narrow_sharp_subject_snaps_without_box_mean_spill() {
    // 1000 × 1000 working image has energy radius r = 16, so eroding by r + 1 = 17 would erase
    // any component narrower than 35 px. A 20 px wide sharp bar must still snap to its exact
    // boundary instead of keeping the box-mean spill into the blurred background.
    let (w, h) = (1000, 1000);
    let bar = Rect::new(490, 200, 510, 800);
    let mut s = checkerboard_document(w, h, bar);
    s.execute("select.focusArea", json!({})).unwrap();
    let (bbox, full, partial) = measure(&s, w, h);
    assert_eq!(bbox, Some(bar), "narrow 20 px bar must snap to exact sharp bounds");
    assert_eq!(full, 12_000, "whole 20x600 bar selected");
    assert_eq!(partial, 0, "default stays strictly binary");
}

#[test]
fn params_spec_documents_soften_edge() {
    let specs = specs();
    let spec = specs.iter().find(|c| c.id == "select.focusArea").unwrap();
    assert!(spec.params.contains(r#""softenEdge":bool=false"#), "{}", spec.params);
}
