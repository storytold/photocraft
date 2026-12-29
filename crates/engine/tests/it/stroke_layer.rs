//! Stroke layers (#6821): Brush strokes on them stay editable paths with per-point width and
//! opacity; the native format keeps them, PSD gets their pixels, Rasterize Layer turns them into a
//! pixel layer.

use photocraft_color::ColorMode;
use photocraft_doc::{Document, LayerContent, LayerId, StrokeLayer};
use photocraft_engine::Session;
use serde_json::json;

/// A white 100 x 100 document with an empty stroke layer active.
fn doc_with_stroke_layer() -> (Session, LayerId) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 100, "height": 100, "background": "white"})).unwrap();
    let id = s.execute("layer.new.strokeLayer", json!({})).unwrap()["layer"].as_u64().unwrap();
    (s, LayerId(id))
}

/// A pen stroke from light to full pressure, size following pressure.
fn pen_stroke(s: &mut Session) -> serde_json::Value {
    s.execute(
        "paint.stroke",
        json!({"points": [[10, 50, 0.2], [50, 50, 0.6], [90, 50, 1.0]], "size": 12, "hardness": 1.0, "color": "#ff0000", "brush": {"pressureSize": true}}),
    )
    .unwrap()
}

fn strokes(doc: &Document, id: LayerId) -> &StrokeLayer {
    match &doc.layer(id).expect("the stroke layer").content {
        LayerContent::Strokes(st) => st,
        other => panic!("expected a stroke layer, found a {} layer", other.kind_name()),
    }
}

/// Alpha of the layer's own pixels at `(x, y)`.
fn alpha(doc: &Document, id: LayerId, x: i32, y: i32) -> f32 {
    doc.layer(id).and_then(|l| l.surface()).map_or(0.0, |s| s.pixel(x, y).last().copied().unwrap_or(0.0))
}

/// How many pixels of column `x` the layer covers.
fn thickness(doc: &Document, id: LayerId, x: i32) -> usize {
    (0..100).filter(|y| alpha(doc, id, x, *y) > 0.5).count()
}

#[test]
fn a_brush_stroke_on_a_stroke_layer_is_kept_as_a_path_with_its_pressure() {
    let (mut s, id) = doc_with_stroke_layer();
    pen_stroke(&mut s);
    let doc = &s.active().unwrap().doc;
    let st = strokes(doc, id);
    assert_eq!(st.strokes.len(), 1, "one stroke recorded");
    let points = &st.strokes[0].points;
    assert_eq!(points.len(), 3, "every point of the stroke is kept");
    assert!(points[0].width < points[2].width, "light pressure is thinner than full pressure");
    // The layer shows the stroke, thin where the pen was light, and nothing away from it.
    assert!(alpha(doc, id, 50, 50) > 0.99, "the stroke is drawn");
    assert_eq!(alpha(doc, id, 50, 20), 0.0, "nothing is drawn away from it");
    assert!(thickness(doc, id, 85) > thickness(doc, id, 15), "the full-pressure end is thicker");
    // A second stroke is added on top, and Undo takes back only that one.
    s.execute("paint.stroke", json!({"points": [[50, 10], [50, 90]], "size": 4})).unwrap();
    assert_eq!(strokes(&s.active().unwrap().doc, id).strokes.len(), 2);
    s.execute("edit.undo", json!({})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert_eq!(strokes(doc, id).strokes.len(), 1);
    assert_eq!(alpha(doc, id, 50, 20), 0.0, "Undo clears the second stroke's pixels too");
}

#[test]
fn moving_a_stroke_layer_moves_its_strokes() {
    let (mut s, id) = doc_with_stroke_layer();
    pen_stroke(&mut s);
    let before = strokes(&s.active().unwrap().doc, id).strokes[0].points[0];
    s.execute("layer.translate", json!({"layer": id.0, "dx": 0, "dy": 20})).unwrap();
    let doc = &s.active().unwrap().doc;
    let after = strokes(doc, id).strokes[0].points[0];
    assert!(after.y > before.y && after.x == before.x, "the path moved down with the layer");
    assert!(alpha(doc, id, 50, 70) > 0.99 && alpha(doc, id, 50, 50) == 0.0, "the pixels moved with it");
}

#[test]
fn the_native_format_keeps_the_strokes_and_psd_keeps_their_pixels() {
    let (mut s, id) = doc_with_stroke_layer();
    pen_stroke(&mut s);
    let saved = strokes(&s.active().unwrap().doc, id).strokes.clone();
    let dir = std::env::temp_dir().join(format!("photocraft-stroke-layer-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    let native = dir.join("strokes.pcraft");
    s.execute("file.saveACopy", json!({"path": native})).unwrap();
    let reopened = photocraft_io::import("strokes.pcraft", &std::fs::read(&native).unwrap()).unwrap().document;
    let layer = reopened.layers.iter().find(|l| matches!(l.content, LayerContent::Strokes(_))).expect("a stroke layer after reopening");
    let LayerContent::Strokes(st) = &layer.content else { unreachable!() };
    assert_eq!(st.strokes, saved, "every stroke comes back editable");
    assert!(st.cache.pixel(50, 50).last().is_some_and(|a| *a > 0.99), "with its pixels");

    let psd = dir.join("strokes.psd");
    s.execute("file.saveACopy", json!({"path": psd})).unwrap();
    let name = s.active().unwrap().doc.layer(id).unwrap().name.clone();
    let reopened = photocraft_io::import("strokes.psd", &std::fs::read(&psd).unwrap()).unwrap().document;
    assert!(!reopened.walk().iter().any(|(_, _, l)| matches!(l.content, LayerContent::Strokes(_))), "PSD has no stroke layers");
    assert_eq!(reopened.layers.len(), 2, "the Background and the stroke layer");
    let layer = reopened.layers.iter().find(|l| l.name == name).expect("the stroke layer, by its name");
    assert!(matches!(layer.content, LayerContent::Raster(_)), "the stroke layer is a pixel layer in the PSD");
    let px = layer.surface().expect("its pixels");
    let centre = px.pixel(50, 50);
    assert!(centre[0] > 0.99 && centre[1] < 0.01 && centre[3] > 0.99, "the stroke's red centre: {centre:?}");
    assert_eq!(px.pixel(50, 20).last().copied(), Some(0.0), "clear away from the stroke");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn rasterize_layer_turns_the_strokes_into_the_same_pixels() {
    let (mut s, id) = doc_with_stroke_layer();
    pen_stroke(&mut s);
    let shown = s.active().unwrap().doc.layer(id).and_then(|l| l.surface()).unwrap().read_region(photocraft_geom::Rect::new(0, 0, 100, 100));
    s.execute("layer.rasterize.layer", json!({"layer": id.0})).unwrap();
    let doc = &s.active().unwrap().doc;
    let LayerContent::Raster(px) = &doc.layer(id).unwrap().content else { panic!("a pixel layer after Rasterize Layer") };
    assert_eq!(px.read_region(photocraft_geom::Rect::new(0, 0, 100, 100)), shown, "the pixels did not change");
    // Now a pixel layer, the Eraser works on it as on any other.
    s.execute("paint.stroke", json!({"points": [[10, 50], [90, 50]], "size": 30, "erase": true})).unwrap();
    assert_eq!(alpha(&s.active().unwrap().doc, id, 50, 50), 0.0);
}

#[test]
fn the_eraser_is_refused_on_a_stroke_layer_rather_than_ignored() {
    let (mut s, id) = doc_with_stroke_layer();
    pen_stroke(&mut s);
    let err = s.execute("paint.stroke", json!({"points": [[10, 50], [90, 50]], "size": 30, "erase": true})).unwrap_err().to_string();
    assert!(err.contains("rasterize"), "the refusal says how to erase: {err}");
    assert_eq!(strokes(&s.active().unwrap().doc, id).strokes.len(), 1, "the stroke is left as it was");
}

#[test]
fn image_size_scales_the_strokes_and_draws_them_again() {
    let (mut s, id) = doc_with_stroke_layer();
    pen_stroke(&mut s);
    let before = strokes(&s.active().unwrap().doc, id).strokes[0].clone();
    s.execute("image.imageSize", json!({"width": 200, "height": 200})).unwrap();
    let doc = &s.active().unwrap().doc;
    let after = &strokes(doc, id).strokes[0];
    assert!(after.points[2].x > before.points[2].x, "the path follows the larger canvas");
    assert!(after.points[2].width > before.points[2].width, "and its width with it");
    // Drawn again at the new size, not stretched pixels: the far end is still there and solid.
    let end = (after.points[2].x as i32 - 2, after.points[2].y as i32);
    assert!(alpha(doc, id, end.0, end.1) > 0.99, "the stroke is drawn where its path now is");
}

/// The refusal `paint.stroke` gives on the stroke layer, which is left as it was.
fn refused(s: &mut Session, id: LayerId, params: serde_json::Value) -> String {
    let before = strokes(&s.active().unwrap().doc, id).strokes.clone();
    let err = s.execute("paint.stroke", params).unwrap_err().to_string();
    assert_eq!(strokes(&s.active().unwrap().doc, id).strokes, before, "the strokes are as they were");
    err
}

/// A blend mode a stroke layer can't draw in, Flow below 100 % and Lock Transparent Pixels are
/// refused with what to do instead, never dropped.
#[test]
fn what_a_stroke_layer_cant_keep_is_refused_rather_than_ignored() {
    let (mut s, id) = doc_with_stroke_layer();
    pen_stroke(&mut s);
    let err = refused(&mut s, id, json!({"points": [[10, 20], [90, 20]], "size": 8, "mode": "multiply"}));
    assert!(err.contains("Normal") && err.contains("rasterize"), "{err}");
    let err = refused(&mut s, id, json!({"points": [[10, 20], [90, 20]], "size": 8, "mode": "behind"}));
    assert!(err.contains("Behind"), "{err}");
    let err = refused(&mut s, id, json!({"points": [[10, 20], [90, 20]], "size": 8, "flow": 0.5}));
    assert!(err.contains("Flow"), "{err}");
    s.execute("layer.toggleLockTransparency", json!({})).unwrap();
    let err = refused(&mut s, id, json!({"points": [[10, 20], [90, 20]], "size": 8}));
    assert!(err.contains("Lock Transparent Pixels"), "{err}");
}

/// Shape Dynamics' Size Control and Transfer's Opacity Control on Pen Pressure set each point's
/// width and opacity, as they set each dab of a pixel stroke, without the options bar's buttons.
#[test]
fn the_brushs_own_pressure_controls_set_each_points_width_and_opacity() {
    let (mut s, id) = doc_with_stroke_layer();
    let brush = json!({"pressureSize": false, "pressureOpacity": false, "shapeDynamics": {"enabled": true, "size": {"control": "penPressure"}}, "transfer": {"enabled": true, "opacity": {"control": "penPressure"}}});
    s.execute("paint.stroke", json!({"points": [[10, 50, 0.2], [90, 50, 1.0]], "size": 20, "brush": brush})).unwrap();
    let st = strokes(&s.active().unwrap().doc, id);
    let points = &st.strokes[0].points;
    assert!(points[0].width < points[1].width, "light pressure is thinner: {points:?}");
    assert!(points[0].opacity < points[1].opacity, "and lighter: {points:?}");
}

/// With Symmetry on, the mirrored stroke is kept too, as a part of the same stroke, in the same
/// history step.
#[test]
fn symmetry_adds_the_mirrored_strokes() {
    let (mut s, id) = doc_with_stroke_layer();
    s.execute("paint.setSymmetry", json!({"mode": "vertical", "center": [50, 50]})).unwrap();
    s.execute("paint.stroke", json!({"points": [[20, 30], [30, 40]], "size": 6})).unwrap();
    let doc = &s.active().unwrap().doc;
    let st = strokes(doc, id);
    assert_eq!(st.strokes.len(), 1, "one gesture, one stroke");
    let parts = st.strokes[0].polylines();
    assert_eq!(parts.len(), 2, "the stroke and its mirror");
    let (a, b) = (parts[0][0], parts[1][0]);
    assert!((a.x - b.x).abs() > 1.0 || (a.y - b.y).abs() > 1.0, "the mirror lies elsewhere");
    assert!(alpha(doc, id, b.x as i32, b.y as i32) > 0.99, "and is drawn");
    s.execute("edit.undo", json!({})).unwrap();
    assert!(strokes(&s.active().unwrap().doc, id).strokes.is_empty(), "one Undo takes back both");
}

/// Where a stroke and its Symmetry copy overlap, they cover once at the stroke's opacity, as the
/// pixel Brush's copies do, not twice.
#[test]
fn symmetry_copies_overlap_at_the_strokes_own_opacity() {
    let (mut s, id) = doc_with_stroke_layer();
    s.execute("paint.setSymmetry", json!({"mode": "vertical", "center": [50, 50]})).unwrap();
    s.execute("paint.stroke", json!({"points": [[20, 50], [70, 50]], "size": 6, "opacity": 0.5})).unwrap();
    let doc = &s.active().unwrap().doc;
    let (alone, both) = (alpha(doc, id, 25, 50), alpha(doc, id, 50, 50));
    // 8-bit pixels: within one step of 50 %.
    assert!((alone - 0.5).abs() <= 1.0 / 255.0, "the stroke is drawn at its opacity: {alone}");
    assert!((both - 0.5).abs() <= 1.0 / 255.0, "the overlap is no more opaque than the stroke: {both} vs {alone}");
}

/// Smoothing, Brush Pose and a Fade shape the stroke as they shape a pixel stroke: the kept path
/// is the smoothed one, a pose's pressure sets the width, and a Size Fade ends at its distance.
#[test]
fn smoothing_pose_and_fade_shape_the_kept_stroke() {
    let (mut s, id) = doc_with_stroke_layer();
    let smooth = json!({"smoothing": {"enabled": true, "amount": 1.0, "pulledString": false, "catchUpOnEnd": false}});
    s.execute("paint.stroke", json!({"points": [[10, 50], [50, 50], [90, 50]], "size": 6, "brush": smooth})).unwrap();
    let last = *strokes(&s.active().unwrap().doc, id).strokes[0].points.last().unwrap();
    assert!(last.x < 89.0, "the kept path is the smoothed one, behind the pointer: {last:?}");

    let posed = json!({"pressureSize": true, "smoothing": {"enabled": false}, "pose": {"enabled": true, "overridePressure": true, "pressure": 0.2}});
    s.execute("paint.stroke", json!({"points": [[10, 20, 1.0], [90, 20, 1.0]], "size": 20, "brush": posed})).unwrap();
    let w = strokes(&s.active().unwrap().doc, id).strokes[1].points[0].width;
    assert!(w < 10.0, "the pose's light pressure, not the pen's, sets the width: {w}");

    let fade = json!({"smoothing": {"enabled": false}, "spacing": 0.1, "shapeDynamics": {"enabled": true, "size": {"control": "fade", "fadeSteps": 1, "minimum": 0.0}}});
    s.execute("paint.stroke", json!({"points": [[10, 80], [90, 80]], "size": 20, "brush": fade})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert!(alpha(doc, id, 10, 80) > 0.5, "the stroke starts at full size");
    assert_eq!(alpha(doc, id, 50, 80), 0.0, "and has faded out long before the middle");
}

/// A sparse curve (a fast circle reported a dozen times) is rounded on a stroke layer as on a
/// pixel layer, at 0 % smoothing and above, instead of kept as a polygon.
#[test]
fn a_sparse_curve_is_rounded_on_a_stroke_layer_as_on_a_pixel_layer() {
    let (cx, cy, r, n) = (200.0f64, 200.0f64, 150.0f64, 12);
    let ring: Vec<[f64; 2]> = (0..=n)
        .map(|i| {
            let a = std::f64::consts::TAU * f64::from(i) / f64::from(n);
            [cx + r * a.cos(), cy + r * a.sin()]
        })
        .collect();
    // The farthest covered radius along the ray midway between two samples, where a polygon sags.
    let reach = |doc: &Document, id: LayerId, k: i32| {
        let a = std::f64::consts::TAU * (f64::from(k) + 0.5) / f64::from(n);
        (0..2000)
            .map(|t| f64::from(t) * 0.1)
            .filter(|d| alpha(doc, id, (cx + d * a.cos()).round() as i32, (cy + d * a.sin()).round() as i32) > 0.5)
            .fold(0.0, f64::max)
    };
    for amount in [0.0, 0.1] {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 400, "height": 400, "background": "white"})).unwrap();
        let pixels = LayerId(s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
        let kept = LayerId(s.execute("layer.new.strokeLayer", json!({})).unwrap()["layer"].as_u64().unwrap());
        let brush = json!({"smoothing": {"enabled": true, "amount": amount, "pulledString": false}});
        for id in [pixels, kept] {
            s.execute("paint.stroke", json!({"layer": id.0, "points": ring, "size": 8, "hardness": 1.0, "color": "#000000", "brush": brush})).unwrap();
        }
        let doc = &s.active().unwrap().doc;
        for k in 0..n {
            let (want, got) = (reach(doc, pixels, k), reach(doc, kept, k));
            assert!((want - got).abs() <= 1.5, "smoothing {amount}, between samples {k} and {}: the pixel Brush reaches {want}, the stroke layer {got}", k + 1);
        }
    }
}

/// A stroke keeps the colour the pixel Brush paints: in a CMYK document, a colour picked as CMYK
/// is drawn with its inks.
#[test]
fn a_colour_picked_as_cmyk_keeps_its_inks_on_a_stroke_layer() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 100, "height": 100, "mode": "cmyk", "background": "white"})).unwrap();
    let id = LayerId(s.execute("layer.new.strokeLayer", json!({})).unwrap()["layer"].as_u64().unwrap());
    let inks = [0.1, 0.9, 0.8, 0.05];
    s.tools.remember_cmyk([1.0, 0.0, 0.0], inks);
    s.execute("paint.stroke", json!({"points": [[10, 50], [90, 50]], "size": 12, "color": "#ff0000"})).unwrap();
    let px = strokes(&s.active().unwrap().doc, id).cache.pixel(50, 50);
    assert!(px.iter().zip(inks).all(|(a, b)| (a - b).abs() <= 1.0 / 255.0), "the picked inks {inks:?}, drawn as {px:?}");
}

/// A depth change into 32 bits takes the strokes' colours through the same tone change as their
/// pixels: drawing them again afterwards gives the converted pixels back.
#[test]
fn a_depth_change_converts_the_stroke_colours_with_their_pixels() {
    let (mut s, id) = doc_with_stroke_layer();
    s.execute("paint.stroke", json!({"points": [[10, 50], [90, 50]], "size": 12, "color": "#808080"})).unwrap();
    s.execute("image.mode.bits32", json!({})).unwrap();
    let converted = strokes(&s.active().unwrap().doc, id).cache.pixel(50, 50);
    s.execute("image.imageRotation.180", json!({})).unwrap();
    s.execute("image.imageRotation.180", json!({})).unwrap();
    let redrawn = strokes(&s.active().unwrap().doc, id).cache.pixel(50, 50);
    assert!(converted[0] < 0.4, "32-bit pixels hold linear light: {converted:?}");
    assert!(converted.iter().zip(&redrawn).all(|(a, b)| (a - b).abs() <= 1e-3), "{converted:?} drawn again as {redrawn:?}");
}

/// Skewing or scaling a stroke layer more one way than the other is refused with what to do
/// instead: its round tips would have to become ellipses. Even scaling still works.
#[test]
fn an_uneven_scale_or_skew_of_a_stroke_layer_is_refused() {
    let (mut s, id) = doc_with_stroke_layer();
    pen_stroke(&mut s);
    let before = strokes(&s.active().unwrap().doc, id).strokes.clone();
    for matrix in [json!([2, 0, 0, 1, 0, 0]), json!([1, 0, 0.5, 1, 0, 0])] {
        let err = s.execute("edit.transform", json!({"matrix": matrix})).unwrap_err().to_string();
        assert!(err.contains("Rasterize"), "{err}");
        assert_eq!(strokes(&s.active().unwrap().doc, id).strokes, before, "the strokes are as they were");
    }
    let err = s.execute("image.imageSize", json!({"width": 200, "height": 100})).unwrap_err().to_string();
    assert!(err.contains("rasterize"), "{err}");
    s.execute("edit.transform", json!({"matrix": [0.5, 0, 0, 0.5, 0, 0]})).unwrap();
    s.execute("image.imageSize", json!({"width": 50, "height": 50})).unwrap();
}

/// Image › Mode converts a stroke layer's pixels and its strokes' colours: a redraw after the
/// change gives the converted pixels back.
#[test]
fn a_mode_change_converts_the_pixels_and_the_stroke_colours() {
    let (mut s, id) = doc_with_stroke_layer();
    pen_stroke(&mut s);
    // A half-opaque stroke across it: the overlap stays what the converted strokes draw.
    s.execute("paint.stroke", json!({"points": [[50, 10], [50, 90]], "size": 8, "color": "#0000ff", "opacity": 0.5})).unwrap();
    s.execute("image.mode.grayscale", json!({})).unwrap();
    let doc = &s.active().unwrap().doc;
    let st = strokes(doc, id);
    assert_eq!(st.cache.format().mode, ColorMode::Grayscale, "the pixels are grey");
    assert_eq!(st.strokes[0].color.mode, ColorMode::Grayscale, "and so is the stroke's colour");
    let converted = st.cache.pixel(50, 50);
    // Turning the canvas round and back draws the strokes again from their colours.
    s.execute("image.imageRotation.180", json!({})).unwrap();
    s.execute("image.imageRotation.180", json!({})).unwrap();
    let redrawn = strokes(&s.active().unwrap().doc, id).cache.pixel(50, 50);
    assert!(converted.iter().zip(&redrawn).all(|(a, b)| (a - b).abs() <= 1.5 / 255.0), "{converted:?} drawn again as {redrawn:?}");
}

/// Layer › New › Stroke Layer is greyed where it would be refused: Bitmap documents too, not only
/// Indexed Color.
#[test]
fn new_stroke_layer_is_greyed_where_it_is_refused() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 16, "height": 16, "mode": "bitmap", "background": "white"})).unwrap();
    assert!(!s.is_enabled("layer.new.strokeLayer"));
    assert!(s.execute("layer.new.strokeLayer", json!({})).is_err());
}

/// Tips a stroke can't keep (it draws round, anti-aliased dabs) and a Flow Jitter that could lower
/// Flow are refused with what to do instead, not drawn as something else.
#[test]
fn tips_and_flow_jitter_a_stroke_cant_keep_are_refused() {
    let (mut s, id) = doc_with_stroke_layer();
    let line = |brush: serde_json::Value| json!({"points": [[10, 20], [90, 20]], "size": 8, "brush": brush});
    let err = refused(&mut s, id, line(json!({"aliased": true, "square": true})));
    assert!(err.contains("round") && err.contains("Rasterize"), "{err}");
    let err = refused(&mut s, id, line(json!({"roundness": 0.5})));
    assert!(err.contains("round"), "{err}");
    let err = refused(&mut s, id, line(json!({"transfer": {"enabled": true, "flow": {"jitter": 0.5}}})));
    assert!(err.contains("Flow"), "{err}");
    // A Flow Jitter whose minimum keeps Flow at 100 % can't lower it, so the stroke is kept.
    s.execute("paint.stroke", line(json!({"transfer": {"enabled": true, "flow": {"jitter": 0.5, "minimum": 1.0}}}))).unwrap();
}

/// A Size Fade ends where the pixel Brush's does: its dabs come closer as they shrink, so with
/// size 20, spacing 100 % and 4 steps the fourth step, where the width reaches zero, is 50 px
/// along (20 + 15 + 10 + 5), not 80. A Fade of 0 steps ends at the first step, 20 px along.
#[test]
fn a_fade_ends_at_the_pixel_brushs_dab_schedule() {
    let (mut s, id) = doc_with_stroke_layer();
    let fade = |steps: u32| json!({"smoothing": {"enabled": false}, "spacing": 1.0, "shapeDynamics": {"enabled": true, "size": {"control": "fade", "fadeSteps": steps, "minimum": 0.0}}});
    s.execute("paint.stroke", json!({"points": [[10, 30], [190, 30]], "size": 20, "brush": fade(4)})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert!(alpha(doc, id, 52, 30) > 0.5, "still drawn 42 px along, between the third and fourth step");
    assert_eq!(alpha(doc, id, 63, 30), 0.0, "faded out 53 px along");
    s.execute("paint.stroke", json!({"points": [[10, 70], [90, 70]], "size": 20, "brush": fade(0)})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert!(alpha(doc, id, 10, 70) > 0.5, "the stroke starts at full size");
    assert_eq!(alpha(doc, id, 40, 70), 0.0, "and has faded out 30 px along");
}

/// A short stroke with a very long Fade is kept without setting aside room for steps it never
/// reaches.
#[test]
fn a_long_fade_on_a_short_stroke_is_kept() {
    let (mut s, id) = doc_with_stroke_layer();
    let fade = json!({"smoothing": {"enabled": false}, "shapeDynamics": {"enabled": true, "size": {"control": "fade", "fadeSteps": u32::MAX}}});
    s.execute("paint.stroke", json!({"points": [[50, 50]], "size": 10, "brush": fade})).unwrap();
    assert_eq!(strokes(&s.active().unwrap().doc, id).strokes[0].points.len(), 1);
}

/// A dithered profile change converts the strokes' colours with their pixels, as the ordinary
/// one does: drawing them again afterwards gives the converted colour, not the old one.
#[test]
fn a_dithered_profile_change_converts_the_stroke_colours() {
    let convert = |dither: bool| {
        let (mut s, id) = doc_with_stroke_layer();
        s.execute("paint.stroke", json!({"points": [[10, 50], [90, 50]], "size": 12, "color": "#808080"})).unwrap();
        let before = strokes(&s.active().unwrap().doc, id).strokes[0].color;
        s.execute("edit.convertToProfile", json!({"profile": "linear-srgb", "intent": "relative", "bpc": false, "dither": dither})).unwrap();
        (before, strokes(&s.active().unwrap().doc, id).strokes[0].color)
    };
    let (before, ordinary) = convert(false);
    let (_, dithered) = convert(true);
    assert!((ordinary.c[0] - before.c[0]).abs() > 0.1, "the ordinary change converts the colour: {before:?} to {ordinary:?}");
    assert!(dithered.c.iter().zip(ordinary.c).all(|(a, b)| (a - b).abs() <= 1e-3), "the dithered one too: {dithered:?}, not {before:?}");
}

/// Image Size refuses a size no single even scale rounds to, however small the difference: a
/// 10000 x 10 document can't become 11000 x 10. A size that keeps the proportions within each
/// side's rounding still works.
#[test]
fn image_size_refuses_a_size_no_even_scale_rounds_to() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 10000, "height": 10, "background": "white"})).unwrap();
    s.execute("layer.new.strokeLayer", json!({})).unwrap();
    s.execute("paint.stroke", json!({"points": [[10, 5], [90, 5]], "size": 4})).unwrap();
    let err = s.execute("image.imageSize", json!({"width": 11000, "height": 10})).unwrap_err().to_string();
    assert!(err.contains("rasterize"), "{err}");
    s.execute("image.imageSize", json!({"width": 11000})).unwrap();
}

/// Each side's rounding takes a half pixel up: 100 x 100 to 101 x 100 would need the scale 1.005
/// for both, which makes 101 x 101, so no even scale gives it and it is refused.
#[test]
fn image_size_refuses_a_size_whose_scales_only_meet_at_a_half_pixel() {
    let (mut s, id) = doc_with_stroke_layer();
    pen_stroke(&mut s);
    let before = strokes(&s.active().unwrap().doc, id).strokes.clone();
    let err = s.execute("image.imageSize", json!({"width": 101, "height": 100})).unwrap_err().to_string();
    assert!(err.contains("rasterize"), "{err}");
    assert_eq!(strokes(&s.active().unwrap().doc, id).strokes, before, "the strokes are as they were");
    s.execute("image.imageSize", json!({"width": 101, "height": 101})).unwrap();
}

/// Brush settings that change the pixel Brush's dabs in a way one swept path can't keep are
/// refused with what to do instead, not drawn as a plain stroke.
#[test]
fn brush_settings_a_stroke_cant_keep_are_refused() {
    let (mut s, id) = doc_with_stroke_layer();
    let line = |brush: serde_json::Value| json!({"points": [[10, 20], [90, 20]], "size": 8, "brush": brush});
    for (brush, name) in [
        (json!({"buildUp": true}), "Build-up"),
        (json!({"wetEdges": true}), "Wet Edges"),
        (json!({"noise": true}), "Noise"),
        (json!({"scattering": {"enabled": true, "scatter": {"jitter": 2.0}}}), "Scattering"),
        (json!({"shapeDynamics": {"enabled": true, "size": {"jitter": 0.5}}}), "Size Jitter"),
        (json!({"transfer": {"enabled": true, "opacity": {"jitter": 0.5}}}), "Opacity Jitter"),
        (json!({"dualBrush": {"enabled": true}}), "Dual Brush"),
        (json!({"texture": {"enabled": true}}), "Texture"),
        (json!({"colorDynamics": {"enabled": true, "hueJitter": 0.5}}), "Color Dynamics"),
    ] {
        let err = refused(&mut s, id, line(brush.clone()));
        assert!(err.contains(name) && err.contains("Rasterize"), "{brush}: {err}");
    }
    // A Size Jitter whose minimum keeps the full size can't change a dab, so the stroke is kept.
    s.execute("paint.stroke", line(json!({"shapeDynamics": {"enabled": true, "size": {"jitter": 0.5, "minimum": 1.0}}}))).unwrap();
}

/// Spacing above 100 % leaves gaps between the pixel Brush's dabs, which one swept path would
/// close into a solid line, so it is refused; at 100 % the dabs touch and the stroke is kept.
#[test]
fn spacing_above_100_percent_is_refused_on_a_stroke_layer() {
    let (mut s, id) = doc_with_stroke_layer();
    let line = |spacing: f64| json!({"points": [[10, 20], [90, 20]], "size": 8, "brush": {"spacing": spacing}});
    let err = refused(&mut s, id, line(2.0));
    assert!(err.contains("Spacing") && err.contains("Rasterize"), "{err}");
    s.execute("paint.stroke", line(1.0)).unwrap();
}

/// A selection can't cut a path, so a stroke on a stroke layer with a selection active is refused
/// with what to do instead, rather than kept whole outside the selection.
#[test]
fn a_stroke_with_a_selection_active_is_refused() {
    let (mut s, id) = doc_with_stroke_layer();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4, "mode": "replace"})).unwrap();
    let err = refused(&mut s, id, json!({"points": [[20, 50], [30, 50]], "size": 6}));
    assert!(err.contains("Deselect") && err.contains("Rasterize"), "{err}");
    assert_eq!(alpha(&s.active().unwrap().doc, id, 25, 50), 0.0, "nothing is drawn outside the selection");
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("paint.stroke", json!({"points": [[20, 50], [30, 50]], "size": 6})).unwrap();
}

/// With Spacing off, the pixel Brush places its dabs by stroke time, so a Size Fade over the same
/// path ends sooner on a slow stroke than on a fast one; the stroke layer's Fade does the same.
#[test]
fn with_spacing_off_a_fade_follows_the_strokes_time() {
    let fade_end = |ms: f64| {
        let (mut s, id) = doc_with_stroke_layer();
        let brush = json!({"smoothing": {"enabled": false}, "spacingEnabled": false, "shapeDynamics": {"enabled": true, "size": {"control": "fade", "fadeSteps": 4, "minimum": 0.0}}});
        s.execute("paint.stroke", json!({"points": [[10, 50, 1, 0, 0, 0, 0], [90, 50, 1, 0, 0, 0, ms]], "size": 20, "brush": brush})).unwrap();
        let st = strokes(&s.active().unwrap().doc, id);
        st.strokes[0].points.iter().find(|p| p.width < 1.0).map(|p| p.x).expect("the fade ends on the stroke")
    };
    let (slow, fast) = (fade_end(800.0), fade_end(80.0));
    assert!(fast > slow + 10.0, "the fast stroke's dabs are further apart, so its fade ends further along: {fast} vs {slow}");
}

/// The points a Fade adds between two input points take the pen's barrel rotation from along the
/// segment, as the pixel Brush's dabs do: with Size following Rotation, the stroke widens towards
/// the end turned further, not only at its last point.
#[test]
fn fade_points_follow_the_pens_rotation_along_the_segment() {
    let (mut s, id) = doc_with_stroke_layer();
    let brush = json!({
        "smoothing": {"enabled": false},
        "shapeDynamics": {"enabled": true, "size": {"control": "rotation", "minimum": 0.2}},
        "transfer": {"enabled": true, "opacity": {"control": "fade", "fadeSteps": 4}},
    });
    s.execute("paint.stroke", json!({"points": [[10, 50, 1, 0, 0, 0], [90, 50, 1, 0, 0, 180]], "size": 20, "brush": brush})).unwrap();
    let st = strokes(&s.active().unwrap().doc, id);
    let points = &st.strokes[0].points;
    let (first, last) = (points[0], points[points.len() - 1]);
    let inner: Vec<_> = points.iter().filter(|p| p.x > first.x && p.x < last.x).collect();
    assert!(!inner.is_empty(), "the Fade adds points between the two input points");
    assert!(
        inner.iter().all(|p| p.width > first.width && p.width < last.width),
        "each added point is wider than the start and narrower than the end: {points:?}"
    );
}

/// Perspective Crop maps stroke layers only with a map that keeps their tips round; otherwise it
/// turns them into pixels first, as it does shapes, so they follow the crop's pixels.
#[test]
fn perspective_crop_rasterizes_a_stroke_layer_it_cant_keep_round() {
    let crop = |corners: serde_json::Value, width: u32, height: u32| {
        let (mut s, id) = doc_with_stroke_layer();
        pen_stroke(&mut s);
        let result = s.execute("image.perspectiveCrop", json!({"corners": corners, "width": width, "height": height})).unwrap();
        let kept = matches!(s.active().unwrap().doc.layer(id).expect("the layer").content, LayerContent::Strokes(_));
        // The result names a stroke layer it rasterized, and only then.
        assert_eq!(result.get("rasterizedStrokeLayers").is_some(), !kept, "the result names the rasterized stroke layer: {result}");
        kept
    };
    let square = json!([[0, 0], [100, 0], [100, 100], [0, 100]]);
    assert!(crop(square.clone(), 50, 50), "an even scale keeps the strokes");
    assert!(!crop(square, 100, 50), "an uneven scale rasterizes them");
    assert!(!crop(json!([[10, 0], [90, 0], [100, 100], [0, 100]]), 100, 100), "a perspective rasterizes them");
}

/// Delete Cropped Pixels removes the strokes cropped away: a stroke layer reaching past the crop
/// becomes a pixel layer of what is inside it (and the result says so), so extending the canvas
/// again shows nothing of them. Without Delete Cropped Pixels the strokes are kept.
#[test]
fn delete_cropped_pixels_removes_the_cropped_strokes() {
    let crop = |delete: bool| {
        let (mut s, id) = doc_with_stroke_layer();
        pen_stroke(&mut s);
        let r = s.execute("image.crop", json!({"x": 0, "y": 0, "width": 30, "height": 100, "deleteCroppedPixels": delete})).unwrap();
        s.execute("image.canvasSize", json!({"width": 100, "height": 100, "anchor": "left"})).unwrap();
        let doc = &s.active().unwrap().doc;
        (r, matches!(doc.layer(id).expect("the layer").content, LayerContent::Strokes(_)), alpha(doc, id, 20, 50), alpha(doc, id, 60, 50))
    };
    let (r, kept, inside, outside) = crop(true);
    assert!(!kept && r["rasterizedStrokeLayers"].as_array().is_some_and(|a| !a.is_empty()), "the layer became pixels: {r}");
    assert!(inside > 0.99 && outside == 0.0, "the part inside the crop is kept, the rest is gone");
    let (r, kept, _, outside) = crop(false);
    assert!(kept && r.get("rasterizedStrokeLayers").is_none(), "{r}");
    assert!(outside > 0.99, "without Delete Cropped Pixels the stroke comes back with the canvas");
}

/// Trim turns a stroke layer into pixels only when it cuts some of the layer's pixels (and the
/// result names it then): the strokes of a layer that loses none stay editable, though their
/// bounds reach past the visible pixels the trim keeps.
#[test]
fn trim_rasterizes_a_stroke_layer_only_when_it_cuts_its_pixels() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 100, "height": 100, "background": "transparent"})).unwrap();
    let paint = |s: &mut Session, points: serde_json::Value| {
        let id = s.execute("layer.new.strokeLayer", json!({})).unwrap()["layer"].as_u64().unwrap();
        s.execute("paint.stroke", json!({"points": points, "size": 10, "hardness": 1.0, "color": "#ff0000"})).unwrap();
        LayerId(id)
    };
    let far = paint(&mut s, json!([[70, 50, 1.0], [90, 50, 1.0]]));
    let near = paint(&mut s, json!([[10, 20, 1.0], [20, 20, 1.0]]));
    let kept = |s: &Session, id| matches!(s.active().unwrap().doc.layer(id).expect("the layer").content, LayerContent::Strokes(_));

    let r = s.execute("image.trim", json!({"basedOn": "transparent"})).unwrap();
    assert!(kept(&s, far) && kept(&s, near), "no visible pixel is cut: {r}");
    assert!(r.get("rasterizedStrokeLayers").is_none(), "{r}");

    let (mut s, far, near) = {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 100, "height": 100, "background": "transparent"})).unwrap();
        let far = paint(&mut s, json!([[70, 50, 1.0], [90, 50, 1.0]]));
        s.execute("layer.hideLayers", json!({"layer": far.0})).unwrap();
        let near = paint(&mut s, json!([[10, 20, 1.0], [20, 20, 1.0]]));
        (s, far, near)
    };
    let r = s.execute("image.trim", json!({"basedOn": "transparent"})).unwrap();
    assert!(!kept(&s, far) && kept(&s, near), "the hidden layer's pixels outside the frame are cut: {r}");
    assert_eq!(r["rasterizedStrokeLayers"], json!([far.0]), "{r}");
}

/// The Crop tool's target size scales the document as Image Size does, so it refuses what Image
/// Size refuses: an uneven scale of a stroke layer, and strokes it would draw past Memory Usage.
#[test]
fn a_crop_to_a_target_size_refuses_what_image_size_refuses() {
    let (mut s, id) = doc_with_stroke_layer();
    pen_stroke(&mut s);
    let before = strokes(&s.active().unwrap().doc, id).strokes.clone();
    let err = s.execute("image.crop", json!({"x": 0, "y": 0, "width": 100, "height": 100, "targetWidth": 200, "targetHeight": 100})).unwrap_err().to_string();
    assert!(err.contains("rasterize"), "an uneven scale is refused with what to do: {err}");
    let doc = &s.active().unwrap().doc;
    assert_eq!((doc.size.width, doc.size.height), (100, 100), "the document is as it was");
    assert_eq!(strokes(doc, id).strokes, before, "and so are the strokes");
    s.execute("image.crop", json!({"x": 0, "y": 0, "width": 100, "height": 100, "targetWidth": 200, "targetHeight": 200})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert!(strokes(doc, id).strokes[0].points[0].x > before[0].points[0].x, "an even scale scales the strokes");
}

/// Moving the pixels (a crop, a flip of the canvas) moves the strokes with them and leaves the
/// pixels as they were moved, not drawn again.
#[test]
fn a_canvas_turn_moves_the_strokes_with_their_pixels() {
    let (mut s, id) = doc_with_stroke_layer();
    pen_stroke(&mut s);
    let before = strokes(&s.active().unwrap().doc, id).strokes[0].points[0];
    s.execute("image.imageRotation.flipCanvasHorizontal", json!({})).unwrap();
    let doc = &s.active().unwrap().doc;
    let after = strokes(doc, id).strokes[0].points[0];
    assert_eq!((after.x, after.y), (100.0 - before.x, before.y), "the path is mirrored");
    assert!(alpha(doc, id, 50, 50) > 0.99 && thickness(doc, id, 15) > thickness(doc, id, 85), "so are the pixels: the thick end is on the left now");
}
