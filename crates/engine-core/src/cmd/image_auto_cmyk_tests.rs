//! #30434: Image > Auto Tone and Auto Contrast in a CMYK document stretch the stored inks.

use super::*;

const TONE: &str = "image.autoTone";
const CONTRAST: &str = "image.autoContrast";
/// The cyan, magenta, yellow and black of four bands, in percent, before and after, as measured.
const BEFORE: [[f32; 4]; 4] = [[57.7, 58.4, 65.9, 69.4], [47.8, 49.8, 59.2, 46.3], [37.7, 42.0, 52.6, 27.5], [28.2, 32.2, 41.2, 11.4]];
const AUTO_TONE: [[f32; 4]; 4] = [[98.8, 98.4, 98.4, 69.4], [66.3, 66.7, 72.2, 46.3], [32.6, 37.7, 46.3, 27.5], [1.2, 1.6, 1.6, 11.4]];
const AUTO_CONTRAST: [[f32; 4]; 4] = [[79.2, 80.4, 93.3, 99.2], [62.4, 65.9, 82.0, 59.6], [45.1, 52.2, 70.6, 27.5], [29.0, 35.7, 51.0, 0.0]];

/// A CMYK document of vertical bands, 20 px wide, with these inks in percent and this opacity.
fn bands(depth: u32, inks: &[[f32; 4]], opacity: f32) -> Session {
    let mut s = crate::session();
    let background = if opacity < 1.0 { "transparent" } else { "white" };
    s.execute("file.new", json!({"width": 20 * inks.len(), "height": 30, "mode": "cmyk", "depth": depth, "background": background})).unwrap();
    s.edit("bands", |doc, _| {
        let surf = doc.layers[0].surface_mut().unwrap();
        for y in 0..30 {
            for x in 0..20 * inks.len() {
                let mut pixel = inks[x / 20].map(|ink| ink / 100.0).to_vec();
                pixel.resize(surf.channels(), opacity);
                surf.write_pixel(x as i32, y, &pixel);
            }
        }
        Ok(())
    })
    .unwrap();
    s
}

/// The inks of every band, in percent.
fn inks(s: &Session) -> Vec<[f32; 4]> {
    let doc = &s.active().unwrap().doc;
    let surf = doc.layers[0].surface().unwrap();
    let band = |x: i32| -> [f32; 4] { surf.read_region(Rect::new(x, 15, x + 1, 16))[..4].iter().map(|v| v * 100.0).collect::<Vec<_>>().try_into().unwrap() };
    (0..doc.bounds().x1 / 20).map(|i| band(i * 20 + 10)).collect()
}

#[test]
fn the_measured_bands() {
    for (id, name, want) in [(TONE, "Auto Tone", AUTO_TONE), (CONTRAST, "Auto Contrast", AUTO_CONTRAST)] {
        let mut s = bands(8, &BEFORE, 1.0);
        let (before, steps) = (inks(&s), s.active().unwrap().history.past_len());
        s.execute(id, json!({})).unwrap();
        let after = inks(&s);
        for (got, want) in after.iter().zip(&want) {
            assert!(got.iter().zip(want).all(|(got, want)| (got - want).abs() <= 1.0), "{name}: {after:?}");
        }
        if id == TONE {
            assert!(after.iter().zip(&before).all(|(a, b)| a[3] == b[3]), "Auto Tone leaves black ink alone: {after:?}");
        }
        assert_eq!((s.active().unwrap().history.past_len(), s.active().unwrap().history.undo_label()), (steps + 1, Some(name)));
        s.undo();
        assert_eq!(inks(&s), before, "{name}");
    }
}

/// Paper and solid ink have nowhere to go, and Auto Tone leaves an ink that is the same everywhere alone.
#[test]
fn ink_that_already_reaches_the_ends_stays() {
    let before = [[0.0, 0.0, 30.0, 0.0], [40.0, 50.0, 30.0, 0.0], [100.0, 80.0, 30.0, 60.0]];
    let mut s = bands(8, &before, 1.0);
    let stored = inks(&s);
    s.execute(TONE, json!({})).unwrap();
    let after = inks(&s);
    assert_eq!(after[0], stored[0], "{after:?}");
    assert_eq!((after[2][0], after[2][2]), (100.0, stored[2][2]), "{after:?}");
    assert!(after[2][1] > stored[2][1] && after[1][1] > stored[1][1], "magenta is stretched: {after:?}");
}

/// As in Multichannel, which keeps the inks' relation, and a layer of one color as it is.
#[test]
fn auto_contrast_moves_a_flat_ink_with_the_others() {
    let mut s = bands(8, &[[20.0, 40.0, 60.0, 70.0], [30.0, 40.0, 50.0, 60.0]], 1.0);
    s.execute(CONTRAST, json!({})).unwrap();
    let after = inks(&s);
    let want = (40.0 - 20.0) / (70.0 - 20.0) * 99.2;
    assert!(after.iter().all(|band| (band[1] - want).abs() <= 1.0), "{after:?}, not {want}");

    let mut s = bands(8, &[[30.0, 40.0, 50.0, 60.0]; 2], 1.0);
    let before = inks(&s);
    s.execute(CONTRAST, json!({})).unwrap();
    assert_eq!(inks(&s), before);
}

/// The other histograms of so large a picture leave out every second row and column.
#[test]
fn a_detail_of_a_large_picture_counts() {
    for id in [TONE, CONTRAST] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 4000, "height": 4000, "mode": "cmyk", "background": "white"})).unwrap();
        s.edit("detail", |doc, _| {
            doc.layers[0].surface_mut().unwrap().write_pixel(1, 1, &[0.5, 0.0, 0.0, 0.0]);
            Ok(())
        })
        .unwrap();
        s.execute(id, json!({})).unwrap();
        let doc = &s.active().unwrap().doc;
        let detail = doc.layers[0].surface().unwrap().read_region(Rect::new(1, 1, 2, 2));
        assert!(detail[0] > 0.9, "{id}: {detail:?}");
    }
}

/// An opaque white pixel of the layer past the canvas is stretched too, so it bounds the ends: it stays paper.
#[test]
fn opaque_paper_past_the_canvas_stays() {
    for id in [TONE, CONTRAST] {
        let mut s = bands(8, &[[20.0, 20.0, 20.0, 20.0], [60.0, 60.0, 60.0, 60.0]], 1.0);
        s.execute("layer.new.layerFromBackground", json!({})).unwrap();
        s.edit("paper", |doc, _| {
            doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(90, 0, 100, 10), &[0.0, 0.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
        s.execute(id, json!({})).unwrap();
        let doc = &s.active().unwrap().doc;
        let paper = doc.layers[0].surface().unwrap().read_region(Rect::new(95, 5, 96, 6));
        assert!(paper[..3].iter().all(|ink| *ink == 0.0), "{id}: {paper:?}");
    }
}

/// On a layer that is paper by default nothing is stored for it, here between the canvas and a tile of solid ink.
#[test]
fn untouched_paper_past_the_canvas_stays() {
    for id in [TONE, CONTRAST] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 256, "height": 256, "mode": "cmyk", "background": "white"})).unwrap();
        s.edit("inks", |doc, _| {
            let layer = doc.layers[0].surface_mut().unwrap();
            *layer = photocraft_raster::Surface::with_default(layer.format(), &[0.0, 0.0, 0.0, 0.0, 1.0]);
            for (x, ink) in [(0..128, 0.2), (128..256, 0.6), (512..768, 1.0)] {
                layer.fill_rect(Rect::new(x.start, 0, x.end, 256), &[ink, ink, ink, ink, 1.0]);
            }
            Ok(())
        })
        .unwrap();
        s.execute(id, json!({})).unwrap();
        let doc = &s.active().unwrap().doc;
        let pixel = |x: i32| doc.layers[0].surface().unwrap().read_region(Rect::new(x, 100, x + 1, 101));
        assert!(pixel(384)[..3].iter().all(|ink| *ink == 0.0), "{id}: {:?}", pixel(384));
        assert!(pixel(640)[..3].iter().all(|ink| *ink == 1.0), "{id}: {:?}", pixel(640));
    }
}

/// Not measured, so the stretch of the RGB values stays: 16 bits, a selection and a layer with transparency, also with soft
/// pixels past the canvas only. It makes the black ink anew.
#[test]
fn other_cases_keep_the_stretch_of_the_rgb_values() {
    for case in ["16-bit", "selection", "transparency", "past the canvas"] {
        let mut s = bands(if case == "16-bit" { 16 } else { 8 }, &BEFORE, if case == "transparency" { 0.5 } else { 1.0 });
        if case == "selection" {
            s.execute("select.all", json!({})).unwrap();
        }
        if case == "past the canvas" {
            s.execute("layer.new.layerFromBackground", json!({})).unwrap();
            s.edit("soft pixels", |doc, _| {
                doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(90, 0, 100, 10), &[0.3, 0.3, 0.3, 0.3, 0.5]);
                Ok(())
            })
            .unwrap();
        }
        let before = inks(&s);
        s.execute(TONE, json!({})).unwrap();
        assert!(inks(&s).iter().zip(&before).any(|(a, b)| (a[3] - b[3]).abs() > 2.0), "{case}");
    }
}
