//! #26648. Generate the three alpha levels in one RGB8 layer, with the stroke crossing all three.
use super::*;

fn sample(s: &Session, x: i32, y: i32) -> [u8; 4] {
    let st = s.active().unwrap();
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    surface.rgba(x, y).map(|v| (v * 255.0).round() as u8)
}

#[test]
fn behind_and_clear_use_only_the_center_band_and_undo_in_one_step() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "depth": 8, "background": "transparent"})).unwrap();
    s.edit("Paint", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(0, 0, 200, 150), &[1.0, 0.0, 0.0, 1.0]);
        surface.fill_rect(Rect::new(200, 0, 400, 150), &[0.0, 128.0 / 255.0, 1.0, 0.5]);
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 100, "y": 50, "width": 200, "height": 200})).unwrap();
    let band = |s: &Session| [sample(s, 150, 50), sample(s, 250, 48), sample(s, 300, 200)];
    let off_band = |s: &Session| [sample(s, 150, 100), sample(s, 320, 100), sample(s, 150, 200)];
    let before = band(&s);
    let untouched = off_band(&s);
    let past = s.active().unwrap().history.past_len();
    for mode in ["behind", "clear"] {
        s.execute("edit.stroke", json!({"mode": mode, "width": 10, "location": "center", "color": "#c81e1e", "opacity": 100})).unwrap();
        let [red, blue, empty] = band(&s);
        if mode == "behind" {
            assert_eq!(red, [255, 0, 0, 255]);
            // Equal parts blue and stroke colour, within one byte for the quantized half alpha.
            for (got, want) in blue.into_iter().zip([100, 79, 143, 255]) {
                assert!(got.abs_diff(want) <= 1, "{blue:?}");
            }
            assert_eq!(empty, [200, 30, 30, 255]);
        } else {
            assert_eq!([red, blue, empty], [[0; 4]; 3]);
        }
        assert_eq!(off_band(&s), untouched);
        let history = &s.active().unwrap().history;
        assert_eq!(history.past_len(), past + 1);
        assert_eq!(history.entries().last().map(String::as_str), Some("Stroke"));
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(band(&s), before);
    }
}

#[test]
fn opacity_scales_both_painting_modes() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "transparent"})).unwrap();
    s.execute("select.rect", json!({"x": 4, "y": 4, "width": 8, "height": 8})).unwrap();
    for (mode, alpha) in [("behind", 128), ("clear", 64)] {
        s.execute("edit.stroke", json!({"mode": mode, "opacity": 50, "color": "#ff0000"})).unwrap();
        let pixel = sample(&s, 4, 8);
        assert_eq!(&pixel[..3], &[255, 0, 0]);
        assert!(pixel[3].abs_diff(alpha) <= 1, "{mode}: {pixel:?}");
    }
}

#[test]
fn behind_and_clear_refuse_background_and_preserved_alpha_without_editing() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    s.execute("select.rect", json!({"x": 4, "y": 4, "width": 8, "height": 8})).unwrap();
    for preserve in [false, true] {
        if preserve {
            s.execute("layer.new.layerFromBackground", json!({})).unwrap();
        }
        let past = s.active().unwrap().history.past_len();
        for mode in ["behind", "clear"] {
            let err = s.execute("edit.stroke", json!({"mode": mode, "preserveTransparency": preserve})).unwrap_err();
            assert!(err.to_string().contains("transparency"), "{err}");
            assert_eq!(s.active().unwrap().history.past_len(), past);
            assert_eq!(sample(&s, 4, 8), [255; 4]);
        }
    }
}
