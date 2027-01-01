use super::tests::{selection, session, surface};
use super::*;
use photocraft_color::SampleType;

#[test]
fn named_channel_move_keeps_the_requested_history_step_and_target() {
    let mut s = session(ColorMode::Rgb, SampleType::U16);
    s.execute("layer.new.layerFromBackground", json!({})).unwrap();
    s.execute("channel.target", json!({"channel":"green"})).unwrap();
    let before = surface(&s).clone();
    s.execute("layer.translate", json!({"dx":1, "stepName":"Free Transform"})).unwrap();
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Free Transform"));
    let after = surface(&s);
    assert_eq!(after.sample_channel(5, 2, 1), before.sample_channel(4, 2, 1));
    assert_eq!(after.sample_channel(5, 2, 0), before.sample_channel(5, 2, 0));
    assert!(s.undo());
    assert_eq!(surface(&s), &before);
}

#[test]
fn shifted_components_survive_beyond_sparse_source_edges_at_native_depth() {
    for mode in [ColorMode::Rgb, ColorMode::Cmyk, ColorMode::Lab] {
        for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
            for colors in [vec![1], vec![0, 2]] {
                for (dx, dy) in [(9, 2), (-263, -5)] {
                    let mut s = session(mode, depth);
                    s.execute("layer.new.layerFromBackground", json!({})).unwrap();
                    let source = Rect::new(254, 2, 259, 5);
                    s.edit("sparse native fixture", |doc, id| {
                        let dst = doc.layer_mut(id.unwrap()).unwrap().surface_mut().unwrap();
                        *dst = Surface::new(dst.format());
                        for y in source.y0..source.y1 {
                            for x in source.x0..source.x1 {
                                let mut pixel: Vec<_> = (0..dst.channels()).map(|c| (x - 253 + y + c as i32) as f32 / 12.0).collect();
                                if depth == SampleType::F32 {
                                    pixel[0] = if x % 2 == 0 { -0.0 } else { 1.75 };
                                    pixel[1] = -0.25;
                                }
                                dst.write_pixel(x, y, &pixel);
                            }
                        }
                        Ok(())
                    })
                    .unwrap();
                    let original = surface(&s).clone();
                    let frame = source.union(&source.translate(dx, dy));
                    let fmt = original.format();
                    let background = from_rgba(&fmt, s.tools.background);
                    let mut expected = original.clone();
                    for y in frame.y0..frame.y1 {
                        for x in frame.x0..frame.x1 {
                            let mut pixel = original.pixel(x, y);
                            for &c in &colors {
                                if source.contains(x - dx, y - dy) {
                                    pixel[c] = original.sample_channel(x - dx, y - dy, c);
                                } else if source.contains(x, y) {
                                    pixel[c] = background[c];
                                }
                            }
                            expected.write_pixel(x, y, &pixel);
                        }
                    }
                    s.execute("layer.translate", json!({"target":{"colors":colors},"dx":dx,"dy":dy})).unwrap();
                    assert_eq!(
                        surface(&s).try_to_interleaved(frame).unwrap(),
                        expected.try_to_interleaved(frame).unwrap(),
                        "{mode:?}/{depth:?}/{colors:?}/{dx}/{dy}"
                    );
                    s.undo();
                    assert_eq!(surface(&s), &original);
                    s.redo();
                    assert_eq!(surface(&s).try_to_interleaved(frame).unwrap(), expected.try_to_interleaved(frame).unwrap());
                }
            }
        }
    }
}

#[test]
fn selected_component_and_set_moves_carry_the_outline_once_regardless_of_carry_flag() {
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        for colors in [vec![0], vec![0, 2]] {
            for carry in [None, Some(false), Some(true)] {
                let mut s = session(ColorMode::Rgb, depth);
                s.execute("layer.new.layerFromBackground", json!({})).unwrap();
                selection(&mut s, 3);
                let before = s.active().unwrap().doc.clone();
                let old = before.selection.as_ref().unwrap();
                let expected = old.translated(2, -1, old.content_bounds());
                let mut params = json!({"target":{"colors":colors},"dx":2,"dy":-1});
                if let Some(carry) = carry {
                    params["selection"] = json!(carry);
                }
                let history = s.active().unwrap().history.past_len();
                s.execute("layer.translate", params).unwrap();
                assert_eq!(s.active().unwrap().doc.selection.as_ref(), Some(&expected));
                assert_eq!(s.active().unwrap().history.past_len(), history + 1);
                let moved = surface(&s).clone();
                s.undo();
                assert_eq!(s.active().unwrap().doc.selection, before.selection);
                assert_eq!(surface(&s), before.layers[0].surface().unwrap());
                s.redo();
                assert_eq!(s.active().unwrap().doc.selection.as_ref(), Some(&expected));
                assert_eq!(surface(&s), &moved);
            }
        }
    }
}

#[test]
fn unreachable_or_oversized_channel_moves_fail_without_pixel_or_history_changes() {
    let mut s = session(ColorMode::Rgb, SampleType::F32);
    s.execute("layer.new.layerFromBackground", json!({})).unwrap();
    for (dx, dy) in [(i32::MIN, 0), (i32::MAX, 0), (i32::MIN, i32::MAX), (100_000_000, 0)] {
        let before = s.active().unwrap().doc.clone();
        let history = s.active().unwrap().history.past_len();
        assert!(s.execute("layer.translate", json!({"target":{"colors":[0,2]},"dx":dx,"dy":dy})).is_err());
        assert!(std::sync::Arc::ptr_eq(&before, &s.active().unwrap().doc));
        assert_eq!(s.active().unwrap().history.past_len(), history);
    }
}

#[test]
fn preview_limits_use_the_same_native_bounds_and_budget_as_commit() {
    use photocraft_algo::transform::{Homography, WARP_REACH};
    let mut s = session(ColorMode::Rgb, SampleType::F32);
    let doc = &s.active().unwrap().doc;
    let id = s.active().unwrap().active_layer;
    let params = json!({"target":{"color":1}});
    let mut limits = AffinePreviewBounds::new(doc.clone(), id, &params, s.tools.background).unwrap();
    for h in
        [Homography([1.0, 0.0, f64::from(WARP_REACH) + 1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]), Homography([1000.0, 0.0, 0.0, 0.0, 1000.0, 0.0, 0.0, 0.0, 1.0])]
    {
        assert!(limits.check(&h).is_err());
    }
    s.edit("default-valued channel except one sample", |doc, id| {
        let surface = doc.layer_mut(id.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(0, 0, 12, 8), &[1.0, 1.0, 1.0, 1.0]);
        surface.write_pixel(0, 0, &[1.0, 0.25, 1.0, 1.0]);
        Ok(())
    })
    .unwrap();
    let doc = &s.active().unwrap().doc;
    let h = Homography([200_000.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
    assert!(
        crate::transform_cmds::check_channel_geometry(
            Rect::new(0, 0, 12, 8),
            PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false),
            &h,
            Some(Rect::new(0, 0, 12, 8))
        )
        .is_err()
    );
    let mut limits = AffinePreviewBounds::new(doc.clone(), id, &params, s.tools.background).unwrap();
    assert!(limits.check(&h).is_ok(), "a conservative frame must not refuse a valid sparse channel");
}

#[test]
fn native_writeback_union_is_priced_before_affine_and_warp_previews_or_commits() {
    use photocraft_color::Color;
    use photocraft_doc::{Document, Size};
    use photocraft_geom::warp::{BezierMesh, Warp};
    let mut s = crate::session();
    let mut doc = Document::with_background("union limits", Size::new(3000, 1000), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let rect = doc.bounds();
    doc.layers[0].surface_mut().unwrap().fill_rect(rect, &[0.25, 0.5, 0.75, 1.0]);
    s.add_document(doc, None);
    let st = s.active().unwrap();
    let before = st.doc.clone();
    let layer = st.active_layer;
    let params = json!({"target":{"colors":[0,2]}});
    let mut limits = AffinePreviewBounds::new(before.clone(), layer, &params, s.tools.background).unwrap();
    let h = photocraft_algo::transform::Homography([1.0, 0.0, 100_000.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
    assert!(limits.check(&h).is_err());
    assert!(s.execute("edit.transform", json!({"target":{"colors":[0,2]},"dx":100_000})).is_err());
    let rect = [0.0, 0.0, 3000.0, 1000.0];
    let warp = Warp::custom(BezierMesh::identity(rect, 1, 1).map_points(|[x, y]| [x + 100_000.0, y]), rect);
    assert!(crate::warp_cmds::check_channel_warp_geometry(&before, layer, &params, rect, &warp).is_err());
    assert!(s.execute("edit.transform.warp", json!({"target":{"colors":[0,2]},"warp":warp})).is_err());
    assert!(std::sync::Arc::ptr_eq(&before, &s.active().unwrap().doc));
}

#[test]
fn pattern_channel_moves_wrap_native_samples_and_preserve_other_encoded_components() {
    for mode in [ColorMode::Rgb, ColorMode::Cmyk, ColorMode::Lab] {
        for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
            for colors in [vec![0], vec![0, 2]] {
                for (dx, dy) in [(2_i32, 1_i32), (-14, -9), (12, 8)] {
                    let mut s = session(mode, depth);
                    s.execute("layer.new.layerFromBackground", json!({})).unwrap();
                    s.edit("native wrap sentinels", |doc, active| {
                        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
                        surface.write_pixel(-1, 3, &vec![0.7; surface.channels()]);
                        if depth == SampleType::F32 {
                            let mut pixel = surface.pixel(5, 3);
                            pixel[0] = -0.0;
                            pixel[1] = f32::from_bits(0x7fc0_1234);
                            pixel[2] = 1.75;
                            surface.write_pixel(5, 3, &pixel);
                        }
                        Ok(())
                    })
                    .unwrap();
                    let before = surface(&s).clone();
                    let fmt = before.format();
                    let bounds = s.active().unwrap().doc.bounds();
                    let original = before.try_to_interleaved(bounds).unwrap();
                    let history = s.active().unwrap().history.past_len();
                    s.execute("layer.translate", json!({"target":{"colors":colors},"dx":dx,"dy":dy,"wrap":true})).unwrap();
                    let actual = surface(&s).try_to_interleaved(bounds).unwrap();
                    let outside = Rect::new(-2, 0, 0, 8);
                    assert_eq!(surface(&s).try_to_interleaved(outside).unwrap(), before.try_to_interleaved(outside).unwrap());
                    let bytes = depth.bytes();
                    let bpp = fmt.bytes_per_pixel();
                    for y in 0..8 {
                        for x in 0..12 {
                            let dest = (y * 12 + x) as usize * bpp;
                            let source = (((y - dy).rem_euclid(8) * 12) + (x - dx).rem_euclid(12)) as usize * bpp;
                            for c in 0..fmt.channels() {
                                let from = if colors.contains(&c) { source } else { dest };
                                assert_eq!(
                                    &actual[dest + c * bytes..dest + (c + 1) * bytes],
                                    &original[from + c * bytes..from + (c + 1) * bytes],
                                    "{mode:?}/{depth:?}/{colors:?}/{dx}/{dy}/{x}/{y}/{c}"
                                );
                            }
                        }
                    }
                    assert_eq!(s.active().unwrap().history.past_len(), history + usize::from((dx.rem_euclid(12), dy.rem_euclid(8)) != (0, 0)));
                    if surface(&s) != &before {
                        let moved = surface(&s).clone();
                        assert!(s.undo());
                        assert_eq!(surface(&s), &before);
                        assert!(s.redo());
                        assert_eq!(surface(&s), &moved);
                    }
                }
            }
        }
    }
}

#[test]
fn single_selected_move_changes_only_selected_channel_samples_and_moves_outline_once() {
    for mode in [ColorMode::Rgb, ColorMode::Cmyk, ColorMode::Lab] {
        for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
            for kind in [1, 2, 3] {
                let mut s = session(mode, depth);
                selection(&mut s, kind);
                s.execute("channel.target", json!({"channel":{"color":0}})).unwrap();
                let before = s.active().unwrap().doc.clone();
                let original = surface(&s).clone();
                let mut oracle = crate::session();
                oracle.tools.background = s.tools.background;
                oracle.add_document((*before).clone(), None);
                oracle.execute("edit.transform", json!({"target":{"color":0},"dx":3,"dy":1,"interpolation":"nearest"})).unwrap();
                s.execute("layer.translate", json!({"dx":3,"dy":1,"selection":true})).unwrap();
                let bounds = before.bounds().union(&surface(&s).content_bounds());
                assert_eq!(surface(&s).try_to_interleaved(bounds).unwrap(), surface(&oracle).try_to_interleaved(bounds).unwrap(), "{mode:?}/{depth:?}/{kind}");
                assert_eq!(s.active().unwrap().doc.selection, oracle.active().unwrap().doc.selection);
                assert!(s.active().unwrap().doc.is_background(s.active().unwrap().active_layer.unwrap()));
                assert!(s.undo());
                assert_eq!(surface(&s), &original);
                assert_eq!(s.active().unwrap().doc.selection, before.selection);
            }
        }
    }
}

#[test]
fn selected_wrapped_components_match_coverage_math_and_leave_off_canvas_samples_untouched() {
    for mode in [ColorMode::Rgb, ColorMode::Cmyk, ColorMode::Lab] {
        for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
            for colors in [vec![0], vec![0, 2]] {
                for coverage in [1.0, 0.5] {
                    let mut s = session(mode, depth);
                    s.tools.background = [0.2, 0.4, 0.6, 1.0];
                    s.edit("wrap selection", |doc, active| {
                        let source = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
                        source.write_pixel(-1, 3, &vec![0.7; source.channels()]);
                        let mut sel = Surface::new(PixelFormat::new(ColorMode::Grayscale, depth, false));
                        sel.fill_rect(Rect::new(10, 2, 12, 5), &[coverage]);
                        sel.write_pixel(-1, 3, &[coverage]);
                        doc.selection = Some(sel);
                        Ok(())
                    })
                    .unwrap();
                    let before = s.active().unwrap().doc.clone();
                    let original = surface(&s).clone();
                    let sel = before.selection.as_ref().unwrap();
                    let space = photocraft_compose::cmyk_space(&before);
                    let fill = photocraft_color::convert::with_cmyk_space(space.as_ref(), || from_rgba(&original.format(), s.tools.background));
                    let fill = Surface::with_default(original.format(), &fill).pixel(0, 0);
                    // Quantize the cleared samples at native depth before blending the lifted
                    // coverage, independently of the transform/Move implementations.
                    let mut rest = original.clone();
                    for y in 0..8 {
                        for x in 0..12 {
                            let a = sel.sample_channel(x, y, 0);
                            let mut pixel = original.pixel(x, y);
                            for &c in &colors {
                                pixel[c] = pixel[c] * (1.0 - a) + fill[c] * a;
                            }
                            rest.write_pixel(x, y, &pixel);
                        }
                    }
                    let mut expected = original.clone();
                    for y in 0..8 {
                        for x in 0..12 {
                            let (sx, sy) = ((x - 3_i32).rem_euclid(12), (y - 1_i32).rem_euclid(8));
                            let a = sel.sample_channel(sx, sy, 0);
                            let mut pixel = original.pixel(x, y);
                            for &c in &colors {
                                pixel[c] = original.sample_channel(sx, sy, c) * a + rest.sample_channel(x, y, c) * (1.0 - a);
                            }
                            expected.write_pixel(x, y, &pixel);
                        }
                    }
                    let history = s.active().unwrap().history.past_len();
                    s.execute("layer.translate", json!({"target":{"colors":colors},"dx":-9,"dy":-7,"selection":true,"wrap":true})).unwrap();
                    let area = Rect::new(-2, -1, 15, 10);
                    assert_eq!(
                        surface(&s).try_to_interleaved(area).unwrap(),
                        expected.try_to_interleaved(area).unwrap(),
                        "{mode:?}/{depth:?}/{colors:?}/{coverage}"
                    );
                    let moved_selection = s.active().unwrap().doc.selection.as_ref().unwrap();
                    for y in 0..8 {
                        for x in 0..12 {
                            assert_eq!(moved_selection.sample_channel(x, y, 0), sel.sample_channel((x - 3_i32).rem_euclid(12), (y - 1_i32).rem_euclid(8), 0));
                        }
                    }
                    assert_eq!(moved_selection.sample_channel(-1, 3, 0), sel.sample_channel(-1, 3, 0));
                    assert_eq!(s.active().unwrap().history.past_len(), history + 1);
                    assert!(s.undo());
                    assert_eq!(surface(&s), &original);
                    assert_eq!(s.active().unwrap().doc.selection, before.selection);
                    assert!(s.redo());
                    assert_eq!(surface(&s).try_to_interleaved(area).unwrap(), expected.try_to_interleaved(area).unwrap());
                }
            }
        }
    }
}

#[test]
fn floating_channel_offsets_preserve_the_source_until_a_single_drop() {
    for mode in [ColorMode::Rgb, ColorMode::Cmyk, ColorMode::Lab] {
        for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
            for copy in [false, true] {
                for target in [json!({"color":0}), json!({"colors":[0,2]})] {
                    let mut s = session(mode, depth);
                    selection(&mut s, 3);
                    s.tools.background = [0.2, 0.6, 0.4, 1.0];
                    let st = s.active().unwrap();
                    let (before, history) = (st.doc.clone(), st.history.past_len());
                    let mut expected = (*before).clone();
                    let move_target = channel_move::MoveTarget::resolve(&s, &json!({"target":target})).unwrap().unwrap();
                    move_target.apply(&mut expected, (3, 1), s.tools.background, None, copy).unwrap();

                    let start = json!({"target":target, "dx":1, "copy":copy});
                    assert!(s.is_enabled_with("select.float", &start));
                    s.execute("select.float", start).unwrap();
                    s.tools.background = [1.0; 4];
                    let r = s.execute("select.float", json!({"dx":2,"dy":1})).unwrap();
                    assert_eq!(r["offset"], json!([3, 1]));
                    let st = s.active().unwrap();
                    assert!(std::sync::Arc::ptr_eq(&st.doc, &before));
                    assert_eq!(st.history.past_len(), history);
                    let shown = crate::float_cmds::displayed(st, (0, 0)).unwrap();
                    assert_eq!(shown.layers, expected.layers);
                    assert_ne!(shown.layers, before.layers);
                    assert_eq!(crate::float_cmds::selection_after_drop(st).as_deref(), expected.selection.as_ref());

                    s.execute("select.drop", json!({})).unwrap();
                    let st = s.active().unwrap();
                    assert_eq!(st.history.past_len(), history + 1);
                    assert_eq!(st.doc.layers, shown.layers);
                    assert_eq!(st.doc.selection, expected.selection);
                    assert!(s.undo());
                    assert_eq!(s.active().unwrap().doc.layers, before.layers);
                    assert_eq!(s.active().unwrap().doc.selection, before.selection);
                    assert!(s.redo());
                    assert_eq!(s.active().unwrap().doc.layers, shown.layers);
                }
            }
        }
    }
}

#[test]
fn float_follows_the_panel_and_refuses_retargeting_without_changing_the_pending_move() {
    let mut s = session(ColorMode::Rgb, SampleType::U16);
    s.execute("channel.target", json!({"channel":"red"})).unwrap();
    assert!(!s.is_enabled("select.float"));
    selection(&mut s, 2);
    let before = s.active().unwrap().doc.clone();
    let history = s.active().unwrap().history.past_len();
    assert!(s.is_enabled("select.float"));
    s.execute("select.float", json!({"dx":2})).unwrap();
    for params in [json!({"layer":999999,"dx":1}), json!({"layers":[1,2],"dx":1})] {
        assert!(s.execute("select.float", params).is_err());
    }
    for target in [json!("pixels"), json!({"color":1}), json!({"channel":0}), json!("typo"), json!({"color":99})] {
        let p = json!({"target":target,"dx":1});
        assert!(!s.is_enabled_with("select.float", &p));
        assert!(s.execute("select.float", p).is_err());
    }
    let st = s.active().unwrap();
    let shown = crate::float_cmds::displayed(st, (0, 0)).unwrap();
    let id = st.active_layer.unwrap();
    let src = surface(&s);
    let dst = shown.layer(id).unwrap().surface().unwrap();
    assert_eq!(dst.sample_channel(4, 2, 0), src.sample_channel(2, 2, 0));
    for k in 1..4 {
        assert_eq!(dst.sample_channel(4, 2, k), src.sample_channel(4, 2, k));
    }
    s.execute("edit.undo", json!({})).unwrap();
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_none());
    assert!(std::sync::Arc::ptr_eq(&before, &s.active().unwrap().doc));
    assert_eq!(s.active().unwrap().history.past_len(), history);
    // An explicit pixel target deliberately keeps the existing full-pixel operation.
    s.execute("select.float", json!({"target":"pixels","dx":2})).unwrap();
    for target in ["vectorMask", "filterMask"] {
        assert!(s.execute("select.float", json!({"target":target,"dx":1})).is_err());
    }
    assert_eq!(crate::float_cmds::floating(s.active().unwrap()).unwrap().offset, (2, 0));
    let shown = crate::float_cmds::displayed(s.active().unwrap(), (0, 0)).unwrap();
    assert_eq!(shown.layer(id).unwrap().surface().unwrap().sample_channel(2, 2, 1), 1.0);
}

#[test]
fn saved_channel_float_requires_no_layer_and_can_drop_implicitly() {
    let mut s = session(ColorMode::Rgb, SampleType::U8);
    s.execute("channel.new", json!({"name":"alpha"})).unwrap();
    s.edit("mark", |doc, _| {
        doc.channels[0].surface.write_pixel(2, 2, &[1.0]);
        doc.selection = Some(Surface::with_default(PixelFormat::GRAY8, &[1.0]));
        Ok(())
    })
    .unwrap();
    s.active_mut().unwrap().set_active_layer(None);
    let before = s.active().unwrap().doc.clone();
    let res = s.execute("select.float", json!({"target":{"channel":0},"dx":3,"copy":true})).unwrap();
    assert!(res["layer"].is_null());
    let st = s.active().unwrap();
    assert_eq!(crate::float_cmds::selection_after_drop(st).unwrap().content_bounds(), before.bounds().translate(3, 0));
    s.execute("select.deselect", json!({})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.doc.layers, before.layers);
    assert_eq!(st.doc.channels[0].surface.sample_channel(2, 2, 0), 1.0);
    assert_eq!(st.doc.channels[0].surface.sample_channel(5, 2, 0), 1.0);
    assert!(st.doc.selection.is_none());
}

#[test]
fn float_rejects_bad_targets_and_locked_components_before_lifting() {
    let mut s = session(ColorMode::Rgb, SampleType::U8);
    selection(&mut s, 1);
    s.edit("lock", |doc, id| {
        doc.layer_mut(id.unwrap()).unwrap().locks.pixels = true;
        Ok(())
    })
    .unwrap();
    let before = s.active().unwrap().doc.clone();
    for target in [
        json!({"color":0}),
        json!({"channel":999}),
        json!("quickMask"),
        json!({"color":0,"channel":0}),
        json!("vectorMask"),
        json!("filterMask"),
        json!("unknown"),
    ] {
        let p = json!({"target":target,"dx":2});
        assert!(!s.is_enabled_with("select.float", &p));
        assert!(s.execute("select.float", p).is_err());
        assert!(crate::float_cmds::floating(s.active().unwrap()).is_none());
        assert!(std::sync::Arc::ptr_eq(&before, &s.active().unwrap().doc));
    }
}

#[test]
fn quick_mask_float_rejects_bad_copy_or_oversized_offset_without_losing_the_pending_move() {
    let mut s = session(ColorMode::Rgb, SampleType::U16);
    s.execute("select.editInQuickMaskMode", json!({"on":true})).unwrap();
    s.edit("pattern", |doc, _| {
        doc.quick_mask.as_mut().unwrap().surface.fill_rect(Rect::new(2, 2, 4, 5), &[0.4]);
        Ok(())
    })
    .unwrap();
    selection(&mut s, 2);
    let st = s.active().unwrap();
    let before = st.doc.clone();
    assert!(s.execute("select.float", json!({"dx":1,"copy":"true"})).is_err());
    s.execute("select.float", json!({"dx":2})).unwrap();
    assert!(s.execute("select.float", json!({"dx":10000000,"dy":10000000})).is_err());
    let st = s.active().unwrap();
    assert_eq!(crate::float_cmds::floating(st).unwrap().offset, (2, 0));
    let shown = crate::float_cmds::displayed(st, (0, 0)).unwrap();
    assert_ne!(shown.quick_mask, before.quick_mask);
    s.execute("select.drop", json!({})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.doc.layers, before.layers);
    assert_eq!(st.doc.quick_mask, shown.quick_mask);
    assert_eq!(st.doc.selection, shown.selection);
}

#[test]
fn implicit_canvas_selection_matches_bounded_coverage_for_native_move() {
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        for colors in [vec![0], vec![0, 2]] {
            for coverage in [0.25, 1.0] {
                for hole in [false, true] {
                    for wrap in [false, true] {
                        let mut implicit = session(ColorMode::Rgb, depth);
                        let mut bounded = session(ColorMode::Rgb, depth);
                        for (s, default) in [(&mut implicit, true), (&mut bounded, false)] {
                            s.edit("equivalent coverage", |doc, _| {
                                let fmt = PixelFormat::new(ColorMode::Grayscale, depth, false);
                                let mut mask = if default { Surface::with_default(fmt, &[coverage]) } else { Surface::new(fmt) };
                                if !default {
                                    mask.fill_rect(doc.bounds(), &[coverage]);
                                }
                                if hole {
                                    mask.fill_rect(Rect::new(3, 2, 6, 4), &[0.0]);
                                }
                                doc.selection = Some(mask);
                                Ok(())
                            })
                            .unwrap();
                            let before = s.active().unwrap().doc.clone();
                            s.execute("layer.translate", json!({"target":{"colors":colors},"dx":2,"dy":1,"wrap":wrap})).unwrap();
                            let moved = s.active().unwrap().doc.clone();
                            assert!(s.undo());
                            assert_eq!(s.active().unwrap().doc.layers, before.layers);
                            assert_eq!(s.active().unwrap().doc.selection, before.selection);
                            assert!(s.redo());
                            assert_eq!(s.active().unwrap().doc.layers, moved.layers);
                            assert_eq!(s.active().unwrap().doc.selection, moved.selection);
                        }
                        let area = Rect::new(-2, -2, 16, 12);
                        assert_eq!(
                            surface(&implicit).try_to_interleaved(area).unwrap(),
                            surface(&bounded).try_to_interleaved(area).unwrap(),
                            "{depth:?}/{colors:?}/{coverage}/{hole}/{wrap}"
                        );
                        assert_eq!(
                            implicit.active().unwrap().doc.selection,
                            bounded.active().unwrap().doc.selection,
                            "the same coverage moves its outline once"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn off_canvas_float_uses_the_swatch_only_for_the_cut_and_preserves_the_gap() {
    for copy in [false, true] {
        for red in [0.25, 1.0] {
            let mut s = session(ColorMode::Rgb, SampleType::F32);
            s.tools.background = [1.0; 4];
            s.edit("edge", |doc, active| {
                doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().write_pixel(11, 2, &[red, 0.5, 0.6, 1.0]);
                Ok(())
            })
            .unwrap();
            s.execute("select.rect", json!({"x":11,"y":2,"width":1,"height":1})).unwrap();
            let original = surface(&s).clone();
            let params = json!({"target":{"color":0},"dx":5,"copy":copy});
            s.execute("select.float", params.clone()).unwrap();
            let preview = crate::float_cmds::displayed(s.active().unwrap(), (0, 0)).unwrap();
            s.execute("select.drop", json!({})).unwrap();
            let moved = surface(&s).clone();
            assert_eq!(preview.layers, s.active().unwrap().doc.layers);
            assert_eq!(moved.sample_channel(11, 2, 0), if copy { red } else { 1.0 });
            assert_eq!(moved.sample_channel(16, 2, 0), red);
            for (x, y) in [(12, 2), (14, 5), (16, 6)] {
                assert_eq!(moved.sample_channel(x, y, 0), original.sample_channel(x, y, 0));
            }
            for k in 1..4 {
                assert_eq!(moved.sample_channel(16, 2, k), original.sample_channel(16, 2, k));
            }
            assert!(s.undo());
            s.execute("layer.translate", params).unwrap();
            assert_eq!(surface(&s), &moved);
        }
    }
}

#[test]
fn both_moves_check_the_resulting_colour_extent_before_replacing_a_valid_offset() {
    let mut s = session(ColorMode::Rgb, SampleType::U8);
    s.edit("larger canvas", |doc, _| {
        doc.size = photocraft_geom::Size::new(1024, 1024);
        Ok(())
    })
    .unwrap();
    selection(&mut s, 2);
    let far = json!({"target":{"color":0}, "dx":120000, "copy":true});
    // The thin selection fits. The resulting layer extent would exceed 100 MP.
    let before = s.active().unwrap().doc.clone();
    let bounds = before.selection.as_ref().unwrap().content_bounds();
    assert!(crate::channel_cmds::color_move_destination(bounds, 120000, 0).is_ok());
    assert!(s.execute("layer.translate", far.clone()).is_err());
    assert!(s.execute("select.float", far.clone()).is_err());
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_none());

    s.execute("select.float", json!({"target":{"color":0},"dx":6,"copy":true})).unwrap();
    assert!(s.execute("select.float", far).is_err());
    let st = s.active().unwrap();
    assert_eq!(crate::float_cmds::floating(st).unwrap().offset, (6, 0));
    assert!(std::sync::Arc::ptr_eq(&before, &st.doc));
    let shown = crate::float_cmds::displayed(st, (0, 0)).unwrap();
    let original = surface(&s).sample_channel(2, 2, 0);
    s.execute("select.drop", json!({})).unwrap();
    assert_eq!(surface(&s).sample_channel(8, 2, 0), original);
    assert_eq!(s.active().unwrap().doc.layers, shown.layers);
}

#[test]
fn off_canvas_cut_budget_includes_the_source_but_a_copy_only_writes_the_destination() {
    let mut s = session(ColorMode::Rgb, SampleType::U8);
    s.tools.background = [1.0; 4];
    s.edit("far selection", |doc, _| {
        doc.size = photocraft_geom::Size::new(1024, 1024);
        let mut selection = Surface::new(PixelFormat::GRAY8);
        selection.fill_rect(Rect::new(120002, 2, 120004, 4), &[1.0]);
        doc.selection = Some(selection);
        Ok(())
    })
    .unwrap();
    let before = s.active().unwrap().doc.clone();
    for id in ["layer.translate", "select.float"] {
        assert!(s.execute(id, json!({"target":{"color":0},"dx":-120000})).is_err());
    }
    let st = s.active().unwrap();
    assert!(crate::float_cmds::floating(st).is_none());
    assert!(std::sync::Arc::ptr_eq(&before, &st.doc));

    // Returning to the original coverage writes nothing, even when storing
    // the copy out there would put the layer over the working-area limit.
    let history = st.history.past_len();
    s.execute("select.float", json!({"target":{"color":0},"dx":-120000,"copy":true})).unwrap();
    let returned = crate::float_cmds::displayed(s.active().unwrap(), (120000, 0)).unwrap();
    assert_eq!(returned, *before);
    let result = s.execute("select.float", json!({"dx":120000})).unwrap();
    assert_eq!(result["offset"], json!([0, 0]));
    s.execute("select.drop", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc, before);
    assert_eq!(s.active().unwrap().history.past_len(), history);

    // The second call omits copy. The pending copy must not turn into a cut.
    s.execute("select.float", json!({"target":{"color":0},"dx":-120000,"copy":true})).unwrap();
    s.execute("select.float", json!({"dx":1})).unwrap();
    let shown = crate::float_cmds::displayed(s.active().unwrap(), (0, 0)).unwrap();
    s.execute("select.drop", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.layers, shown.layers);
    assert_eq!(s.active().unwrap().doc.selection.as_ref().unwrap().content_bounds(), Rect::new(3, 2, 5, 4));
}

fn over_budget_selection() -> Session {
    let mut s = session(ColorMode::Rgb, SampleType::F32);
    s.edit("sparse large canvas", |doc, _| {
        doc.size = photocraft_geom::Size::new(2048, 2048);
        doc.selection = Some(Surface::with_default(PixelFormat::GRAY8, &[1.0]));
        Ok(())
    })
    .unwrap();
    s
}

#[test]
fn an_over_budget_float_is_rejected_before_it_can_block_the_next_command() {
    let mut s = over_budget_selection();
    let before = s.active().unwrap().doc.clone();
    let err = s.execute("select.float", json!({"target":{"colors":[0,2]}, "dx":1})).unwrap_err();
    assert!(err.to_string().contains("Memory Usage"));
    let st = s.active().unwrap();
    assert!(crate::float_cmds::floating(st).is_none());
    assert!(std::sync::Arc::ptr_eq(&before, &st.doc));
    s.execute("select.deselect", json!({})).unwrap();
}

#[test]
fn wrapped_selected_noop_matches_commit_without_materializing_over_budget_sources() {
    let mut s = over_budget_selection();
    let st = s.active().unwrap();
    let before = st.doc.clone();
    let history = st.history.past_len();
    let id = st.active_layer.unwrap();
    let colors = crate::color_channels::ColorChannels::from_indices([0, 2], 3).unwrap();
    // The fixture exceeds the test's 20 MiB Memory Usage limit, without allocating those planes.
    assert!(retained_source_bytes(&before, Some(id), &json!({"target":colors.params()})).unwrap_err().to_string().contains("Memory Usage"));
    let mut preview = (*before).clone();
    crate::channel_cmds::move_color_channels_wrapping(&mut preview, id, colors, 2048, 0, s.tools.background, Some(before.bounds())).unwrap();
    assert_eq!(preview.layers, before.layers);
    assert_eq!(preview.selection, before.selection);
    s.execute("layer.translate", json!({"target":colors.params(),"dx":2048,"wrap":true})).unwrap();
    assert!(std::sync::Arc::ptr_eq(&before, &s.active().unwrap().doc));
    assert_eq!(s.active().unwrap().history.past_len(), history);
}

fn float_saved_selection(s: &mut Session, copy: bool) -> Document {
    let st = s.active().unwrap();
    let (before, history) = (st.doc.clone(), st.history.past_len());
    assert!(s.is_enabled("select.float"));
    s.execute("select.float", json!({"dx": 2, "copy": copy})).unwrap();
    let preview = crate::float_cmds::displayed(s.active().unwrap(), (0, 0)).unwrap();
    assert!(std::sync::Arc::ptr_eq(&before, &s.active().unwrap().doc));
    s.execute("select.drop", json!({})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.doc.layers, before.layers);
    assert_eq!(st.doc.channels, preview.channels);
    assert_eq!(st.doc.selection, preview.selection);
    assert_eq!(st.history.past_len(), history + 1);
    assert!(s.undo());
    preview
}

#[test]
fn saved_channels_move_and_copy_feathered_native_samples_in_one_step() {
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        for spot in [false, true] {
            for copy in [false, true] {
                let mut s = session(ColorMode::Rgb, depth);
                s.execute("channel.new", json!({"name":"Untouched","fill":"white"})).unwrap();
                if spot {
                    super::tests::add_spot(&mut s, "Target");
                } else {
                    s.execute("channel.new", json!({"name":"Target"})).unwrap();
                }
                let target = s.active().unwrap().doc.channels.iter().position(|ch| ch.name == "Target").unwrap();
                let other = 1 - target;
                s.edit("scalar fixture", |doc, _| {
                    let channel = &mut doc.channels[target].surface;
                    for (x, v) in [(2, 0.8), (3, 0.4), (4, 0.2), (5, 0.6)] {
                        channel.write_pixel(x, 2, &[v]);
                    }
                    let mut selection = Surface::new(PixelFormat::GRAY8);
                    selection.write_pixel(2, 2, &[1.0]);
                    selection.write_pixel(3, 2, &[0.5]);
                    selection.write_pixel(4, 2, &[1.0]);
                    doc.selection = Some(selection);
                    Ok(())
                })
                .unwrap();
                s.execute("channel.target", json!({"channel":"Target"})).unwrap();
                let (before, history, view) = {
                    let st = s.active().unwrap();
                    (st.doc.clone(), st.history.past_len(), st.channel_view.clone())
                };
                let preview = float_saved_selection(&mut s, copy);
                assert!(s.execute("layer.translate", json!({"target":{"channel":99}, "dx":2,"copy":copy})).is_err());
                assert_eq!(s.active().unwrap().doc.channels, before.channels);
                assert_eq!(s.active().unwrap().doc.selection, before.selection);
                s.execute("layer.translate", json!({"dx":2, "copy":copy})).unwrap();
                assert_eq!(s.active().unwrap().doc.channels, preview.channels);
                assert_eq!(s.active().unwrap().doc.selection, preview.selection);
                let st = s.active().unwrap();
                assert_eq!(st.doc.layers, before.layers);
                assert_eq!(st.doc.channels[other], before.channels[other]);
                assert_eq!(st.channel_view, view);
                assert_eq!(st.history.past_len(), history + 1);
                let original = &before.channels[target].surface;
                let result = &st.doc.channels[target].surface;
                let sample = |x| original.sample_channel(x, 2, 0);
                let strength = before.selection.as_ref().unwrap().sample_channel(3, 2, 0);
                let expected = [
                    if copy { sample(2) } else { 0.0 },
                    if copy { sample(3) } else { sample(3) * (1.0 - strength) },
                    sample(2),
                    sample(3) * strength + sample(5) * (1.0 - strength),
                    sample(4),
                ];
                for (x, expected) in (2..7).zip(expected) {
                    assert!((result.sample_channel(x, 2, 0) - expected).abs() <= 1.0 / 255.0, "{depth:?}/{spot}/{copy}: x={x}");
                }
                assert_eq!(st.doc.selection.as_ref().unwrap().content_bounds(), Rect::new(4, 2, 7, 3));
                let after = st.doc.clone();
                assert!(s.undo());
                assert_eq!(s.active().unwrap().doc.channels, before.channels);
                assert_eq!(s.active().unwrap().doc.selection, before.selection);
                assert!(s.redo());
                assert_eq!(s.active().unwrap().doc.channels, after.channels);
            }
        }
    }
}

#[test]
fn copying_selected_colour_sets_preserves_unedited_encoded_samples_across_modes() {
    for mode in [ColorMode::Rgb, ColorMode::Cmyk, ColorMode::Lab] {
        for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
            for selected in [&[0][..], &[0, 2][..]] {
                let mut s = session(mode, depth);
                selection(&mut s, 2);
                let before = surface(&s).clone();
                let area = Rect::new(0, 0, 12, 8);
                let mut expected = before.clone();
                for y in 2..5 {
                    for x in 2..6 {
                        let source = before.pixel(x, y);
                        let mut pixel = before.pixel(x + 2, y + 1);
                        for &k in selected {
                            pixel[k] = source[k];
                        }
                        expected.write_pixel(x + 2, y + 1, &pixel);
                    }
                }
                s.execute("layer.translate", json!({"target":{"colors":selected},"dx":2,"dy":1,"copy":true})).unwrap();
                assert_eq!(surface(&s).try_to_interleaved(area).unwrap(), expected.try_to_interleaved(area).unwrap(), "{mode:?}/{depth:?}/{selected:?}");
                assert_eq!(s.active().unwrap().doc.selection.as_ref().unwrap().content_bounds(), Rect::new(4, 3, 8, 6));
                assert!(s.undo());
                assert_eq!(surface(&s), &before);
            }
        }
    }
}

#[test]
fn a_linked_raster_mask_move_preserves_the_host_and_fills_from_the_background_swatch() {
    let mut s = session(ColorMode::Rgb, SampleType::U16);
    s.execute("layer.new.layerFromBackground", json!({})).unwrap();
    selection(&mut s, 2);
    s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
    s.execute("channel.target", json!({"channel":"mask"})).unwrap();
    s.execute("tools.setColors", json!({"background":[0.25,0.25,0.25,1.0]})).unwrap();
    selection(&mut s, 2);
    let before = surface(&s).clone();
    s.execute("layer.translate", json!({"dx":5})).unwrap();
    let st = s.active().unwrap();
    let mask = st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap();
    assert!(mask.linked);
    let fill = from_rgba(&mask.surface.format(), [0.25, 0.25, 0.25, 1.0])[0];
    assert!((mask.surface.sample_channel(2, 2, 0) - fill).abs() <= 1.0 / 255.0);
    assert_eq!(mask.surface.sample_channel(7, 2, 0), 1.0);
    assert_eq!(&before, surface(&s));
}

#[test]
fn a_malformed_channel_surface_cannot_leave_an_undroppable_float() {
    let mut s = session(ColorMode::Rgb, SampleType::U8);
    s.execute("channel.new", json!({"name":"alpha"})).unwrap();
    s.execute("select.rect", json!({"x":1,"y":1,"width":3,"height":3})).unwrap();
    s.edit("mismatched surfaces", |doc, active| {
        let raster = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        *raster = Surface::new(PixelFormat::GRAY8);
        doc.channels[0].surface = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, true));
        Ok(())
    })
    .unwrap();
    let before = s.active().unwrap().doc.clone();
    for target in [json!({"color":2}), json!({"colors":[0,1]}), json!({"channel":0})] {
        let p = json!({"target":target,"dx":1});
        assert!(!s.is_enabled_with("select.float", &p));
        assert!(s.execute("select.float", p).is_err());
        let st = s.active().unwrap();
        assert!(crate::float_cmds::floating(st).is_none());
        assert_eq!(st.doc, before);
    }
    s.execute("select.deselect", json!({})).unwrap();
}

#[test]
fn a_small_floating_colour_patch_shares_distant_tiles_through_preview_and_drop() {
    let mut s = session(ColorMode::Rgb, SampleType::U16);
    s.edit("distant tile", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().write_pixel(1025, 600, &[0.2, 0.3, 0.4, 1.0]);
        Ok(())
    })
    .unwrap();
    selection(&mut s, 3);
    let far = Rect::new(1025, 600, 1026, 601).tiles().next().unwrap();
    let distant = surface(&s).tile(far).unwrap().clone();
    let id = s.active().unwrap().active_layer.unwrap();
    s.execute("select.float", json!({"target":{"colors":[0,2]},"dx":3})).unwrap();
    let preview = crate::float_cmds::displayed(s.active().unwrap(), (0, 0)).unwrap();
    let shown = preview.layer(id).unwrap().surface().unwrap();
    assert!(std::sync::Arc::ptr_eq(&distant, shown.tile(far).unwrap()));
    assert_ne!(shown, surface(&s));
    s.execute("select.drop", json!({})).unwrap();
    assert_eq!(shown, surface(&s));
    assert!(std::sync::Arc::ptr_eq(&distant, surface(&s).tile(far).unwrap()));
}

#[test]
fn float_checks_the_covered_strip_of_an_implicit_selection_on_every_offset() {
    let mut s = session(ColorMode::Rgb, SampleType::U8);
    s.execute("channel.new", json!({})).unwrap();
    s.edit("thin selection", |doc, _| {
        doc.size = photocraft_geom::Size::new(1024, 1024);
        let mut selection = Surface::with_default(PixelFormat::GRAY8, &[1.]);
        selection.fill_rect(Rect::new(0, 1, 1024, 1024), &[0.]);
        doc.selection = Some(selection);
        doc.channels[0].surface.write_pixel(2, 0, &[1.]);
        Ok(())
    })
    .unwrap();
    let params = json!({"target":{"channel":0},"dx":120000});
    s.execute("select.float", params.clone()).unwrap();
    s.execute("select.float", json!({"dx":1})).unwrap();
    s.execute("select.drop", json!({})).unwrap();
    let moved = s.active().unwrap().doc.clone();
    assert_eq!(moved.channels[0].surface.sample_channel(120003, 0, 0), 1.);
    assert!(s.undo());
    s.execute("layer.translate", json!({"target":{"channel":0},"dx":120001})).unwrap();
    assert_eq!(s.active().unwrap().doc.channels, moved.channels);
    assert_eq!(s.active().unwrap().doc.selection, moved.selection);
}

#[test]
fn channel_float_wraps_the_same_samples_and_coverage_as_a_direct_move() {
    for target in [json!({"color":0}), json!({"channel":0})] {
        for copy in [false, true] {
            let mut s = session(ColorMode::Rgb, SampleType::U16);
            selection(&mut s, 3);
            s.execute("channel.new", json!({"fill":"selection"})).unwrap();
            let original = s.active().unwrap().doc.clone();
            let history = s.active().unwrap().history.past_len();
            assert!(s.execute("select.float", json!({"target":target,"wrap":1})).is_err());
            // The 12×8 canvas folds these large signed offsets to (-3, -1).
            let (dx, dy) = (-12_000_003, 15_999_999);
            s.execute("select.float", json!({"target":target,"copy":copy,"wrap":true,"dx":dx})).unwrap();
            assert!(s.execute("select.float", json!({"dy":1_i64<<32})).is_err());
            let projected = crate::float_cmds::dropped(s.active().unwrap(), (0, dy)).unwrap();
            s.execute("select.float", json!({"dy":dy})).unwrap();
            let st = s.active().unwrap();
            let preview = crate::float_cmds::displayed(st, (0, 0)).unwrap();
            assert_eq!(crate::float_cmds::selection_after_drop(st).as_deref(), preview.selection.as_ref());
            s.execute("select.drop", json!({})).unwrap();
            assert_eq!(s.active().unwrap().history.past_len(), history + 1);
            let committed = s.active().unwrap().doc.clone();
            assert!(s.undo());
            assert_eq!(s.active().unwrap().doc.layers, original.layers);
            s.execute("layer.translate", json!({"target":target,"copy":copy,"wrap":true,"dx":dx,"dy":dy})).unwrap();
            for doc in [&projected, &preview, &*committed] {
                assert_eq!(doc.channels, s.active().unwrap().doc.channels);
                assert_eq!(doc.layers, s.active().unwrap().doc.layers);
                assert_eq!(doc.selection, s.active().unwrap().doc.selection);
            }
            assert!(s.undo());
            let history = s.active().unwrap().history.past_len();
            s.execute("select.float", json!({"target":target,"wrap":true,"dx":12})).unwrap();
            s.execute("select.drop", json!({})).unwrap();
            assert_eq!(s.active().unwrap().history.past_len(), history);
        }
    }
}

#[test]
fn wrapped_channel_preview_reduces_the_step_before_adding_extreme_offsets() {
    for target in [json!({"color":0}), json!({"channel":0})] {
        let mut s = session(ColorMode::Rgb, SampleType::U16);
        selection(&mut s, 3);
        s.execute("channel.new", json!({"fill":"selection"})).unwrap();
        let original = s.active().unwrap().doc.clone();
        let history = s.active().unwrap().history.past_len();
        // On this 12 × 8 canvas, both totals are whole periods just past i32::MAX.
        s.execute("select.float", json!({"target":target,"wrap":true,"dx":5,"dy":1})).unwrap();
        let preview = crate::float_cmds::displayed(s.active().unwrap(), (i32::MAX, i32::MAX)).unwrap();
        let result = s.execute("select.float", json!({"dx":i32::MAX,"dy":i32::MAX})).unwrap();
        assert_eq!(result["offset"], json!([0, 0]));
        s.execute("select.drop", json!({})).unwrap();
        let st = s.active().unwrap();
        assert_eq!(st.doc, original);
        assert_eq!(preview, *st.doc);
        assert_eq!(st.history.past_len(), history);
    }
}

#[test]
fn wrapped_float_rejects_an_oversized_native_plane_before_lifting() {
    let mut s = session(ColorMode::Rgb, SampleType::U8);
    s.edit("sparse extent", |doc, layer| {
        doc.layer_mut(layer.unwrap()).unwrap().surface_mut().unwrap().write_pixel(10500, 10500, &[1., 0., 0., 1.]);
        Ok(())
    })
    .unwrap();
    selection(&mut s, 2);
    let st = s.active().unwrap();
    let before = st.doc.clone();
    let history = st.history.past_len();
    let err = s.execute("select.float", json!({"target":{"color":0},"dx":1,"wrap":true})).unwrap_err();
    assert!(err.to_string().contains("100 megapixel"), "{err}");
    let st = s.active().unwrap();
    assert!(crate::float_cmds::floating(st).is_none());
    assert!(std::sync::Arc::ptr_eq(&before, &st.doc));
    assert_eq!(st.history.past_len(), history);
    s.execute("select.deselect", json!({})).unwrap();
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn a_geometry_worker_publishes_the_pending_channel_move_only_on_success() {
    for target in [json!({"color":0}), json!({"channel":0})] {
        for outcome in ["error", "cancel", "success"] {
            let mut s = session(ColorMode::Rgb, SampleType::U16);
            selection(&mut s, 2);
            s.execute("channel.new", json!({"fill":"selection"})).unwrap();
            s.execute("channel.target", json!({"channel":"composite"})).unwrap();
            let original = s.active().unwrap().doc.clone();
            let history = s.active().unwrap().history.past_len();
            s.execute("select.float", json!({"target":target,"dx":1})).unwrap();
            let preview = crate::float_cmds::displayed(s.active().unwrap(), (0, 0)).unwrap();
            let dx = if outcome == "error" { 1_000_000_000 } else { 2 };
            let params = json!({"target":target,"matrix":[1,0,0,1,dx,0],"interpolation":"nearest"});
            let crate::jobs::Started::Job(job) = s.start("edit.transform", params.clone()).unwrap() else {
                panic!("expected worker");
            };
            let st = s.active().unwrap();
            assert_eq!(st.doc, original);
            assert_eq!(st.history.past_len(), history);
            s.execute("channel.setVisible", json!({"channel":"green","visible":false})).unwrap();
            let view = s.active().unwrap().channel_view.clone();
            if outcome == "cancel" {
                assert!(s.cancel_job(job));
                s.join_cancelled_jobs();
            }
            let event = super::tests::wait_for_job(&mut s, job);
            use crate::jobs::JobOutcome;
            let st = s.active().unwrap();
            assert_eq!(st.channel_view, view);
            if outcome == "success" {
                assert!(matches!(event.outcome, JobOutcome::Done(_)), "{:?}", event.outcome);
                assert!(crate::float_cmds::floating(st).is_none());
                assert_eq!(st.history.past_len(), history + 2);
                let result = st.doc.clone();
                assert!(s.undo());
                assert_eq!(*s.active().unwrap().doc, preview);
                assert!(s.undo());
                assert_eq!(s.active().unwrap().doc, original);
                s.execute("select.float", json!({"target":target,"dx":1})).unwrap();
                s.execute("edit.transform", params).unwrap();
                assert_eq!(s.active().unwrap().doc, result);
            } else {
                assert!(matches!((outcome, &event.outcome), ("error", JobOutcome::Failed(_)) | ("cancel", JobOutcome::Cancelled)), "{:?}", event.outcome);
                assert_eq!(st.doc, original);
                assert_eq!(st.history.past_len(), history);
                assert_eq!(crate::float_cmds::displayed(st, (0, 0)).unwrap(), preview);
            }
        }
    }
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn queries_and_a_refused_mask_switch_cannot_consume_a_workers_channel_float() {
    for target in [json!({"color":0}), json!("pixels")] {
        for dx in [0, 1] {
            let mut s = session(ColorMode::Rgb, SampleType::U16);
            s.execute("layer.new.layerFromBackground", json!({})).unwrap();
            let original = s.active().unwrap().active_layer.unwrap();
            s.execute("layer.new.layer", json!({})).unwrap();
            let other = s.active().unwrap().active_layer.unwrap();
            s.execute("layer.layerMask.revealAll", json!({})).unwrap();
            s.execute("layer.select", json!({"layer":original.0})).unwrap();
            selection(&mut s, 2);
            let before = s.active().unwrap().doc.clone();
            let history = s.active().unwrap().history.past_len();
            s.execute("select.float", json!({"target":{"color":0},"dx":dx})).unwrap();
            let crate::jobs::Started::Job(job) = s.start("edit.transform", json!({"target":target,"dx":2})).unwrap() else {
                panic!("expected worker");
            };
            s.select_layer(original).unwrap();
            for id in ["document.inspect", "channel.list"] {
                s.execute(id, json!({})).unwrap();
            }
            assert!(s.execute("view.layerMask", json!({"mode":"overlay","layer":other.0})).is_err());
            assert!(crate::float_cmds::drop_floating(&mut s).is_err());
            let st = s.active().unwrap();
            assert_eq!(st.active_layer, Some(original));
            assert_eq!(crate::float_cmds::floating(st).unwrap().offset, (dx, 0));
            assert_eq!(st.doc, before);
            assert_eq!(st.history.past_len(), history);
            let event = super::tests::wait_for_job(&mut s, job);
            assert!(matches!(event.outcome, crate::jobs::JobOutcome::Done(_)), "{:?}", event.outcome);
            let st = s.active().unwrap();
            assert_eq!(st.history.past_len(), history + 1 + usize::from(dx != 0));
            assert!(crate::float_cmds::floating(st).is_none());
        }
    }
}

#[test]
fn a_refused_guide_edit_keeps_the_pending_channel_and_its_history() {
    for target in [json!({"color":0}), json!({"channel":0})] {
        let mut s = session(ColorMode::Rgb, SampleType::U16);
        selection(&mut s, 2);
        s.execute("channel.new", json!({"fill":"selection"})).unwrap();
        s.execute("channel.target", json!({"channel":"composite"})).unwrap();
        let original = s.active().unwrap().doc.clone();
        let history = s.active().unwrap().history.past_len();
        s.execute("select.float", json!({"target":target,"dx":2})).unwrap();
        let preview = crate::float_cmds::displayed(s.active().unwrap(), (0, 0)).unwrap();
        for (command, params) in [("view.moveGuide", json!({"index":0,"position":5})), ("view.newGuide", json!({}))] {
            assert!(s.execute(command, params).is_err());
            let st = s.active().unwrap();
            let pending = crate::float_cmds::floating(st).unwrap();
            assert_eq!(pending.parts.target_param(), target);
            assert_eq!(pending.offset, (2, 0));
            assert_eq!(st.doc, original);
            assert_eq!(st.history.past_len(), history);
            assert_eq!(crate::float_cmds::displayed(st, (0, 0)).unwrap(), preview);
        }
        assert_eq!(s.execute("select.drop", json!({})).unwrap()["dropped"], true);
        assert_eq!(*s.active().unwrap().doc, preview);
        assert!(s.undo());
        assert_eq!(s.active().unwrap().doc, original);
    }
}

#[test]
fn guide_edits_land_the_move_first_while_ruler_changes_keep_it_floating() {
    for target in [json!({"color":0}), json!({"channel":0})] {
        let mut s = session(ColorMode::Rgb, SampleType::U16);
        selection(&mut s, 2);
        s.execute("channel.new", json!({"fill":"selection"})).unwrap();
        s.execute("channel.target", json!({"channel":"composite"})).unwrap();
        let original = s.active().unwrap().doc.clone();
        let history = s.active().unwrap().history.past_len();
        s.execute("select.float", json!({"target":target,"dx":3})).unwrap();
        let preview = crate::float_cmds::displayed(s.active().unwrap(), (0, 0)).unwrap();
        s.execute("view.setRulerOrigin", json!({"x":1,"y":1})).unwrap();
        s.execute("view.resetRulerOrigin", json!({})).unwrap();
        assert_eq!(crate::float_cmds::floating(s.active().unwrap()).unwrap().offset, (3, 0));
        s.execute("view.newGuide", json!({"orientation":"vertical","position":3})).unwrap();
        let st = s.active().unwrap();
        assert!(st.floating.is_none());
        assert_eq!(st.doc.layers, preview.layers);
        assert_eq!(st.doc.channels, preview.channels);
        assert_eq!(st.doc.selection, preview.selection);
        assert_eq!(st.history.past_len(), history + 2);
        assert!(s.undo());
        assert_eq!(*s.active().unwrap().doc, preview);
        assert!(s.undo());
        assert_eq!(s.active().unwrap().doc, original);
    }
}

#[test]
fn a_mask_view_redraw_keeps_the_floating_channel_and_its_offset() {
    for target in [json!({"color":0}), json!({"channel":0})] {
        let mut s = session(ColorMode::Rgb, SampleType::U16);
        s.execute("layer.new.layerFromBackground", json!({})).unwrap();
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        selection(&mut s, 2);
        s.execute("channel.new", json!({"fill":"selection"})).unwrap();
        s.execute("channel.target", json!({"channel":"composite"})).unwrap();
        let original = s.active().unwrap().doc.clone();
        let history = s.active().unwrap().history.past_len();
        s.execute("select.float", json!({"target":target,"dx":2})).unwrap();
        s.execute("view.layerMask", json!({"mode":"overlay"})).unwrap();
        assert_eq!(crate::float_cmds::floating(s.active().unwrap()).unwrap().offset, (2, 0));
        s.execute("select.float", json!({"dx":1})).unwrap();
        let st = s.active().unwrap();
        let f = crate::float_cmds::floating(st).unwrap();
        assert_eq!(f.parts.target_param(), target);
        assert_eq!(f.offset, (3, 0));
        let shown = crate::float_cmds::displayed(st, (0, 0)).unwrap();
        s.execute("view.layerMask", json!({"mode":"off"})).unwrap();
        assert_eq!(s.execute("select.drop", json!({})).unwrap()["dropped"], true);
        let st = s.active().unwrap();
        assert_eq!(st.doc.layers, shown.layers);
        assert_eq!(st.doc.channels, shown.channels);
        assert_eq!(st.doc.selection, shown.selection);
        assert_eq!(st.history.past_len(), history + 1);
        assert!(s.undo());
        assert_eq!(s.active().unwrap().doc.layers, original.layers);
        assert_eq!(s.active().unwrap().doc.channels, original.channels);
    }
}

#[test]
fn reselecting_a_layer_preserves_a_channel_float_and_switching_commits_to_the_original() {
    for target in [json!({"color":0}), json!({"channel":0})] {
        for switch in [false, true] {
            let mut s = session(ColorMode::Rgb, SampleType::U16);
            s.execute("layer.new.layerFromBackground", json!({})).unwrap();
            let original = s.active().unwrap().active_layer.unwrap();
            s.execute("layer.new.layer", json!({})).unwrap();
            let other = s.active().unwrap().active_layer.unwrap();
            s.select_layer(original).unwrap();
            selection(&mut s, 2);
            s.execute("channel.new", json!({"fill":"selection"})).unwrap();
            let before = s.active().unwrap().doc.clone();
            let history = s.active().unwrap().history.past_len();
            s.execute("select.float", json!({"target":target,"dx":2})).unwrap();
            let shown = crate::float_cmds::displayed(s.active().unwrap(), (0, 0)).unwrap();
            s.select_layer(original).unwrap();
            let st = s.active().unwrap();
            assert_eq!(st.history.past_len(), history);
            assert_eq!(crate::float_cmds::displayed(st, (0, 0)).unwrap(), shown);
            if switch {
                s.select_layer(other).unwrap();
                assert_eq!(s.active().unwrap().active_layer, Some(other));
            } else {
                assert_eq!(s.execute("select.drop", json!({})).unwrap()["dropped"], true);
            }
            let st = s.active().unwrap();
            assert!(crate::float_cmds::floating(st).is_none());
            assert_eq!(*st.doc, shown);
            assert_eq!(st.history.past_len(), history + 1);
            assert!(s.undo());
            assert_eq!(s.active().unwrap().doc, before);
        }
    }
}

#[test]
fn viewing_a_different_hosts_mask_drops_the_float_on_its_original_layer() {
    let mut s = session(ColorMode::Rgb, SampleType::U8);
    s.execute("layer.new.layerFromBackground", json!({})).unwrap();
    let original = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let other = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("layer.select", json!({"layer":original.0})).unwrap();
    selection(&mut s, 2);
    s.execute("select.float", json!({"target":{"color":0},"dx":2})).unwrap();
    let shown = crate::float_cmds::displayed(s.active().unwrap(), (0, 0)).unwrap();
    s.execute("view.layerMask", json!({"mode":"overlay","layer":other.0})).unwrap();
    let st = s.active().unwrap();
    assert!(crate::float_cmds::floating(st).is_none());
    assert_eq!(st.active_layer, Some(other));
    assert_eq!(st.doc.layers, shown.layers);
    assert_eq!(st.doc.selection, shown.selection);
}

#[test]
fn invalid_offsets_cannot_lift_or_partially_move_a_channel() {
    let mut s = session(ColorMode::Rgb, SampleType::U8);
    selection(&mut s, 2);
    let before = s.active().unwrap().doc.clone();
    for pending in [false, true] {
        if pending {
            s.execute("select.float", json!({"target":{"color":0},"dx":2})).unwrap();
        }
        for mut params in [json!({"dx":"4","dy":2}), json!({"dx":3,"dy":false}), json!({"dy":null}), json!({"dx":1_i64<<32})] {
            if !pending {
                params["target"] = json!({"color":0});
            }
            assert!(!s.is_enabled_with("select.float", &params));
            assert!(s.execute("select.float", params).is_err());
            let st = s.active().unwrap();
            assert!(std::sync::Arc::ptr_eq(&before, &st.doc));
            assert_eq!(crate::float_cmds::floating(st).map(|f| f.offset), pending.then_some((2, 0)));
        }
    }
}
