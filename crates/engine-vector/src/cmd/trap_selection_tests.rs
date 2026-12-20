use photocraft_geom::Rect;

use super::*;

fn cmyk_halves() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100, "mode": "cmyk", "depth": 8, "background": "white"})).unwrap();
    s.edit("Paint opposing inks", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(0, 0, 100, 100), &[1.0, 0.0, 0.0, 0.0, 1.0]);
        surface.fill_rect(Rect::new(100, 0, 200, 100), &[0.0, 1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s
}

fn surface(s: &Session) -> &photocraft_raster::Surface {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap()
}

#[test]
fn trap_mixes_the_whole_canvas_result_through_the_selection() {
    let mut whole = cmyk_halves();
    let bounds = whole.active().unwrap().doc.bounds();
    let original = surface(&whole).read_region(bounds);
    whole.execute("image.trap", json!({"width": 4})).unwrap();
    let trapped = surface(&whole).read_region(bounds);
    let ch = surface(&whole).channels();
    assert_ne!(original, trapped, "the fixture has a trap edge");

    let mut s = cmyk_halves();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 200, "height": 50})).unwrap();
    // Include a partially covered row at the selection boundary.
    s.edit("Partial selection edge", |doc, _| {
        doc.selection.as_mut().unwrap().fill_rect(Rect::new(0, 50, 200, 51), &[0.5]);
        Ok(())
    })
    .unwrap();
    let selection = s.active().unwrap().doc.selection.clone().unwrap();
    let history = s.active().unwrap().history.past_len();
    s.execute("image.trap", json!({"width": 4})).unwrap();
    let actual = surface(&s).read_region(bounds);

    for (i, ((old, full), result)) in original.chunks_exact(ch).zip(trapped.chunks_exact(ch)).zip(actual.chunks_exact(ch)).enumerate() {
        let y = (i / 200) as i32;
        let x = (i % 200) as i32;
        let coverage = selection.sample_channel(x, y, 0);
        if coverage == 0.0 {
            assert_eq!(result, old, "outside the selection at ({x}, {y})");
        } else if coverage == 1.0 {
            assert_eq!(result, full, "inside the selection at ({x}, {y})");
        } else {
            for ((&before, &after), &mixed) in old.iter().zip(full).zip(result) {
                assert!(
                    (mixed - (before * (1.0 - coverage) + after * coverage)).abs() <= 0.5 / 255.0 + f32::EPSILON,
                    "fractional coverage at ({x}, {y}): {before} -> {after}, got {mixed}"
                );
            }
        }
    }
    let doc = s.active().unwrap();
    assert_eq!(doc.doc.selection.as_ref(), Some(&selection));
    assert_eq!(doc.history.past_len(), history + 1);
}
