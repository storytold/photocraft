//! #32220: in a 16-bit Lab document Pencil Auto Erase compares the start pixel with the foreground in 8-bit levels.
//! Measured in the reference application, in 15-bit steps: L x 327.68, (a + 128) x 128, (b + 128) x 128.

use serde_json::json;

use crate::brush_cmds::LiveStroke;

/// Whether a click with the foreground `color` on a pixel of `steps` and `alpha` paints the background colour, white.
fn paints_background(color: &serde_json::Value, steps: [i32; 3], alpha: f32) -> bool {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "mode": "lab", "depth": 16, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("tools.setColors", json!({"background": "#ffffff"})).unwrap();
    s.execute("tools.setColors", color.clone()).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    let [l, a, b] = steps.map(|v| v as f32);
    s.edit("start pixel", |doc, _| {
        let bounds = doc.bounds();
        doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(bounds, &[l / 32768.0, a / 32640.0, b / 32640.0, alpha]);
        Ok(())
    })
    .unwrap();
    let p = json!({"points": [[8, 8]], "size": 3, "autoErase": true, "smoothing": 0.0});
    let preview = LiveStroke::begin_with(&s, "paint.pencil", &p).unwrap().doc.layer(id).unwrap().surface().unwrap().rgba(8, 8);
    s.execute("paint.pencil", p).unwrap();
    let painted = s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().rgba(8, 8);
    assert_eq!(preview, painted, "the live preview agrees on {steps:?}");
    painted.iter().all(|v| *v > 0.99)
}

#[test]
fn about_one_8_bit_level_counts_as_the_foreground() {
    // L 50, a 0, b 0 as the RGB the Color Picker would set: 16384, 16384, 16384.
    let format = photocraft_color::PixelFormat::new(photocraft_color::ColorMode::Lab, photocraft_color::SampleType::F32, true);
    let neutral = json!({"foreground": photocraft_raster::to_rgba(&format, &[0.5, 128.0 / 255.0, 128.0 / 255.0, 1.0])});
    let orange = json!({"foreground": "#c86432"}); // 17766, 21274, 22304
    for channel in 0..3 {
        for (offset, background) in [(-4, false), (1, true), (64, true), (128, true), (132, false)] {
            let mut steps = [16384; 3];
            steps[channel] += offset;
            assert_eq!(paints_background(&neutral, steps, 1.0), background, "channel {channel} at {offset:+}");
        }
    }
    for (offset, background) in [(-10, false), (30, true), (100, true), (127, false)] {
        assert_eq!(paints_background(&orange, [17766, 21274 + offset, 22304], 1.0), background, "a at {offset:+}");
    }
    assert!(paints_background(&neutral, [16448; 3], 0.5), "a half-transparent pixel compares by its own colour");
}
