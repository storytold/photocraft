use super::*;

/// 80×60 document, a new layer with a patterned 50×30 block at (10, 10).
fn session(depth: u64) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 60, "depth": depth})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        let l = doc.layer_mut(active.unwrap()).unwrap();
        let surf = l.surface_mut().unwrap();
        for y in 10..40 {
            for x in 10..60 {
                let v = ((x / 3 + y / 3) % 2) as f32;
                surf.write_pixel(x, y, &[v, 1.0 - v, (x as f32) / 80.0, 1.0]);
            }
        }
        Ok(())
    })
    .unwrap();
    s
}

fn active_surface(s: &Session) -> Surface {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().clone()
}

fn worst(a: &Surface, b: &Surface, r: Rect) -> f32 {
    a.read_region(r).iter().zip(b.read_region(r)).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max)
}

fn smart(s: &Session) -> photocraft_doc::SmartObject {
    let st = s.active().unwrap();
    match &st.doc.layer(st.active_layer.unwrap()).unwrap().content {
        LayerContent::Smart(sm) => sm.clone(),
        _ => panic!("not smart"),
    }
}

#[test]
fn liquify_identity_stroke_displacement_reconstruct_and_undo() {
    for depth in [8u64, 16, 32] {
        let mut s = session(depth);
        let before = active_surface(&s);
        let r = s.execute(LIQUIFY, json!({})).unwrap();
        assert_eq!(r["changed"], false);
        let r = s.execute(LIQUIFY, json!({"strokes": [{"tool": "forwardWarp", "size": 30, "pressure": 0, "points": [[30, 25], [45, 25]]}]})).unwrap();
        assert_eq!(r["changed"], false, "zero pressure is a no-op");
        let hist = s.active().unwrap().history.past_len();
        let stroke = json!({"tool": "forwardWarp", "size": 30, "points": [[30, 25], [42, 25]]});
        let r = s.execute(LIQUIFY, json!({"strokes": [stroke]})).unwrap();
        assert_eq!(r["changed"], true);
        assert!(r["maxDisplacement"].as_f64().unwrap() > 4.0);
        assert_eq!(s.active().unwrap().history.past_len(), hist + 1, "one history step");
        let after = active_surface(&s);
        // The pattern moved right: the output at (42, 25) shows what was a few px to the left.
        let d = (0..12).map(|k| worst_px(&after.pixel(42, 25), &before.pixel(42 - k, 25))).enumerate().min_by(|a, b| a.1.total_cmp(&b.1)).unwrap().0;
        assert!(d >= 3, "{depth}: displaced by {d}");
        assert_ne!(after, before);
        // Reconstruct All in the same stroke list restores the original.
        let mut s2 = session(depth);
        s2.execute(LIQUIFY, json!({"strokes": [stroke, {"tool": "reconstructAll", "amount": 100}]})).unwrap();
        assert!(worst(&active_surface(&s2), &before, Rect::new(0, 0, 80, 60)) <= 1.0 / 255.0);
        s.undo();
        assert_eq!(active_surface(&s), before);
        assert!(s.execute(LIQUIFY, json!({"strokes": [{"tool": "melt", "points": [[1, 1]]}]})).is_err());
        assert!(s.execute(LIQUIFY, json!({"strokes": [{"points": [[1]]}]})).is_err());
        assert!(s.execute(LIQUIFY, json!({"strokes": [], "meshSize": 0})).is_err());
    }
}

fn worst_px(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max)
}

#[test]
fn liquify_respects_the_selection() {
    let mut s = session(8);
    let before = active_surface(&s);
    s.execute("select.all", json!({})).ok();
    s.edit("sel", |doc, _| {
        let mut sel = Surface::new(PixelFormat::GRAY8);
        sel.fill_rect(Rect::new(0, 0, 35, 60), &[1.0]);
        doc.selection = Some(sel);
        Ok(())
    })
    .unwrap();
    s.execute(LIQUIFY, json!({"strokes": [{"tool": "bloat", "size": 60, "points": [[35, 25], [35, 25], [35, 25], [35, 25]]}]})).unwrap();
    let after = active_surface(&s);
    assert_eq!(after.read_region(Rect::new(36, 0, 80, 60)), before.read_region(Rect::new(36, 0, 80, 60)), "unselected pixels stay");
    assert_ne!(after.read_region(Rect::new(10, 10, 35, 40)), before.read_region(Rect::new(10, 10, 35, 40)));
}

#[test]
fn liquify_elapsed_time_is_wasm_safe() {
    let mut s = session(8);
    let r = s.execute(LIQUIFY, json!({"strokes": [{"tool": "forwardWarp", "size": 30, "points": [[30, 25], [42, 25]]}]})).unwrap();
    assert_eq!(r["changed"], true);
    let ms = r["ms"].as_f64().unwrap();
    assert!(ms.is_finite() && ms >= 0.0);
    #[cfg(target_arch = "wasm32")]
    assert_eq!(ms, 0.0, "the web build uses the wasm-safe stopwatch fallback");
}

#[test]
fn puppet_identity_translation_and_undo() {
    for depth in [8u64, 16, 32] {
        let mut s = session(depth);
        let before = active_surface(&s);
        assert_eq!(s.execute(PUPPET, json!({})).unwrap()["changed"], false);
        assert_eq!(s.execute(PUPPET, json!({"pins": [{"src": [20, 20], "dst": [20, 20]}]})).unwrap()["changed"], false);
        s.execute(PUPPET, json!({"pins": [{"src": [30, 25], "dst": [36, 29]}], "mode": "rigid", "interpolation": "bilinear"})).unwrap();
        let after = active_surface(&s);
        assert_eq!(after.content_bounds(), Rect::new(16, 14, 66, 44), "{depth}");
        assert!(
            worst(&after.convert(before.format()), &photocraft_algo::resample::translate_surface(&before, 6, 4), Rect::new(16, 14, 66, 44)) <= 1.0 / 255.0,
            "{depth}"
        );
        s.undo();
        assert_eq!(active_surface(&s), before);
        assert!(s.execute(PUPPET, json!({"pins": [{"src": [1, 1]}]})).is_err());
        assert!(s.execute(PUPPET, json!({"pins": [], "mode": "wobbly"})).is_err());
        assert!(s.execute(PUPPET, json!({"pins": [], "density": "lots"})).is_err());
    }
}

fn mask_at(s: &Session, x: i32, y: i32) -> f32 {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap().surface.sample_channel(x, y, 0)
}

/// [`session`] with a reveal-all mask that hides the stripes `stripes` (x ranges, y 10..40).
fn masked_session(depth: u64, stripes: &[(i32, i32)]) -> Session {
    let mut s = session(depth);
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.edit("mask", |doc, active| {
        let m = doc.layer_mut(active.unwrap()).unwrap().mask.as_mut().unwrap();
        for &(x0, x1) in stripes {
            m.surface.fill_rect(Rect::new(x0, 10, x1, 40), &[0.0]);
        }
        Ok(())
    })
    .unwrap();
    s
}

#[test]
fn puppet_moves_a_linked_mask_with_the_pixels() {
    // #4910: Puppet Warp warped only the pixels and left a linked mask behind. A one-pin rigid
    // warp moves the block by (6, 4); the stripe the mask hides (x 20..24) must move with it.
    for depth in [8u64, 16, 32] {
        let mut s = masked_session(depth, &[(20, 24)]);
        let before = s.active().unwrap().doc.clone();
        s.execute(PUPPET, json!({"pins": [{"src": [30, 25], "dst": [36, 29]}], "mode": "rigid", "interpolation": "bilinear"})).unwrap();
        for y in [16, 30, 42] {
            assert!(mask_at(&s, 27, y) < 0.01, "{depth}: the stripe moved to x 26..30 (y {y})");
            assert!(mask_at(&s, 21, y) > 0.99, "{depth}: and left x 20..24 (y {y})");
        }
        assert!(mask_at(&s, 27, 12) > 0.99, "{depth}: and down by 4");
        // Pixels and mask still line up: the same layer pixel is hidden as before the warp.
        let was = before.layer(s.active().unwrap().active_layer.unwrap()).unwrap().surface().unwrap().pixel(21, 26);
        assert!(worst_px(&active_surface(&s).pixel(27, 30), &was) <= 1.0 / 255.0, "{depth}");
        s.undo();
        assert!(mask_at(&s, 21, 30) < 0.01 && mask_at(&s, 27, 30) > 0.99, "{depth}: undo puts the mask back");
    }
}

#[test]
fn puppet_leaves_an_unlinked_mask_in_place() {
    let mut s = masked_session(8, &[(20, 24)]);
    s.execute("layer.layerMask.linked", json!({"linked": false})).unwrap();
    s.execute(PUPPET, json!({"pins": [{"src": [30, 25], "dst": [36, 29]}], "mode": "rigid"})).unwrap();
    assert!(mask_at(&s, 21, 30) < 0.01 && mask_at(&s, 27, 30) > 0.99);
    assert_eq!(active_surface(&s).content_bounds(), Rect::new(16, 14, 66, 44), "the pixels still moved");
}

#[test]
fn puppet_with_a_selection_moves_only_the_selected_part_of_a_linked_mask() {
    // The selection lifts the block's left part (x 10..30): the stripe hidden there moves with
    // it, the one outside (x 40..44) stays over its pixels.
    let mut s = masked_session(8, &[(20, 24), (40, 44)]);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 30, "height": 60})).unwrap();
    s.execute(PUPPET, json!({"pins": [{"src": [20, 25], "dst": [26, 29]}], "mode": "rigid"})).unwrap();
    assert!(mask_at(&s, 27, 30) < 0.01 && mask_at(&s, 21, 30) > 0.99, "the selected stripe moved");
    assert!(mask_at(&s, 41, 30) < 0.01 && mask_at(&s, 45, 30) > 0.99, "the other stayed");
    assert_eq!(active_surface(&s).pixel(41, 30)[3], 1.0, "over its pixels");
}

#[test]
fn puppet_with_an_expansion_that_empties_the_mesh_keeps_the_layer() {
    // #951: a pinned warp over an empty mesh panicked in the solver; it must not erase the layer
    // either (the rasterizer keeps only pixels inside the mesh).
    let mut s = session(8);
    let before = active_surface(&s);
    s.execute(PUPPET, json!({"pins": [{"src": [30, 25], "dst": [36, 29]}], "expansion": -200})).unwrap();
    assert_eq!(active_surface(&s).read_region(Rect::new(0, 0, 80, 60)), before.read_region(Rect::new(0, 0, 80, 60)));
}

#[test]
fn puppet_refuses_pins_that_stretch_the_content_too_far() {
    // #1019: a pin dragged to (2^20, 2^20) stretched the mesh over ~17.6 million tiles, and the
    // renderer allocated bookkeeping for every one before drawing anything.
    let far = json!({"pins": [{"src": [20, 20], "dst": [20, 20]}, {"src": [50, 30], "dst": [1048576, 1048576]}]});
    let full = Rect::new(0, 0, 80, 60);
    for (depth, selected) in [(8u64, false), (16, true)] {
        let mut s = session(depth);
        if selected {
            s.execute("select.rect", json!({"x": 10, "y": 10, "width": 30, "height": 30})).unwrap();
        }
        let (before, past) = (active_surface(&s), s.active().unwrap().history.past_len());
        let err = s.execute(PUPPET, far.clone()).unwrap_err();
        assert!(err.to_string().contains("too far"), "{depth} {selected}: {err}");
        assert_eq!(active_surface(&s).read_region(full), before.read_region(full), "{depth} {selected}: layer unchanged");
        assert_eq!(s.active().unwrap().history.past_len(), past, "{depth} {selected}: no history step");
    }
    // Controls: a rigid move still moves the content, and a pin 4000 px out (well inside the
    // budget) still warps.
    let mut s = session(8);
    s.execute(PUPPET, json!({"pins": [{"src": [20, 20], "dst": [30, 25]}, {"src": [50, 30], "dst": [60, 35]}], "mode": "rigid"})).unwrap();
    assert_eq!(active_surface(&s).content_bounds(), Rect::new(20, 15, 70, 45));
    let mut s = session(32);
    s.execute(PUPPET, json!({"pins": [{"src": [20, 20], "dst": [20, 20]}, {"src": [50, 30], "dst": [4050, 4030]}]})).unwrap();
    assert!(active_surface(&s).content_bounds().x1 > 1000);
    // A smart object stores the filter; a warp too far to render leaves its pixels as they were.
    let mut s = session(8);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let before = active_surface(&s);
    s.execute(PUPPET_SMART, far).unwrap();
    assert_eq!(smart(&s).smart_filters.len(), 1);
    assert_eq!(active_surface(&s), before);
}

#[test]
fn puppet_two_pins_bend_the_block() {
    let mut s = session(8);
    // Hold the left end, lift the right end: the right side rises, the left stays.
    s.execute(PUPPET, json!({"pins": [{"src": [15, 25], "dst": [15, 25]}, {"src": [55, 25], "dst": [55, 10]}], "mode": "normal", "density": "more"})).unwrap();
    let after = active_surface(&s);
    assert!(after.pixel(12, 25)[3] > 0.5, "the held end stays");
    assert!(after.content_bounds().y0 < 6, "{:?}", after.content_bounds());
}

#[test]
fn puppet_mesh_follows_the_outline_so_separate_shapes_move_separately() {
    // #3105: the mesh was every grid cell touching opaque pixels, so two bars 24 px apart (more
    // than a mesh cell at Fewer Points) shared cells and a pin on one dragged the other along.
    // The mesh now follows the outline grown by the expansion: two meshes, and the unpinned one
    // stays put.
    for depth in [8u64, 16, 32] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 260, "height": 140, "depth": depth})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        s.edit("paint", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for (y0, y1) in [(20, 60), (84, 120)] {
                for y in y0..y1 {
                    for x in 10..250 {
                        let v = ((x / 4 + y / 4) % 2) as f32;
                        surf.write_pixel(x, y, &[v, 1.0 - v, (y as f32) / 140.0, 1.0]);
                    }
                }
            }
            Ok(())
        })
        .unwrap();
        let before = active_surface(&s);
        s.execute(PUPPET, json!({"pins": [{"src": [130, 40], "dst": [130, 30]}], "density": "fewer", "expansion": 2, "interpolation": "bilinear"})).unwrap();
        let after = active_surface(&s).convert(before.format());
        let lower = Rect::new(0, 70, 260, 140);
        let still = worst(&after, &before, lower);
        assert!(still <= 1.0 / 255.0, "{depth}: the unpinned bar stays ({still})");
        assert!(
            worst(&after, &photocraft_algo::resample::translate_surface(&before, 0, -10), Rect::new(0, 0, 260, 60)) <= 1.0 / 255.0,
            "{depth}: the pinned bar moves"
        );
    }
}

#[test]
fn perspective_identity_known_homography_and_mask() {
    for depth in [8u64, 16, 32] {
        let mut s = session(depth);
        let before = active_surface(&s);
        let q = [[10.0, 10.0], [60.0, 10.0], [60.0, 40.0], [10.0, 40.0]];
        let r = s.execute(PERSPECTIVE, json!({"planes": [{"src": q, "dst": q}]})).unwrap();
        assert_eq!(r["changed"], false);
        // Shift the whole quad by (5, 3): a pure translation of the layer.
        let d = q.map(|p| [p[0] + 5.0, p[1] + 3.0]);
        s.execute(PERSPECTIVE, json!({"planes": [{"src": q, "dst": d}], "interpolation": "bilinear"})).unwrap();
        let after = active_surface(&s);
        assert_eq!(after.content_bounds(), Rect::new(15, 13, 65, 43));
        assert!(
            worst(&after.convert(before.format()), &photocraft_algo::resample::translate_surface(&before, 5, 3), Rect::new(15, 13, 65, 43)) <= 1.0 / 255.0,
            "{depth}"
        );
        s.undo();
        assert_eq!(active_surface(&s), before);
    }
    // A keystone: corners land where asked.
    let mut s = session(8);
    let q = [[10.0, 10.0], [60.0, 10.0], [60.0, 40.0], [10.0, 40.0]];
    let d = [[20.0, 10.0], [50.0, 10.0], [70.0, 50.0], [0.0, 50.0]];
    s.execute("layer.layerMask.revealAll", json!({})).ok();
    s.execute(PERSPECTIVE, json!({"planes": [{"src": q, "dst": d}]})).unwrap();
    let after = active_surface(&s);
    let b = after.content_bounds();
    assert!(b.x0 <= 1 && b.x1 >= 69 && b.y1 >= 49 && b.y0 >= 9, "{b:?}");
    assert!(after.pixel(15, 12)[3] < 0.1, "the top narrowed");
    assert!(s.execute(PERSPECTIVE, json!({})).is_err());
    assert!(s.execute(PERSPECTIVE, json!({"planes": [{"src": [[0, 0], [0, 0], [0, 0], [0, 0]], "dst": [[0, 0], [0, 0], [0, 0], [0, 0]]}]})).is_err());
    assert!(s.execute(PERSPECTIVE, json!({"planes": [{"src": q, "dst": d}], "straighten": "sideways"})).is_err());
}

#[test]
fn perspective_warps_the_whole_layer_and_its_mask_whatever_the_selection() {
    // #25055: the preview shows the whole layer warped, and the reference application ignores the
    // selection on a pixel layer and keeps it, so a selection changes nothing in the result. The
    // linked mask hides a stripe inside the selection (x 12..16) and one outside it (x 40..44).
    let warp = |selected: bool| {
        let mut s = session(8);
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        s.edit("mask", |doc, active| {
            let m = doc.layer_mut(active.unwrap()).unwrap().mask.as_mut().unwrap();
            m.surface.fill_rect(Rect::new(12, 10, 16, 40), &[0.0]);
            m.surface.fill_rect(Rect::new(40, 10, 44, 40), &[0.0]);
            Ok(())
        })
        .unwrap();
        if selected {
            s.execute("select.rect", json!({"x": 0, "y": 0, "width": 30, "height": 60})).unwrap();
        }
        let q = [[0.0, 0.0], [30.0, 0.0], [30.0, 60.0], [0.0, 60.0]];
        let d = q.map(|p| [p[0] + 4.0, p[1]]);
        s.execute(PERSPECTIVE, json!({"planes": [{"src": q, "dst": d}], "interpolation": "bilinear"})).unwrap();
        let st = s.active().unwrap();
        let mask = st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap().surface.clone();
        (active_surface(&s), mask, st.doc.selection.is_some())
    };
    let (pixels, mask, kept) = warp(true);
    let (whole_pixels, whole_mask, _) = warp(false);
    assert!(kept, "the selection stays");
    let all = Rect::new(-10, -10, 100, 70);
    assert_eq!(pixels.read_region(all), whole_pixels.read_region(all), "the pixels outside the selection warp too");
    assert_eq!(mask.read_region(all), whole_mask.read_region(all), "the whole linked mask warps");
    assert!(mask.sample_channel(47, 25, 0) < 0.01 && mask.sample_channel(43, 25, 0) > 0.99, "the unselected stripe moved");
}

#[test]
fn perspective_warp_is_unavailable_on_a_smart_object_with_a_selection() {
    // #25055: the reference application greys Perspective Warp on a smart object while there is a
    // selection, rather than warping only the selected part.
    let q = [[10.0, 10.0], [60.0, 10.0], [60.0, 40.0], [10.0, 40.0]];
    let planes = json!([{"src": q, "dst": [[12.0, 10.0], [58.0, 10.0], [60.0, 40.0], [10.0, 40.0]]}]);
    let mut s = session(8);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 30, "height": 60})).unwrap();
    assert!(s.is_enabled(PERSPECTIVE), "a pixel layer warps whatever the selection");
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 30, "height": 60})).unwrap();
    let layer = s.active().unwrap().active_layer.unwrap();
    assert!(!s.is_enabled(PERSPECTIVE) && !s.is_enabled(PERSPECTIVE_SMART));
    let steps = s.active().unwrap().history.past_len();
    for (cmd, p) in [
        (PERSPECTIVE, json!({"planes": planes, "layer": layer.0})),
        (PERSPECTIVE_SMART, json!({"planes": planes})),
        (PERSPECTIVE_SMART, json!({"planes": planes, "layer": layer.0})),
    ] {
        assert!(s.execute(cmd, p.clone()).is_err(), "{cmd} {p}");
    }
    assert!(smart(&s).smart_filters.is_empty());
    assert_eq!(s.active().unwrap().history.past_len(), steps, "no history step");
    s.execute("select.deselect", json!({})).unwrap();
    assert!(s.is_enabled(PERSPECTIVE) && s.is_enabled(PERSPECTIVE_SMART));
    s.execute(PERSPECTIVE_SMART, json!({"planes": planes})).unwrap();
    assert_eq!(smart(&s).smart_filters.len(), 1);
}

#[test]
fn smart_objects_store_distortions_as_smart_filters_losslessly() {
    for depth in [8u64, 16, 32] {
        let mut s = session(depth);
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        let original = active_surface(&s);
        assert!(s.is_enabled(PUPPET_SMART) && s.is_enabled(PERSPECTIVE_SMART));
        s.execute(LIQUIFY, json!({"strokes": [{"tool": "twirlCw", "size": 40, "points": [[35, 25], [35, 25], [35, 25]]}]})).unwrap();
        let liq = active_surface(&s);
        assert_ne!(liq, original);
        s.execute(PUPPET_SMART, json!({"pins": [{"src": [30, 25], "dst": [34, 25]}], "mode": "rigid"})).unwrap();
        let q = [[10.0, 10.0], [60.0, 10.0], [60.0, 40.0], [10.0, 40.0]];
        s.execute(PERSPECTIVE_SMART, json!({"planes": [{"src": q, "dst": [[12.0, 10.0], [58.0, 10.0], [60.0, 40.0], [10.0, 40.0]]}]})).unwrap();
        let sm = smart(&s);
        let ids: Vec<&str> = sm.smart_filters.iter().map(|f| f.command.as_str()).collect();
        assert_eq!(ids, [LIQUIFY, PUPPET_SMART, PERSPECTIVE_SMART]);
        // Deleting the top two filters re-renders exactly the liquified state; deleting all
        // gives back the original pixels (nothing accumulated).
        s.execute("layer.smartFilter.delete", json!({})).unwrap();
        s.execute("layer.smartFilter.delete", json!({})).unwrap();
        assert_eq!(active_surface(&s), liq, "{depth}");
        s.execute("layer.smartFilter.delete", json!({})).unwrap();
        assert_eq!(active_surface(&s), original, "{depth}");
        s.undo();
        assert_eq!(active_surface(&s), liq);
    }
}

#[test]
fn enabled_states() {
    let mut s = session(8);
    assert!(s.is_enabled(LIQUIFY) && s.is_enabled(PUPPET) && s.is_enabled(PERSPECTIVE));
    assert!(!s.is_enabled(PUPPET_SMART) && !s.is_enabled(PERSPECTIVE_SMART));
    s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    assert!(!s.is_enabled(PUPPET) && !s.is_enabled(PERSPECTIVE));
    let mut empty = crate::session();
    assert!(!empty.is_enabled(LIQUIFY));
    assert!(empty.execute(PUPPET, json!({"pins": []})).is_err());
}

/// #29665: Puppet Warp is refused on a hidden layer for a script or agent as in the menu; an open session's commit,
/// which names its layer, still runs.
#[test]
fn puppet_warp_refuses_a_hidden_active_layer_unless_the_call_names_it() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        let layer = doc.layer_mut(active.unwrap()).unwrap();
        layer.surface_mut().unwrap().fill_rect(Rect::new(4, 4, 16, 12), &[1.0, 0.0, 0.0, 1.0]);
        layer.visible = false;
        Ok(())
    })
    .unwrap();
    let st = s.active().unwrap();
    let (before, steps, id) = (st.doc.clone(), st.history.past_len(), st.active_layer.unwrap());
    let mut params = json!({"pins": [{"src": [8, 8], "dst": [11, 10]}], "mode": "rigid"});
    let err = s.execute(PUPPET, params.clone()).unwrap_err();
    assert!(err.to_string().contains("hidden"), "{err}");
    let st = s.active().unwrap();
    assert!(Arc::ptr_eq(&before, &st.doc) && st.history.past_len() == steps, "nothing changed");
    params["layer"] = json!(id.0);
    assert_eq!(s.execute(PUPPET, params).unwrap()["changed"], true);
}

#[test]
fn background_layer_is_floated_by_geometric_warps() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "depth": 8})).unwrap();
    s.execute(PUPPET, json!({"pins": [{"src": [20, 15], "dst": [25, 15]}], "mode": "rigid"})).unwrap();
    let st = s.active().unwrap();
    let l = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert_eq!(l.name, "Layer 0");
    assert!(l.surface().unwrap().format().alpha);
    assert!(l.surface().unwrap().pixel(2, 15)[3] < 0.01, "exposed area is transparent");
}

#[test]
fn liquify_with_a_far_off_stroke_point_returns() {
    // #937: the issue's request walked ~3.3e14 dab steps along a segment to (1e15, 0).
    for depth in [8u64, 16, 32] {
        let mut s = session(depth);
        let r = s.execute(LIQUIFY, json!({"strokes": [{"tool": "forwardWarp", "size": 30, "points": [[0, 0], [1e15, 0]]}]})).unwrap();
        assert_eq!(r["changed"], true, "{depth}: the start of the stroke is on the canvas");
        let mut s = session(depth);
        let before = active_surface(&s);
        s.execute(LIQUIFY, json!({"strokes": [{"tool": "bloat", "size": 30, "points": [[5000, 5000], [1e15, 1e15]]}]})).unwrap();
        assert_eq!(active_surface(&s).read_region(Rect::new(0, 0, 80, 60)), before.read_region(Rect::new(0, 0, 80, 60)), "{depth}: off-canvas only");
    }
}

/// The three distortions on the active smart object, each with a visible change.
fn smart_distortions() -> [(&'static str, Value); 3] {
    let q = [[10.0, 10.0], [60.0, 10.0], [60.0, 40.0], [10.0, 40.0]];
    [
        (LIQUIFY, json!({"strokes": [{"tool": "twirlCw", "size": 40, "points": [[35, 25], [35, 25], [35, 25]]}]})),
        (PUPPET_SMART, json!({"pins": [{"src": [30, 25], "dst": [34, 25]}], "mode": "rigid"})),
        (PERSPECTIVE_SMART, json!({"planes": [{"src": q, "dst": [[12.0, 10.0], [58.0, 10.0], [60.0, 40.0], [10.0, 40.0]]}]})),
    ]
}

#[test]
fn locked_smart_objects_refuse_distortions() {
    // As filters do: a pixel or full lock (the layer's own or its group's) refuses the smart
    // filter, leaving the layer and the history as they were.
    for lock in [json!({"all": true}), json!({"pixels": true})] {
        for on_group in [false, true] {
            for (cmd, p) in smart_distortions() {
                let mut s = session(8);
                s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
                let layer = s.active().unwrap().active_layer.unwrap();
                if on_group {
                    s.execute("layer.new.groupFromLayers", json!({})).unwrap();
                }
                s.execute("layer.lockLayers", lock.clone()).unwrap();
                s.execute("layer.select", json!({"layer": layer.0})).unwrap();
                let locks = s.active().unwrap().doc.effective_locks(layer);
                assert!(locks.all || locks.pixels, "the lock reaches the smart object ({lock}, group: {on_group})");
                let steps = s.active().unwrap().history.past_len();
                let before = s.active().unwrap().doc.layer(layer).unwrap().clone();
                let r = s.execute(cmd, p);
                assert!(r.is_err(), "{cmd} edited a smart object locked with {lock} (group: {on_group}): {r:?}");
                let st = s.active().unwrap();
                let LayerContent::Smart(sm) = &st.doc.layer(layer).unwrap().content else { panic!("not smart") };
                assert!(sm.smart_filters.is_empty(), "{cmd} {lock} group: {on_group}");
                assert_eq!(st.doc.layer(layer).unwrap().surface(), before.surface(), "{cmd} {lock} group: {on_group}");
                assert_eq!(st.history.past_len(), steps, "{cmd} {lock} group: {on_group}: no history step");
            }
        }
    }
}

#[test]
fn unlocked_or_position_locked_smart_objects_take_distortions() {
    // Filters don't check the position lock, so neither do the smart-filter distortions.
    for lock in [None, Some(json!({"position": true})), Some(json!({"transparency": true}))] {
        for (cmd, p) in smart_distortions() {
            let mut s = session(8);
            s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
            if let Some(lock) = &lock {
                s.execute("layer.lockLayers", lock.clone()).unwrap();
            }
            let steps = s.active().unwrap().history.past_len();
            s.execute(cmd, p).unwrap();
            assert_eq!(smart(&s).smart_filters.len(), 1, "{cmd} {lock:?}");
            assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "{cmd} {lock:?}");
        }
    }
}

#[test]
fn face_reshape_with_given_landmarks_one_step_undo_and_replay() {
    // A "face" on the patterned block: eyes, nose and mouth corners.
    let lm = json!([[25, 20], [45, 20], [35, 27], [29, 33], [41, 33]]);
    let mut s = session(8);
    let before = active_surface(&s);
    let r = s.execute(LIQUIFY, json!({"faces": [{"landmarks": lm, "eyeSize": 0}]})).unwrap();
    assert_eq!(r["changed"], false, "neutral sliders are a no-op");
    let hist = s.active().unwrap().history.past_len();
    let p = json!({"faces": [{"landmarks": lm, "eyeSize": 100, "smile": 60}]});
    let r = s.execute(LIQUIFY, p.clone()).unwrap();
    assert_eq!(r["changed"], true);
    assert_eq!(r["faces"], json!([[[25.0, 20.0], [45.0, 20.0], [35.0, 27.0], [29.0, 33.0], [41.0, 33.0]]]));
    assert_eq!(s.active().unwrap().history.past_len(), hist + 1, "one history step");
    let after = active_surface(&s);
    assert!(worst(&after, &before, Rect::new(20, 15, 30, 25)) > 0.2, "around the eye");
    assert!(worst(&after, &before, Rect::new(0, 50, 80, 60)) == 0.0, "far from the face");
    // The smart-filter path gives the same pixels.
    let canvas = Rect::new(0, 0, 80, 60);
    assert_eq!(apply_to_surface(LIQUIFY, &p, &before, canvas).unwrap(), after);
    s.undo();
    assert_eq!(active_surface(&s), before);
}

#[test]
fn face_reshape_refuses_bad_faces() {
    let mut s = session(8);
    let lm = json!([[25, 20], [45, 20], [35, 27], [29, 33], [41, 33]]);
    let before = active_surface(&s);
    let steps = s.active().unwrap().history.past_len();
    let unchanged = |s: &Session, what: &str| {
        assert_eq!(active_surface(s), before, "{what}: pixels changed");
        assert_eq!(s.active().unwrap().history.past_len(), steps, "{what}: history step");
    };
    for bad in [
        json!({"faces": {"smile": 10}}),
        json!({"faces": [{"landmarks": lm, "smile": 150}]}),
        json!({"faces": [{"landmarks": lm, "smiel": 10}]}),
        json!({"faces": [{"landmarks": [[1, 2], [3, 4]], "smile": 10}]}),
        json!({"faces": [{"landmarks": lm, "eyeSize": [10, "x"]}]}),
        json!({"faces": [{"face": -1, "smile": 10}]}),
        // Finite, but no warp made from them fits the field.
        json!({"faces": [{"landmarks": [[-1e40, 20], [1e40, 20], [35, 27], [29, 33], [41, 33]], "smile": 10}]}),
    ] {
        assert!(s.execute(LIQUIFY, bad.clone()).is_err(), "{bad}");
        unchanged(&s, &bad.to_string());
    }
    // More faces than the cap: refused before any warp, however neutral they are.
    let many = vec![json!({"landmarks": lm, "smile": 10}); MAX_FACES + 1];
    let e = s.execute(LIQUIFY, json!({"faces": many})).unwrap_err();
    assert!(e.to_string().contains(&format!("at most {MAX_FACES} faces")), "{e}");
    unchanged(&s, "too many faces");
    assert!(liquify_faces(LIQUIFY, &json!({"faces": vec![json!({}); 100_000]})).is_err());
    assert_eq!(liquify_faces(LIQUIFY, &json!({"faces": vec![json!({"landmarks": lm}); MAX_FACES]})).map(|f| f.len()).ok(), Some(MAX_FACES));
    // A face to detect that isn't there.
    let e = s.execute(LIQUIFY, json!({"faces": [{"smile": 10}]})).unwrap_err();
    assert!(e.to_string().contains("no face 0 (found 0)"), "{e}");
    unchanged(&s, "no face 0");
}

#[test]
fn replaying_a_face_to_detect_on_a_huge_canvas_is_refused_before_allocating_it() {
    // Params edited on the smart filter can name a face to detect. On the largest canvas the
    // detector's pixels would take 1.3 TB: the replay leaves the smart object as it is.
    let huge = Rect::new(0, 0, 300_000, 300_000);
    let surf = active_surface(&session(8));
    let e = surface_faces(&surf, huge).unwrap_err();
    assert!(e.to_string().contains("face detection would need"), "{e}");
    assert!(apply_to_surface(LIQUIFY, &json!({"faces": [{"face": 0, "smile": 50}]}), &surf, huge).is_none());
}

#[test]
fn face_reshape_runs_on_the_worker_with_the_same_result() {
    let p = json!({"faces": [{"landmarks": [[25, 20], [45, 20], [35, 27], [29, 33], [41, 33]], "smile": 60}]});
    for smart_object in [false, true] {
        let run = |threaded: bool| {
            let mut s = session(8);
            if smart_object {
                s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
            }
            let mut r = if threaded { run_as_job(&mut s, LIQUIFY, p.clone()) } else { s.execute(LIQUIFY, p.clone()).unwrap() };
            r.as_object_mut().unwrap().remove("ms");
            // Each session numbers its layers from a process-wide counter, so only the pixels
            // and the rest of the result have to match, and the id has to be the edited layer.
            let layer = r.as_object_mut().unwrap().remove("layer");
            assert_eq!(layer.and_then(|l| l.as_u64()), s.active().and_then(|st| st.active_layer).map(|id| id.0), "{r}");
            (r, active_surface(&s))
        };
        let (inline, job) = (run(false), run(true));
        assert_eq!(inline.0["faces"].as_array().map(Vec::len), Some(1), "smart object {smart_object}: {}", inline.0);
        assert!(inline.0["maxDisplacement"].as_f64().is_some_and(|m| m > 0.0), "smart object {smart_object}: {}", inline.0);
        assert_eq!(inline, job, "smart object {smart_object}");
    }
}

#[test]
fn neutral_faces_are_skipped_even_with_strokes() {
    // A dialog that sends every face slot with neutral sliders plus a brush stroke: the neutral
    // face must not start detection (none here, and none at all in the browser build).
    let mut s = session(8);
    let before = active_surface(&s);
    let p = json!({
        "faces": [{"face": 0, "smile": 0}, {"face": 3}],
        "strokes": [{"tool": "forwardWarp", "size": 30, "points": [[20, 20], [50, 30]]}],
    });
    let r = s.execute(LIQUIFY, p.clone()).unwrap();
    assert_eq!(r["changed"], true);
    assert!(r.get("faces").is_none(), "{r}");
    let after = active_surface(&s);
    assert!(worst(&after, &before, Rect::new(10, 10, 60, 40)) > 0.1);
    // The smart-filter replay skips them the same way.
    assert_eq!(apply_to_surface(LIQUIFY, &p, &before, Rect::new(0, 0, 80, 60)).unwrap(), after);
}

#[test]
fn a_smart_filter_stores_the_landmarks_it_used() {
    // Detected faces are written into the stored params, so a replay does not detect again and
    // cannot land on another face or none.
    let p = json!({
        "faces": [{"face": 1, "smile": 40}, {"eyeSize": 0}, {"landmarks": [[1, 2], [3, 4], [5, 6], [7, 8], [9, 10]], "smile": 5}],
        "layer": 3,
    });
    let specs = liquify_faces(LIQUIFY, &p).unwrap();
    let found: Vec<Landmarks> = vec![[[0.0; 2]; 5], [[10.0, 20.0], [30.0, 20.0], [20.0, 28.0], [14.0, 34.0], [26.0, 34.0]]];
    let faces = resolve_faces(LIQUIFY, &specs, || Ok(found.clone())).unwrap();
    assert_eq!(faces.len(), 2, "the neutral face is left out");
    let stored = with_resolved_landmarks(&p, &specs, &faces);
    assert_eq!(
        stored,
        json!({
            "faces": [
                {"landmarks": [[10.0, 20.0], [30.0, 20.0], [20.0, 28.0], [14.0, 34.0], [26.0, 34.0]], "smile": 40},
                {"eyeSize": 0},
                {"landmarks": [[1.0, 2.0], [3.0, 4.0], [5.0, 6.0], [7.0, 8.0], [9.0, 10.0]], "smile": 5},
            ],
            "layer": 3,
        })
    );
    // Replaying the stored params needs no detection.
    let again = resolve_faces(LIQUIFY, &liquify_faces(LIQUIFY, &stored).unwrap(), || Err(EngineError::Other("detected again".into()))).unwrap();
    assert_eq!(again, faces);
    // Params without faces pass through.
    assert_eq!(with_resolved_landmarks(&json!({"strokes": []}), &[], &[]), json!({"strokes": []}));
}

#[test]
fn liquify_on_a_smart_object_keeps_given_landmarks_in_the_filter() {
    let lm = json!([[25, 20], [45, 20], [35, 27], [29, 33], [41, 33]]);
    let mut s = session(8);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute(LIQUIFY, json!({"faces": [{"landmarks": lm, "smile": 60}]})).unwrap();
    let sm = smart(&s);
    assert_eq!(sm.smart_filters.len(), 1);
    assert_eq!(sm.smart_filters[0].params["faces"][0]["landmarks"], json!([[25.0, 20.0], [45.0, 20.0], [35.0, 27.0], [29.0, 33.0], [41.0, 33.0]]));
}

#[test]
fn a_stored_puppet_mesh_is_drawn_while_its_pins_hold() {
    // A Photoshop file's Puppet Warp carries its solved mesh: it is drawn as it is (here a whole
    // move by (2, 1), although one pin alone would move the block by (6, 4)), until the pins
    // change; then the pins are solved.
    let surf = active_surface(&session(8));
    let canvas = Rect::new(0, 0, 80, 60);
    let pins = json!([{"src": [30, 25], "dst": [36, 29]}]);
    let verts = [[8.0, 8.0], [62.0, 8.0], [62.0, 42.0], [8.0, 42.0]];
    let moved: Vec<[f64; 2]> = verts.iter().map(|v| [v[0] + 2.0, v[1] + 1.0]).collect();
    let mesh = json!({"pins": pins, "verts": verts, "deformed": moved, "tris": [[0, 1, 2], [0, 2, 3]]});
    let shifted = |dx, dy| photocraft_algo::resample::translate_surface(&surf, dx, dy);
    let p = json!({"pins": pins, "interpolation": "bilinear", "mesh": mesh});
    let out = apply_to_surface(PUPPET_SMART, &p, &surf, canvas).unwrap();
    assert_eq!(out.content_bounds(), Rect::new(12, 11, 62, 41));
    assert!(worst(&out, &shifted(2, 1), Rect::new(12, 11, 62, 41)) <= 1.0 / 255.0);
    // Pins edited after import: the stored mesh no longer applies.
    let mut edited = p.clone();
    edited["mesh"]["pins"][0]["dst"] = json!([40, 29]);
    let out = apply_to_surface(PUPPET_SMART, &edited, &surf, canvas).unwrap();
    assert_eq!(out.content_bounds(), Rect::new(16, 14, 66, 44));
    // So does a solver setting set after import (imported params set none).
    for (k, v) in [("mode", json!("rigid")), ("density", json!("more")), ("expansion", json!(2.0))] {
        let mut q = p.clone();
        q[k] = v;
        let out = apply_to_surface(PUPPET_SMART, &q, &surf, canvas).unwrap();
        assert_eq!(out.content_bounds(), Rect::new(16, 14, 66, 44), "{k}");
    }
    // A malformed mesh is ignored the same way.
    for bad in [
        json!({"pins": pins, "verts": verts, "deformed": [[0, 0]], "tris": [[0, 1, 2]]}),
        json!({"pins": pins, "verts": verts, "deformed": moved, "tris": [[0, 1, 9]]}),
    ] {
        let mut q = p.clone();
        q["mesh"] = bad;
        let out = apply_to_surface(PUPPET_SMART, &q, &surf, canvas).unwrap();
        assert_eq!(out.content_bounds(), Rect::new(16, 14, 66, 44));
    }
}

#[test]
fn a_stored_puppet_mesh_is_drawn_only_on_the_placement_it_was_made_for() {
    // The mesh sits in document pixels where the layer was on import (`mesh.placement`); once the
    // smart object is moved, transformed or warped, its pins are solved instead.
    let surf = active_surface(&session(8));
    let canvas = Rect::new(0, 0, 80, 60);
    let pins = json!([{"src": [30, 25], "dst": [36, 29]}]);
    let verts = [[8.0, 8.0], [62.0, 8.0], [62.0, 42.0], [8.0, 42.0]];
    let moved: Vec<[f64; 2]> = verts.iter().map(|v| [v[0] + 2.0, v[1] + 1.0]).collect();
    let src = photocraft_doc::SmartSource::Linked { path: "x.png".into() };
    let mut sm = photocraft_doc::SmartObject::new(src, photocraft_geom::Affine::IDENTITY, None);
    let mesh = json!({"pins": pins, "verts": verts, "deformed": moved, "tris": [[0, 1, 2], [0, 2, 3]], "placement": sm.placement_json()});
    let params = json!({"pins": pins, "interpolation": "bilinear", "mesh": mesh});
    sm.smart_filters.push(SmartFilter { command: PUPPET_SMART.into(), params, blend: photocraft_color::BlendMode::Normal, opacity: 1.0, visible: true });
    let render = |sm: &photocraft_doc::SmartObject| crate::smart_cmds::apply_smart_filters(&surf, sm, canvas).unwrap().content_bounds();
    assert_eq!(render(&sm), Rect::new(12, 11, 62, 41), "the stored mesh");
    let mut placed = sm.clone();
    placed.transform = photocraft_geom::Affine { m: [1.0, 0.0, 0.0, 1.0, 4.0, 0.0] };
    assert_eq!(render(&placed), Rect::new(16, 14, 66, 44), "moved: solved");
    let mut warped = sm.clone();
    warped.warp = Some(photocraft_geom::warp::Warp::preset(photocraft_geom::warp::WarpStyle::Arc, 10.0, [0.0, 0.0, 50.0, 30.0]));
    assert_eq!(render(&warped), Rect::new(16, 14, 66, 44), "warped: solved");
    // A mesh with no placement recorded is treated the same way.
    let mut bare = sm.clone();
    bare.smart_filters[0].params["mesh"].as_object_mut().unwrap().remove("placement");
    assert_eq!(render(&bare), Rect::new(16, 14, 66, 44), "no placement: solved");
}

/// Starts `cmd` as the UI does (`Session::start`) and waits for its background job; returns the
/// command's result.
fn run_as_job(s: &mut Session, cmd: &str, p: Value) -> Value {
    let outcome = job_outcome(s, cmd, p);
    let crate::jobs::JobOutcome::Done(value) = outcome else { panic!("{cmd}: {outcome:?}") };
    value
}

fn job_outcome(s: &mut Session, cmd: &str, p: Value) -> crate::jobs::JobOutcome {
    let crate::jobs::Started::Job(id) = s.start(cmd, p).unwrap() else { panic!("{cmd} ran inline") };
    let t = std::time::Instant::now();
    loop {
        if let Some(e) = s.poll_jobs().into_iter().find(|e| e.id == id) {
            return e.outcome;
        }
        assert!(t.elapsed().as_secs() < 60, "{cmd} did not finish");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

#[test]
fn puppet_warp_job_moves_a_linked_mask_with_the_pixels() {
    // #4910 on the worker: the layer's warp hands the moved mask to the mask step there too.
    for depth in [8u64, 16, 32] {
        let mut s = masked_session(depth, &[(20, 24)]);
        let before = s.active().unwrap().doc.clone();
        let steps = s.active().unwrap().history.past_len();
        run_as_job(&mut s, PUPPET, json!({"pins": [{"src": [30, 25], "dst": [36, 29]}], "mode": "rigid", "interpolation": "bilinear"}));
        assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "{depth}: one undo step");
        for y in [16, 30, 42] {
            assert!(mask_at(&s, 27, y) < 0.01, "{depth}: the stripe moved to x 26..30 (y {y})");
            assert!(mask_at(&s, 21, y) > 0.99, "{depth}: and left x 20..24 (y {y})");
        }
        let was = before.layer(s.active().unwrap().active_layer.unwrap()).unwrap().surface().unwrap().pixel(21, 26);
        assert!(worst_px(&active_surface(&s).pixel(27, 30), &was) <= 1.0 / 255.0, "{depth}");
        s.undo();
        assert!(mask_at(&s, 21, 30) < 0.01 && mask_at(&s, 27, 30) > 0.99, "{depth}: undo puts the mask back");
    }
}

#[test]
fn liquify_job_on_a_smart_object_adds_its_smart_filter() {
    let mut s = session(8);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let original = active_surface(&s);
    let steps = s.active().unwrap().history.past_len();
    let (cmd, p) = smart_distortions()[0].clone();
    let r = run_as_job(&mut s, cmd, p.clone());
    assert_eq!(r["changed"], true, "{r}");
    let sm = smart(&s);
    assert_eq!(sm.smart_filters.len(), 1);
    assert_eq!(sm.smart_filters[0].command, LIQUIFY);
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "one undo step");
    // The same render as the synchronous command.
    let mut inline = session(8);
    inline.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let inline_r = inline.execute(cmd, p).unwrap();
    assert_eq!(active_surface(&s), active_surface(&inline));
    assert_ne!(active_surface(&s), original);
    // The field's largest displacement comes back on a smart object too, measured on the worker.
    assert!(r["maxDisplacement"].as_f64().is_some_and(|m| m > 0.0), "{r}");
    assert_eq!(r["maxDisplacement"], inline_r["maxDisplacement"], "{r} vs {inline_r}");
}

#[test]
fn liquify_that_displaces_nothing_leaves_no_history_step() {
    // Zero pressure moves nothing: no undo step, inline or as a background job, and the layer
    // and document stay as they were.
    let p = json!({"strokes": [{"tool": "forwardWarp", "size": 30, "pressure": 0, "points": [[30, 25], [45, 25]]}]});
    for threaded in [false, true] {
        let mut s = session(8);
        let doc = s.active().unwrap().doc.clone();
        let steps = s.active().unwrap().history.past_len();
        let r = if threaded { run_as_job(&mut s, LIQUIFY, p.clone()) } else { s.execute(LIQUIFY, p.clone()).unwrap() };
        assert_eq!(r["changed"], false, "threaded {threaded}: {r}");
        assert_eq!(r["maxDisplacement"], 0.0, "threaded {threaded}: {r}");
        assert_eq!(s.active().unwrap().history.past_len(), steps, "threaded {threaded}: no history step");
        assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &doc), "threaded {threaded}: the document was not replaced");
    }
}

#[test]
fn liquify_selection_blend_stops_when_cancelled() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let old = active_surface(&session(8));
    let mut new = old.clone();
    new.fill_rect(Rect::new(10, 10, 60, 40), &[1.0, 0.0, 0.0, 1.0]);
    let mut sel = Surface::new(PixelFormat::GRAY8);
    sel.fill_rect(Rect::new(0, 0, 35, 60), &[1.0]);
    // Already cancelled: the blend stops at its first check, before it reads or allocates any
    // pixels, and asks nothing more.
    let calls = AtomicUsize::new(0);
    let yes = || {
        calls.fetch_add(1, Ordering::SeqCst);
        true
    };
    assert!(matches!(mix_by_selection(&old, &new, &sel, &Interrupt::cancel_only(&yes)), Err(EngineError::Cancelled)));
    assert_eq!(calls.load(Ordering::SeqCst), 1, "stopped before the first band");
    let mixed = mix_by_selection(&old, &new, &sel, &Interrupt::NONE).unwrap();
    assert_eq!(mixed.read_region(Rect::new(10, 10, 35, 40)), new.read_region(Rect::new(10, 10, 35, 40)), "selected pixels take the result");
    assert_eq!(mixed.read_region(Rect::new(35, 10, 60, 40)), old.read_region(Rect::new(35, 10, 60, 40)), "unselected pixels stay");
}

#[test]
fn liquify_selection_blend_stops_mid_blend_when_cancelled() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    // A selected area 400 rows tall: seven bands.
    let area = Rect::new(0, 0, 50, 400);
    let mut old = Surface::new(PixelFormat::RGBA8);
    old.fill_rect(Rect::new(0, 0, 100, 400), &[0.2, 0.4, 0.6, 1.0]);
    let mut new = Surface::new(PixelFormat::RGBA8);
    new.fill_rect(Rect::new(0, 0, 100, 400), &[1.0, 0.0, 0.0, 1.0]);
    let mut sel = Surface::new(PixelFormat::GRAY8);
    sel.fill_rect(area, &[1.0]);
    let bands = 400usize.div_ceil(MIX_BAND_ROWS as usize);
    // Not cancelled: one check before any pixel is read, one per band and one per prune batch
    // (two tiles: one batch).
    let calls = AtomicUsize::new(0);
    let never = || {
        calls.fetch_add(1, Ordering::SeqCst);
        false
    };
    let mixed = mix_by_selection(&old, &new, &sel, &Interrupt::cancel_only(&never)).unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1 + bands + 1);
    assert_eq!(mixed.read_region(area), new.read_region(area), "selected pixels take the result");
    assert_eq!(mixed.read_region(Rect::new(50, 0, 100, 400)), old.read_region(Rect::new(50, 0, 100, 400)), "unselected pixels stay");
    // Cancelled as the third band is about to start: the first two were blended, the rest are
    // never read, blended or written, and nothing more is asked.
    let calls = AtomicUsize::new(0);
    let at_third_band = || calls.fetch_add(1, Ordering::SeqCst) + 1 >= 4;
    assert!(matches!(mix_by_selection(&old, &new, &sel, &Interrupt::cancel_only(&at_third_band)), Err(EngineError::Cancelled)));
    assert_eq!(calls.load(Ordering::SeqCst), 4, "no band after the cancel was processed");
}

/// Runs `cmd` inline under `ctx` (as a live preview does), so a test can count and trip its
/// cancel checks.
fn run_inline(s: &mut Session, ctx: &crate::jobs::JobCtx, cmd: &str, p: Value) -> Result<Value> {
    s.set_inline_job_ctx(Some(ctx.clone()));
    let r = s.execute(cmd, p);
    s.set_inline_job_ctx(None);
    r
}

/// 64×1024 document whose new layer is painted all over and wholly selected: Liquify's selection
/// blend there takes 16 bands.
fn tall_selected_session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 1024, "depth": 8})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for y in 0..1024 {
            for x in 0..64 {
                let v = ((x / 3 + y / 3) % 2) as f32;
                surf.write_pixel(x, y, &[v, 1.0 - v, 0.5, 1.0]);
            }
        }
        let mut sel = Surface::new(PixelFormat::GRAY8);
        sel.fill_rect(Rect::new(0, 0, 64, 1024), &[1.0]);
        doc.selection = Some(sel);
        Ok(())
    })
    .unwrap();
    s
}

#[test]
fn liquify_cancelled_mid_blend_leaves_the_document_and_history() {
    // A brush taller than the canvas, dragged 200 px: the warp touches all four of its 64×256
    // tiles. (Dabs fall a twentieth of the radius apart, so the drag must be longer than that or
    // the stroke lays no dab and warps nothing.)
    let stroke = |pressure: u32| json!({"strokes": [{"tool": "forwardWarp", "size": 2400, "pressure": pressure, "points": [[32, 400], [32, 600]]}]});
    let (tiles, bands) = (4, 1024 / MIX_BAND_ROWS as usize);
    let checks = |selected: bool, p: Value| {
        let mut s = tall_selected_session();
        if !selected {
            s.edit("deselect", |doc, _| {
                doc.selection = None;
                Ok(())
            })
            .unwrap();
        }
        let ctx = crate::jobs::JobCtx::new();
        run_inline(&mut s, &ctx, LIQUIFY, p).unwrap();
        ctx.checks()
    };
    // Before the warp: zero pressure warps nothing and returns before its first check.
    let before = checks(false, stroke(0));
    // Without a selection: those, the warp's (one per tile and one per batch of tiles) and the
    // ones after the warp, which also follow the blend.
    let unblended = checks(false, stroke(100));
    assert!(unblended > before + tiles, "unblended {unblended} <= before {before} + tiles {tiles}: the stroke warps nothing");
    let after = unblended.saturating_sub(before + tiles + 1);
    assert!(after < bands / 2, "after {after} >= bands {bands} / 2 (before {before}, unblended {unblended})");
    // With it, the selection path's own checks: the blend's (one before its first band, one per
    // band, one per prune batch), all between the warp and the `after` checks.
    let selected = checks(true, stroke(100));
    let span = selected.saturating_sub(unblended);
    assert!(span > bands, "span {span} <= bands {bands} (selected {selected}, unblended {unblended}, before {before}, after {after})");
    // The warp ends at check `unblended - after`; halfway through the selection path's checks is
    // a band's: at least a few bands in, with as many still to come, whether the selection path's
    // checks besides the bands come before them or after.
    let trip = unblended - after + span / 2;
    let mut s = tall_selected_session();
    let doc = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.past_len();
    let ctx = crate::jobs::JobCtx::new();
    ctx.cancel_at_check(trip);
    let r = run_inline(&mut s, &ctx, LIQUIFY, stroke(100));
    assert!(matches!(r, Err(EngineError::Cancelled)), "{r:?}");
    let made = ctx.checks();
    assert!(made == trip, "made {made} != trip {trip}: no band after the cancel was read, blended or written (span {span}, after {after})");
    assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &doc), "the document is unchanged");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "no history step");
}

#[test]
fn liquify_cancelled_while_replaying_its_strokes_leaves_the_document_and_history() {
    // #210: `n` strokes of a 30 px brush, each dragged 25 px (dabs 0.75 px apart: over thirty
    // per stroke, so none is an identity at full pressure).
    let strokes = |n: usize, pressure: u32| {
        let s: Vec<Value> =
            (0..n).map(|i| json!({"tool": "forwardWarp", "size": 30, "pressure": pressure, "points": [[20, 12 + 3 * i], [45, 14 + 3 * i]]})).collect();
        json!({"strokes": s})
    };
    let n = 8;
    let checks = |p: Value| {
        let mut s = session(8);
        let ctx = crate::jobs::JobCtx::new();
        let r = run_inline(&mut s, &ctx, LIQUIFY, p).unwrap();
        (ctx.checks(), r["changed"] == true)
    };
    // At zero pressure the field stays an identity and the job returns right after the replay:
    // the job's first check, one before the field is allocated and one between strokes.
    let (one, _) = checks(strokes(1, 0));
    let (idle, _) = checks(strokes(n, 0));
    assert!(one == 2 && idle == one + n - 1, "{one} {idle}: expected 2 and {} (n {n})", 1 + n);
    // At full pressure the warp's own checks follow: the first is check `idle + 1`.
    let (full, changed) = checks(strokes(n, 100));
    assert!(changed && full > idle + 2, "{full} {idle} {changed}: the warp checks after the replay");
    // Cancelled at the check before stroke n / 2: half the strokes replayed, half never were,
    // and the warp never started.
    let trip = one + n / 2;
    assert!(trip < idle, "{trip} {idle}: the trip lands in the replay");
    let mut s = session(8);
    let doc = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.past_len();
    let ctx = crate::jobs::JobCtx::new();
    ctx.cancel_at_check(trip);
    let r = run_inline(&mut s, &ctx, LIQUIFY, strokes(n, 100));
    let made = ctx.checks();
    assert!(made == trip, "{made} {trip}: no check after the cancel (idle {idle}, full {full})");
    assert!(matches!(r, Err(EngineError::Cancelled)), "{r:?}");
    assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &doc), "the document is unchanged");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "no history step");
}

/// 320×320 document whose new layer holds a pattern over (20, 20)–(300, 300): its warps draw
/// into the canvas's four 256 px tiles. `tint` makes the pixels (and so a smart
/// object made of them, which the smart filter stage cache keys by) the caller's own.
fn big_session(tint: f32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 320, "height": 320, "depth": 8})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", move |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for y in 20..300 {
            for x in 20..300 {
                let v = ((x / 7 + y / 7) % 2) as f32;
                surf.write_pixel(x, y, &[v, 1.0 - v, tint, 1.0]);
            }
        }
        Ok(())
    })
    .unwrap();
    s
}

#[test]
fn smart_filter_replay_stops_mid_warp_when_cancelled() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    // Content over several destination tiles, so a cancel halfway lands after tiles were drawn.
    let surf = active_surface(&big_session(0.31));
    let canvas = Rect::new(0, 0, 320, 320);
    let pins = json!([{"src": [240, 240], "dst": [255, 248]}]);
    let verts = [[18.0, 18.0], [302.0, 18.0], [302.0, 302.0], [18.0, 302.0]];
    let moved: Vec<[f64; 2]> = verts.iter().map(|v| [v[0] + 2.0, v[1] + 1.0]).collect();
    let mesh = json!({"pins": pins, "verts": verts, "deformed": moved, "tris": [[0, 1, 2], [0, 2, 3]]});
    let q = [[20.0, 20.0], [300.0, 20.0], [300.0, 300.0], [20.0, 300.0]];
    let cases = [
        ("liquify", LIQUIFY, json!({"strokes": [{"tool": "forwardWarp", "size": 260, "points": [[200, 240], [280, 240]]}]})),
        ("puppet, solved", PUPPET_SMART, json!({"pins": pins, "mode": "rigid"})),
        ("puppet, stored mesh", PUPPET_SMART, json!({"pins": pins, "mesh": mesh})),
        ("perspective", PERSPECTIVE_SMART, json!({"planes": [{"src": q, "dst": [[30.0, 20.0], [290.0, 25.0], [300.0, 300.0], [20.0, 295.0]]}]})),
    ];
    for (name, id, p) in cases {
        let calls = AtomicUsize::new(0);
        let count = || {
            calls.fetch_add(1, Ordering::SeqCst);
            false
        };
        let out = apply_to_surface_with(id, &p, &surf, canvas, &Interrupt::cancel_only(&count)).unwrap().unwrap();
        assert_eq!(out, apply_to_surface(id, &p, &surf, canvas).unwrap(), "{name}: the same pixels as the replay nothing cancels");
        assert_ne!(out, surf, "{name}: warped");
        let total = calls.load(Ordering::SeqCst);
        assert!(total >= 4, "{name}: the warp checks per destination tile ({total})");
        // Cancelled halfway through its checks: the replay gives up instead of finishing.
        let calls = AtomicUsize::new(0);
        let halfway = || calls.fetch_add(1, Ordering::SeqCst) + 1 >= total.div_ceil(2);
        let r = apply_to_surface_with(id, &p, &surf, canvas, &Interrupt::cancel_only(&halfway));
        assert!(matches!(r, Some(Err(EngineError::Cancelled))), "{name}: {r:?}");
    }
}

#[test]
fn smart_object_warp_cancelled_while_running_leaves_the_document() {
    // Each warp as an identity (its params checked the same way, nothing to draw), as it is
    // (with a default spelled out, so its rendered stage isn't cached for the cancelled run), and
    // the warp to cancel. The smart object's source is this test's own (`big_session`'s tint), so
    // no other test can have cached its stages. Each warp draws into several 256 px tiles.
    let q = [[20.0, 20.0], [300.0, 20.0], [300.0, 300.0], [20.0, 300.0]];
    let r = [[30.0, 22.0], [290.0, 20.0], [300.0, 300.0], [20.0, 290.0]];
    let stroke = |pressure: u32| json!([{"tool": "forwardWarp", "size": 260, "pressure": pressure, "points": [[200, 240], [280, 240]]}]);
    let pins = json!([{"src": [240, 240], "dst": [255, 248]}]);
    let cases = [
        (LIQUIFY, json!({"strokes": stroke(0)}), json!({"strokes": stroke(100), "meshSize": 2}), json!({"strokes": stroke(100)})),
        (
            PUPPET_SMART,
            json!({"pins": [], "mode": "rigid"}),
            json!({"pins": pins, "mode": "rigid", "interpolation": "bicubic"}),
            json!({"pins": pins, "mode": "rigid"}),
        ),
        (
            PERSPECTIVE_SMART,
            json!({"planes": [{"src": q, "dst": q}]}),
            json!({"planes": [{"src": q, "dst": r}], "interpolation": "bicubic"}),
            json!({"planes": [{"src": q, "dst": r}]}),
        ),
    ];
    let smart_session = || {
        let mut s = big_session(0.43);
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        s
    };
    for (cmd, identity, spelled_out, warp) in cases {
        let checks = |p: &Value| {
            let ctx = crate::jobs::JobCtx::new();
            run_inline(&mut smart_session(), &ctx, cmd, p.clone()).unwrap();
            ctx.checks()
        };
        // The checks before the warp starts (and after it ends), and the warp's own.
        let around = checks(&identity);
        let during = checks(&spelled_out).saturating_sub(around);
        assert!(during >= 4, "{cmd}: the smart object's warp checks per destination tile ({during})");
        let mut s = smart_session();
        let doc = s.active().unwrap().doc.clone();
        let steps = s.active().unwrap().history.past_len();
        let ctx = crate::jobs::JobCtx::new();
        // Halfway through the warp's checks: after its first tiles, before its last.
        ctx.cancel_at_check(around + during.div_ceil(2));
        let out = run_inline(&mut s, &ctx, cmd, warp);
        assert!(matches!(out, Err(EngineError::Cancelled)), "{cmd}: {out:?}");
        assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &doc), "{cmd}: the document is unchanged");
        assert!(smart(&s).smart_filters.is_empty(), "{cmd}: no smart filter recorded");
        assert_eq!(s.active().unwrap().history.past_len(), steps, "{cmd}: no history step");
    }
}

/// #29674: a layer without alpha is opaque where it holds its default pixel too (black here), so a selected part of it
/// warps. The first warp gives the layer alpha and leaves that default opaque; the second warps such pixels as well.
#[test]
fn puppet_moves_the_default_pixels_of_a_layer_without_alpha() {
    let mut s = session(8);
    s.edit("no alpha", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        *surf = Surface::new(PixelFormat::new(photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8, false));
        Ok(())
    })
    .unwrap();
    for (x, y) in [(50, 40), (10, 10)] {
        s.execute("select.rect", json!({"x": x, "y": y, "width": 16, "height": 12})).unwrap();
        s.execute(PUPPET, json!({"pins": [{"src": [x + 8, y + 6], "dst": [x + 14, y + 6]}], "mode": "rigid"})).unwrap();
        let surf = active_surface(&s);
        assert_eq!(surf.rgba(x + 1, y + 6)[3], 0.0, "({x}, {y}): the pixels moved away");
        assert_eq!(surf.rgba(x + 11, y + 6), [0.0, 0.0, 0.0, 1.0], "({x}, {y}): to where others left");
    }
}

#[test]
fn puppet_refuses_a_selection_with_nothing_in_it() {
    // The block sits at (10, 10)..(60, 40); the selection is clear pixels away from it. The warp
    // would move nothing, so the command is refused instead of recording an empty step.
    let (cmd, params) = (PUPPET, json!({"pins": [{"src": [70, 50], "dst": [66, 48]}], "mode": "rigid"}));
    let mut s = session(8);
    s.execute("select.rect", json!({"x": 62, "y": 45, "width": 16, "height": 13})).unwrap();
    let (before, past) = (active_surface(&s), s.active().unwrap().history.past_len());
    let err = s.execute(cmd, params.clone()).expect_err(cmd).to_string();
    let outcome = job_outcome(&mut s, cmd, params.clone());
    let crate::jobs::JobOutcome::Failed(background_error) = outcome else { panic!("{cmd}: {outcome:?}") };
    assert_eq!(background_error, err);
    assert!(err.contains("Could not use Puppet Warp because the selected area is empty."), "{err}");
    assert_eq!(s.active().unwrap().history.past_len(), past, "no history step");
    assert_eq!(worst(&active_surface(&s), &before, Rect::new(0, 0, 80, 60)), 0.0, "layer untouched");
    // A selection that does cover the block still warps.
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 30, "height": 60})).unwrap();
    let past = s.active().unwrap().history.past_len();
    s.execute(cmd, json!({"pins": [{"src": [20, 25], "dst": [26, 29]}], "mode": "rigid"})).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), past + 1, "a covered selection records one step");
    // Perspective Warp ignores the selection (#25055): the same empty one leaves the block to warp.
    let mut s = session(8);
    s.execute("select.rect", json!({"x": 62, "y": 45, "width": 16, "height": 13})).unwrap();
    let (before, past) = (active_surface(&s), s.active().unwrap().history.past_len());
    let q = [[0.0, 0.0], [30.0, 0.0], [30.0, 60.0], [0.0, 60.0]];
    s.execute(PERSPECTIVE, json!({"planes": [{"src": q, "dst": q.map(|p| [p[0] + 4.0, p[1]])}], "interpolation": "bilinear"})).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), past + 1);
    assert!(worst(&active_surface(&s), &before, Rect::new(0, 0, 80, 60)) > 0.0, "the block warped");
}

/// #10457: with a layer mask (or the Quick Mask) targeted, Photoshop applies Liquify, Filter
/// Gallery and Camera Raw Filter to the mask and greys out Lens Correction, Adaptive Wide Angle and
/// Vanishing Point. They all edited the layer's pixels.
#[test]
fn dialog_filters_follow_a_targeted_mask_as_photoshops_do() {
    let mask_of = |s: &Session| {
        let st = s.active().unwrap();
        st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap().surface.read_region(st.doc.bounds())
    };
    let masked = || {
        let mut s = session(8);
        s.execute("select.rect", json!({"x": 20, "y": 15, "width": 30, "height": 20})).unwrap();
        s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
        // Reveal Selection uses the selection up, as in Photoshop.
        assert!(s.active().unwrap().doc.selection.is_none());
        s.execute("channel.target", json!({"channel": "mask"})).unwrap();
        s
    };
    let stroke = json!({"strokes": [{"tool": "forwardWarp", "size": 30, "points": [[22, 25], [34, 25]]}]});
    let edits = [
        (LIQUIFY, stroke.clone()),
        ("filter.filterGallery", json!({"effects": [{"filter": "spatter", "params": {}}]})),
        (crate::lens_cmds::RAW, json!({"exposure": -1.5})),
    ];
    for (id, params) in edits {
        let mut s = masked();
        let (pixels, mask) = (active_surface(&s), mask_of(&s));
        s.execute(id, params).unwrap();
        assert_eq!(active_surface(&s), pixels, "{id}: the layer's pixels are untouched");
        assert_ne!(mask_of(&s), mask, "{id}: the mask is filtered");
    }
    for id in [crate::lens_cmds::LENS, crate::lens_cmds::WIDE, crate::vp_cmds::VP] {
        let mut s = masked();
        assert!(s.execute(id, json!({})).is_err(), "{id} is disabled on a targeted mask");
        s.execute("channel.target", json!({"channel": "composite"})).unwrap();
        assert!(s.is_enabled(id), "{id} is enabled on the layer again");
    }
    // Quick Mask: Liquify deforms it, not the layer.
    let mut s = session(8);
    s.execute("select.rect", json!({"x": 20, "y": 15, "width": 30, "height": 20})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    let pixels = active_surface(&s);
    let quick = |s: &Session| s.active().unwrap().doc.quick_mask.as_ref().unwrap().surface.read_region(s.active().unwrap().doc.bounds());
    let before = quick(&s);
    s.execute(LIQUIFY, stroke).unwrap();
    assert_eq!(active_surface(&s), pixels, "Quick Mask: the layer's pixels are untouched");
    assert_ne!(quick(&s), before, "Quick Mask: deformed");
}

/// #10457 (CodeRabbit on #10469): Lens Correction, Adaptive Wide Angle and Vanishing Point refuse
/// a mask named in their params as they do a mask targeted in the Channels panel, so a caller's
/// `"target":"mask"` neither filters the mask nor slips past to the layer.
#[test]
fn lens_filters_and_vanishing_point_refuse_an_explicit_mask_target() {
    let mut s = session(8);
    s.execute("select.rect", json!({"x": 20, "y": 15, "width": 30, "height": 20})).unwrap();
    s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
    let mask_of = |s: &Session| {
        let st = s.active().unwrap();
        st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap().surface.read_region(st.doc.bounds())
    };
    let (pixels, mask) = (active_surface(&s), mask_of(&s));
    let calls = [
        (crate::lens_cmds::LENS, json!({"target": "mask", "distortion": 10})),
        (crate::lens_cmds::WIDE, json!({"target": "mask", "model": "perspective", "scale": 90})),
        (crate::vp_cmds::VP, json!({"target": "mask"})),
    ];
    for (id, params) in calls {
        assert!(s.is_enabled(id), "{id} is enabled on the layer");
        assert!(!s.is_enabled_with(id, &params), "{id} is disabled on a mask named in its params");
        let err = s.execute(id, params).unwrap_err();
        assert!(matches!(err, EngineError::Disabled(..)), "{id}: {err}");
        assert_eq!(active_surface(&s), pixels, "{id}: the layer's pixels are untouched");
        assert_eq!(mask_of(&s), mask, "{id}: the mask is untouched");
    }
}

/// #10457: a set of colour channels is still the layer's pixels, so the lens filters and Vanishing
/// Point stay enabled there; only a mask or channel greys them out.
#[test]
fn lens_filters_and_vanishing_point_stay_enabled_on_a_colour_set() {
    let mut s = session(8);
    s.execute("channel.target", json!({"colors": [0, 2]})).unwrap();
    for id in [crate::lens_cmds::LENS, crate::lens_cmds::WIDE, crate::vp_cmds::VP] {
        assert!(s.is_enabled(id), "{id} is enabled on a colour set: {:?}", s.disabled_reason(id));
    }
}

/// A levels adjustment layer whose mask reveals a 30×20 block, in a document of `mode`.
fn adjustment_with_mask(mode: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 60, "mode": mode})).unwrap();
    s.execute("layer.newAdjustmentLayer.levels", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 20, "y": 15, "width": 30, "height": 20})).unwrap();
    s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
    s
}

/// An adjustment layer's mask (the active layer's), and the Quick Mask, over the canvas.
fn adjustment_mask(s: &Session) -> Vec<f32> {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap().surface.read_region(st.doc.bounds())
}

/// Checks that dialog filter `id` with `params` filters an adjustment layer's mask, whether it is
/// targeted in the Channels panel or named in the params, and the Quick Mask over one.
fn filters_an_adjustment_layers_mask(id: &str, params: &Value) {
    let mut s = adjustment_with_mask("rgb");
    assert!(!s.is_enabled(id), "{id}: no pixels to filter on the layer itself");
    let mut explicit = params.clone();
    explicit["target"] = json!("mask");
    assert!(s.is_enabled_with(id, &explicit), "{id}: enabled on a mask named in its params");
    s.execute("channel.target", json!({"channel": "mask"})).unwrap();
    assert!(s.is_enabled(id), "{id}: enabled on the targeted mask");
    let mask = adjustment_mask(&s);
    s.execute(id, params.clone()).unwrap();
    assert_ne!(adjustment_mask(&s), mask, "{id}: the mask is filtered");
    // The Quick Mask, with the adjustment layer active.
    let mut s = adjustment_with_mask("rgb");
    s.execute("select.rect", json!({"x": 20, "y": 15, "width": 30, "height": 20})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    assert!(s.is_enabled(id), "{id}: enabled in Quick Mask on an adjustment layer");
    let quick = |s: &Session| s.active().unwrap().doc.quick_mask.as_ref().unwrap().surface.read_region(s.active().unwrap().doc.bounds());
    let before = quick(&s);
    s.execute(id, params.clone()).unwrap();
    assert_ne!(quick(&s), before, "{id}: the Quick Mask is filtered");
}

/// #10457 (CodeRabbit on #10469): an adjustment layer's targeted mask takes Liquify as it takes the
/// other filters (#780), though the layer has no pixels of its own.
#[test]
fn liquify_deforms_an_adjustment_layers_targeted_mask() {
    let stroke = json!({"strokes": [{"tool": "forwardWarp", "size": 30, "points": [[22, 25], [34, 25]]}]});
    filters_an_adjustment_layers_mask(LIQUIFY, &stroke);
}

/// #10457 (CodeRabbit on #10469): an adjustment layer's targeted mask takes the Camera Raw Filter as
/// it takes the other filters (#780). It still needs an RGB or Grayscale document.
#[test]
fn camera_raw_filters_an_adjustment_layers_targeted_mask() {
    filters_an_adjustment_layers_mask(crate::lens_cmds::RAW, &json!({"exposure": -1.5}));
    let mut s = adjustment_with_mask("cmyk");
    let raw = crate::lens_cmds::RAW;
    assert!(!s.is_enabled_with(raw, &json!({"target": "mask"})), "Camera Raw: not in CMYK, even on a mask");
    s.execute("channel.target", json!({"channel": "mask"})).unwrap();
    assert!(!s.is_enabled(raw), "Camera Raw: not in CMYK, even on a targeted mask");
}

/// #10457 (CodeRabbit on #10469): an alpha channel or the Quick Mask named in the params takes Liquify
/// and the Camera Raw Filter on an adjustment layer with the composite targeted, as it does when
/// targeted in the Channels panel; a pixel target there still needs pixels.
#[test]
fn dialog_filters_take_a_channel_named_in_their_params_on_an_adjustment_layer() {
    let stroke = json!({"strokes": [{"tool": "forwardWarp", "size": 30, "points": [[22, 25], [34, 25]]}]});
    for (id, params) in [(LIQUIFY, stroke), (crate::lens_cmds::RAW, json!({"exposure": -1.5}))] {
        let mut s = adjustment_with_mask("rgb");
        s.execute("select.rect", json!({"x": 20, "y": 15, "width": 30, "height": 20})).unwrap();
        s.execute("select.saveSelection", json!({})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        s.execute("channel.target", json!({"channel": "composite"})).unwrap();
        assert!(!s.is_enabled(id), "{id}: no pixels to filter on the layer itself");
        let mut explicit = params.clone();
        explicit["target"] = json!({"channel": 0});
        assert!(s.is_enabled_with(id, &explicit), "{id}: enabled on an alpha channel named in its params");
        let alpha = |s: &Session| s.active().unwrap().doc.channels[0].surface.read_region(s.active().unwrap().doc.bounds());
        let before = alpha(&s);
        s.execute(id, explicit).unwrap();
        assert_ne!(alpha(&s), before, "{id}: the alpha channel is filtered");
        let mut missing = params.clone();
        missing["target"] = json!({"channel": 5});
        assert!(!s.is_enabled_with(id, &missing), "{id}: no such alpha channel");
    }
    let mut s = adjustment_with_mask("cmyk");
    s.execute("select.rect", json!({"x": 20, "y": 15, "width": 30, "height": 20})).unwrap();
    s.execute("select.saveSelection", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    assert!(!s.is_enabled_with(crate::lens_cmds::RAW, &json!({"target": {"channel": 0}})), "Camera Raw: not in CMYK, even on a channel");
}

/// #10457 (CodeRabbit on #10469): Liquify naming its layer (`"layer"`) runs wherever it reads as
/// enabled: on an adjustment layer with its mask or an alpha channel targeted in the Channels
/// panel, the command judges the target the panel fills in, as `is_enabled_with` does.
#[test]
fn liquify_naming_its_layer_runs_wherever_it_is_enabled() {
    for target in [json!("mask"), json!(0)] {
        let mut s = adjustment_with_mask("rgb");
        s.execute("select.rect", json!({"x": 20, "y": 15, "width": 30, "height": 20})).unwrap();
        s.execute("select.saveSelection", json!({})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        s.execute("channel.target", json!({"channel": target})).unwrap();
        let layer = s.active().unwrap().active_layer.unwrap();
        let p = json!({"layer": layer.0, "strokes": [{"tool": "forwardWarp", "size": 30, "points": [[22, 25], [34, 25]]}]});
        assert!(s.is_enabled_with(LIQUIFY, &p), "{target}: enabled");
        let r = s.execute(LIQUIFY, p);
        assert!(r.is_ok(), "{target}: enabled, so it runs: {r:?}");
    }
}

/// #10457 (CodeRabbit on #10469): Camera Raw naming its layer (`"layer"`) with a mask targeted is
/// admitted by that layer, as it runs on that layer's mask: it runs exactly when the named layer
/// has a mask, whatever the active layer has, and is otherwise refused up front.
#[test]
fn camera_raw_naming_its_layer_is_admitted_by_that_layers_mask() {
    let raw = crate::lens_cmds::RAW;
    let mut s = session(8);
    let plain = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    // A flat grey over the whole layer: `edit.fill` belongs to another engine crate.
    s.edit("fill", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for y in 0..60 {
            for x in 0..80 {
                surf.write_pixel(x, y, &[0.5, 0.5, 0.5, 1.0]);
            }
        }
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 20, "y": 15, "width": 30, "height": 20})).unwrap();
    s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
    let masked = s.active().unwrap().active_layer.unwrap();
    for (active, named) in [(masked, plain), (plain, masked)] {
        s.execute("layer.select", json!({"layer": active.0})).unwrap();
        let ran = s.execute(raw, json!({"layer": named.0, "target": "mask", "exposure": -1.5}));
        assert_eq!(ran.is_ok(), named == masked, "active {active:?}, named {named:?}: runs iff the named layer has a mask: {ran:?}");
        if let Err(e) = ran {
            assert!(matches!(e, EngineError::Disabled(..)), "refused at admission: {e}");
        }
    }
}

/// The session's layer with a mask that reveals a 30×20 block at (20, 15).
fn session_with_mask() -> Session {
    let mut s = session(8);
    s.execute("select.rect", json!({"x": 20, "y": 15, "width": 30, "height": 20})).unwrap();
    s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
    s
}

fn active_mask(s: &Session) -> Surface {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap().surface.clone()
}

/// FredApps on #10469: Photoshop's Puppet Warp "works on image layers, layer masks, and vector
/// masks" (Adobe's help), so with the layer mask named in its params it warps the mask, which
/// stays a one-channel mask, and leaves the layer's pixels. A layer with no mask refuses the call
/// up front, with no history step.
#[test]
fn puppet_warp_warps_a_targeted_mask_and_refuses_a_missing_one() {
    let p = json!({"target": "mask", "pins": [{"src": [20, 20], "dst": [20, 20]}, {"src": [50, 30], "dst": [56, 34]}, {"src": [30, 35], "dst": [30, 35]}]});
    let mut s = session_with_mask();
    let (pixels, mask) = (active_surface(&s), active_mask(&s));
    s.execute(PUPPET, p.clone()).unwrap();
    let warped = active_mask(&s);
    assert_eq!(active_surface(&s), pixels, "the layer's pixels are untouched");
    assert_eq!(warped.format(), mask.format(), "the mask stays a one-channel mask");
    let canvas = s.active().unwrap().doc.bounds();
    assert_ne!(warped.read_region(canvas), mask.read_region(canvas), "the mask is warped");
    // The pins pull the revealed block's right side down: the strip it vacates along the block's
    // top edge takes the mask's default (black for Reveal Selection), not the white it held.
    let default = mask.default_pixel()[0];
    let vacated = Rect::new(40, 15, 50, 16);
    assert!(mask.read_region(vacated).iter().all(|&v| v != default), "the strip held content: {:?}", mask.read_region(vacated));
    assert!(warped.read_region(vacated).iter().all(|&v| v == default), "vacated: {:?}", warped.read_region(vacated));
    // No mask: refused before it runs, and nothing is recorded.
    let mut s = session(8);
    let (pixels, steps) = (active_surface(&s), s.active().unwrap().history.entries().len());
    assert!(!s.is_enabled_with(PUPPET, &p), "disabled on a layer without a mask");
    let err = s.execute(PUPPET, p).unwrap_err();
    assert!(matches!(&err, EngineError::Disabled(_, why) if why.contains("no layer mask")), "{err}");
    assert_eq!(s.active().unwrap().history.entries().len(), steps, "no history step");
    assert_eq!(active_surface(&s), pixels, "the layer's pixels are untouched");
}

/// FredApps on #10469: Adobe's help doesn't document Perspective Warp on a layer mask, so it keeps
/// what it did before #10469 with a `"target"`: it warps the layer, and its linked mask with it,
/// exactly as without one.
#[test]
fn perspective_warp_warps_the_layer_whatever_the_target() {
    let quad = json!({"planes": [{"src": [[10, 10], [60, 10], [60, 40], [10, 40]], "dst": [[14, 10], [60, 12], [58, 40], [10, 38]]}]});
    let mut targeted = quad.clone();
    targeted["target"] = json!("mask");
    let run = |p: &Value| {
        let mut s = session_with_mask();
        s.execute(PERSPECTIVE, p.clone()).unwrap();
        (active_surface(&s), active_mask(&s))
    };
    let pixels = active_surface(&session_with_mask());
    let (plain, mask) = run(&quad);
    assert_ne!(plain, pixels, "the layer is warped");
    assert!(run(&targeted) == (plain, mask), "a mask target changes nothing");
}

/// FredApps on #10469: with an alpha channel targeted in the Channels panel over a pixel layer, the
/// Camera Raw Filter filters the channel and leaves the layer's pixels.
#[test]
fn camera_raw_filters_an_alpha_channel_targeted_in_the_channels_panel() {
    let raw = crate::lens_cmds::RAW;
    let mut s = session(8);
    s.execute("select.rect", json!({"x": 20, "y": 15, "width": 30, "height": 20})).unwrap();
    s.execute("select.saveSelection", json!({})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": 0})).unwrap();
    let alpha = |s: &Session| s.active().unwrap().doc.channels[0].surface.read_region(s.active().unwrap().doc.bounds());
    let (pixels, before) = (active_surface(&s), alpha(&s));
    assert!(s.is_enabled(raw), "enabled on the targeted channel: {:?}", s.disabled_reason(raw));
    s.execute(raw, json!({"exposure": -1.5})).unwrap();
    assert_eq!(active_surface(&s), pixels, "the layer's pixels are untouched");
    assert_ne!(alpha(&s), before, "the alpha channel is filtered");
}

/// FredApps on #10469: once the composite is targeted again after Liquifying the layer mask,
/// Liquify deforms the layer's pixels and leaves the mask as it was.
#[test]
fn liquify_deforms_the_pixels_again_once_the_composite_is_targeted() {
    let stroke = json!({"strokes": [{"tool": "forwardWarp", "size": 30, "points": [[22, 25], [34, 25]]}]});
    let mut s = session_with_mask();
    s.execute("channel.target", json!({"channel": "mask"})).unwrap();
    let mask = active_mask(&s);
    s.execute(LIQUIFY, stroke.clone()).unwrap();
    assert_ne!(active_mask(&s), mask, "the targeted mask is deformed");
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    let (pixels, mask) = (active_surface(&s), active_mask(&s));
    s.execute(LIQUIFY, stroke).unwrap();
    assert_ne!(active_surface(&s), pixels, "the layer's pixels are deformed");
    assert_eq!(active_mask(&s), mask, "the mask is untouched");
}

/// CodeRabbit on #10469: with a smart object's filter mask named in the params, Liquify and the
/// Camera Raw Filter act on the smart object as the menu does (they're left out of
/// `follows_filter_mask`: in Photoshop they add a smart filter, they don't filter the filter mask),
/// so the filter mask stays as it was and a new smart filter records the edit.
#[test]
fn liquify_and_camera_raw_add_a_smart_filter_when_the_filter_mask_is_named() {
    let stroke = json!({"strokes": [{"tool": "forwardWarp", "size": 30, "points": [[22, 25], [34, 25]]}]});
    for (id, params) in [(LIQUIFY, stroke), (crate::lens_cmds::RAW, json!({"exposure": -1.5}))] {
        let mut s = session(8);
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        s.execute("filter.blur.gaussianBlur", json!({"radius": 3})).unwrap();
        // A black stroke down x = 30 gives the smart object a filter mask that isn't plain white.
        // (Written to the mask directly: `paint.stroke` belongs to another engine crate.)
        let layer = s.active().unwrap().active_layer.unwrap();
        s.edit("setup", |doc, _| {
            let mask = crate::smart_cmds::filter_mask_surface(doc, layer)?;
            let black = photocraft_raster::from_rgba(&mask.format(), [0.0, 0.0, 0.0, 1.0]);
            let r = Rect::new(26, 5, 8, 50);
            let data: Vec<f32> = (0..(r.width() * r.height()) as usize).flat_map(|_| black.iter().copied()).collect();
            mask.write_region(r, &data);
            crate::smart_cmds::refresh_after_filter_mask_edit(doc, layer)
        })
        .unwrap();
        let canvas = s.active().unwrap().doc.bounds();
        let filter_mask = |s: &Session| smart(s).filter_mask.expect("a filter mask").surface.read_region(canvas);
        let before = filter_mask(&s);
        let mut named = params.clone();
        named["target"] = json!("filterMask");
        s.execute(id, named).unwrap();
        assert!(filter_mask(&s) == before, "{id}: the filter mask is untouched");
        let commands: Vec<String> = smart(&s).smart_filters.iter().map(|f| f.command.clone()).collect();
        assert_eq!(commands, ["filter.blur.gaussianBlur", id], "{id}: added as a smart filter, as from the menu");
    }
}

#[test]
fn linked_mask_refusal_discards_the_successful_pixel_step() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let mut s = masked_session(8, &[(20, 24)]);
    let state = s.active().unwrap();
    let id = state.active_layer.unwrap();
    assert!(state.doc.layer(id).unwrap().mask.as_ref().unwrap().linked);
    let before = state.doc.clone();
    let history = state.history.past_len();
    let pixels_done = Arc::new(AtomicBool::new(false));
    let mask_called = Arc::new(AtomicBool::new(false));
    let (pixel_step, mask_step) = (pixels_done.clone(), pixels_done.clone());
    let mask_seen = mask_called.clone();
    let result = run_on_layer(
        &mut s,
        PERSPECTIVE,
        "Perspective Warp",
        &json!({}),
        true,
        Box::new(move |surf, _, _, _| {
            let mut changed = surf.clone();
            changed.write_pixel(0, 0, &[0.0, 0.0, 1.0, 1.0]);
            assert_ne!(changed.pixel(0, 0), surf.pixel(0, 0));
            pixel_step.store(true, Ordering::Relaxed);
            Ok(Some(changed))
        }),
        Some(Box::new(move |_, _, _| {
            assert!(mask_step.load(Ordering::Relaxed));
            mask_seen.store(true, Ordering::Relaxed);
            Err(photocraft_raster::AllocationError::SizeOverflow.into())
        })),
        None,
        |v| v,
    );
    assert!(matches!(result, Err(EngineError::Other(ref message)) if message.contains("not enough memory")));
    assert!(mask_called.load(Ordering::Relaxed));
    let after = s.active().unwrap();
    assert!(after.doc == before);
    assert_eq!(after.history.past_len(), history);
}
