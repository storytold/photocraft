//! #12583. Generate the clean background first, then compare the repair with its original pixels.

use super::*;

fn background() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 600, "depth": 8, "mode": "rgb"})).unwrap();
    s.edit("Pattern on green", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let gray = |v: u8| [v as f32 / 255.0, v as f32 / 255.0, v as f32 / 255.0, 1.0];
        surface.fill_rect(Rect::new(0, 0, 400, 600), &gray(128));
        surface.fill_rect(Rect::new(400, 0, 800, 600), &[40.0 / 255.0, 160.0 / 255.0, 60.0 / 255.0, 1.0]);
        for y in 0..12 {
            for x in 0..16 {
                let cell = Rect::from_xywh(440 + x * 10, 420 + y * 10, 10, 10);
                surface.fill_rect(cell, &gray(if (x + y) % 2 == 0 { 60 } else { 200 }));
            }
        }
        Ok(())
    })
    .unwrap();
    s
}

fn repair(x: i32, y: i32, spot: [f32; 4]) {
    let mut s = background();
    let st = s.active().unwrap();
    let layer = st.active_layer.unwrap();
    let clean = st.doc.layer(layer).unwrap().surface().unwrap().clone();
    s.edit("Blemish", |doc, _| {
        doc.layer_mut(layer).unwrap().surface_mut().unwrap().fill_rect(Rect::from_xywh(x - 10, y - 10, 20, 20), &spot);
        Ok(())
    })
    .unwrap();
    s.execute("paint.spotHealing", json!({"points": [[x, y]], "size": 40, "hardness": 100, "type": "contentAware"})).unwrap();
    let healed = s.active().unwrap().doc.layer(layer).unwrap().surface().unwrap();
    for row in y - 30..=y + 30 {
        for col in x - 30..=x + 30 {
            assert_eq!(healed.rgba(col, row), clean.rgba(col, row), "at {col},{row}");
        }
    }
}

#[test]
fn a_content_aware_dab_continues_the_checker_in_phase() {
    repair(520, 480, [220.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0, 1.0]);
}

#[test]
fn a_content_aware_dab_keeps_flat_backgrounds_uniform() {
    repair(200, 200, [0.0, 0.0, 0.0, 1.0]);
    repair(600, 200, [1.0; 4]);
}

#[test]
fn a_repeating_patch_needs_agreement_all_around_the_dab() {
    let mut image = Region::new(Rect::new(0, 0, 48, 48), 4);
    let bounds = Rect::new(17, 17, 31, 31);
    let mut hole = vec![false; image.width() * image.height()];
    // A coloured tile with different horizontal and vertical periods.
    for y in 0..48 {
        for x in 0..48 {
            hole[image.index(x, y)] = bounds.contains(x, y);
            image.px_mut(x, y).copy_from_slice(&[(x % 3) as f32 / 2.0, (y % 5) as f32 / 4.0, 0.0, 1.0]);
        }
    }
    let clean = image.data.clone();
    for y in bounds.y0..bounds.y1 {
        for x in bounds.x0..bounds.x1 {
            image.px_mut(x, y)[2] = 1.0;
        }
    }
    let patch = |img: &Region| repeating_patch(img, &hole, bounds, &PixelFormat::RGBA32F);
    assert!(patch(&image).is_some_and(|pixels| pixels == clean));
    image.px_mut(24, 32)[2] = 1.0;
    assert!(patch(&image).is_none(), "a break below the dab contradicts the top and left edges");
    image.px_mut(24, 32)[2] = 0.0;
    image.px_mut(23, 24)[3] = 0.0;
    assert!(patch(&image).is_none(), "do not replace transparent pixels with an opaque pattern");
}
