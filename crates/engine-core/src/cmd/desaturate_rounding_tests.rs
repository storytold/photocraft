use super::*;

fn desaturate(depth: u32) -> Vec<[f32; 4]> {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 1, "depth": depth, "mode": "rgb"})).unwrap();
    s.edit("setup", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for (x, rgb) in [[255, 128, 0], [200, 50, 50], [30, 60, 90], [255, 255, 255]].into_iter().enumerate() {
            let [r, g, b] = rgb.map(|c| c as f32 / 255.0);
            surface.write_pixel(x as i32, 0, &[r, g, b, 0.5]);
        }
        Ok(())
    })
    .unwrap();
    s.execute("image.adjustments.desaturate", json!({})).unwrap();
    let d = s.active().unwrap();
    let surface = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap();
    (0..4).map(|x| surface.rgba(x, 0)).collect()
}

#[test]
fn rgb8_midpoints_round_down_and_preserve_alpha() {
    for (pixel, expected) in desaturate(8).into_iter().zip([127, 125, 60, 255]) {
        assert_eq!(pixel[..3], [expected as f32 / 255.0; 3]);
        assert_eq!((pixel[3] * 255.0).round(), 128.0);
    }
}

#[test]
fn higher_depths_keep_the_fractional_midpoint() {
    for depth in [16, 32] {
        assert!((desaturate(depth)[0][0] - 0.5).abs() < 0.0001);
    }
}

/// A 4 × 1 document whose active layer is an opaque orange (255, 128, 0) smart object.
fn orange_smart_object() -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 1, "depth": 8, "mode": "rgb"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("setup", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for x in 0..4 {
            surface.write_pixel(x, 0, &[1.0, 128.0 / 255.0, 0.0, 1.0]);
        }
        Ok(())
    })
    .unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s
}

/// Desaturate is greyed on a smart object (#30386): stores its smart filter as the command used to
/// (and as a document that already holds one has it), the selection becoming its filter mask.
fn store_desaturate_filter(s: &mut crate::Session) {
    assert!(adjust_as_smart_filter(s, "desaturate", "Desaturate", &json!({})).unwrap(), "a stored Desaturate filter");
}

/// The last pixel's gray in the smart object's rendered pixels.
fn smart_gray(s: &crate::Session) -> u8 {
    let d = s.active().unwrap();
    let LayerContent::Smart(sm) = &d.doc.layer(d.active_layer.unwrap()).unwrap().content else { panic!("a smart object") };
    (sm.cache.as_ref().unwrap().rgba(3, 0)[0] * 255.0).round() as u8
}

#[test]
fn a_smart_desaturate_changes_its_rounding_only_under_a_filter_mask_that_hides_something() {
    let mut s = orange_smart_object();
    store_desaturate_filter(&mut s);
    // Remove the first filter's white mask to test the unmasked rounding first.
    s.execute("layer.smartFilter.deleteFilterMask", json!({})).unwrap();
    assert_eq!(smart_gray(&s), 127);
    s.execute("layer.smartFilter.addFilterMask", json!({})).unwrap();
    assert_eq!(smart_gray(&s), 127, "a white mask limits nothing");
    let paint_first_mask_pixel = |s: &mut crate::Session, value: f32| {
        s.edit("Paint mask", |doc, active| {
            let id = active.unwrap();
            crate::smart_cmds::filter_mask_surface(doc, id)?.write_pixel(0, 0, &[value]);
            crate::smart_cmds::refresh_after_filter_mask_edit(doc, id)
        })
        .unwrap();
    };
    paint_first_mask_pixel(&mut s, 0.0);
    assert_eq!(smart_gray(&s), 128, "a mask that hides a pixel keeps the Hue/Saturation path");
    paint_first_mask_pixel(&mut s, 1.0);
    assert_eq!(smart_gray(&s), 127, "painted white again, its stored tile limits nothing");
}

/// Without its source the adjustment edits the cached pixels, which must round as the render from the returned source.
#[test]
fn a_smart_desaturate_without_its_source_rounds_by_the_filter_mask_not_the_selection() {
    for (hides, expected) in [(true, 128), (false, 127)] {
        let mut s = orange_smart_object();
        s.edit("setup", |doc, active| {
            let LayerContent::Smart(sm) = &mut doc.layer_mut(active.unwrap()).unwrap().content else { panic!("a smart object") };
            sm.source = photocraft_doc::SmartSource::Linked { path: "/no/such/source.pcraft".into() };
            if hides {
                let mut mask = photocraft_doc::LayerMask::reveal_all();
                mask.surface.write_pixel(0, 0, &[0.0]);
                sm.filter_mask = Some(mask);
            }
            Ok(())
        })
        .unwrap();
        if !hides {
            s.execute("select.rect", json!({"x": 0, "y": 0, "width": 2, "height": 1})).unwrap();
        }
        store_desaturate_filter(&mut s);
        assert_eq!(smart_gray(&s), expected, "filter mask that hides a pixel: {hides}");
    }
}
