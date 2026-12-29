//! #30383: Equalize works on the document's own channels: all four inks in CMYK, only the lightness in Lab.

use serde_json::{Value, json};

use crate::Session;

const EQUALIZE: &str = "image.adjustments.equalize";

/// A document of vertical bands, 10 px wide, with these stored channels.
fn bands<const N: usize>(mode: &str, depth: u32, bands: &[[f32; N]]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 10 * bands.len(), "height": 20, "mode": mode, "depth": depth})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("bands", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for (x, y) in (0..20).flat_map(|y| (0..10 * bands.len()).map(move |x| (x, y))) {
            let mut pixel = bands[x / 10].to_vec();
            pixel.push(1.0);
            surf.write_pixel(x as i32, y, &pixel);
        }
        Ok(())
    })
    .unwrap();
    s
}

/// The stored channels in the middle of every band, a smart object's as rendered.
fn stored<const N: usize>(s: &Session) -> Vec<[f32; N]> {
    let st = s.active().unwrap();
    let surf = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    (0..st.doc.bounds().x1 / 10).map(|i| surf.read_region(photocraft_geom::Rect::new(i * 10 + 5, 10, i * 10 + 6, 11))[..N].try_into().unwrap()).collect()
}

fn run(s: &mut Session, params: Value) {
    s.execute(EQUALIZE, params).unwrap();
}

/// Every ink value covers as much as every other, so they spread evenly, black ink like the rest. Counted in RGB, the bands
/// would have four other tones and a black ink made anew.
#[test]
fn the_four_inks_share_one_table_and_white_stays_white() {
    const INKS: [[f32; 4]; 4] = [[0.0, 0.0, 0.0, 0.0], [0.2, 0.4, 0.8, 0.2], [0.4, 0.8, 0.2, 0.4], [0.8, 0.2, 0.4, 0.8]];
    // 0 four times, then 0.2, 0.4 and 0.8 four times each.
    let spread = |ink: f32| if ink == 0.0 { 0.0 } else { (ink * 5.0).log2().mul_add(1.0, 1.0) / 3.0 };
    let mut s = bands("cmyk", 8, &INKS);
    run(&mut s, json!({}));
    let after = stored::<4>(&s);
    for (after, before) in after.iter().zip(&INKS) {
        for (after, before) in after.iter().zip(before) {
            assert!((after - spread(*before)).abs() < 0.01, "{before}: {after}, not {}", spread(*before));
        }
    }
    let mut s = bands("cmyk", 16, &INKS);
    run(&mut s, json!({}));
    let after = stored::<4>(&s);
    assert_eq!(after[0], [0.0; 4], "16-bit");
    assert!(after[1][0] == after[3][1] && after[1][0] == after[1][3], "one table in 16-bit too: {after:?}");
}

#[test]
fn only_the_lightness_of_lab_changes() {
    const LAB: [[f32; 3]; 4] = [[0.46, 0.7, 0.3], [0.71, 0.4, 0.6], [0.31, 0.55, 0.2], [1.0, 0.5, 0.5]];
    for depth in [8, 16, 32] {
        let mut s = bands("lab", depth, &LAB);
        let before = stored::<3>(&s);
        run(&mut s, json!({}));
        let after = stored::<3>(&s);
        for (after, before) in after.iter().zip(&before) {
            assert_eq!(after[1..], before[1..], "{depth}-bit: a and b stay");
        }
        let lightness: Vec<f32> = after.iter().map(|lab| lab[0]).collect();
        assert_eq!((lightness[2], lightness[3]), (0.0, 1.0), "{depth}-bit");
        assert!(lightness[0] < lightness[1] && lightness[0] != before[0][0], "{depth}-bit: {lightness:?}");
    }
}

/// The histogram counts the selected pixels, and only they change unless the whole image is asked for.
#[test]
fn a_selection_limits_what_is_counted_and_what_changes() {
    const INKS: [[f32; 4]; 4] = [[0.1; 4], [0.3; 4], [0.5; 4], [0.3; 4]];
    for whole in [false, true] {
        let mut s = bands("cmyk", 8, &INKS);
        let before = stored::<4>(&s);
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 30, "height": 20})).unwrap();
        run(&mut s, json!({"selectedAreaOnly": !whole}));
        let after = stored::<4>(&s);
        assert_eq!((after[0], after[2]), ([0.0; 4], [1.0; 4]), "whole: {whole}");
        assert_eq!(after[3], if whole { after[1] } else { before[3] }, "whole: {whole}");
    }
}

/// On a smart object Equalize is a smart filter; it renders what the command gives on pixels.
#[test]
fn a_smart_object_gets_the_same_result() {
    const INKS: [[f32; 4]; 3] = [[0.0, 0.1, 0.5, 0.0], [0.2, 0.4, 0.8, 0.3], [0.9, 0.2, 0.4, 0.6]];
    let mut layer = bands("cmyk", 8, &INKS);
    run(&mut layer, json!({}));
    let mut smart = bands("cmyk", 8, &INKS);
    smart.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    run(&mut smart, json!({}));
    assert_eq!(stored::<4>(&smart), stored::<4>(&layer));
}
