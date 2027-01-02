//! #28339: a smart object is drawn with Bicubic Smoother, Sharper and Automatic as the Image Interpolation preference says.
//! The sample rows are the table in issue #28339, measured for that specification on this generated document. The border
//! levels and the per-axis, group and 16-bit cases were measured on the same document while this change was written (see
//! the pull request, #30913).

use photocraft_doc::LayerContent;
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::Session;
use crate::prefs::Interpolation as Pref;

const VARIANTS: [Pref; 3] = [Pref::BicubicSmoother, Pref::BicubicSharper, Pref::BicubicAutomatic];

/// 400 × 300 px with a 200 × 150 px smart object at (100, 75): grey 128, a black line every 10 px.
fn smart_lined(mode: &str, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "mode": mode, "depth": depth})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("Lines", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let grey = photocraft_raster::from_rgba(&surface.format(), [128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 1.0]);
        let black = photocraft_raster::from_rgba(&surface.format(), [0.0, 0.0, 0.0, 1.0]);
        surface.fill_rect(Rect::new(100, 75, 300, 225), &grey);
        (100..300).step_by(10).for_each(|x| surface.fill_rect(Rect::new(x, 75, x + 1, 225), &black));
        (75..225).step_by(10).for_each(|y| surface.fill_rect(Rect::new(100, y, 300, y + 1), &black));
        Ok(())
    })
    .unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s
}

fn prefer(s: &mut Session, method: Pref) {
    s.edit_prefs(|p| p.general.image_interpolation = method);
}

fn pixels(s: &Session) -> Surface {
    let st = s.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert!(matches!(layer.content, LayerContent::Smart(_)));
    layer.surface().unwrap().clone()
}

/// The smart object after `step` with the preference at `method`; the step is undone again.
fn drawn(s: &mut Session, method: Pref, step: &Value) -> Surface {
    prefer(s, method);
    s.execute("edit.transform", step.clone()).unwrap();
    let out = pixels(s);
    assert!(s.undo());
    out
}

/// The twelve red levels over white from x = 140 on row `y`.
fn row(s: &Surface, y: i32) -> [f32; 12] {
    std::array::from_fn(|i| {
        let p = s.pixel(140 + i as i32, y);
        (p[0] * p[3] + 1.0 - p[3]) * 255.0
    })
}

#[test]
fn a_scale_draws_the_references_pixels() {
    let (mut s, mut deep) = (smart_lined("rgb", 8), smart_lined("rgb", 16));
    let mut wrong = Vec::new();
    for (scale, y, method, want) in [
        (173, 200, Pref::Bicubic, [128, 128, 128, 128, 128, 128, 142, 109, 17, 23, 115, 141]),
        (173, 200, Pref::BicubicSmoother, [128, 128, 128, 128, 128, 131, 138, 99, 29, 33, 104, 138]),
        (173, 200, Pref::BicubicSharper, [128, 128, 128, 128, 128, 129, 146, 101, 19, 23, 107, 146]),
        (57, 150, Pref::BicubicSmoother, [255, 255, 255, 76, 137, 128, 128, 136, 83, 86, 136, 128]),
        (57, 150, Pref::BicubicSharper, [255, 255, 255, 68, 149, 128, 128, 144, 75, 77, 144, 128]),
    ] {
        for (depth, s) in [(8, &mut s), (16, &mut deep)] {
            let got = row(&drawn(s, method, &json!({"scaleX": scale, "scaleY": scale})), y);
            if got.iter().zip(want).any(|(g, w)| (g - w as f32).abs() > 3.0) {
                wrong.push(format!("{scale} % {method:?}, {depth} bit: {:?}, the reference draws {want:?}", got.map(|v| v.round())));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn automatic_is_smoother_when_enlarged_sharper_when_reduced_and_bicubic_otherwise() {
    let mut s = smart_lined("rgb", 8);
    for (step, method) in [
        (json!({"scaleX": 173, "scaleY": 173}), Pref::BicubicSmoother),
        (json!({"scaleX": 57, "scaleY": 57}), Pref::BicubicSharper),
        (json!({"rotate": 30}), Pref::Bicubic),
        (json!({"matrix": [1, 0, 0.36397, 1, -54.6, 0]}), Pref::Bicubic),
    ] {
        let methods = [Pref::Bicubic, Pref::BicubicSmoother, Pref::BicubicSharper].map(|m| (m, drawn(&mut s, m, &step)));
        let automatic = drawn(&mut s, Pref::BicubicAutomatic, &step);
        for (m, out) in &methods {
            assert_eq!(automatic == *out, *m == method, "{step}: Automatic against {m:?}");
        }
    }
}

/// Each axis has its own method when one grows and the other shrinks. Alone and in a group.
#[test]
fn automatic_picks_per_axis_alone_and_in_a_group() {
    let step = json!({"scaleX": 173, "scaleY": 57});
    let mut s = smart_lined("rgb", 8);
    let out = drawn(&mut s, Pref::BicubicAutomatic, &step);
    let across = row(&out, 150);
    let down: [f32; 12] = std::array::from_fn(|i| out.pixel(145, 140 + i as i32)[0] * 255.0);
    let wants = [[128, 128, 128, 128, 128, 131, 138, 99, 29, 33, 104, 138], [143, 63, 106, 138, 131, 134, 117, 59, 134, 131, 131, 144]];
    for (got, want) in [across, down].iter().zip(wants) {
        assert!(got.iter().zip(want).all(|(g, w)| (g - w as f32).abs() <= 3.0), "{got:?}, the reference draws {want:?}");
    }

    let id = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.groupLayers", json!({})).unwrap();
    s.execute("edit.transform", step).unwrap();
    assert!(*s.active().unwrap().doc.layer(id).unwrap().surface().unwrap() == out, "in a group");
}

/// A placement scaled in two steps is drawn from the source with the whole scale, not the last step's.
#[test]
fn the_whole_placement_decides_not_the_last_step() {
    let mut s = smart_lined("rgb", 8);
    prefer(&mut s, Pref::BicubicAutomatic);
    s.execute("edit.transform", json!({"matrix": [3, 0, 0, 3, -400, -300]})).unwrap();
    let half = json!({"matrix": [0.5, 0, 0, 0.5, 100, 75]});
    s.execute("edit.transform", half).unwrap();
    let twice = pixels(&s);
    let mut once = smart_lined("rgb", 8);
    let whole = json!({"matrix": [1.5, 0, 0, 1.5, -100, -75]});
    assert!(twice == drawn(&mut once, Pref::BicubicSmoother, &whole), "enlarged as a whole");
    assert!(twice != drawn(&mut once, Pref::BicubicSharper, &whole), "not by the last step, a reduction");
}

/// The modes and depths that were not measured draw the variants as Bicubic.
#[test]
fn other_modes_and_depths_keep_bicubic() {
    let step = json!({"scaleX": 57, "scaleY": 57});
    let one = |method| std::slice::from_ref(method);
    for (mode, depth, methods) in [("rgb", 32, &VARIANTS[..]), ("gray", 8, one(&VARIANTS[0])), ("cmyk", 8, one(&VARIANTS[1])), ("lab", 8, one(&VARIANTS[2]))] {
        let mut s = smart_lined(mode, depth);
        let bicubic = drawn(&mut s, Pref::Bicubic, &step);
        for &method in methods {
            assert!(drawn(&mut s, method, &step) == bicubic, "{mode} {depth} bit {method:?}");
        }
    }
}

/// A move keeps the pixels while the preference stays the same, and takes a new variant after a change.
#[test]
fn a_move_by_command_takes_a_changed_variant() {
    let step = json!({"scaleX": 173, "scaleY": 173});
    let mut s = smart_lined("rgb", 8);
    let sharper = drawn(&mut s, Pref::BicubicSharper, &step);
    prefer(&mut s, Pref::BicubicSmoother);
    s.execute("edit.transform", step).unwrap();
    let smoother = pixels(&s);
    assert!(smoother != sharper, "the fixture tells the methods apart");
    let there_and_back = |s: &mut Session| {
        s.execute("layer.translate", json!({"dx": 10, "dy": 0})).unwrap();
        s.execute("layer.translate", json!({"dx": -10, "dy": 0})).unwrap();
        pixels(s)
    };
    assert!(there_and_back(&mut s) == smoother, "the same preference");
    prefer(&mut s, Pref::BicubicSharper);
    assert!(there_and_back(&mut s) == sharper, "a changed preference");
}

/// An object with no method on record (an imported one) keeps the pixels it came with when it moves.
#[test]
fn the_first_move_of_an_object_never_drawn_here_keeps_its_pixels() {
    let mut s = smart_lined("rgb", 8);
    s.edit("Imported look", |doc, active| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(active.unwrap()).unwrap().content else { panic!("a smart object") };
        sm.cache.as_mut().unwrap().fill_rect(Rect::new(150, 100, 160, 110), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    let before = pixels(&s);
    for method in VARIANTS {
        prefer(&mut s, method);
        s.execute("layer.translate", json!({"dx": 10, "dy": 0})).unwrap();
        assert!(s.undo());
        s.execute("layer.translate", json!({"dx": 10, "dy": 0})).unwrap();
        s.execute("layer.translate", json!({"dx": -10, "dy": 0})).unwrap();
        assert!(pixels(&s) == before, "{method:?}");
    }
}

/// An object with plain Bicubic on record (what `edit.transform` stored under the default preference before the variants)
/// keeps its pixels when it moves, whichever bicubic the preference names.
#[test]
fn a_recorded_bicubic_keeps_its_pixels_on_a_move_under_a_bicubic_variant() {
    let mut s = smart_lined("rgb", 8);
    s.edit("Recorded Bicubic", |doc, active| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(active.unwrap()).unwrap().content else { panic!("a smart object") };
        sm.drawn_interpolation = Some(photocraft_geom::Interpolation::Bicubic);
        sm.cache.as_mut().unwrap().fill_rect(Rect::new(150, 100, 160, 110), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    let before = pixels(&s);
    for method in VARIANTS {
        prefer(&mut s, method);
        s.execute("layer.translate", json!({"dx": 10, "dy": 0})).unwrap();
        s.execute("layer.translate", json!({"dx": -10, "dy": 0})).unwrap();
        assert!(pixels(&s) == before, "{method:?}");
    }
}

/// The outermost pixels of an opaque object let the rest of the filter's reach through, as measured.
#[test]
fn the_border_fades_as_the_reference_draws_it() {
    let mut s = smart_lined("rgb", 8);
    for (scale, method, want) in [(25, Pref::BicubicSharper, 242), (57, Pref::BicubicSmoother, 229), (173, Pref::BicubicSmoother, 238)] {
        let out = drawn(&mut s, method, &json!({"scaleX": scale, "scaleY": scale}));
        let b = out.content_bounds();
        let alpha = |x: i32| out.pixel(x, (b.y0 + b.y1) / 2)[3] * 255.0;
        for (edge, inside) in [(b.x0, b.x0 + 1), (b.x1 - 1, b.x1 - 2)] {
            assert!((alpha(edge) - want as f32).abs() <= 1.0, "{scale} % {method:?}: {}, the reference draws {want}", alpha(edge));
            assert!(alpha(inside) > 254.0, "{scale} % {method:?}: opaque inside");
        }
    }
}

/// Convert to Layers keeps the pixels the object was drawn with, as in the reference application.
#[test]
fn converting_to_layers_keeps_the_pixels() {
    let cases = [
        (Pref::Nearest, 57),
        (Pref::Bicubic, 57),
        (Pref::Bicubic, 173),
        (Pref::BicubicAutomatic, 57),
        (Pref::BicubicAutomatic, 173),
        (Pref::BicubicSharper, 173),
    ];
    for (method, scale) in cases {
        let mut s = smart_lined("rgb", 8);
        prefer(&mut s, method);
        s.execute("edit.transform", json!({"scaleX": scale, "scaleY": scale})).unwrap();
        let before = pixels(&s);
        s.execute("layer.smartObjects.convertToLayers", json!({})).unwrap();
        let st = s.active().unwrap();
        let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
        assert!(matches!(layer.content, LayerContent::Raster(_)));
        for y in [120, 150, 180] {
            let (got, want) = (row(layer.surface().unwrap(), y), row(&before, y));
            assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 1.0), "{scale} % {method:?}, y {y}: {got:?} was {want:?}");
        }
    }
}

/// A linked mask lands on the same whole pixels as the pixels it belongs to: its hard edge stays on their black line.
#[test]
fn a_converted_mask_stays_on_its_pixels() {
    let mut s = smart_lined("rgb", 8);
    s.undo();
    s.edit("Mask", |doc, active| {
        let mut mask = photocraft_doc::LayerMask::hide_all();
        mask.surface.fill_rect(Rect::new(100, 75, 200, 225), &[1.0]);
        doc.layer_mut(active.unwrap()).unwrap().mask = Some(mask);
        Ok(())
    })
    .unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    prefer(&mut s, Pref::BicubicSmoother);
    s.execute("edit.transform", json!({"matrix": [0.55, 0, 0, 0.55, 20.49, 20.49]})).unwrap();
    let before = pixels(&s);
    s.execute("layer.smartObjects.convertToLayers", json!({})).unwrap();
    let st = s.active().unwrap();
    let mut layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    if let Some(children) = layer.children() {
        layer = &children[0];
    }
    let mask = &layer.mask.as_ref().expect("the contents keep their mask").surface;
    let surface = layer.surface().unwrap();
    let b = before.content_bounds();
    let y = (b.y0 + b.y1) / 2;
    for x in b.x1 - 4..b.x1 + 4 {
        let (got, want) = (surface.pixel(x, y)[3] * mask.pixel(x, y)[0], before.pixel(x, y)[3]);
        assert!((got - want).abs() < 0.2, "x {x}: {got}, the smart object had {want}");
    }
}

/// A smart object's own linked mask moves onto the whole pixels its content is drawn in: the mask's edge is the content's.
#[test]
fn a_smart_objects_linked_mask_follows_its_whole_pixel_box() {
    let mut s = smart_lined("rgb", 8);
    s.edit("Mask", |doc, active| {
        let mut mask = photocraft_doc::LayerMask::hide_all();
        mask.surface.fill_rect(Rect::new(100, 75, 300, 225), &[1.0]);
        doc.layer_mut(active.unwrap()).unwrap().mask = Some(mask);
        Ok(())
    })
    .unwrap();
    prefer(&mut s, Pref::BicubicAutomatic);
    s.execute("edit.transform", json!({"matrix": [0.555, 0, 0, 0.555, 20.3, 20.3]})).unwrap();
    let st = s.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    let mask = &layer.mask.as_ref().expect("the object keeps its mask").surface;
    let b = layer.surface().unwrap().content_bounds();
    let (x, y) = ((b.x0 + b.x1) / 2, (b.y0 + b.y1) / 2);
    for (inside, outside) in [((b.x0, y), (b.x0 - 1, y)), ((b.x1 - 1, y), (b.x1, y)), ((x, b.y0), (x, b.y0 - 1)), ((x, b.y1 - 1), (x, b.y1))] {
        let (i, o) = (mask.pixel(inside.0, inside.1)[0], mask.pixel(outside.0, outside.1)[0]);
        assert!(i > 0.9 && o < 0.05, "the mask is {i} on the object's edge pixel {inside:?} and {o} next to it at {outside:?}");
    }
}

/// The method a request names does not reach a smart object, nor its masks: its layer mask is warped as its filter mask
/// and its pixels are, with the preference.
#[test]
fn a_smart_objects_layer_mask_ignores_the_method_the_request_names() {
    let masks = |named: &str| {
        let mut s = smart_lined("rgb", 8);
        s.edit("Masks", |doc, active| {
            let layer = doc.layer_mut(active.unwrap()).unwrap();
            let mut mask = photocraft_doc::LayerMask::hide_all();
            for x in 100..300 {
                mask.surface.fill_rect(Rect::new(x, 75, x + 1, 225), &[(x - 100) as f32 / 200.0]);
            }
            let LayerContent::Smart(sm) = &mut layer.content else { panic!("a smart object") };
            sm.filter_mask = Some(mask.clone());
            layer.mask = Some(mask);
            Ok(())
        })
        .unwrap();
        prefer(&mut s, Pref::BicubicAutomatic);
        s.execute("edit.transform", json!({"matrix": [0.555, 0, 0, 0.555, 20.3, 20.3], "interpolation": named})).unwrap();
        let st = s.active().unwrap();
        let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
        let LayerContent::Smart(sm) = &layer.content else { panic!("a smart object") };
        let (layer_mask, filter_mask) = (layer.mask.as_ref().unwrap().surface.clone(), sm.filter_mask.as_ref().unwrap().surface.clone());
        (layer_mask, filter_mask, layer.surface().unwrap().content_bounds())
    };
    let (nearest, nearest_filter, b) = masks("nearest");
    let (bilinear, bilinear_filter, _) = masks("bilinear");
    for y in b.y0..b.y1 {
        for x in b.x0..b.x1 {
            let at = |m: &Surface| m.pixel(x, y)[0];
            assert!((at(&nearest) - at(&bilinear)).abs() < 1e-6, "the layer mask follows the request at ({x}, {y})");
            assert!((at(&nearest) - at(&nearest_filter)).abs() < 1e-6, "the layer mask differs from the filter mask at ({x}, {y})");
            assert!((at(&bilinear_filter) - at(&nearest_filter)).abs() < 1e-6, "the filter mask follows the request at ({x}, {y})");
        }
    }
}

/// [`smart_lined`] with a linked mask, a filter mask and a vector mask on the object's edge, scaled onto a whole-pixel box.
fn masked_on_a_whole_pixel_box() -> Session {
    let mut s = smart_lined("rgb", 8);
    s.edit("Masks", |doc, active| {
        let layer = doc.layer_mut(active.unwrap()).unwrap();
        let mut mask = photocraft_doc::LayerMask::hide_all();
        mask.surface.fill_rect(Rect::new(100, 75, 300, 225), &[1.0]);
        let LayerContent::Smart(sm) = &mut layer.content else { panic!("a smart object") };
        sm.filter_mask = Some(mask.clone());
        layer.mask = Some(mask);
        let path = photocraft_doc::Path {
            subpaths: vec![photocraft_doc::Subpath::polygon(&[(100.0, 75.0), (300.0, 75.0), (300.0, 225.0), (100.0, 225.0)])],
            ..Default::default()
        };
        layer.vector_mask = Some(photocraft_doc::VectorMask::new(path));
        Ok(())
    })
    .unwrap();
    prefer(&mut s, Pref::BicubicSmoother);
    s.execute("edit.transform", json!({"matrix": [0.555, 0, 0, 0.555, 20.3, 20.3]})).unwrap();
    s
}

/// The layer mask, filter mask and vector mask each cover the object's pixels and nothing next to them.
fn assert_masks_on_the_object(s: &Session, what: &str) {
    let st = s.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    let LayerContent::Smart(sm) = &layer.content else { panic!("a smart object") };
    let pixels = layer.surface().unwrap();
    let b = pixels.content_bounds();
    let vector = &layer.vector_mask.as_ref().unwrap().path;
    let (x0, y0, x1, y1) = vector.control_bounds().unwrap();
    let (x, y) = ((b.x0 + b.x1) / 2, (b.y0 + b.y1) / 2);
    for mask in [&layer.mask.as_ref().unwrap().surface, &sm.filter_mask.as_ref().unwrap().surface] {
        for (inside, outside) in [((b.x0, y), (b.x0 - 1, y)), ((b.x1 - 1, y), (b.x1, y)), ((x, b.y0), (x, b.y0 - 1)), ((x, b.y1 - 1), (x, b.y1))] {
            let (i, o) = (mask.pixel(inside.0, inside.1)[0], mask.pixel(outside.0, outside.1)[0]);
            // The edge falls between the two pixels. A mask resampled again is softer than a fresh one.
            assert!(i > 0.6 && o < 0.4, "{what}: the mask is {i} at {inside:?} and {o} at {outside:?}");
        }
    }
    // The path is exact: within the pixel rounding of the object's box.
    for (got, want) in [(x0, b.x0), (y0, b.y0), (x1, b.x1), (y1, b.y1)] {
        assert!((got - f64::from(want)).abs() <= 0.5, "{what}: the vector mask is at {got}, the pixels at {want}");
    }
}

fn vector_box(s: &Session) -> [f64; 4] {
    let st = s.active().unwrap();
    let (x0, y0, x1, y1) = st.doc.layer(st.active_layer.unwrap()).unwrap().vector_mask.as_ref().unwrap().path.control_bounds().unwrap();
    [x0, y0, x1, y1]
}

/// The vector mask's box where the object's exact placement puts its source rect.
fn assert_vector_mask_on_the_exact_placement(s: &Session, what: &str) {
    let st = s.active().unwrap();
    let LayerContent::Smart(sm) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a smart object") };
    let b = crate::smart_cmds::source_box(&st.doc, sm).unwrap();
    let h = crate::smart_cmds::placement(sm);
    let corners = [(b[0], b[1]), (b[2], b[1]), (b[2], b[3]), (b[0], b[3])].map(|(x, y)| h.apply(x, y));
    let want = [
        corners.iter().map(|p| p.0).fold(f64::MAX, f64::min),
        corners.iter().map(|p| p.1).fold(f64::MAX, f64::min),
        corners.iter().map(|p| p.0).fold(f64::MIN, f64::max),
        corners.iter().map(|p| p.1).fold(f64::MIN, f64::max),
    ];
    let got = vector_box(s);
    assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-6), "{what}: the vector mask is {got:?}, the placement {want:?}");
}

/// An object that leaves its whole-pixel box for an exact draw takes its masks with it.
#[test]
fn masks_leave_a_whole_pixel_box_with_the_object() {
    let mut s = masked_on_a_whole_pixel_box();
    assert_masks_on_the_object(&s, "the first draw");
    for (method, step) in [
        (Pref::Bicubic, json!({"scaleX": 200, "scaleY": 200})),
        (Pref::BicubicSmoother, json!({"rotate": 30})),
        (Pref::BicubicSmoother, json!({"matrix": [1, 0, 0.36397, 1, -54.6, 0]})),
        // Back to 100 %.
        (Pref::BicubicSmoother, json!({"scaleX": 100.0 / 0.555, "scaleY": 100.0 / 0.555})),
    ] {
        prefer(&mut s, method);
        s.execute("edit.transform", step.clone()).unwrap();
        assert_vector_mask_on_the_exact_placement(&s, &step.to_string());
        assert!(s.undo());
    }
    prefer(&mut s, Pref::BicubicSmoother);
    s.execute("layer.smartObjects.resetTransform", json!({})).unwrap();
    assert_vector_mask_on_the_exact_placement(&s, "Reset Transform");
}

/// Drawn anew with another method where it is, by a move or by a method of its own, the object takes its masks along.
#[test]
fn masks_follow_a_redraw_with_another_method() {
    let mut s = masked_on_a_whole_pixel_box();
    prefer(&mut s, Pref::Nearest);
    s.execute("layer.translate", json!({"dx": 10, "dy": 0})).unwrap();
    assert_vector_mask_on_the_exact_placement(&s, "a move by command");
    prefer(&mut s, Pref::BicubicSmoother);
    s.execute("layer.translate", json!({"dx": -10, "dy": 0})).unwrap();
    assert_masks_on_the_object(&s, "a move back");
    s.execute("layer.smartObjects.setInterpolation", json!({"interpolation": "bicubic"})).unwrap();
    assert_vector_mask_on_the_exact_placement(&s, "setInterpolation");
}

/// An object that can't be drawn anew keeps its pixels, moved by the transform, and so do its masks.
#[test]
fn masks_follow_the_cached_pixels_when_the_redraw_fails() {
    let mut s = masked_on_a_whole_pixel_box();
    s.edit("Unsupported filter", |doc, active| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(active.unwrap()).unwrap().content else { panic!("a smart object") };
        sm.smart_filters.push(photocraft_doc::SmartFilter {
            command: "filter.doesNotExist".into(),
            params: json!({}),
            blend: photocraft_color::BlendMode::Normal,
            opacity: 1.0,
            visible: true,
        });
        Ok(())
    })
    .unwrap();
    let [x0, y0, x1, y1] = vector_box(&s);
    s.execute("edit.transform", json!({"matrix": [1, 0, 0, 1, 1, 0]})).unwrap();
    let got = vector_box(&s);
    assert!(got.iter().zip([x0 + 1.0, y0, x1 + 1.0, y1]).all(|(g, w)| (g - w).abs() < 1e-9), "{got:?}");
}

fn smart_surface(s: &Session, id: photocraft_doc::LayerId) -> Surface {
    let LayerContent::Smart(sm) = &s.active().unwrap().doc.layer(id).unwrap().content else { panic!("a smart object") };
    sm.cache.clone().unwrap()
}

/// Moving a group carries a Lock All object in it, but does not draw it anew: that is a change of its pixels.
#[test]
fn a_move_does_not_redraw_a_lock_all_object_in_the_group() {
    for locked in [false, true] {
        let mut s = smart_lined("rgb", 8);
        prefer(&mut s, Pref::BicubicSharper);
        s.execute("edit.transform", json!({"scaleX": 173, "scaleY": 173})).unwrap();
        let object = s.active().unwrap().active_layer.unwrap();
        let group = photocraft_doc::LayerId(s.execute("layer.groupLayers", json!({"layer": object.0})).unwrap()["layer"].as_u64().unwrap());
        s.edit("Lock", |doc, _| {
            doc.layer_mut(object).unwrap().locks.all = locked;
            Ok(())
        })
        .unwrap();
        prefer(&mut s, Pref::BicubicSmoother);
        let before = smart_surface(&s, object);
        s.execute("layer.translate", json!({"layer": group.0, "dx": 10, "dy": 0})).unwrap();
        let carried = crate::layer_multi_cmds::shift_surface(&before, 10, 0);
        assert_eq!(smart_surface(&s, object) == carried, locked, "locked: {locked}");
    }
}

/// A plain SVG is rasterised at the scale of its placement and drawn with the map divided by it: at a scale that is a
/// multiple of a sixteenth the drawn map is 1:1 and keeps its exact box, however the object's own map would round.
#[test]
fn the_box_of_a_vector_source_is_the_one_it_is_rasterised_in() {
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="160"><rect width="200" height="160" fill="#336699"/></svg>"##;
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    crate::file_cmds::place_bytes(&mut s, "box.svg", svg.to_vec(), None, &json!({"smartObject": true})).unwrap();
    for (scale, snaps) in [(0.5, false), (0.53, true)] {
        let st = s.active().unwrap();
        let LayerContent::Smart(sm) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a smart object") };
        let mut old = sm.clone();
        old.transform = photocraft_geom::Affine { m: [scale, 0.0, 0.0, scale, 20.3, 20.3] };
        old.drawn_interpolation = Some(photocraft_geom::Interpolation::Bicubic);
        old.interpolation = None;
        let mut new = old.clone();
        new.transform.m[4] += 1.0;
        let map = crate::transform_cmds::box_map(&st.doc, &old, &new, &photocraft_geom::Affine::IDENTITY, photocraft_geom::Interpolation::BicubicSmoother);
        assert_eq!(map.is_some(), snaps, "scale {scale}: {map:?}");
    }
}

/// Saving smaller contents scales the placement up, here to 1:1, where the new draw keeps the exact placement: the masks
/// stay on it, though the old placement alone would have them rounded to a whole-pixel box.
#[test]
fn saved_contents_move_the_masks_to_the_box_they_are_drawn_in() {
    let mut s = masked_on_a_whole_pixel_box();
    s.undo();
    prefer(&mut s, Pref::Bicubic);
    s.execute("edit.transform", json!({"matrix": [0.5, 0, 0, 0.5, 20.3, 20.3]})).unwrap();
    assert_vector_mask_on_the_exact_placement(&s, "before");
    let source = s.active().unwrap().doc.id;
    let id = s.execute("layer.smartObjects.editContents", json!({})).unwrap()["document"].as_u64().unwrap() as usize;
    let (width, height) = {
        let size = s.documents()[id].doc.size;
        (size.width / 2, size.height / 2)
    };
    s.execute("image.imageSize", json!({"width": width, "height": height})).unwrap();
    prefer(&mut s, Pref::BicubicSmoother);
    crate::smart_cmds::commit_child(&mut s, id).unwrap().unwrap();
    s.set_active(s.documents().iter().position(|d| d.doc.id == source).unwrap());
    assert_vector_mask_on_the_exact_placement(&s, "saved contents");
}

/// Saved contents of another size are fitted to the frame, and the object is drawn on a whole-pixel box again before and
/// after: the masks stay on the object's pixels, as the fit leaves the frame as it was and the box with it.
#[test]
fn saved_contents_of_another_size_keep_the_masks_on_a_whole_pixel_box() {
    let mut s = masked_on_a_whole_pixel_box();
    assert_masks_on_the_object(&s, "before");
    let source = s.active().unwrap().doc.id;
    let id = s.execute("layer.smartObjects.editContents", json!({})).unwrap()["document"].as_u64().unwrap() as usize;
    let (width, height) = {
        let size = s.documents()[id].doc.size;
        (size.width / 2, size.height / 2)
    };
    s.execute("image.imageSize", json!({"width": width, "height": height})).unwrap();
    crate::smart_cmds::commit_child(&mut s, id).unwrap().unwrap();
    s.set_active(s.documents().iter().position(|d| d.doc.id == source).unwrap());
    assert_masks_on_the_object(&s, "saved contents");
}
