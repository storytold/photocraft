//! #11529: Replace Contents fits the new contents into the frame the old ones filled.
//!
//! The report: a vector (`.ai`) smart object from a print file, Replace Contents with a PNG. The
//! old transform was kept, so the art rendered about eight times too large and `warnings` came
//! back empty. Photoshop keeps the frame — its position, rotation and size — and puts the new art
//! into it; and it is the same frame every further Replace Contents puts art into, because the fit
//! maps each replacement's box exactly onto it. A warp belongs to the contents' source space, so
//! it follows the fit instead of being left behind on the replaced contents' pixels.

use super::*;
use photocraft_doc::VectorPreview;
use photocraft_geom::warp::{BezierMesh, Warp, WarpStyle};

/// `.ai` contents as PSD import keeps them: bytes for the external editor, which PhotoCraft
/// stores but can't draw itself.
const AI: &[u8] = b"%PDF-1.7\nillustrator artwork";
/// The vector's source frame, in source pixels: 20 × 10.
const PREVIEW: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="20" height="10" fill="#336699"/></svg>"##;
/// The frame those contents fill when the object is placed at (4, 6): 20 × 10 document pixels.
const FRAME: [[f64; 2]; 4] = [[4.0, 6.0], [24.0, 6.0], [24.0, 16.0], [4.0, 16.0]];

/// A document holding one vector smart object named `name`, placed by `transform`, its `.ai`
/// contents shown from the preview PSD import stores beside them when `preview`.
fn vector_session(name: &str, transform: Affine, preview: bool) -> (Session, LayerId) {
    let mut s = session(8);
    let mut sm = SmartObject::new(SmartSource::Embedded { file_name: "Logo.ai".into(), bytes: Arc::new(AI.to_vec()) }, transform, None);
    if preview {
        sm.vector_preview = Some(VectorPreview { source_hash: *blake3::hash(AI).as_bytes(), svg: Arc::new(PREVIEW.as_bytes().to_vec()) });
    }
    let layer = Layer::new(name, LayerContent::Smart(sm));
    let id = layer.id;
    s.edit("vector smart object", |doc, active| {
        doc.layers.push(layer);
        *active = Some(id);
        Ok(())
    })
    .unwrap();
    (s, id)
}

fn smart_of(doc: &Document, id: LayerId) -> SmartObject {
    match &doc.layer(id).unwrap().content {
        LayerContent::Smart(sm) => sm.clone(),
        other => panic!("not a smart object: {}", other.kind_name()),
    }
}

/// The first smart object of `doc`, as a PSD or `.pcraft` reopen lists it.
fn first_smart(doc: &Document) -> (LayerId, SmartObject) {
    doc.walk().into_iter().find_map(|(_, _, l)| matches!(&l.content, LayerContent::Smart(_)).then(|| (l.id, smart_of(doc, l.id)))).expect("a smart object")
}

/// Sets the object's warp, as a Warp-mode commit or a PSD import would.
fn set_warp(s: &mut Session, id: LayerId, w: Warp) {
    s.edit("warp", |doc, _| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(id).unwrap().content else { panic!("smart object") };
        sm.warp = Some(w);
        Ok(())
    })
    .unwrap();
}

/// The corners of the contents' source frame in document pixels, clockwise from its top-left:
/// the frame Photoshop keeps when it replaces contents.
fn corners(doc: &Document, sm: &SmartObject) -> [[f64; 2]; 4] {
    let [x0, y0, x1, y1] = source_box(doc, sm).expect("the contents' source frame");
    let h = placement(sm);
    [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| {
        let (px, py) = h.apply(x, y);
        [px, py]
    })
}

fn same_corners(a: &[[f64; 2]; 4], b: &[[f64; 2]; 4]) -> bool {
    near(a, b, 1e-9)
}

fn near(a: &[[f64; 2]], b: &[[f64; 2]], tol: f64) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(p, q)| p.iter().zip(q).all(|(x, y)| (x - y).abs() < tol))
}

/// The warp box's corners and edge midpoints, warped and placed: the frame as a warped object
/// actually stands in it.
fn warped_quad(sm: &SmartObject) -> Vec<[f64; 2]> {
    let w = sm.warp.clone().expect("a warp");
    let [x0, y0, x1, y1] = w.bounds;
    let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let h = placement(sm);
    [(x0, y0), (mx, y0), (x1, y0), (x1, my), (x1, y1), (mx, y1), (x0, y1), (x0, my)]
        .iter()
        .map(|&(x, y)| {
            let (u, v) = w.map(x, y);
            let (px, py) = h.apply(u, v);
            [px, py]
        })
        .collect()
}

fn bbox(points: &[[f64; 2]]) -> [f64; 4] {
    points.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])])
}

/// An opaque red PNG of `w` × `h` px, written into `dir`.
fn png(dir: &std::path::Path, name: &str, w: u32, h: u32) -> String {
    let doc = photocraft_doc::Document::with_background(
        name,
        Size::new(w, h),
        photocraft_color::ColorMode::Rgb,
        photocraft_color::SampleType::U8,
        photocraft_color::Color::rgba(1.0, 0.0, 0.0, 1.0),
    );
    let path = dir.join(name);
    std::fs::write(&path, photocraft_io::export(&doc, "png", &Default::default()).unwrap().bytes).unwrap();
    path.to_str().unwrap().to_string()
}

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("pcraft-replace-fit-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Replaces `id`'s contents with a fresh PNG of `w` × `h` px and returns the command's result.
fn replace(s: &mut Session, dir: &std::path::Path, id: LayerId, name: &str, w: u32, h: u32) -> Value {
    s.execute("layer.smartObjects.replaceContents", json!({"layer": id.0, "path": png(dir, name, w, h)})).unwrap()
}

/// The issue's case: a vector smart object whose `.ai` contents measure 20 × 10 source pixels,
/// replaced by a PNG four times its pixel size. The frame is what stays, so the art can't render
/// too large, and a replacement of the frame's own shape has nothing to report.
#[test]
fn a_larger_raster_replacement_is_fitted_into_the_vectors_frame() {
    let dir = temp_dir("fit");
    let (mut s, id) = vector_session("Topper", Affine::translate(4.0, 6.0), true);
    let doc = s.active().unwrap().doc.clone();
    let before = corners(&doc, &smart_of(&doc, id));
    assert_eq!(before, FRAME, "the vector fills 20 × 10 px");
    let r = replace(&mut s, &dir, id, "wide.png", 40, 20);
    assert_eq!(r["warnings"], json!([]), "a replacement of the frame's shape says nothing: {r}");
    let doc = s.active().unwrap().doc.clone();
    let sm = smart_of(&doc, id);
    assert!(same_corners(&corners(&doc, &sm), &before), "the frame the vector filled is the frame the PNG fills: {:?}", corners(&doc, &sm));
    assert_eq!(sm.transform.m, [0.5, 0.0, 0.0, 0.5, 4.0, 6.0], "a uniform scale of the placement, its shape kept");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A runtime `placed_size` is the replacement frame's unit space even without a PSD record:
/// fitting the new contents composes onto that box instead of measuring the old source pixels.
#[test]
fn a_replacement_frames_placed_size_units_without_a_psd_record() {
    let dir = temp_dir("fit-placed-units");
    let (mut s, id) = vector_session("Topper", Affine::translate(4.0, 6.0), true);
    s.edit("placed size", |doc, _| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(id).unwrap().content else { panic!("smart object") };
        sm.placed_size = Some(Box::new((10.0, 5.0)));
        Ok(())
    })
    .unwrap();
    let doc = s.active().unwrap().doc.clone();
    let before = corners(&doc, &smart_of(&doc, id));
    assert!(same_corners(&before, &[[4.0, 6.0], [14.0, 6.0], [14.0, 11.0], [4.0, 11.0]]), "half-size units: {before:?}");

    let r = replace(&mut s, &dir, id, "wide.png", 40, 20);
    assert_eq!(r["warnings"], json!([]), "{r}");
    let doc = s.active().unwrap().doc.clone();
    let sm = smart_of(&doc, id);
    assert!(same_corners(&corners(&doc, &sm), &before), "the 10 × 5 unit frame stays: {:?}", corners(&doc, &sm));
    assert_eq!(sm.transform.m, [0.25, 0.0, 0.0, 0.25, 4.0, 6.0], "40 × 20 px scaled onto the 10 × 5 unit frame");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A rotated and skewed placement is a frame too: Replace Contents keeps it whole.
#[test]
fn a_replacement_fits_a_rotated_frame_without_turning_it_straight() {
    let dir = temp_dir("rotated");
    let placed_at = Affine::translate(4.0, 6.0).mul(&Affine { m: [2.0, 0.5, -0.25, 1.5, 0.0, 0.0] });
    let (mut s, id) = vector_session("Topper", placed_at, true);
    let doc = s.active().unwrap().doc.clone();
    let before = corners(&doc, &smart_of(&doc, id));
    replace(&mut s, &dir, id, "wide.png", 40, 20);
    let doc = s.active().unwrap().doc.clone();
    assert!(same_corners(&corners(&doc, &smart_of(&doc, id)), &before), "the tilted frame is unchanged: {:?}", corners(&doc, &smart_of(&doc, id)));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Distort and Perspective store a projective map; the fit composes onto it and leaves it
/// projective, so the fourth corner survives replacing the contents.
#[test]
fn a_replacement_fits_a_perspective_frame_and_keeps_it_projective() {
    let dir = temp_dir("perspective");
    let (mut s, id) = vector_session("Topper", Affine::translate(4.0, 6.0), true);
    s.edit("distort", |doc, _| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(id).unwrap().content else { panic!("smart object") };
        sm.perspective = Some([1.0, 0.0, 4.0, 0.25, 1.0, 6.0, 0.002, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    let doc = s.active().unwrap().doc.clone();
    let before = corners(&doc, &smart_of(&doc, id));
    replace(&mut s, &dir, id, "wide.png", 40, 20);
    let doc = s.active().unwrap().doc.clone();
    let sm = smart_of(&doc, id);
    assert!(sm.perspective.is_some(), "a Distort or Perspective placement isn't flattened by a replace");
    assert!(same_corners(&corners(&doc, &sm), &before), "the projective frame is unchanged: {:?}", corners(&doc, &sm));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Contents of another shape fill the frame rather than sitting small in it — the report's own
/// workaround dragged the corners onto the frame, which is a stretch — and the stretch is
/// reported (#11529 asks for the empty list to stop meaning "nothing was reported").
#[test]
fn a_replacement_of_another_shape_fills_the_frame_and_says_so() {
    let dir = temp_dir("shape");
    let (mut s, id) = vector_session("Topper", Affine::translate(4.0, 6.0), true);
    let r = replace(&mut s, &dir, id, "square.png", 20, 20);
    assert_eq!(
        r["warnings"],
        json!(["layer \"Topper\": the new contents are 20 × 20 px and the frame they replace is 20 × 10 px, so they are stretched to fill the frame"]),
        "{r}"
    );
    let doc = s.active().unwrap().doc.clone();
    let sm = smart_of(&doc, id);
    assert!(same_corners(&corners(&doc, &sm), &FRAME), "the square spans the whole frame, not half of it: {:?}", corners(&doc, &sm));
    assert_eq!(sm.transform.m, [1.0, 0.0, 0.0, 0.5, 4.0, 6.0], "per-axis, so the frame's shape wins");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The review's chained case: each Replace Contents fills the frame the object has, so a swap back
/// to the original shape fills it again instead of creeping into the previous contents' smaller
/// footprint (20 × 10 → 20 × 20 → 20 × 10 came out 10 × 5 px).
#[test]
fn a_chain_of_replacements_always_fills_the_same_frame() {
    let dir = temp_dir("chain");
    let (mut s, id) = vector_session("Topper", Affine::translate(4.0, 6.0), true);
    for (name, w, h) in [("square.png", 20u32, 20), ("wide.png", 40, 20), ("same.png", 20, 10), ("tall.png", 10, 40)] {
        let r = replace(&mut s, &dir, id, name, w, h);
        let doc = s.active().unwrap().doc.clone();
        let got = corners(&doc, &smart_of(&doc, id));
        assert!(same_corners(&got, &FRAME), "after replacing with {name} the frame is still the frame: {got:?}");
        assert!(r["warnings"].as_array().is_some_and(|v| v.len() <= 1), "at most the one shape report: {r}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The frame is not extra state to keep in step with the object: it is the placement of the
/// current source box, so it is exactly as durable as the transform and the contents it is read
/// from. Replace, save the document as `.pcraft`, reopen, replace again: still the same frame.
#[test]
fn the_frame_survives_a_pcraft_save_and_reopen() {
    let dir = temp_dir("pcraft");
    let (mut s, id) = vector_session("Topper", Affine::translate(4.0, 6.0), true);
    replace(&mut s, &dir, id, "square.png", 20, 20);
    let saved = encode_source(&s.active().unwrap().doc).unwrap();
    let mut s = crate::session();
    s.add_document(decode_source("Topper.pcraft", &saved).unwrap(), None);
    let doc = s.active().unwrap().doc.clone();
    let (id, restored) = first_smart(&doc);
    assert!(same_corners(&corners(&doc, &restored), &FRAME), "the reopened frame is the frame: {:?}", corners(&doc, &restored));
    replace(&mut s, &dir, id, "wide.png", 40, 20);
    let doc = s.active().unwrap().doc.clone();
    assert!(same_corners(&corners(&doc, &smart_of(&doc, id)), &FRAME), "and the next replacement fills it");
    let _ = std::fs::remove_dir_all(&dir);
}

/// PSD is the format the report's print file came in as: the frame is read back out of the saved
/// placed layer, so a replacement that goes through a PSD save and reopen still fills the box the
/// layer was converted with.
#[test]
fn the_frame_survives_a_psd_save_and_reopen() {
    let dir = temp_dir("psd");
    let mut s = session(8);
    paint(&mut s);
    convert(&mut s);
    let (id, sm) = first_smart(&s.active().unwrap().doc);
    let original = corners(&s.active().unwrap().doc, &sm);
    assert_eq!(bbox(&original), [-6.0, 5.0, 40.0, 38.0], "the converted layer's own box");
    replace(&mut s, &dir, id, "square.png", 8, 8);
    let bytes = photocraft_io::export(&s.active().unwrap().doc, "psd", &Default::default()).unwrap().bytes;
    let mut s = crate::session();
    s.add_document(photocraft_io::import("topper.psd", &bytes).unwrap().document, None);
    let doc = s.active().unwrap().doc.clone();
    let (id, reopened) = first_smart(&doc);
    assert!(near(&corners(&doc, &reopened), original.as_slice(), 0.5), "PSD keeps the frame: {original:?} then {:?}", corners(&doc, &reopened));
    replace(&mut s, &dir, id, "wide.png", 92, 66);
    let doc = s.active().unwrap().doc.clone();
    let after = corners(&doc, &smart_of(&doc, id));
    assert!(near(&after, original.as_slice(), 0.5), "a replace after a PSD round trip fills it again: {original:?} then {after:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Contents already the size of the frame: nothing moves and nothing is said, so a `.psd` edited
/// in place or an action that replaces and re-replaces stays quiet and lossless.
#[test]
fn a_replacement_of_the_same_frame_is_left_alone_and_silent() {
    let dir = temp_dir("same");
    let (mut s, id) = vector_session("Topper", Affine::translate(4.0, 6.0), true);
    let r = replace(&mut s, &dir, id, "same.png", 20, 10);
    assert_eq!(r["warnings"], json!([]), "{r}");
    let doc = s.active().unwrap().doc.clone();
    assert_eq!(smart_of(&doc, id).transform, Affine::translate(4.0, 6.0), "the placement is bit-for-bit what it was");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Copies of one smart object each keep their own frame, so one Replace Contents fits every
/// instance's new art into the box that instance stands in.
#[test]
fn each_shared_instance_keeps_its_own_frame() {
    let dir = temp_dir("instances");
    let (mut s, id) = vector_session("Topper", Affine::translate(4.0, 6.0), true);
    let copy = {
        let doc = s.active().unwrap().doc.clone();
        let mut l = doc.layer(id).unwrap().clone();
        l.id = LayerId::fresh();
        l.name = "Copy".into();
        if let LayerContent::Smart(sm) = &mut l.content {
            sm.transform = Affine::translate(30.0, 20.0);
        }
        let id = l.id;
        s.edit("second instance", move |doc, _| {
            doc.layers.push(l);
            Ok(())
        })
        .unwrap();
        id
    };
    let r = replace(&mut s, &dir, id, "wide.png", 40, 20);
    assert_eq!(r["warnings"], json!([]), "{r}");
    let doc = s.active().unwrap().doc.clone();
    for (id, x0, y0) in [(id, 4.0, 6.0), (copy, 30.0, 20.0)] {
        let got = corners(&doc, &smart_of(&doc, id));
        assert!(near(&got, &[[x0, y0], [x0 + 20.0, y0], [x0 + 20.0, y0 + 10.0], [x0, y0 + 10.0]], 1e-9), "instance {} keeps its own frame: {:?}", id.0, got);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Contents whose frame can't be measured at all (no preview, no PSD placed layer): the placement
/// has to stay as it was, which is the one case the issue accepts — provided it is reported.
#[test]
fn an_unmeasurable_frame_keeps_the_transform_and_says_so() {
    let dir = temp_dir("unmeasurable");
    let (mut s, id) = vector_session("Topper", Affine::translate(4.0, 6.0), false);
    let r = replace(&mut s, &dir, id, "wide.png", 40, 20);
    assert_eq!(
        r["warnings"],
        json!(["layer \"Topper\": the frame of the replaced contents could not be measured, so its transform was kept: the new contents may not fit it"]),
        "{r}"
    );
    let doc = s.active().unwrap().doc.clone();
    assert_eq!(smart_of(&doc, id).transform, Affine::translate(4.0, 6.0), "nothing was scaled without measuring");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A custom warp lives in the contents' source space, so a replacement moves it with the fit: its
/// box becomes the new contents' box and its points step back by the fit's inverse, so the warped
/// art keeps spanning the same warped frame instead of shrinking to half of it with the placement.
#[test]
fn a_custom_warp_follows_the_fit_into_the_new_contents() {
    let dir = temp_dir("warp-custom");
    let (mut s, id) = vector_session("Topper", Affine::translate(4.0, 6.0), true);
    // A bow: the middle columns sag, so the warped frame is not the plain box.
    let mesh = BezierMesh::fit(&|u, v| [20.0 * u, 10.0 * v + 6.0 * u * (1.0 - u)], vec![0.0, 0.5, 1.0], vec![0.0, 0.5, 1.0]);
    set_warp(&mut s, id, Warp::custom(mesh, [0.0, 0.0, 20.0, 10.0]));
    let before = warped_quad(&smart_of(&s.active().unwrap().doc, id));
    let box_before = bbox(&before);
    assert!(box_before[3] - box_before[1] > 10.0, "the bow reaches past the 10 px box: {box_before:?}");
    let r = replace(&mut s, &dir, id, "wide.png", 40, 20);
    assert_eq!(r["warnings"], json!([]), "the warp followed the fit, so there is nothing to report: {r}");
    let doc = s.active().unwrap().doc.clone();
    let sm = smart_of(&doc, id);
    let warp = sm.warp.clone().expect("the warp is still there");
    assert_eq!(warp.style, WarpStyle::Custom);
    assert_eq!(warp.bounds, [0.0, 0.0, 40.0, 20.0], "the warp is re-based on the new contents' pixels");
    let after = warped_quad(&sm);
    assert!(near(&after, &before, 1e-9), "the warped art spans the frame it spanned before, not half of it: {before:?} then {after:?}");
    assert_eq!(bbox(&after), box_before, "same warped extent");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A uniform fit is a similarity, so a preset stays a preset: the same bend percentage over the
/// new contents' box, and the warped art still spans the same warped frame.
#[test]
fn a_uniform_fit_keeps_a_preset_warp_a_preset() {
    let dir = temp_dir("warp-preset");
    let (mut s, id) = vector_session("Topper", Affine::translate(4.0, 6.0), true);
    set_warp(&mut s, id, Warp::preset(WarpStyle::Arc, 50.0, [0.0, 0.0, 20.0, 10.0]));
    let before = warped_quad(&smart_of(&s.active().unwrap().doc, id));
    let r = replace(&mut s, &dir, id, "wide.png", 40, 20);
    assert_eq!(r["warnings"], json!([]), "{r}");
    let doc = s.active().unwrap().doc.clone();
    let sm = smart_of(&doc, id);
    let warp = sm.warp.clone().expect("the warp is still there");
    assert_eq!(warp.style, WarpStyle::Arc, "a similarity keeps the preset, so its editor and its PSD save do");
    assert_eq!((warp.bounds, warp.bend), ([0.0, 0.0, 40.0, 20.0], 50.0), "re-based on the new contents, same bend");
    let after = warped_quad(&sm);
    assert!(near(&after, &before, 1e-9), "the arc spans the same warped frame: {before:?} then {after:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A stretched fit is not a similarity: one bend percentage would then measure the wrong axis, so
/// a preset is stored as the mesh that draws it exactly (as a rotated Warp commit stores a
/// cylinder as its mesh), while a cylinder keeps its seven values with the depth following the
/// change of aspect, so a PSD save still writes `warpCylinder`. Either way the warped art keeps
/// spanning the same warped frame instead of a wrong fraction of it.
#[test]
fn a_stretched_fit_keeps_the_warp_bending_the_same_way() {
    let dir = temp_dir("warp-stretch");
    for (style, values) in [(WarpStyle::Arc, Vec::new()), (WarpStyle::Cylinder, vec![0.0, 0.0, 20.0, 10.0, 0.3, 0.3, 0.5])] {
        let (mut s, id) = vector_session("Topper", Affine::translate(4.0, 6.0), true);
        let w = match style {
            WarpStyle::Cylinder => Warp::cylinder(&values, [0.0, 0.0, 20.0, 10.0]).expect("a valid cylinder"),
            st => Warp::preset(st, 50.0, [0.0, 0.0, 20.0, 10.0]),
        };
        set_warp(&mut s, id, w);
        let before = warped_quad(&smart_of(&s.active().unwrap().doc, id));
        replace(&mut s, &dir, id, "square.png", 20, 20);
        let doc = s.active().unwrap().doc.clone();
        let sm = smart_of(&doc, id);
        let warp = sm.warp.clone().expect("the warp is still there");
        let want = if style == WarpStyle::Cylinder { WarpStyle::Cylinder } else { WarpStyle::Custom };
        assert_eq!(warp.style, want, "{style:?} under a stretch");
        assert_eq!(warp.bounds, [0.0, 0.0, 20.0, 20.0], "re-based on the new contents' pixels");
        if style == WarpStyle::Cylinder {
            // The fit halves y onto the frame, so the box maps up and the ellipses' depth, in
            // units of the half axis, follows the change of aspect.
            assert_eq!(warp.values, vec![0.0, 0.0, 20.0, 20.0, 0.6, 0.6, 0.5], "the edges map, the depth follows the aspect");
        }
        let after = warped_quad(&sm);
        assert!(near(&after, &before, 1e-9), "{style:?} spans the same warped frame: {before:?} then {after:?}");
        assert!(near(&corners(&doc, &sm), FRAME.as_slice(), 1e-9), "{style:?} still fills the frame");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The report's other complaint: an `.ai` file edited elsewhere is refused with
/// `codec: unrecognized image format`, which says nothing about what to do instead. PhotoCraft
/// has no AI, PDF or EPS importer, so the refusal names the way out and leaves the document alone.
#[test]
fn an_edited_ai_replacement_is_refused_with_the_way_out() {
    let dir = temp_dir("ai-sniff");
    let edited = dir.join("Topper edited.ai");
    std::fs::write(&edited, b"%PDF-1.6\nre-saved by another app").unwrap();
    let (mut s, id) = vector_session("Topper", Affine::translate(4.0, 6.0), true);
    let before = s.active().unwrap().doc.clone();
    let err = s.execute("layer.smartObjects.replaceContents", json!({"layer": id.0, "path": edited.to_str().unwrap()})).unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("doesn't open AI, PDF or EPS artwork"), "{msg}");
    assert!(msg.contains("layer.smartObjects.updateVectorSource"), "{msg}");
    assert!(!msg.contains("unrecognized image format"), "{msg}");
    assert_eq!(s.active().unwrap().doc, before, "a refused replace changes nothing");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The clearer refusal replaces `codec: unrecognized image format`; it adds no new refusal. A
/// readable file whose name claims a vector format still replaces the contents (#11529).
#[test]
fn a_readable_replacement_named_like_a_vector_still_replaces() {
    let dir = temp_dir("misnamed");
    let (mut s, id) = vector_session("Topper", Affine::translate(4.0, 6.0), true);
    let r = s.execute("layer.smartObjects.replaceContents", json!({"layer": id.0, "path": png(&dir, "actually-a-png.pdf", 40, 20)})).unwrap();
    assert_eq!(r["warnings"], json!([]), "the file reads, so its name says nothing: {r}");
    let doc = s.active().unwrap().doc.clone();
    assert!(same_corners(&corners(&doc, &smart_of(&doc, id)), &FRAME), "and it is fitted like any other");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Replaces `id`'s contents with a fresh PNG of `w` × `h` px, placed as `fit` says (#8065).
fn replace_fitted(s: &mut Session, dir: &std::path::Path, id: LayerId, name: &str, (w, h): (u32, u32), fit: &str) -> Value {
    s.execute("layer.smartObjects.replaceContents", json!({"layer": id.0, "path": png(dir, name, w, h), "fit": fit})).unwrap()
}

fn centre(b: [f64; 4]) -> [f64; 2] {
    [(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0]
}

fn aspect(b: [f64; 4]) -> f64 {
    (b[2] - b[0]) / (b[3] - b[1])
}

/// #8065, `fit: "cover"`: square contents in the 20 × 10 frame keep their shape and cover it,
/// centred on it, instead of being squashed into it; that they spill past the frame is said.
#[test]
fn cover_keeps_the_shape_and_covers_the_frame_from_its_centre() {
    let dir = temp_dir("cover");
    let (mut s, id) = vector_session("Topper", Affine::translate(4.0, 6.0), true);
    let r = replace_fitted(&mut s, &dir, id, "square.png", (20, 20), "cover");
    let doc = s.active().unwrap().doc.clone();
    let placed = bbox(&corners(&doc, &smart_of(&doc, id)));
    let frame = bbox(&FRAME);
    assert!((aspect(placed) - 1.0).abs() < 1e-9, "the square stays square: {placed:?}");
    assert!(placed[0] <= frame[0] && placed[1] <= frame[1] && placed[2] >= frame[2] && placed[3] >= frame[3], "{placed:?} covers {frame:?}");
    assert!(near(&[centre(placed)], &[centre(frame)], 1e-9), "centred on the frame: {placed:?}");
    assert!(placed[2] - placed[0] <= frame[2] - frame[0] + 1e-9, "no larger than it takes to cover: {placed:?}");
    let warnings = r["warnings"].as_array().unwrap();
    assert!(warnings.len() == 1 && warnings[0].as_str().unwrap().contains("not cropped"), "the overflow is reported: {r}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #8065, `fit: "contain"`: the same square sits inside the frame, centred, at the frame's
/// height, with nothing stretched and so nothing to report.
#[test]
fn contain_keeps_the_shape_inside_the_frame() {
    let dir = temp_dir("contain");
    let (mut s, id) = vector_session("Topper", Affine::translate(4.0, 6.0), true);
    let r = replace_fitted(&mut s, &dir, id, "square.png", (20, 20), "contain");
    assert_eq!(r["warnings"], json!([]), "{r}");
    let doc = s.active().unwrap().doc.clone();
    let placed = bbox(&corners(&doc, &smart_of(&doc, id)));
    let frame = bbox(&FRAME);
    assert!((aspect(placed) - 1.0).abs() < 1e-9, "the square stays square: {placed:?}");
    assert!(placed[0] >= frame[0] && placed[1] >= frame[1] - 1e-9 && placed[2] <= frame[2] && placed[3] <= frame[3] + 1e-9, "{placed:?} inside {frame:?}");
    assert!(near(&[centre(placed)], &[centre(frame)], 1e-9), "centred on the frame: {placed:?}");
    assert!(((placed[3] - placed[1]) - (frame[3] - frame[1])).abs() < 1e-9, "as large as fits: {placed:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #8065, `fit: "none"`: the placement is kept as it is, so new contents twice the old ones'
/// pixel size show twice as large from the same origin.
#[test]
fn fit_none_keeps_the_placement() {
    let dir = temp_dir("none");
    let placed_at = Affine::translate(4.0, 6.0).mul(&Affine { m: [0.5, 0.0, 0.0, 0.5, 0.0, 0.0] });
    let (mut s, id) = vector_session("Topper", placed_at, true);
    let r = replace_fitted(&mut s, &dir, id, "wide.png", (40, 20), "none");
    assert_eq!(r["warnings"], json!([]), "{r}");
    let doc = s.active().unwrap().doc.clone();
    let sm = smart_of(&doc, id);
    assert_eq!(sm.transform, placed_at, "the transform is untouched");
    let placed = bbox(&corners(&doc, &sm));
    assert!(
        near(&[[placed[0], placed[1]], [placed[2] - placed[0], placed[3] - placed[1]]], &[[4.0, 6.0], [20.0, 10.0]], 1e-9),
        "40 × 20 px at 50 %: {placed:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// `fit: "none"` after a PSD stored size restatement measures the replacement in its own pixels:
/// the kept placement is not scaled by the replaced contents' size again.
#[test]
fn fit_none_after_a_stored_size_uses_the_new_contents_pixels() {
    let dir = temp_dir("none-stored-size");
    let transform = Affine::translate(4.0, 6.0);
    let spec = photocraft_io::smart_map::PlacedSpec {
        idnt: "fit-none-uuid",
        placed: "fit-none-placed",
        transform,
        perspective: None,
        size: (10.0, 5.0),
        dpi: 72.0,
        warp: None,
        filter_fx: None,
    };
    let sold = photocraft_io::smart_map::sold_bytes(None, &spec, &mut Vec::new());
    let (mut s, id) = vector_session("Topper", transform, true);
    s.edit("stored size", |doc, _| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(id).unwrap().content else { panic!("smart") };
        sm.psd_raw = Some(Arc::new(sold));
        sm.placed_size = Some(Box::new((10.0, 5.0)));
        Ok(())
    })
    .unwrap();

    let r = replace_fitted(&mut s, &dir, id, "wide.png", (40, 20), "none");
    assert_eq!(r["warnings"], json!([]), "{r}");
    let doc = s.active().unwrap().doc.clone();
    let sm = smart_of(&doc, id);
    assert_eq!(sm.transform.m, [0.5, 0.0, 0.0, 0.5, 4.0, 6.0], "the restated placement is kept");
    assert_eq!(sm.placed_size(), Some((40.0, 20.0)), "the replacement's own pixels");
    let placed = bbox(&corners(&doc, &sm));
    assert!(
        near(&[[placed[0], placed[1]], [placed[2] - placed[0], placed[3] - placed[1]]], &[[4.0, 6.0], [20.0, 10.0]], 1e-9),
        "40 × 20 px at the kept 50 % placement: {placed:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// #8065, `fit: "none"` on a warped object: the warp stays on the old contents' box, so new contents
/// of another size are reported, and contents of the same size are not.
#[test]
fn fit_none_reports_a_warp_left_on_the_old_contents_box() {
    let dir = temp_dir("none-warp");
    let bow = BezierMesh::fit(&|u, v| [20.0 * u, 10.0 * v + 6.0 * u * (1.0 - u)], vec![0.0, 0.5, 1.0], vec![0.0, 0.5, 1.0]);
    let warps = [
        Warp::custom(bow, [0.0, 0.0, 20.0, 10.0]),
        Warp::cylinder(&[0.0, 0.0, 20.0, 10.0, 0.3, 0.3, 0.5], [0.0, 0.0, 20.0, 10.0]).expect("a valid cylinder"),
        Warp::preset(WarpStyle::Arc, 50.0, [0.0, 0.0, 20.0, 10.0]),
    ];
    for w in &warps {
        for (size, changed) in [((40, 20), true), ((20, 10), false)] {
            let (mut s, id) = vector_session("Topper", Affine::translate(4.0, 6.0), true);
            set_warp(&mut s, id, w.clone());
            let r = replace_fitted(&mut s, &dir, id, "new.png", size, "none");
            let warnings = r["warnings"].as_array().unwrap();
            let told = warnings.iter().any(|v| v.as_str().is_some_and(|m| m.contains("its warp was kept")));
            assert_eq!(told, changed, "{:?}, {size:?}: {r}", w.style);
            assert_eq!(smart_of(&s.active().unwrap().doc, id).warp.as_ref(), Some(w), "the warp is untouched");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// #8065: a `fit` the command doesn't know is refused before the document changes.
#[test]
fn an_unknown_fit_is_refused_with_nothing_changed() {
    let dir = temp_dir("bad-fit");
    let (mut s, id) = vector_session("Topper", Affine::translate(4.0, 6.0), true);
    let revision = s.active().unwrap().revision;
    for fit in [json!("stretch"), json!(1), json!(true)] {
        let r = s.execute("layer.smartObjects.replaceContents", json!({"layer": id.0, "path": png(&dir, "square.png", 20, 20), "fit": fit}));
        assert!(r.is_err(), "{fit} is refused");
    }
    assert_eq!(s.active().unwrap().revision, revision, "nothing changed");
    let doc = s.active().unwrap().doc.clone();
    assert_eq!(corners(&doc, &smart_of(&doc, id)), FRAME);
    let _ = std::fs::remove_dir_all(&dir);
}

/// #8065 review: a custom mesh and a cylinder store output points, so under `cover` and `contain`
/// the warped outline moves with the contents onto the box they were placed in. Mapped back by the
/// fit's inverse instead, the outline stayed on the old frame and the new contents were stretched
/// across it, so the fit did nothing to a warped object.
#[test]
fn cover_and_contain_carry_a_mesh_or_cylinder_warp_onto_the_placed_box() {
    let dir = temp_dir("fit-warp");
    let bow = BezierMesh::fit(&|u, v| [20.0 * u, 10.0 * v + 6.0 * u * (1.0 - u)], vec![0.0, 0.5, 1.0], vec![0.0, 0.5, 1.0]);
    let warps =
        [Warp::custom(bow, [0.0, 0.0, 20.0, 10.0]), Warp::cylinder(&[0.0, 0.0, 20.0, 10.0, 0.3, 0.3, 0.5], [0.0, 0.0, 20.0, 10.0]).expect("a valid cylinder")];
    for fit in ["cover", "contain"] {
        for w in &warps {
            let (mut s, id) = vector_session("Topper", Affine::translate(4.0, 6.0), true);
            set_warp(&mut s, id, w.clone());
            let before = warped_quad(&smart_of(&s.active().unwrap().doc, id));
            replace_fitted(&mut s, &dir, id, "square.png", (20, 20), fit);
            let doc = s.active().unwrap().doc.clone();
            let sm = smart_of(&doc, id);
            assert_eq!(sm.warp.as_ref().map(|w| w.style), Some(w.style), "{fit}: the {:?} warp keeps its kind", w.style);
            let frame = bbox(&FRAME);
            let placed = bbox(&corners(&doc, &sm));
            assert!((aspect(placed) - 1.0).abs() < 1e-9, "{fit}: the square stays square: {placed:?}");
            // The old warped outline, carried from the frame onto the box the contents now fill.
            let (sx, sy) = ((placed[2] - placed[0]) / (frame[2] - frame[0]), (placed[3] - placed[1]) / (frame[3] - frame[1]));
            let want: Vec<[f64; 2]> = before.iter().map(|p| [placed[0] + (p[0] - frame[0]) * sx, placed[1] + (p[1] - frame[1]) * sy]).collect();
            let after = warped_quad(&sm);
            assert!(!near(&want, &before, 1e-6), "{fit}: the placed box is not the frame, so the outline has to move: {placed:?}");
            assert!(near(&after, &want, 1e-9), "{fit}, {:?}: the warped outline follows the contents onto {placed:?}: {want:?} then {after:?}", w.style);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// #8065 review: a custom mesh or a cylinder whose bounds a PSD (or an explicit warp box) stored
/// wider than the contents' frame. Both are normalised over those bounds, so they move with the
/// points: every pixel of the new contents keeps the mesh parameter of the matching pixel of the
/// old ones, and the warped contents land on the old warped contents carried onto the box the fit
/// placed them in. Reset to the new box, the bounds made the frame's corners read another part of
/// the mesh.
#[test]
fn a_mesh_or_cylinder_warp_wider_than_the_frame_keeps_its_bounds_relative_to_the_contents() {
    let dir = temp_dir("fit-warp-bounds");
    let bounds = [-5.0, -5.0, 25.0, 15.0];
    let bow = BezierMesh::fit(&|u, v| [-5.0 + 30.0 * u, -5.0 + 20.0 * v + 6.0 * u * (1.0 - u)], vec![0.0, 0.5, 1.0], vec![0.0, 0.5, 1.0]);
    let warps = [Warp::custom(bow, bounds), Warp::cylinder(&[-5.0, -5.0, 25.0, 15.0, 0.3, 0.3, 0.5], bounds).expect("a valid cylinder")];
    // The contents' own corners and edge midpoints, warped and placed.
    let outline = |doc: &Document, sm: &SmartObject| -> Vec<[f64; 2]> {
        let [x0, y0, x1, y1] = source_box(doc, sm).expect("the contents' source frame");
        let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        let (w, h) = (sm.warp.clone().expect("a warp"), placement(sm));
        [(x0, y0), (mx, y0), (x1, y0), (x1, my), (x1, y1), (mx, y1), (x0, y1), (x0, my)]
            .iter()
            .map(|&(x, y)| {
                let (u, v) = w.map(x, y);
                let (px, py) = h.apply(u, v);
                [px, py]
            })
            .collect()
    };
    for fit in ["contents", "cover", "contain"] {
        for w in &warps {
            let (mut s, id) = vector_session("Topper", Affine::translate(4.0, 6.0), true);
            set_warp(&mut s, id, w.clone());
            let before = outline(&s.active().unwrap().doc, &smart_of(&s.active().unwrap().doc, id));
            replace_fitted(&mut s, &dir, id, "square.png", (20, 20), fit);
            let doc = s.active().unwrap().doc.clone();
            let sm = smart_of(&doc, id);
            assert_eq!(sm.warp.as_ref().map(|w| w.style), Some(w.style), "{fit}: the {:?} warp keeps its kind", w.style);
            let frame = bbox(&FRAME);
            let placed = bbox(&corners(&doc, &sm));
            let (sx, sy) = ((placed[2] - placed[0]) / (frame[2] - frame[0]), (placed[3] - placed[1]) / (frame[3] - frame[1]));
            let want: Vec<[f64; 2]> = before.iter().map(|p| [placed[0] + (p[0] - frame[0]) * sx, placed[1] + (p[1] - frame[1]) * sy]).collect();
            let after = outline(&doc, &sm);
            assert!(near(&after, &want, 1e-9), "{fit}, {:?}: the warped contents follow onto {placed:?}: {want:?} then {after:?}", w.style);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// #8065 review: a preset warp is defined over its own box, which may be smaller than the contents'
/// frame (an explicit warp rect, or the visible bounds of contents with transparent margins). The
/// box moves with the contents like a custom mesh's bounds, so the bend stays on the same part of
/// the contents; reset to the new box it jumped to another part, with no warning.
#[test]
fn a_preset_warp_box_smaller_than_the_frame_follows_the_contents() {
    let dir = temp_dir("fit-preset-box");
    let bounds = [4.0, 2.0, 16.0, 8.0];
    // Cover and contain place contents of another shape in a box that is no uniform scale of the
    // frame, which a preset's bend can't follow: they are checked on the frame's own shape.
    for (size, fit) in [((40, 20), "contents"), ((40, 20), "cover"), ((40, 20), "contain"), ((20, 20), "contents")] {
        let (mut s, id) = vector_session("Topper", Affine::translate(4.0, 6.0), true);
        set_warp(&mut s, id, Warp::preset(WarpStyle::Arc, 50.0, bounds));
        let before = warped_quad(&smart_of(&s.active().unwrap().doc, id));
        replace_fitted(&mut s, &dir, id, "new.png", size, fit);
        let doc = s.active().unwrap().doc.clone();
        let sm = smart_of(&doc, id);
        let warp = sm.warp.clone().expect("the warp is still there");
        if size == (40, 20) {
            assert_eq!(warp.bounds, [8.0, 4.0, 32.0, 16.0], "{fit}: the box covers the same part of the contents");
        }
        let frame = bbox(&FRAME);
        let placed = bbox(&corners(&doc, &sm));
        let (sx, sy) = ((placed[2] - placed[0]) / (frame[2] - frame[0]), (placed[3] - placed[1]) / (frame[3] - frame[1]));
        let want: Vec<[f64; 2]> = before.iter().map(|p| [placed[0] + (p[0] - frame[0]) * sx, placed[1] + (p[1] - frame[1]) * sy]).collect();
        let after = warped_quad(&sm);
        assert!(near(&after, &want, 1e-9), "{size:?}, {fit}: the bend stays on the same part of the contents: {want:?} then {after:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A Photoshop PSD places a vector (`.ai`/`.eps`/`.pdf`) smart object using `SoLd`'s `Sz` in
/// points (72 dpi), so `parse_smart` builds `transform` over `[0..Sz]`. PhotoCraft now decodes
/// `.ai`/`.eps` at 300 dpi, so `source_box` is ~4.17× larger than `Sz`; Replace Contents must fit
/// against the `SoLd` frame (`placed_frame`) that `transform` maps onto the canvas, not the
/// higher-DPI decoded source box (#11529).
#[test]
fn a_psd_placed_vector_fits_its_sold_frame_even_when_source_decodes_at_higher_dpi() {
    let dir = temp_dir("sold-vector");
    let ai = b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 72 36\n%%EndComments\n1 0 0 setrgbcolor\n0 0 72 36 rectfill\nshowpage\n%%EOF\n";
    let target_frame = [[10.0, 20.0], [210.0, 20.0], [210.0, 120.0], [10.0, 120.0]];
    let sold_transform = Affine { m: [200.0 / 72.0, 0.0, 0.0, 100.0 / 36.0, 10.0, 20.0] };
    let spec = photocraft_io::smart_map::PlacedSpec {
        idnt: "vec-ai-uuid",
        placed: "vec-ai-placed",
        transform: sold_transform,
        perspective: None,
        size: (72.0, 36.0),
        dpi: 72.0,
        warp: None,
        filter_fx: None,
    };
    let mut warnings = Vec::new();
    let sold = photocraft_io::smart_map::sold_bytes(None, &spec, &mut warnings);
    let parsed = photocraft_io::smart_map::parse_sold(&sold).expect("valid SoLd");

    let mut s = session(8);
    let mut sm = SmartObject::new(SmartSource::Embedded { file_name: "Topper.ai".into(), bytes: Arc::new(ai.to_vec()) }, parsed.transform, None);
    sm.psd_raw = Some(Arc::new(sold));
    let layer = Layer::new("Topper", LayerContent::Smart(sm));
    let id = layer.id;
    s.edit("psd vector smart object", |doc, active| {
        doc.layers.push(layer);
        *active = Some(id);
        Ok(())
    })
    .unwrap();

    let r = replace(&mut s, &dir, id, "topper.png", 400, 200);
    assert_eq!(r["warnings"], json!([]), "{r}");
    let doc = s.active().unwrap().doc.clone();
    let got = corners(&doc, &smart_of(&doc, id));
    assert!(near(&got, &target_frame, 1e-6), "PNG must fit the SoLd placed frame, not 300-dpi source_box: got {got:?}");

    // Once `psd_raw` is detached, a subsequent replacement still keeps that same frame.
    let r2 = replace(&mut s, &dir, id, "topper2.png", 100, 50);
    assert_eq!(r2["warnings"], json!([]), "{r2}");
    let doc = s.active().unwrap().doc.clone();
    let got2 = corners(&doc, &smart_of(&doc, id));
    assert!(near(&got2, &target_frame, 1e-6), "second replacement keeps the same frame: got {got2:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// After Reset Transforms establishes a unit-scale frame over decoded source pixels (`300x150`),
/// Replace Contents must fit that reset frame rather than shrinking back to the old `SoLd` `Sz`
/// (`72x36`).
#[test]
fn replace_after_reset_transforms_uses_decoded_frame_not_stale_sold_size() {
    let dir = temp_dir("sold-reset");
    let ai = b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 72 36\n%%EndComments\n1 0 0 setrgbcolor\n0 0 72 36 rectfill\nshowpage\n%%EOF\n";
    let sold_transform = Affine { m: [200.0 / 72.0, 0.0, 0.0, 100.0 / 36.0, 10.0, 20.0] };
    let spec = photocraft_io::smart_map::PlacedSpec {
        idnt: "vec-ai-uuid",
        placed: "vec-ai-placed",
        transform: sold_transform,
        perspective: None,
        size: (72.0, 36.0),
        dpi: 72.0,
        warp: None,
        filter_fx: None,
    };
    let mut warnings = Vec::new();
    let sold = photocraft_io::smart_map::sold_bytes(None, &spec, &mut warnings);
    let mut parsed = photocraft_io::smart_map::parse_sold(&sold).expect("valid SoLd");
    // Simulate a multi-page PDF smart object selecting page 2: Reset Transforms must preserve
    // source-selection fields (`PgNm`, `totalPages`, `Crop`) while rebasing `Sz  `.
    for (k, v) in &mut parsed.descriptor.items {
        if k.is("PgNm") {
            *v = craft_psd::descriptor::Value::Integer(2);
        } else if k.is("totalPages") {
            *v = craft_psd::descriptor::Value::Integer(5);
        }
    }
    let sold = photocraft_io::smart_map::sold_bytes(Some(&parsed.descriptor), &spec, &mut warnings);
    let parsed = photocraft_io::smart_map::parse_sold(&sold).expect("valid SoLd");

    let mut s = session(8);
    let mut sm = SmartObject::new(SmartSource::Embedded { file_name: "Topper.ai".into(), bytes: Arc::new(ai.to_vec()) }, parsed.transform, None);
    sm.psd_raw = Some(Arc::new(sold));
    let layer = Layer::new("Topper", LayerContent::Smart(sm));
    let id = layer.id;
    s.edit("psd vector smart object", |doc, active| {
        doc.layers.push(layer);
        *active = Some(id);
        Ok(())
    })
    .unwrap();

    placing::reset_transform(&mut s, &json!({ "layer": id.0 })).expect("reset transform");
    let doc_after_reset = s.active().unwrap().doc.clone();
    let reset_sm = smart_of(&doc_after_reset, id);
    let reset_sold = photocraft_io::smart_map::parse_sold(reset_sm.psd_raw.as_deref().expect("psd_raw retained after reset")).expect("valid rebased SoLd");
    assert_eq!(reset_sold.descriptor.get("PgNm"), Some(&craft_psd::descriptor::Value::Integer(2)), "PgNm must be preserved across reset");
    assert_eq!(reset_sold.descriptor.get("totalPages"), Some(&craft_psd::descriptor::Value::Integer(5)), "totalPages must be preserved across reset");
    let reset_corners = corners(&doc_after_reset, &reset_sm);
    let reset_bbox = bbox(&reset_corners);
    assert!(reset_bbox[2] - reset_bbox[0] > 200.0, "reset establishes decoded 300-dpi width: {reset_bbox:?}");

    let r = replace(&mut s, &dir, id, "topper.png", 400, 200);
    assert_eq!(r["warnings"], json!([]), "{r}");
    let doc_after_replace = s.active().unwrap().doc.clone();
    let got = corners(&doc_after_replace, &smart_of(&doc_after_replace, id));
    assert!(near(&got, &reset_corners, 1e-6), "replacement must fill reset frame {reset_corners:?}, got {got:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A native vector with a fractional preview frame (8.3 × 6.2 px, whose integer display canvas is
/// 8 × 6 px): Reset Transforms must rebase `SoLd` `Sz  ` to the exact preview box (8.3 × 6.2), not
/// the rounded `source_box` (8 × 6), so a later New Smart Object via Copy or Replace Contents
/// does not trigger a spurious 8/8.3 × 6/6.2 shrink in `psd_units_fit`.
#[test]
fn reset_transform_with_fractional_preview_does_not_shrink_on_copy_or_replace() {
    let dir = temp_dir("sold-reset-frac");
    let preview_svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="8.3" height="6.2"><rect width="8.3" height="6.2" fill="#336699"/></svg>"##;
    for (tag, initial_size) in [("matching-sz", (8.3, 6.2)), ("stale-sz", (72.0, 36.0))] {
        let spec = photocraft_io::smart_map::PlacedSpec {
            idnt: "vec-frac-uuid",
            placed: "vec-frac-placed",
            transform: Affine { m: [2.0, 0.0, 0.0, 2.0, 10.0, 20.0] },
            perspective: None,
            size: initial_size,
            dpi: 72.0,
            warp: None,
            filter_fx: None,
        };
        let mut warnings = Vec::new();
        let sold = Arc::new(photocraft_io::smart_map::sold_bytes(None, &spec, &mut warnings));
        let parsed = photocraft_io::smart_map::parse_sold(&sold).expect("valid SoLd");

        let mut s = session(8);
        let mut sm = SmartObject::new(SmartSource::Embedded { file_name: "Logo.ai".into(), bytes: Arc::new(AI.to_vec()) }, parsed.transform, None);
        sm.vector_preview = Some(VectorPreview { source_hash: *blake3::hash(AI).as_bytes(), svg: Arc::new(preview_svg.as_bytes().to_vec()) });
        sm.psd_raw = Some(sold.clone());
        sm.placed_size = Some(Box::new(initial_size));
        let layer = Layer::new("Logo", LayerContent::Smart(sm));
        let id = layer.id;
        s.edit("fractional preview vector smart object", |doc, active| {
            doc.layers.push(layer);
            *active = Some(id);
            Ok(())
        })
        .unwrap();

        placing::reset_transform(&mut s, &json!({ "layer": id.0 })).expect("reset transform");
        let doc_after_reset = s.active().unwrap().doc.clone();
        let reset_sm = smart_of(&doc_after_reset, id);
        let reset_raw = reset_sm.psd_raw.as_ref().expect("psd_raw retained after reset");
        let reset_sold = photocraft_io::smart_map::parse_sold(reset_raw).expect("valid SoLd");
        assert_eq!(photocraft_io::smart_map::stored_size(&reset_sold.descriptor), Some((8.3, 6.2)), "{tag}: reset must keep exact fractional preview Sz");
        if initial_size == (8.3, 6.2) {
            assert!(Arc::ptr_eq(reset_raw, &sold), "{tag}: matching Sz must not rewrite raw SoLd");
        }
        let reset_corners = corners(&doc_after_reset, &reset_sm);
        let reset_transform = reset_sm.transform;

        let copy_res = s.execute("layer.smartObjects.newSmartObjectViaCopy", json!({ "layer": id.0 })).expect("via copy");
        let copy_id = LayerId(copy_res["layer"].as_u64().expect("copy layer id"));
        let copy_sm = smart_of(&s.active().unwrap().doc, copy_id);
        assert_eq!(copy_sm.transform, reset_transform, "{tag}: via copy must not shrink fractional preview");

        // Exactly ten times the fractional frame, so the replacement has the same shape.
        let r = replace(&mut s, &dir, id, &format!("{tag}.png"), 83, 62);
        assert_eq!(r["warnings"], json!([]), "{tag}: {r}");
        let doc_after_replace = s.active().unwrap().doc.clone();
        let got = corners(&doc_after_replace, &smart_of(&doc_after_replace, id));
        assert!(near(&got, &reset_corners, 1e-6), "{tag}: replacement must fill reset frame {reset_corners:?}, got {got:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// An imported layer carrying both `SoLd` and `SoLE` retains the non-principal block in
/// `Layer::psd_blocks`. Reset Transforms must rebase `Sz  ` on `sm.psd_raw` and every `SoLd`/`SoLE`
/// entry in `psd_blocks` (leaving `PlLd` untouched) so PSD export on the reuse path does not emit
/// a stale `Sz  ` beside the rebased principal record.
#[test]
fn reset_transform_rebases_both_sold_and_sole_blocks_and_exports_consistently() {
    let png_doc = photocraft_doc::Document::with_background(
        "art.png",
        Size::new(20, 10),
        photocraft_color::ColorMode::Rgb,
        photocraft_color::SampleType::U8,
        photocraft_color::Color::rgba(1.0, 0.0, 0.0, 1.0),
    );
    let png_bytes = photocraft_io::export(&png_doc, "png", &Default::default()).unwrap().bytes;
    let lnk2 = photocraft_io::linked::encode_linked_file(&photocraft_io::linked::LinkedFile {
        uuid: "dual-placed-uuid".into(),
        file_name: "art.png".into(),
        bytes: png_bytes,
    });

    // `Sz  ` is 10 × 5 at 2× scale → `Trnf` spans [10..30, 20..30] (20 × 10 doc px).
    // Once reset rebases `Sz  ` to the 20 × 10 source pixels, `Trnf` maps at 1× scale
    // matching `Affine::translate(10.0, 20.0)` so PSD export takes the reuse path.
    let spec = photocraft_io::smart_map::PlacedSpec {
        idnt: "dual-placed-uuid",
        placed: "dual-placed-id",
        transform: Affine { m: [2.0, 0.0, 0.0, 2.0, 10.0, 20.0] },
        perspective: None,
        size: (10.0, 5.0),
        dpi: 72.0,
        warp: None,
        filter_fx: None,
    };
    let build_with_page = |page: i32| -> Arc<Vec<u8>> {
        let mut warnings = Vec::new();
        let base = photocraft_io::smart_map::sold_bytes(None, &spec, &mut warnings);
        let mut parsed = photocraft_io::smart_map::parse_sold(&base).expect("valid SoLd");
        for (k, v) in &mut parsed.descriptor.items {
            if k.is("PgNm") {
                *v = craft_psd::descriptor::Value::Integer(page);
            } else if k.is("totalPages") {
                *v = craft_psd::descriptor::Value::Integer(5);
            }
        }
        Arc::new(photocraft_io::smart_map::sold_bytes(Some(&parsed.descriptor), &spec, &mut warnings))
    };
    let sold = build_with_page(2);
    let sole = build_with_page(3);
    let plld = Arc::new(photocraft_io::smart_map::plld_bytes(&spec, &mut Vec::new()));

    let mut s = session(8);
    let mut sm = SmartObject::new(SmartSource::Linked { path: "dual-placed-uuid".into() }, spec.transform, None);
    // The placement and warp in the units of the stored size, as an import gives them. Reset Transforms
    // clears the warp and lands on `Affine::translate(10.0, 20.0)`, so `placed_unchanged` holds on PSD export.
    sm.warp = Some(Warp::preset(WarpStyle::Arc, 50.0, [0.0, 0.0, 10.0, 5.0]));
    sm.psd_raw = Some(sold.clone());
    let mut layer = Layer::new("DualPlaced", LayerContent::Smart(sm));
    layer.psd_blocks = vec![(*b"PlLd", plld.clone()), (*b"SoLd", sold.clone()), (*b"SoLE", sole.clone())];
    let id = layer.id;
    s.edit("dual placed smart object", |doc, active| {
        doc.metadata.psd_global_blocks.push((*b"8BIM", *b"lnk2", Arc::new(lnk2)));
        doc.layers.push(layer);
        *active = Some(id);
        Ok(())
    })
    .unwrap();

    placing::reset_transform(&mut s, &json!({ "layer": id.0 })).expect("reset transform");
    let doc = s.active().unwrap().doc.clone();
    let layer_after = doc.layer(id).expect("smart layer");
    let reset_sm = smart_of(&doc, id);
    assert!(reset_sm.warp.is_none(), "reset clears warp");
    assert_eq!(reset_sm.transform, Affine::translate(10.0, 20.0), "reset keeps translated 1:1 placement");

    let raw_arc = reset_sm.psd_raw.as_ref().expect("psd_raw retained");
    let raw_sold = photocraft_io::smart_map::parse_sold(raw_arc).expect("valid rebased psd_raw");
    assert_eq!(photocraft_io::smart_map::stored_size(&raw_sold.descriptor), Some((20.0, 10.0)));
    assert_eq!(raw_sold.descriptor.get("PgNm"), Some(&craft_psd::descriptor::Value::Integer(2)));

    let sold_block = layer_after.psd_blocks.iter().find(|(k, _)| k == b"SoLd").map(|(_, d)| d).expect("SoLd in psd_blocks");
    let sole_block = layer_after.psd_blocks.iter().find(|(k, _)| k == b"SoLE").map(|(_, d)| d).expect("SoLE in psd_blocks");
    let plld_block = layer_after.psd_blocks.iter().find(|(k, _)| k == b"PlLd").map(|(_, d)| d).expect("PlLd in psd_blocks");
    assert!(Arc::ptr_eq(raw_arc, sold_block), "psd_raw and principal SoLd block keep sharing their Arc");
    assert!(Arc::ptr_eq(&plld, plld_block), "PlLd block is untouched");

    let parsed_sole = photocraft_io::smart_map::parse_sold(sole_block).expect("valid rebased SoLE");
    assert_eq!(photocraft_io::smart_map::stored_size(&parsed_sole.descriptor), Some((20.0, 10.0)), "SoLE in psd_blocks must be rebased");
    assert_eq!(parsed_sole.descriptor.get("PgNm"), Some(&craft_psd::descriptor::Value::Integer(3)), "SoLE keeps its own metadata");

    // PSD export on the reuse path retains both `SoLd` and `SoLE`; both must carry the rebased `Sz  `.
    let exported = photocraft_io::export(&doc, "psd", &Default::default()).expect("export PSD");
    let psd = craft_psd::PsdFile::from_bytes(&exported.bytes).expect("parse exported PSD");
    let rec = psd.layers().iter().find(|r| r.name() == "DualPlaced").expect("exported DualPlaced layer");
    let out_sold = photocraft_io::smart_map::parse_sold(&rec.block(b"SoLd").expect("exported SoLd").data).expect("valid exported SoLd");
    let out_sole = photocraft_io::smart_map::parse_sold(&rec.block(b"SoLE").expect("exported SoLE on reuse path").data).expect("valid exported SoLE");
    assert_eq!(photocraft_io::smart_map::stored_size(&out_sold.descriptor), Some((20.0, 10.0)), "exported SoLd must carry rebased Sz");
    assert_eq!(photocraft_io::smart_map::stored_size(&out_sole.descriptor), Some((20.0, 10.0)), "exported SoLE must carry rebased Sz");
    assert_eq!(out_sold.descriptor.get("PgNm"), Some(&craft_psd::descriptor::Value::Integer(2)));
    assert_eq!(out_sole.descriptor.get("PgNm"), Some(&craft_psd::descriptor::Value::Integer(3)));
}

/// `sm` with a preset warp over `stored`, fitted onto contents of `pixels`: as a units restatement
/// when `units_only`, else as a replacement. Returns the warp after.
fn fitted_preset(stored: [f64; 4], pixels: [f64; 4], units_only: bool) -> Warp {
    let mut sm = SmartObject::new(SmartSource::Linked { path: "x.png".into() }, Affine::IDENTITY, None);
    sm.warp = Some(Warp::preset(WarpStyle::Arc, 50.0, stored));
    // The fit from the contents' pixels onto the stored frame.
    let m = Affine { m: [stored[2] / (pixels[2] - pixels[0]), 0.0, 0.0, stored[3] / (pixels[3] - pixels[1]), 0.0, 0.0] };
    contents::compose_fit(&mut sm, &m, None, pixels, units_only);
    sm.warp.unwrap()
}

/// A fit that only restates units differs per axis by the rounding of either size to whole units: a
/// preset warp stays a preset (on the contents' bounds), whether the stored size or the pixels were
/// rounded. A real stretch still stores a mesh.
#[test]
fn a_preset_warp_survives_a_fit_that_only_rounds_to_whole_pixels() {
    let rounded = fitted_preset([0.0, 0.0, 60.4, 45.2], [0.0, 0.0, 60.0, 45.0], true);
    assert_eq!(rounded.style, WarpStyle::Arc);
    assert_eq!(rounded.bounds, [0.0, 0.0, 60.0, 45.0]);
    assert_eq!(rounded.bend, 50.0);
    // 1003 × 751 px at 300 dpi are 240.72 × 180.24 pt, stored as 241 × 180: the stored size is the smaller.
    let points = fitted_preset([0.0, 0.0, 241.0, 180.0], [0.0, 0.0, 1003.0, 751.0], true);
    assert_eq!(points.style, WarpStyle::Arc, "stored size rounded in points");
    assert_eq!(fitted_preset([0.0, 0.0, 60.0, 45.0], [0.0, 0.0, 60.0, 20.0], true).style, WarpStyle::Custom, "a real stretch");
    // Within the cap, but no shape rounds to both sizes.
    assert_eq!(fitted_preset([0.0, 0.0, 20.0, 21.0], [0.0, 0.0, 428.0, 473.0], true).style, WarpStyle::Custom, "a small stretch");
}

/// Replacing contents by others of another shape is a stretch however small the difference: the
/// tolerance for rounding is for a restatement of units only.
#[test]
fn a_preset_warp_follows_a_replacement_of_another_shape_as_a_mesh() {
    assert_eq!(fitted_preset([0.0, 0.0, 20.0, 20.0], [0.0, 0.0, 20.0, 21.0], false).style, WarpStyle::Custom);
    assert_eq!(fitted_preset([0.0, 0.0, 20.0, 10.0], [0.0, 0.0, 1.0, 1.0], false).style, WarpStyle::Custom);
}

/// An ordinary redraw of a PSD layer linked to a file on disk puts its placement in the file's
/// pixels for good: when the file is resized afterwards, a later redraw does not restate it again.
#[test]
fn a_redraw_of_a_linked_psd_layer_records_the_size_it_restated_for() {
    let dir = temp_dir("linked-restate");
    let path = png(&dir, "linked.png", 40, 20);
    let spec = photocraft_io::smart_map::PlacedSpec {
        idnt: "linked-uuid",
        placed: "linked-placed",
        transform: Affine { m: [1.0, 0.0, 0.0, 1.0, 10.0, 20.0] },
        perspective: None,
        size: (80.0, 40.0),
        dpi: 72.0,
        warp: None,
        filter_fx: None,
    };
    let sold = photocraft_io::smart_map::sold_bytes(None, &spec, &mut Vec::new());
    let parsed = photocraft_io::smart_map::parse_sold(&sold).expect("valid SoLd");
    let mut sm = SmartObject::new(SmartSource::Linked { path: path.clone() }, parsed.transform, None);
    sm.psd_raw = Some(Arc::new(sold));
    let mut doc = (*session(8).active().unwrap().doc).clone();
    let layer = Layer::new("Linked", LayerContent::Smart(sm));
    let id = layer.id;
    doc.layers.push(layer);

    assert!(refresh(&mut doc, id).unwrap());
    let first = smart_of(&doc, id);
    assert_eq!(first.source_size, Some(Size::new(40, 20)), "the redraw records the file's size");
    assert_eq!(first.transform.m[..4], [2.0, 0.0, 0.0, 2.0], "restated for the file's pixels: the 80 × 40 frame it showed");

    // The file is replaced by one of another size: its pixels are placed as they are.
    std::fs::copy(png(&dir, "bigger.png", 60, 30), &path).unwrap();
    assert!(refresh(&mut doc, id).unwrap());
    assert_eq!(smart_of(&doc, id).transform, first.transform, "not restated again");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A document with a PSD layer linked to `path` on disk, a 40 × 20 file its record stores as 80 × 40.
fn linked_psd_session(path: &str) -> (Session, LayerId) {
    let spec = photocraft_io::smart_map::PlacedSpec {
        idnt: "linked-uuid",
        placed: "linked-placed",
        transform: Affine { m: [1.0, 0.0, 0.0, 1.0, 10.0, 20.0] },
        perspective: None,
        size: (80.0, 40.0),
        dpi: 72.0,
        warp: None,
        filter_fx: None,
    };
    let sold = photocraft_io::smart_map::sold_bytes(None, &spec, &mut Vec::new());
    let mut sm = SmartObject::new(SmartSource::Linked { path: path.into() }, spec.transform, None);
    sm.psd_raw = Some(Arc::new(sold));
    let mut s = session(8);
    let layer = Layer::new("Linked", LayerContent::Smart(sm));
    let id = layer.id;
    s.edit("linked", |doc, active| {
        doc.layers.push(layer);
        *active = Some(id);
        Ok(())
    })
    .unwrap();
    (s, id)
}

thread_local! {
    /// The linked file, the one that replaces it, and how many reads of it come first.
    static REPLACED: std::cell::RefCell<Option<(String, String, u32)>> = const { std::cell::RefCell::new(None) };
}

/// A gate asked before every read of a linked file: it puts another file there once the reads
/// [`REPLACED`] allows are done, as another program saving it in the middle of a command would.
fn replace_file_between_reads(id: &str, _: &Value) -> Result<()> {
    if id == "layer.smartObjects.updateModifiedContent" {
        REPLACED.with_borrow_mut(|r| match r {
            Some((path, new, 0)) => {
                std::fs::copy(new, path).unwrap();
                *r = None;
            }
            Some((_, _, reads)) => *reads -= 1,
            None => {}
        });
    }
    Ok(())
}

/// New Smart Object via Copy scales the copy for the contents it embeds, also when the linked file is
/// replaced by one of another size right after it was read.
#[test]
fn a_copy_of_a_linked_psd_layer_is_scaled_for_the_contents_it_embeds() {
    let dir = temp_dir("copy-race");
    let path = png(&dir, "linked.png", 40, 20);
    let (mut s, id) = linked_psd_session(&path);
    REPLACED.set(Some((path, png(&dir, "bigger.png", 60, 30), 1)));
    s.authorize = Some(replace_file_between_reads);
    placing::via_copy(&mut s, &json!({"layer": id.0})).unwrap();
    let doc = s.active().unwrap().doc.clone();
    let copy = s.active().unwrap().active_layer.unwrap();
    let (_, quad) = placed_box(&doc, doc.layer(copy).unwrap()).unwrap();
    assert_eq!(quad, [[10.0, 20.0], [90.0, 20.0], [90.0, 60.0], [10.0, 60.0]], "the copy fills the frame of the original");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Reset Transforms measures a linked file, then draws it: replaced by one of another size in between,
/// the reset is refused rather than recording the old size for the new pixels.
#[test]
fn reset_transforms_refuses_a_linked_file_replaced_while_it_runs() {
    let dir = temp_dir("reset-race");
    // Never replaced; replaced after the measurement.
    for reads in [None, Some(1)] {
        let path = png(&dir, "linked.png", 40, 20);
        let (mut s, id) = linked_psd_session(&path);
        let before = smart_of(&s.active().unwrap().doc, id);
        REPLACED.set(reads.map(|n| (path, png(&dir, "bigger.png", 60, 30), n)));
        s.authorize = Some(replace_file_between_reads);
        let reset = placing::reset_transform(&mut s, &json!({"layer": id.0}));
        assert!(REPLACED.take().is_none(), "the file was replaced, {reads:?}");
        let after = smart_of(&s.active().unwrap().doc, id);
        if reads.is_some() {
            assert!(reset.is_err(), "replaced after {reads:?} reads");
            assert_eq!((after.transform, after.psd_raw), (before.transform, before.psd_raw), "the layer is as it was");
        } else {
            reset.unwrap();
            // The 80 × 40 frame at (10, 20) is centred on (50, 40), and so is the 40 × 20 file.
            assert_eq!(after.transform, Affine::translate(30.0, 30.0));
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A redraw that rebases the record rebases the `SoLE` block beside it too: a PSD save writes both.
#[test]
fn a_redraw_rebases_every_placed_block() {
    let dir = temp_dir("placed-blocks");
    let path = png(&dir, "linked.png", 40, 20);
    type Redraw = fn(&mut Document, LayerId) -> Result<bool>;
    for redraw in [refresh as Redraw, refresh_modified] {
        let (s, id) = linked_psd_session(&path);
        let mut doc = (*s.active().unwrap().doc).clone();
        let raw = smart_of(&doc, id).psd_raw.unwrap();
        doc.layer_mut(id).unwrap().psd_blocks = vec![(*b"SoLd", raw.clone()), (*b"SoLE", Arc::new(raw.to_vec()))];
        assert!(redraw(&mut doc, id).unwrap());
        let blocks = &doc.layer(id).unwrap().psd_blocks;
        assert!(Arc::ptr_eq(&blocks[0].1, smart_of(&doc, id).psd_raw.as_ref().unwrap()), "the record and its block stay one");
        for (_, data) in blocks {
            let parsed = photocraft_io::smart_map::parse_sold(data).unwrap();
            assert_eq!(photocraft_io::smart_map::stored_size(&parsed.descriptor), Some((40.0, 20.0)));
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
