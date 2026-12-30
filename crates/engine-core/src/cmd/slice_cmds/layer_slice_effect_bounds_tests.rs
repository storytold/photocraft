use super::*;
use photocraft_doc::Effect;

#[test]
fn a_contour_that_paints_zero_coverage_keeps_the_whole_map_window() {
    use photocraft_doc::adjust::CurvePoint;
    let mut layer = Layer::raster("shadow", photocraft_color::PixelFormat::new(photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8, true));
    let pixels = Rect::new(450, 40, 530, 120);
    layer.surface_mut().unwrap().fill_rect(pixels, &[1.0, 0.0, 0.0, 1.0]);
    layer.effects.enabled = true;
    let mut fx = Effect::default_drop_shadow();
    if let Effect::DropShadow(s) = &mut fx {
        s.use_global_light = false;
        s.angle = 90.0;
        s.distance = 10.0;
        s.spread = 0.0;
        s.size = 5.0;
        s.contour = photocraft_doc::Contour::Custom {
            name: "Flat".into(),
            points: vec![CurvePoint { input: 0.0, output: 1.0 }, CurvePoint { input: 1.0, output: 1.0 }],
            corners: vec![false, false],
        };
    }
    layer.effects.items.push(fx);
    assert_eq!(layer_bounds(&layer), pixels.inflate(photocraft_compose::effects::margin(&layer)));
}

#[test]
fn shifted_gaussian_keeps_the_outer_tap_only_where_it_reaches() {
    let mut layer = Layer::raster("shadow", photocraft_color::PixelFormat::new(photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8, true));
    layer.surface_mut().unwrap().fill_rect(Rect::new(450, 40, 530, 120), &[1.0, 0.0, 0.0, 1.0]);
    layer.effects.enabled = true;
    for (size, aa, expected) in
        [(2.0, false, Rect::new(448, 40, 532, 132)), (2.0, true, Rect::new(447, 40, 532, 132)), (5.0, true, Rect::new(445, 40, 535, 135))]
    {
        let mut fx = Effect::default_drop_shadow();
        if let Effect::DropShadow(shadow) = &mut fx {
            shadow.use_global_light = false;
            shadow.angle = 90.0;
            shadow.distance = 10.0;
            shadow.spread = 0.0;
            shadow.size = size;
            shadow.anti_alias = aa;
            shadow.contour = photocraft_doc::Contour::Custom { name: "Gaussian".into(), points: Vec::new(), corners: Vec::new() };
        }
        layer.effects.items = vec![fx];
        assert_eq!(layer_bounds(&layer), expected);
    }
}

#[test]
fn a_slice_follows_the_shadow_without_growing_on_the_opposite_side() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":600,"height":400})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let pixels = Rect::new(450, 40, 530, 120);
    s.edit("Square", |doc, active| {
        doc.global_light.angle = 90.0;
        let layer = doc.layer_mut(active.unwrap()).unwrap();
        layer.surface_mut().unwrap().fill_rect(pixels, &[1.0, 0.0, 0.0, 1.0]);
        let mut fx = Effect::default_drop_shadow();
        if let Effect::DropShadow(shadow) = &mut fx {
            shadow.use_global_light = true;
            shadow.distance = 10.0;
            shadow.spread = 0.0;
            shadow.size = 5.0;
        }
        layer.effects.enabled = true;
        layer.effects.items.push(fx);
        Ok(())
    })
    .unwrap();
    let created = s.execute("layer.newLayerBasedSlice", json!({})).unwrap();
    assert_eq!(created["rect"], json!([445, 40, 90, 95]));
    let bounds = |s: &Session| s.active().unwrap().doc.slices.list[0].rect;
    assert_eq!(bounds(&s), Rect::new(445, 40, 535, 135));
    for (hidden, remove, expected) in [(false, false, Rect::new(435, 35, 530, 125)), (true, false, pixels), (false, true, pixels)] {
        s.edit("Change shadow", |doc, active| {
            doc.global_light.angle = 0.0;
            let effects = &mut doc.layer_mut(active.unwrap()).unwrap().effects;
            effects.enabled = !hidden;
            if remove {
                effects.items.clear();
            }
            Ok(())
        })
        .unwrap();
        let history = s.active().unwrap().history.past_len();
        s.execute("slice.list", json!({})).unwrap();
        assert_eq!(bounds(&s), expected);
        assert_eq!(s.active().unwrap().history.past_len(), history);
    }
}
