//! #12120: the Patch tool refuses an empty area, a locked layer, a hidden layer and an Indexed Color image with the
//! reference's alert texts, changing nothing and adding no History state. Content-Aware on an empty layer keeps
//! today's behaviour, and a normal patch on a layer with pixels still runs.

use std::sync::Arc;

use super::*;

/// A 128 × 64 RGB document: a white Background, a layer "Paint" filled with a pattern, and an empty layer "Empty"
/// on top, which is active. A 20 × 20 selection at 16,22.
fn session() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 128, "height": 64, "background": "#ffffff"})).unwrap();
    let paint = LayerId(s.execute("layer.new.layer", json!({"name": "Paint"})).unwrap()["layer"].as_u64().unwrap());
    for (x, c) in [(0, "#3366cc"), (40, "#cc6633"), (80, "#33cc66")] {
        s.execute("select.rect", json!({"x": x, "y": 0, "width": 40, "height": 64})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": c})).unwrap();
    }
    let empty = LayerId(s.execute("layer.new.layer", json!({"name": "Empty"})).unwrap()["layer"].as_u64().unwrap());
    s.execute("select.rect", json!({"x": 16, "y": 22, "width": 20, "height": 20})).unwrap();
    (s, paint, empty)
}

fn patch(s: &mut Session) -> std::result::Result<Value, String> {
    s.execute("paint.patch", json!({"offset": [50, 0]})).map_err(|e| e.to_string())
}

/// The document and its History length, to show a refusal changed neither.
fn state(s: &Session) -> (Arc<Document>, usize) {
    let st = s.active().unwrap();
    (Arc::clone(&st.doc), st.history.past_len())
}

fn refused_with(s: &mut Session, text: &str) {
    let (doc, steps) = state(s);
    assert_eq!(patch(s).unwrap_err(), text);
    let (after, after_steps) = state(s);
    assert!(Arc::ptr_eq(&doc, &after), "nothing changed");
    assert_eq!(after_steps, steps, "no History state");
}

#[test]
fn an_empty_area_is_refused() {
    let (mut s, _, _) = session();
    refused_with(&mut s, super::EMPTY_AREA);
}

#[test]
fn a_locked_layer_is_refused() {
    let (mut s, paint, _) = session();
    s.execute("layer.select", json!({"layer": paint.0})).unwrap();
    s.execute("layer.setProps", json!({"layer": paint.0, "locks": {"pixels": true}})).unwrap();
    refused_with(&mut s, super::LOCKED);
}

#[test]
fn a_hidden_layer_is_refused() {
    let (mut s, paint, _) = session();
    s.execute("layer.select", json!({"layer": paint.0})).unwrap();
    s.execute("layer.setProps", json!({"layer": paint.0, "visible": false})).unwrap();
    refused_with(&mut s, crate::hidden_target::PATCH_HIDDEN);
}

#[test]
fn an_indexed_color_image_is_refused() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 128, "height": 64, "background": "#808080"})).unwrap();
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"})).unwrap();
    s.execute("select.rect", json!({"x": 16, "y": 22, "width": 20, "height": 20})).unwrap();
    refused_with(&mut s, super::INDEXED);
}

#[test]
fn a_layer_with_pixels_still_patches_and_content_aware_on_an_empty_layer_runs() {
    let (mut s, paint, _) = session();
    let steps = state(&s).1;
    s.execute("paint.patch", json!({"offset": [50, 0], "contentAware": true})).unwrap();
    assert_eq!(state(&s).1, steps + 1, "Content-Aware on the empty layer adds its state, as today");
    s.execute("layer.select", json!({"layer": paint.0})).unwrap();
    let steps = state(&s).1;
    patch(&mut s).unwrap();
    assert_eq!(state(&s).1, steps + 1, "a normal patch on pixels runs");
}

/// A mask or channel target keeps today's checks on an Indexed Color image: it is not the Indexed alert's business
/// (CodeRabbit on #16178).
#[test]
fn a_mask_target_on_an_indexed_image_does_not_get_the_indexed_alert() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 128, "height": 64, "background": "#808080"})).unwrap();
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"})).unwrap();
    s.execute("select.rect", json!({"x": 16, "y": 22, "width": 20, "height": 20})).unwrap();
    let e = s.execute("paint.patch", json!({"offset": [50, 0], "target": "mask"})).unwrap_err().to_string();
    assert_ne!(e, super::INDEXED, "{e}");
}

/// A 128 × 64 document with one transparent layer, active; `paint` draws on it before the selection is made.
fn blank(paint: impl FnOnce(&mut Session)) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 128, "height": 64, "background": "transparent"})).unwrap();
    paint(&mut s);
    s
}

/// A layer whose pixels are all opaque white through the surface default, with no tiles (as the Affinity importer
/// makes its Background) holds pixels where a patch would repair, though `content_bounds()` is empty (CodeRabbit on
/// #16178).
#[test]
fn a_layer_opaque_by_its_surface_default_is_not_an_empty_area() {
    let mut s = blank(|s| {
        s.edit("opaque default", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            *surface = photocraft_raster::Surface::with_default(surface.format(), &[1.0, 1.0, 1.0, 1.0]);
            Ok(())
        })
        .unwrap();
    });
    s.execute("select.rect", json!({"x": 16, "y": 22, "width": 20, "height": 20})).unwrap();
    let steps = state(&s).1;
    patch(&mut s).unwrap();
    assert_eq!(state(&s).1, steps + 1, "the patch ran");
}

/// Opaque pixels inside the selection's bounding box but outside the selection itself do not count: the patch only
/// changes selected pixels (CodeRabbit on #16178).
#[test]
fn opaque_pixels_in_the_bounds_but_outside_the_selection_are_an_empty_area() {
    let mut s = blank(|s| {
        s.execute("select.rect", json!({"x": 20, "y": 20, "width": 10, "height": 10})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    });
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 30, "height": 30})).unwrap();
    s.execute("select.rect", json!({"x": 18, "y": 18, "width": 14, "height": 14, "mode": "subtract"})).unwrap();
    refused_with(&mut s, super::EMPTY_AREA);
    // Destination mode moves the selection's coverage: the ring lands at x 60..90, still clear of any pixel.
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 30, "height": 30})).unwrap();
    s.execute("select.rect", json!({"x": 18, "y": 18, "width": 14, "height": 14, "mode": "subtract"})).unwrap();
    let (doc, steps) = state(&s);
    let e = s.execute("paint.patch", json!({"offset": [50, 0], "mode": "destination"})).unwrap_err().to_string();
    assert_eq!(e, super::EMPTY_AREA);
    assert!(Arc::ptr_eq(&doc, &state(&s).0) && state(&s).1 == steps, "nothing changed");
}

/// An opaque pixel the selection does cover keeps the patch allowed, in Source and in Destination mode.
#[test]
fn an_opaque_pixel_under_the_selection_keeps_the_patch_allowed() {
    // Source: the repaired area is the selection itself; the ring covers the opaque pixel at (12, 12).
    let mut s = blank(|s| {
        s.execute("select.rect", json!({"x": 12, "y": 12, "width": 1, "height": 1})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
        s.execute("select.rect", json!({"x": 10, "y": 10, "width": 30, "height": 30})).unwrap();
        s.execute("select.rect", json!({"x": 18, "y": 18, "width": 14, "height": 14, "mode": "subtract"})).unwrap();
    });
    let steps = state(&s).1;
    patch(&mut s).unwrap();
    assert_eq!(state(&s).1, steps + 1, "source mode");
    // Destination: the ring moves 50 px right, onto an opaque pixel at (62, 12).
    let mut s = blank(|s| {
        s.execute("select.rect", json!({"x": 62, "y": 12, "width": 1, "height": 1})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
        s.execute("select.rect", json!({"x": 10, "y": 10, "width": 30, "height": 30})).unwrap();
        s.execute("select.rect", json!({"x": 18, "y": 18, "width": 14, "height": 14, "mode": "subtract"})).unwrap();
    });
    let steps = state(&s).1;
    s.execute("paint.patch", json!({"offset": [50, 0], "mode": "destination"})).unwrap();
    assert_eq!(state(&s).1, steps + 1, "destination mode");
}

/// Destination mode copies the selected source into the dragged-to area, which may be transparent (#24835).
#[test]
fn destination_can_patch_transparent_pixels_from_an_opaque_selection() {
    let mut s = blank(|s| {
        s.execute("select.rect", json!({"x": 10, "y": 16, "width": 32, "height": 32})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": "#d04020"})).unwrap();
    });
    s.execute("select.rect", json!({"x": 16, "y": 22, "width": 20, "height": 20})).unwrap();
    let layer = s.active().unwrap().active_layer.unwrap();
    let source_before = s.active().unwrap().doc.layer(layer).unwrap().surface().unwrap().rgba(24, 30);
    assert!(source_before[3] > 0.0);
    assert_eq!(s.active().unwrap().doc.layer(layer).unwrap().surface().unwrap().rgba(74, 30)[3], 0.0);

    s.execute("paint.patch", json!({"offset": [50, 0], "mode": "destination"})).unwrap();

    let surface = s.active().unwrap().doc.layer(layer).unwrap().surface().unwrap();
    assert_eq!(surface.rgba(24, 30), source_before, "the selected source stays intact");
    let destination_after = surface.rgba(74, 30);
    assert!(destination_after[3] > 0.0, "the transparent destination receives donor alpha");
    assert_eq!(destination_after, source_before, "the transparent destination receives the donor color and alpha");
}

/// A red donor on the left; on the right a green area whose columns 74 and up are empty when `half`, else one with an
/// 8 x 8 hole at 72,28. The selection dragged by 50,0 covers the hole, or both sides of the green area's edge.
fn donor_beside_holed_green(half: bool) -> Session {
    let mut s = blank(|s| {
        s.edit("donor and target", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            surface.fill_rect(Rect::new(10, 16, 42, 48), &[0.8, 0.2, 0.1, 1.0]);
            surface.fill_rect(Rect::new(60, 16, 92, 48), &[0.1, 0.6, 0.2, 1.0]);
            let empty = if half { Rect::new(74, 16, 92, 48) } else { Rect::new(72, 28, 80, 36) };
            surface.fill_rect(empty, &[0.0; 4]);
            Ok(())
        })
        .unwrap();
    });
    s.execute("select.rect", json!({"x": 16, "y": 22, "width": 20, "height": 20})).unwrap();
    s
}

fn color_distance(a: [f32; 4], b: [f32; 4]) -> f32 {
    (0..3).map(|c| (a[c] - b[c]).abs()).fold(0.0, f32::max)
}

/// The patch takes the colour around it also where the target is empty: a hole in an opaque area is filled with the
/// healed texture, not with the donor's own colour (#34699).
#[test]
fn destination_fills_a_hole_in_the_colour_around_the_patch() {
    let mut s = donor_beside_holed_green(false);
    let layer = s.active().unwrap().active_layer.unwrap();
    let at = |s: &Session, x: i32, y: i32| s.active().unwrap().doc.layer(layer).unwrap().surface().unwrap().rgba(x, y);
    let (donor, around) = (at(&s, 26, 32), at(&s, 62, 32));
    assert_eq!(at(&s, 76, 32)[3], 0.0, "the target has a hole");

    s.execute("paint.patch", json!({"offset": [50, 0], "mode": "destination"})).unwrap();

    let (hole, beside) = (at(&s, 76, 32), at(&s, 70, 32));
    assert!(hole[3] > 0.99, "the hole is filled: {hole:?}");
    assert!(color_distance(hole, around) < color_distance(hole, donor), "in the colour around the patch: {hole:?}");
    assert!(color_distance(hole, beside) < 0.02, "without a seam at the hole's edge: {hole:?} beside {beside:?}");
}

/// A patch over the edge of an opaque area covers both sides of the edge in one colour (#34699): the empty side takes
/// the donor's coverage and does not darken towards the empty surroundings.
#[test]
fn destination_over_the_edge_of_an_opaque_area_has_no_seam() {
    let mut s = donor_beside_holed_green(true);
    let layer = s.active().unwrap().active_layer.unwrap();
    let at = |s: &Session, x: i32, y: i32| s.active().unwrap().doc.layer(layer).unwrap().surface().unwrap().rgba(x, y);
    let around = at(&s, 62, 32);

    s.execute("paint.patch", json!({"offset": [50, 0], "mode": "destination"})).unwrap();

    for x in [70, 73, 74, 80, 85] {
        let healed = at(&s, x, 32);
        assert!(healed[3] > 0.99, "x {x}: the donor's coverage: {healed:?}");
        assert!(color_distance(healed, around) < 0.02, "x {x}: the colour around the patch: {healed:?}");
    }
    assert_eq!(at(&s, 88, 32)[3], 0.0, "outside the patch stays empty");
}

/// Only what the patch touches decides its colour: with empty pixels all around it, the donor lands as it is, also
/// when something lies a pixel further away.
#[test]
fn destination_on_empty_pixels_ignores_what_it_does_not_touch() {
    let mut s = blank(|s| {
        s.edit("donor and a line", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            surface.fill_rect(Rect::new(10, 16, 42, 48), &[0.8, 0.2, 0.1, 1.0]);
            surface.fill_rect(Rect::new(87, 16, 88, 48), &[0.1, 0.6, 0.2, 1.0]);
            Ok(())
        })
        .unwrap();
    });
    s.execute("select.rect", json!({"x": 16, "y": 22, "width": 20, "height": 20})).unwrap();
    let layer = s.active().unwrap().active_layer.unwrap();
    let at = |s: &Session, x: i32, y: i32| s.active().unwrap().doc.layer(layer).unwrap().surface().unwrap().rgba(x, y);
    let donor = at(&s, 26, 32);

    s.execute("paint.patch", json!({"offset": [50, 0], "mode": "destination"})).unwrap();

    for x in [66, 76, 85] {
        assert_eq!(at(&s, x, 32), donor, "x {x}");
    }
}

/// Faint pixels beside the patch, as a soft brush stroke's fringe, don't take the donor's coverage away where the target
/// is empty.
#[test]
fn destination_on_empty_pixels_beside_faint_ones_keeps_the_donor_coverage() {
    let mut s = blank(|s| {
        s.edit("donor and a faint line", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            surface.fill_rect(Rect::new(10, 16, 42, 48), &[0.8, 0.2, 0.1, 1.0]);
            surface.fill_rect(Rect::new(86, 16, 87, 48), &[0.1, 0.6, 0.2, 0.02]);
            Ok(())
        })
        .unwrap();
    });
    s.execute("select.rect", json!({"x": 16, "y": 22, "width": 20, "height": 20})).unwrap();
    let layer = s.active().unwrap().active_layer.unwrap();
    let at = |s: &Session, x: i32, y: i32| s.active().unwrap().doc.layer(layer).unwrap().surface().unwrap().rgba(x, y);
    let (donor, faint) = (at(&s, 26, 32), at(&s, 86, 32));
    assert!(faint[3] > 0.0 && faint[3] < 0.1, "a faint pixel touches the patch: {faint:?}");

    s.execute("paint.patch", json!({"offset": [50, 0], "mode": "destination"})).unwrap();

    for x in [66, 76, 85] {
        assert_eq!(at(&s, x, 32)[3], donor[3], "x {x}");
    }
    assert_eq!(at(&s, 86, 32), faint, "outside the patch nothing changes");
}

/// A hole the patch covers whole takes the donor's coverage too when all the pixels around it are faint.
#[test]
fn destination_fills_a_hole_among_faint_pixels_with_the_donor_coverage() {
    let mut s = blank(|s| {
        s.edit("donor and a faint area with a hole", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            surface.fill_rect(Rect::new(10, 16, 42, 48), &[0.8, 0.2, 0.1, 1.0]);
            surface.fill_rect(Rect::new(60, 16, 92, 48), &[0.1, 0.6, 0.2, 0.02]);
            surface.fill_rect(Rect::new(72, 28, 80, 36), &[0.0; 4]);
            Ok(())
        })
        .unwrap();
    });
    s.execute("select.rect", json!({"x": 16, "y": 22, "width": 20, "height": 20})).unwrap();
    let layer = s.active().unwrap().active_layer.unwrap();
    let at = |s: &Session, x: i32, y: i32| s.active().unwrap().doc.layer(layer).unwrap().surface().unwrap().rgba(x, y);
    let donor = at(&s, 26, 32);
    assert_eq!(at(&s, 76, 32)[3], 0.0, "the target has a hole");

    s.execute("paint.patch", json!({"offset": [50, 0], "mode": "destination"})).unwrap();

    for (x, y) in [(72, 28), (76, 32), (79, 35)] {
        assert_eq!(at(&s, x, y)[3], donor[3], "{x},{y}");
    }
}

/// An opaque Destination remains accepted when the selected donor is transparent, as on Main.
#[test]
fn destination_with_transparent_source_keeps_the_opaque_target_control() {
    let mut s = blank(|s| {
        s.execute("select.rect", json!({"x": 66, "y": 22, "width": 20, "height": 20})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": "#d04020"})).unwrap();
    });
    s.execute("select.rect", json!({"x": 16, "y": 22, "width": 20, "height": 20})).unwrap();
    let layer = s.active().unwrap().active_layer.unwrap();
    let surface = s.active().unwrap().doc.layer(layer).unwrap().surface().unwrap();
    assert_eq!(surface.rgba(24, 30)[3], 0.0);
    let target_before = surface.rgba(74, 30);
    assert!(target_before[3] > 0.0);
    let steps = state(&s).1;

    s.execute("paint.patch", json!({"offset": [50, 0], "mode": "destination"})).unwrap();

    assert_eq!(state(&s).1, steps + 1, "the formerly accepted destination remains accepted");
    assert_eq!(
        s.active().unwrap().doc.layer(layer).unwrap().surface().unwrap().rgba(74, 30),
        target_before,
        "source-over with a transparent donor preserves the opaque target"
    );
}

/// A translucent Destination retains the pre-existing solved alpha instead of taking the donor alpha.
#[test]
fn destination_keeps_solver_alpha_on_a_translucent_target() {
    let mut s = blank(|s| {
        s.edit("translucent destination", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            let pixel = photocraft_raster::from_rgba(&surface.format(), [0.4, 0.2, 0.1, 0.5]);
            surface.fill_rect(Rect::new(60, 16, 92, 48), &pixel);
            Ok(())
        })
        .unwrap();
        s.execute("select.rect", json!({"x": 10, "y": 16, "width": 32, "height": 32})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": "#d04020"})).unwrap();
    });
    s.execute("select.rect", json!({"x": 16, "y": 22, "width": 20, "height": 20})).unwrap();
    let layer = s.active().unwrap().active_layer.unwrap();
    let target_alpha = s.active().unwrap().doc.layer(layer).unwrap().surface().unwrap().rgba(74, 30)[3];
    assert!((0.0..1.0).contains(&target_alpha), "the stored target alpha is quantized but translucent: {target_alpha}");

    s.execute("paint.patch", json!({"offset": [50, 0], "mode": "destination"})).unwrap();

    let actual_alpha = s.active().unwrap().doc.layer(layer).unwrap().surface().unwrap().rgba(74, 30)[3];
    let composited_alpha = target_alpha + target_alpha * (1.0 - target_alpha);
    let quantized_alpha = (composited_alpha * 255.0).round() / 255.0;
    assert_eq!(actual_alpha, quantized_alpha, "nontransparent targets keep the solver's existing alpha and source-over composition");
}

/// The verdict of [`super::changes_a_pixel`] over the whole selection, read `band_rows` rows at a time.
fn changes(s: &Session, shift: (i32, i32), band_rows: i32) -> bool {
    let st = s.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    let surf = layer.surface().unwrap();
    let sel = st.doc.selection.as_ref().unwrap();
    let a = photocraft_paint::retouch::alpha_index(&surf.format()).unwrap();
    let repaired = super::selection_area(sel, st.doc.bounds()).translate(shift.0, shift.1).intersect(&st.doc.bounds());
    super::changes_a_pixel(surf, sel, repaired, shift, a, band_rows)
}

/// A 40 x 600 document with one transparent layer: an opaque pixel at each of `opaque`, then rows 10..590 selected
/// minus the rows `unselected` (all columns).
fn tall(opaque: &[(i32, i32)], unselected: Option<(i32, i32)>) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 600, "background": "transparent"})).unwrap();
    for &(x, y) in opaque {
        s.execute("select.rect", json!({"x": x, "y": y, "width": 1, "height": 1})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    }
    s.execute("select.rect", json!({"x": 0, "y": 10, "width": 40, "height": 580})).unwrap();
    if let Some((y0, y1)) = unselected {
        s.execute("select.rect", json!({"x": 0, "y": y0, "width": 40, "height": y1 - y0, "mode": "subtract"})).unwrap();
    }
    s
}

/// The banded scan answers as one read of the whole area does, on a layer taller than a band: a pixel only in the
/// last band, only in the first, none, and an opaque pixel the selection does not cover. (A memory bound is not
/// something a test can assert; this pins the verdicts the banding must keep.)
#[test]
fn the_banded_empty_check_gives_the_verdict_of_one_read_of_the_whole_area() {
    for (what, opaque, unselected, want) in [
        ("only in the last band", vec![(5, 589)], None, true),
        ("only in the first band", vec![(5, 10)], None, true),
        ("none", vec![], None, false),
        ("only outside the selection", vec![(5, 300)], Some((200, 400)), false),
        ("one outside, one inside", vec![(5, 300), (7, 550)], Some((200, 400)), true),
    ] {
        let s = tall(&opaque, unselected);
        for shift in [(0, 0), (0, -3)] {
            let whole = changes(&s, shift, 10_000);
            for band in [1, 7, 64, 128, 579, 580, 581] {
                assert_eq!(changes(&s, shift, band), whole, "{what}, shift {shift:?}, band {band}");
            }
            if shift == (0, 0) {
                assert_eq!(whole, want, "{what}");
            }
        }
    }
}
