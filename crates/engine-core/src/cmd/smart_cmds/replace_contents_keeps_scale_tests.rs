//! #29371: Replace Contents keeps each instance's scale, rotation and centre, and shows the new
//! file at its own size under them, instead of stretching it into the frame the old contents filled.
//! Sizes from the reference application: a 72 x 36 pt EPS reset to 300 x 150 px, then replaced by a
//! 100 x 100 px file at 72 ppi, is 417 x 417 px; by a 400 x 200 px file, 1667 x 833 px; a 100 x 60 px
//! raster at 100 % whose contents become a 50 x 100 px file is 50 x 100 px. The `fit` values the
//! command took before keep their behaviour.

use super::*;
use photocraft_doc::VectorPreview;
use photocraft_geom::warp::{Warp, WarpStyle};

const RESET: &str = "layer.smartObjects.resetTransform";
const REPLACE: &str = "layer.smartObjects.replaceContents";
/// A 72 x 36 pt EPS: red where it paints.
const EPS: &[u8] = b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 72 36\n%%EndComments\n1 0 0 setrgbcolor\n0 0 72 36 rectfill\nshowpage\n%%EOF\n";

fn doc_session(w: u32, h: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": w, "height": h})).unwrap();
    s
}

fn smart_of(s: &Session, id: LayerId) -> SmartObject {
    smart(&s.active().unwrap().doc, id).unwrap().clone()
}

/// The placed corners of the contents' box in document pixels, clockwise from the top left.
fn corners(s: &Session, id: LayerId) -> [[f64; 2]; 4] {
    let doc = &s.active().unwrap().doc;
    let sm = smart(doc, id).unwrap();
    let [x0, y0, x1, y1] = source_box(doc, sm).expect("the contents' box");
    let h = placement(sm);
    [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| {
        let (px, py) = h.apply(x, y);
        [px, py]
    })
}

fn bbox(c: &[[f64; 2]; 4]) -> [f64; 4] {
    c.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])])
}

fn centre(c: &[[f64; 2]; 4]) -> [f64; 2] {
    [c.iter().map(|p| p[0]).sum::<f64>() / 4.0, c.iter().map(|p| p[1]).sum::<f64>() / 4.0]
}

fn size(c: &[[f64; 2]; 4]) -> [f64; 2] {
    let b = bbox(c);
    [b[2] - b[0], b[3] - b[1]]
}

fn close(a: [f64; 2], b: [f64; 2], tol: f64) -> bool {
    (a[0] - b[0]).abs() <= tol && (a[1] - b[1]).abs() <= tol
}

/// An opaque PNG of `w` x `h` px at `ppi`.
fn png(w: u32, h: u32, ppi: f32) -> Vec<u8> {
    let mut doc = photocraft_doc::Document::with_background(
        "new.png",
        photocraft_geom::Size::new(w, h),
        photocraft_color::ColorMode::Rgb,
        photocraft_color::SampleType::U8,
        photocraft_color::Color::rgba(0.0, 0.5, 1.0, 1.0),
    );
    doc.resolution_dpi = ppi;
    photocraft_io::export(&doc, "png", &Default::default()).unwrap().bytes
}

fn png_file(dir: &std::path::Path, name: &str, w: u32, h: u32) -> String {
    let path = dir.join(name);
    std::fs::write(&path, png(w, h, 72.0)).unwrap();
    path.to_str().unwrap().to_string()
}

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("pcraft-replace-scale-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A smart object holding `bytes` as `file_name`, placed by `transform`, with a PSD placed record of
/// `size` (in points for a vector, as the reference application writes it).
fn placed_layer(s: &mut Session, file_name: &str, bytes: &[u8], transform: Affine, size: (f64, f64), preview: Option<&str>) -> LayerId {
    let spec = photocraft_io::smart_map::PlacedSpec {
        idnt: "vec-uuid",
        placed: "vec-placed",
        transform,
        perspective: None,
        size,
        dpi: 72.0,
        warp: None,
        filter_fx: None,
    };
    let sold = photocraft_io::smart_map::sold_bytes(None, &spec, &mut Vec::new());
    let parsed = photocraft_io::smart_map::parse_sold(&sold).expect("a valid SoLd");
    let mut sm = SmartObject::new(SmartSource::Embedded { file_name: file_name.into(), bytes: Arc::new(bytes.to_vec()) }, parsed.transform, None);
    sm.psd_raw = Some(Arc::new(sold));
    if let Some(svg) = preview {
        sm.vector_preview = Some(VectorPreview { source_hash: *blake3::hash(bytes).as_bytes(), svg: Arc::new(svg.as_bytes().to_vec()) });
    }
    let layer = Layer::new("Logo", LayerContent::Smart(sm));
    let id = layer.id;
    s.edit("placed vector", |doc, active| {
        doc.layers.push(layer);
        *active = Some(id);
        Ok(())
    })
    .unwrap();
    id
}

/// The issue's EPS: placed from a PSD at twice its point size, then reset to 300 x 150 px around the
/// same centre. Replace Contents keeps that scale (300 px for 72 pt) and centre, from the menu and by
/// default over automation, so a 100 x 100 px file at 72 ppi is 417 x 417 px and a 400 x 200 px one
/// 1667 x 833 px, neither stretched into the 300 x 150 frame.
#[test]
fn replace_after_a_reset_keeps_the_vectors_scale_and_centre() {
    let dir = temp_dir("eps");
    let mut s = doc_session(1000, 800);
    let id = placed_layer(&mut s, "Logo.eps", EPS, Affine { m: [2.0, 0.0, 0.0, 2.0, 100.0, 100.0] }, (72.0, 36.0), None);
    s.execute(RESET, json!({"layer": id.0})).unwrap();
    let reset = corners(&s, id);
    assert!(close(size(&reset), [300.0, 150.0], 1.0), "the EPS resets to 300 ppi: {reset:?}");
    let middle = centre(&reset);
    assert!(close(middle, [172.0, 136.0], 1e-6), "around the centre it had: {reset:?}");
    for (w, h, want) in [(100u32, 100u32, [416.67, 416.67]), (400, 200, [1666.67, 833.33])] {
        for menu in [true, false] {
            if menu {
                replace_contents_bytes(&mut s, id, "new.png", png(w, h, 72.0)).unwrap();
            } else {
                s.execute(REPLACE, json!({"layer": id.0, "path": png_file(&dir, "new.png", w, h)})).unwrap();
            }
            let got = corners(&s, id);
            assert!(close(size(&got), want, 1.0), "{w} x {h} (menu {menu}): {:?}, not {want:?}", size(&got));
            assert!(close(centre(&got), middle, 1e-6), "{w} x {h} (menu {menu}) keeps the centre: {got:?}");
            s.undo();
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The raster case: a 100 x 60 px smart object at 100 % whose contents become a 50 x 100 px file is
/// 50 x 100 px around the same centre. A rotated, scaled copy keeps its rotation and scale.
#[test]
fn a_raster_replacement_keeps_its_own_shape_at_the_layers_scale() {
    let mut s = doc_session(1000, 800);
    crate::file_cmds::place_bytes(&mut s, "old.png", png(100, 60, 72.0), None, &json!({"smartObject": true})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    let before = corners(&s, id);
    assert!(close(size(&before), [100.0, 60.0], 1e-6), "placed at 100 %: {before:?}");
    let r = replace_contents_bytes(&mut s, id, "new.png", png(50, 100, 72.0)).unwrap();
    assert_eq!(r["warnings"], json!([]), "nothing is stretched, so nothing is said: {r}");
    let got = corners(&s, id);
    assert!(close(size(&got), [50.0, 100.0], 1e-6), "its own size: {got:?}");
    assert!(close(centre(&got), centre(&before), 1e-6), "the same centre: {got:?}");
    s.undo();

    let turned = Affine { m: [1.5, 1.0, -0.5, 0.75, 300.0, 200.0] };
    s.edit("turn", |doc, _| {
        smart_mut(doc, id)?.transform = turned;
        Ok(())
    })
    .unwrap();
    let before = corners(&s, id);
    replace_contents_bytes(&mut s, id, "new.png", png(50, 100, 72.0)).unwrap();
    let after = smart_of(&s, id).transform.m;
    assert!(after[..4].iter().zip(&turned.m[..4]).all(|(a, b)| (a - b).abs() < 1e-9), "rotation, skew and scale stay: {after:?}");
    assert!(close(centre(&corners(&s, id)), centre(&before), 1e-6), "and the centre: {:?}", corners(&s, id));
}

/// The scale is the file's own: a file at 300 ppi comes in at 72/300 of its pixels against contents
/// at 72 ppi, as the EPS above goes the other way.
#[test]
fn a_file_at_another_resolution_keeps_its_size_in_inches() {
    let mut s = doc_session(1000, 800);
    crate::file_cmds::place_bytes(&mut s, "old.png", png(100, 60, 72.0), None, &json!({"smartObject": true})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    let before = corners(&s, id);
    replace_contents_bytes(&mut s, id, "new.png", png(100, 60, 300.0)).unwrap();
    let got = corners(&s, id);
    assert!(close(size(&got), [24.0, 14.4], 1e-6), "{got:?}");
    assert!(close(centre(&got), centre(&before), 1e-6), "{got:?}");
}

/// Reset Transforms on a native vector shown through its stored preview (8.3 x 6.2 pt) gives its
/// size at 300 ppi, about 34.6 x 25.8 px, around the same centre, and a copy keeps that size.
#[test]
fn reset_shows_a_preview_vector_at_300_ppi() {
    const AI: &[u8] = b"%PDF-1.7\nillustrator artwork";
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="8.3" height="6.2"><rect width="8.3" height="6.2" fill="#336699"/></svg>"##;
    let mut s = doc_session(200, 200);
    let id = placed_layer(&mut s, "Logo.ai", AI, Affine { m: [2.0, 0.0, 0.0, 2.0, 10.0, 20.0] }, (8.3, 6.2), Some(svg));
    // The preview's exact frame, placed: its display canvas rounds it to 8 x 6.
    let placed = |s: &Session| {
        let sm = smart_of(s, id);
        let [x0, y0, x1, y1] = preview_frame_box(&s.active().unwrap().doc, &sm).expect("the preview's frame");
        let h = placement(&sm);
        (h.apply(x0, y0), h.apply(x1, y1))
    };
    let (a, b) = placed(&s);
    let before = [(a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0];
    s.execute(RESET, json!({"layer": id.0})).unwrap();
    let k = 300.0 / 72.0;
    let sm = smart_of(&s, id);
    let (a, b) = placed(&s);
    assert!(close([b.0 - a.0, b.1 - a.1], [8.3 * k, 6.2 * k], 1e-6), "{a:?} {b:?}");
    assert!(close([(a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0], before, 1e-6), "the same centre: {a:?} {b:?}");
    let copy = s.execute("layer.smartObjects.newSmartObjectViaCopy", json!({"layer": id.0})).unwrap();
    let copy = LayerId(copy["layer"].as_u64().unwrap());
    assert_eq!(smart_of(&s, copy).transform, sm.transform, "the copy keeps the size");
    // A second reset changes nothing.
    let steps = s.active().unwrap().history.past_len();
    s.execute(RESET, json!({"layer": id.0})).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), steps, "already reset");
}

/// The four `fit` values the command took before keep their behaviour; `"scale"` names the default.
#[test]
fn explicit_fits_work_as_before_and_scale_is_the_default() {
    let dir = temp_dir("fits");
    let mut s = doc_session(1000, 800);
    crate::file_cmds::place_bytes(&mut s, "old.png", png(100, 60, 72.0), None, &json!({"smartObject": true})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    let frame = bbox(&corners(&s, id));
    let path = png_file(&dir, "square.png", 40, 40);
    let mut sizes = Vec::new();
    for fit in [json!("contents"), json!("cover"), json!("contain"), json!("none"), json!("scale"), Value::Null] {
        s.execute(REPLACE, json!({"layer": id.0, "path": path, "fit": fit})).unwrap();
        sizes.push(size(&corners(&s, id)));
        s.undo();
    }
    let (fw, fh) = (frame[2] - frame[0], frame[3] - frame[1]);
    assert_eq!(sizes, vec![[fw, fh], [fw, fw], [fh, fh], [40.0, 40.0], [40.0, 40.0], [40.0, 40.0]]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A warped layer was not measured: it keeps filling the frame, as before.
#[test]
fn a_warped_layer_still_fills_its_frame() {
    let mut s = doc_session(1000, 800);
    crate::file_cmds::place_bytes(&mut s, "old.png", png(100, 60, 72.0), None, &json!({"smartObject": true})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("warp", |doc, _| {
        smart_mut(doc, id)?.warp = Some(Warp::preset(WarpStyle::Arc, 50.0, [0.0, 0.0, 100.0, 60.0]));
        Ok(())
    })
    .unwrap();
    let before = corners(&s, id);
    replace_contents_bytes(&mut s, id, "new.png", png(50, 100, 72.0)).unwrap();
    let got = corners(&s, id);
    assert!(close(size(&got), size(&before), 1e-6) && close(centre(&got), centre(&before), 1e-6), "{before:?} then {got:?}");
}

/// Copies share contents but each is measured in its own units: one shown through a stored preview
/// counts in points, one drawn from the EPS itself at 300 ppi. Each keeps its own scale, whichever
/// copy the command names.
#[test]
fn each_copy_keeps_its_scale_in_its_own_units() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="72" height="36"><rect width="72" height="36" fill="#336699"/></svg>"##;
    for named in [0usize, 1] {
        let mut s = doc_session(1000, 800);
        let preview = placed_layer(&mut s, "Logo.eps", EPS, Affine::translate(100.0, 100.0), (72.0, 36.0), Some(svg));
        let copy = LayerId(s.execute("layer.duplicate", json!({"layer": preview.0})).unwrap()["layer"].as_u64().unwrap());
        s.edit("drawn from the file", |doc, _| {
            let sm = smart_mut(doc, copy)?;
            sm.vector_preview = None;
            sm.psd_raw = None;
            sm.transform = Affine::translate(500.0, 300.0);
            Ok(())
        })
        .unwrap();
        assert!(close(size(&corners(&s, copy)), [300.0, 150.0], 1.0), "the EPS draws at 300 ppi: {:?}", corners(&s, copy));
        let centres = [centre(&corners(&s, preview)), centre(&corners(&s, copy))];
        let target = [preview, copy][named];
        replace_contents_bytes(&mut s, target, "new.png", png(100, 100, 72.0)).unwrap();
        for (id, want, was) in [(preview, [100.0, 100.0], centres[0]), (copy, [416.67, 416.67], centres[1])] {
            let got = corners(&s, id);
            assert!(close(size(&got), want, 1.0) && close(centre(&got), was, 1e-6), "named {named}, layer {}: {got:?}", id.0);
        }
    }
}

/// The same file over contents shown through their stored preview keeps the preview, so the new contents count in
/// points as the old did: the size stays, also after a second replacement.
#[test]
fn the_same_file_over_its_preview_keeps_the_size() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="72" height="36"><rect width="72" height="36" fill="#336699"/></svg>"##;
    let mut s = doc_session(1000, 800);
    let id = placed_layer(&mut s, "Logo.eps", EPS, Affine::translate(100.0, 100.0), (72.0, 36.0), Some(svg));
    let before = corners(&s, id);
    for round in 1..=2 {
        replace_contents_bytes(&mut s, id, "Logo.eps", EPS.to_vec()).unwrap();
        let got = corners(&s, id);
        assert!(close(size(&got), size(&before), 1e-6) && close(centre(&got), centre(&before), 1e-6), "replacement {round}: {before:?} then {got:?}");
    }
}

/// After Reset Transforms a preview vector whose display canvas rounds its frame (8.3 x 6.2 pt to 8 x 6) keeps the
/// centre Reset gave it when Replace Contents keeps its scale: both measure the preview's exact frame.
#[test]
fn a_replacement_after_a_reset_keeps_the_exact_centre_of_a_preview_vector() {
    const AI: &[u8] = b"%PDF-1.7\nillustrator artwork";
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="8.49" height="6.49"><rect width="8.49" height="6.49" fill="#336699"/></svg>"##;
    let mut s = doc_session(200, 200);
    let id = placed_layer(&mut s, "Logo.ai", AI, Affine { m: [2.0, 0.0, 0.0, 2.0, 10.0, 20.0] }, (8.49, 6.49), Some(svg));
    s.execute(RESET, json!({"layer": id.0})).unwrap();
    let sm = smart_of(&s, id);
    let [x0, y0, x1, y1] = preview_frame_box(&s.active().unwrap().doc, &sm).expect("the preview's frame");
    let h = placement(&sm);
    let (a, b) = (h.apply(x0, y0), h.apply(x1, y1));
    let reset_centre = [(a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0];
    replace_contents_bytes(&mut s, id, "new.png", png(20, 10, 72.0)).unwrap();
    let got = centre(&corners(&s, id));
    assert!(close(got, reset_centre, 1e-3), "the centre Reset gave: {reset_centre:?}, got {got:?}");
}

/// Stack Mode draws a native vector through its stored preview too, so its contents count in points: a 72 x 36 pt
/// preview replaced by a 100 x 100 px file at 72 ppi is 100 x 100 px, not 417 x 417 px, and the same file again keeps
/// the size.
#[test]
fn a_preview_vector_in_stack_mode_counts_in_points() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="72" height="36"><rect width="72" height="36" fill="#336699"/></svg>"##;
    let stacked = |s: &mut Session| {
        let id = placed_layer(s, "Logo.eps", EPS, Affine::translate(100.0, 100.0), (72.0, 36.0), Some(svg));
        s.edit("stack mode", |doc, _| {
            smart_mut(doc, id)?.stack_mode = Some(photocraft_doc::StackMode::Median);
            Ok(())
        })
        .unwrap();
        id
    };
    let mut s = doc_session(1000, 800);
    let id = stacked(&mut s);
    let was = centre(&corners(&s, id));
    replace_contents_bytes(&mut s, id, "new.png", png(100, 100, 72.0)).unwrap();
    let got = corners(&s, id);
    assert!(close(size(&got), [100.0, 100.0], 1.0) && close(centre(&got), was, 1e-6), "{got:?}");

    let mut s = doc_session(1000, 800);
    let id = stacked(&mut s);
    let before = corners(&s, id);
    replace_contents_bytes(&mut s, id, "Logo.eps", EPS.to_vec()).unwrap();
    let got = corners(&s, id);
    assert!(close(size(&got), size(&before), 1e-6) && close(centre(&got), centre(&before), 1e-6), "{before:?} then {got:?}");
}
