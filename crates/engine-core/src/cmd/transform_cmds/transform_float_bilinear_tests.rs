use super::*;
use photocraft_doc::LayerMask;

fn fixture(mode: &str, depth: u32, target: &Value) -> Session {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 50, "height": 45, "mode": mode, "depth": depth})).unwrap();
    session.execute("layer.new.layer", json!({})).unwrap();
    if target.is_object() {
        session.execute("channel.new", json!({})).unwrap();
    } else if *target == "quickMask" {
        session.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    }
    session
        .edit("Test pattern", |doc, active| {
            let layer = doc.layer_mut(active.unwrap()).unwrap();
            let area = Rect::new(9, 9, 36, 33);
            let patch = Rect::new(14, 16, 23, 23);
            if *target == "pixels" {
                let surface = layer.surface_mut().unwrap();
                surface.fill_rect(area, &[0.0, 0.0, 0.5, 1.0]);
                surface.fill_rect(patch, &[4.0, -2.0, 1.0, 1.0]);
            } else {
                let mask = if *target == "mask" {
                    let mut mask = LayerMask::hide_all();
                    mask.linked = false;
                    &mut layer.mask.insert(mask).surface
                } else if *target == "quickMask" {
                    &mut doc.quick_mask.as_mut().unwrap().surface
                } else {
                    &mut doc.channels[0].surface
                };
                mask.fill_rect(area, &[0.25]);
                mask.fill_rect(patch, &[0.8]);
            }
            Ok(())
        })
        .unwrap();
    session
}

/// Compare the complete command output, including its extent. Undo restores the same source
/// and selection before the next interpolation runs.
fn transformed(s: &mut Session, target: &Value, transform: &Value, interpolation: Option<&str>) -> Surface {
    let mut params = transform.clone();
    params["target"] = target.clone();
    if let Some(name) = interpolation {
        params["interpolation"] = json!(name);
    }
    s.execute("edit.transform", params).unwrap();
    let st = s.active().unwrap();
    let result = if *target == "pixels" {
        st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap()
    } else if *target == "mask" {
        &st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap().surface
    } else if *target == "quickMask" {
        &st.doc.quick_mask.as_ref().unwrap().surface
    } else {
        &st.doc.channels[0].surface
    }
    .clone();
    assert!(s.undo());
    result
}

#[test]
fn quick_mask_free_transform_follows_document_depth() {
    let target = json!("quickMask");
    let transform = json!({"rotate": 30});
    for mode in ["rgb", "gray"] {
        for depth in [8, 16, 32] {
            let mut session = fixture(mode, depth, &target);
            let linear = transformed(&mut session, &target, &transform, Some("bilinear"));
            let nearest = transformed(&mut session, &target, &transform, Some("nearest"));
            assert!(nearest != linear, "Nearest keeps its own sampling at {depth} bit {mode}");
            for choice in ["bicubic", "bicubicSmoother", "bicubicSharper", "bicubicAutomatic"] {
                let result = transformed(&mut session, &target, &transform, Some(choice));
                assert_eq!(result == linear, depth == 32, "{choice} at {depth} bit {mode}");
            }
        }
    }
}

#[test]
fn float_rgb_free_transform_smooth_choices_match_bilinear_on_pixels_masks_and_channels() {
    for target in [json!("pixels"), json!("mask"), json!({"channel": 0})] {
        let mut session = fixture("rgb", 32, &target);
        for transform in [
            json!({"scaleX": 173, "scaleY": 173}),
            json!({"scaleX": 57, "scaleY": 57}),
            json!({"rotate": 30}),
            json!({"matrix": [1, 0, 0.36, 1, -3, 0]}),
            json!({"quad": [[8, 9], [37, 7], [34, 32], [10, 34]]}),
        ] {
            let bilinear = transformed(&mut session, &target, &transform, Some("bilinear"));
            let nearest = transformed(&mut session, &target, &transform, Some("nearest"));
            assert!(nearest != bilinear, "fixture must distinguish Nearest for {target}, {transform}");
            for choice in [None, Some("bicubic"), Some("bicubicSmoother"), Some("bicubicSharper"), Some("bicubicAutomatic")] {
                let result = transformed(&mut session, &target, &transform, choice);
                assert!(result == bilinear, "{target}, {transform}, {choice:?}");
            }
            if target == "pixels" {
                let values = bilinear.read_region(bilinear.content_bounds());
                let (pixels, remainder) = values.as_chunks::<4>();
                assert!(remainder.is_empty());
                assert!(pixels.iter().all(|p| (0.0..=4.0).contains(&p[0]) && (-2.0..=0.0).contains(&p[1])));
                assert!(pixels.iter().any(|p| p[0] == 4.0 && p[1] == -2.0), "source HDR and signed colour survive");
            }
        }
    }
}

/// Two greys with a hard edge between them, and a half-transparent rim.
fn gray_fixture(depth: u32) -> Session {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 50, "height": 45, "mode": "gray", "depth": depth, "background": "transparent"})).unwrap();
    session.execute("layer.new.layer", json!({})).unwrap();
    session
        .edit("Test pattern", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            surface.fill_rect(Rect::new(9, 9, 36, 33), &[0.7, 0.5]);
            surface.fill_rect(Rect::new(11, 11, 34, 31), &[0.7, 1.0]);
            surface.fill_rect(Rect::new(14, 16, 23, 23), &[0.12, 1.0]);
            Ok(())
        })
        .unwrap();
    session
}

#[test]
fn float_grayscale_free_transform_smooth_choices_match_bilinear() {
    let target = json!("pixels");
    for transform in [json!({"scaleX": 173, "scaleY": 173}), json!({"rotate": 30})] {
        let mut session = gray_fixture(32);
        let bilinear = transformed(&mut session, &target, &transform, Some("bilinear"));
        let nearest = transformed(&mut session, &target, &transform, Some("nearest"));
        assert!(nearest != bilinear, "Nearest keeps its own sampling for {transform}");
        for choice in [None, Some("bicubic"), Some("bicubicSmoother"), Some("bicubicSharper"), Some("bicubicAutomatic")] {
            let result = transformed(&mut session, &target, &transform, choice);
            assert!(result == bilinear, "{transform}, {choice:?}");
        }
        let values = bilinear.read_region(bilinear.content_bounds());
        let (pixels, _) = values.as_chunks::<2>();
        let in_range = |p: &[f32; 2]| p[1] == 0.0 || (0.12 - 1e-5..=0.7 + 1e-5).contains(&p[0]);
        assert!(pixels.iter().all(in_range), "a grey outside the source's range for {transform}");

        for depth in [8, 16] {
            let mut session = gray_fixture(depth);
            let linear = transformed(&mut session, &target, &transform, Some("bilinear"));
            let cubic = transformed(&mut session, &target, &transform, Some("bicubic"));
            assert!(cubic != linear, "{depth}-bit Grayscale keeps Bicubic for {transform}");
        }
    }
}

#[test]
fn integer_rgb_free_transform_retains_its_cubic_interpolation() {
    let target = json!("pixels");
    let scale = json!({"scaleX": 173, "scaleY": 173});
    for depth in [8, 16] {
        let mut session = fixture("rgb", depth, &target);
        let linear = transformed(&mut session, &target, &scale, Some("bilinear"));
        let cubic = transformed(&mut session, &target, &scale, Some("bicubic"));
        assert!(cubic != linear, "{depth}-bit interpolation");
    }
}

#[test]
fn an_integer_surface_in_a_float_document_keeps_its_cubic_sampler() {
    let target = json!("pixels");
    let mut session = fixture("rgb", 32, &target);
    session
        .edit("Integer layer", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            *surface = surface.convert(PixelFormat::RGBA8);
            Ok(())
        })
        .unwrap();
    let scale = json!({"scaleX": 173, "scaleY": 173});
    let linear = transformed(&mut session, &target, &scale, Some("bilinear"));
    let cubic = transformed(&mut session, &target, &scale, Some("bicubic"));
    assert!(cubic != linear);
}
