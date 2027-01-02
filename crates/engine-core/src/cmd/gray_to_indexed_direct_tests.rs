//! #30431: the parameters the menu sends for Grayscale 8 → Indexed Color (an exact palette, no dither, no forced
//! colours) keep every flat gray area one even gray, in a single history state.

use super::*;

#[test]
fn exact_without_dither_keeps_each_gray_area_one_gray() {
    let grays = [0u8, 40, 41, 128, 200, 255];
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 12, "height": 2, "mode": "gray", "depth": 8})).unwrap();
    s.edit("swatches", |doc, _| {
        let surface = doc.layers[0].surface_mut().unwrap();
        for (i, gray) in grays.iter().enumerate() {
            for x in [2 * i, 2 * i + 1] {
                for y in 0..2 {
                    surface.write_pixel(x as i32, y, &[f32::from(*gray) / 255.0, 1.0]);
                }
            }
        }
        Ok(())
    })
    .unwrap();
    let past = s.active().unwrap().history.past_len();
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "forced": "none"})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.history.past_len(), past + 1, "one history state");
    assert_eq!(st.doc.mode, ColorMode::Indexed);
    assert_eq!(st.doc.layers.len(), 1);
    let table = st.doc.color_table.as_ref().unwrap();
    assert_eq!(table.colors.len(), grays.len(), "one entry per gray, no in-between colours");
    let surface = st.doc.layers[0].surface().unwrap();
    for i in 0..grays.len() {
        let first = surface.rgba(2 * i as i32, 0);
        for (x, y) in [(2 * i + 1, 0), (2 * i, 1), (2 * i + 1, 1)] {
            assert_eq!(surface.rgba(x as i32, y), first, "area {i} stays one colour");
        }
        assert!(first[0] == first[1] && first[1] == first[2], "area {i} is a gray: {first:?}");
    }
}
