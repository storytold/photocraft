use super::*;
use serde_json::json;

const GRAYS: [u8; 5] = [0, 64, 128, 192, 255];

/// An 8-bit Duotone document with one pixel column per value of [`GRAYS`].
fn duotone(second_ink: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": GRAYS.len(), "height": 1, "depth": 8, "mode": "gray"})).unwrap();
    s.edit("setup", |doc, active| {
        let b = doc.bounds();
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let data: Vec<f32> = GRAYS
            .iter()
            .flat_map(|g| {
                let v = f32::from(*g) / 255.0;
                photocraft_raster::from_rgba(&fmt, [v, v, v, 1.0])
            })
            .collect();
        surf.write_region(b, &data);
        Ok(())
    })
    .unwrap();
    let inks = json!([{"name": "Black", "curve": [[0, 0], [50, 30], [100, 100]]}, {"name": "Second", "color": second_ink}]);
    s.execute("image.mode.duotone", json!({"type": "duotone", "inks": inks})).unwrap();
    s
}

fn pixels(s: &Session) -> Vec<f32> {
    let surf = s.active().unwrap().doc.layers[0].surface().unwrap();
    (0..GRAYS.len() as i32).map(|x| surf.pixel(x, 0)[0]).collect()
}

/// Duotone to Grayscale reads the printed colours, not the gray pixels under the inks (#29017).
#[test]
fn duotone_to_grayscale_converts_the_printed_colours() {
    let mut results = Vec::new();
    for ink in ["#ff8000", "#0040ff"] {
        let mut s = duotone(ink);
        let before = s.active().unwrap().doc.clone();
        let gray = pixels(&s);
        let inks = before.duotone.clone().unwrap();
        let entries = s.active().unwrap().history.entries().len();
        s.execute("image.mode.grayscale", json!({})).unwrap();

        let dst = s.color().working(ColorMode::Grayscale);
        let t = Transform::new(Builtin::Srgb.profile(), &dst, s.color().settings.intent(), s.color().settings.bpc).unwrap();
        let got = pixels(&s);
        for (v, g) in gray.iter().zip(&got) {
            let mut want = [0.0f32; 16];
            t.eval(&inks.render(*v), &mut want).unwrap();
            assert!((g - want[0]).abs() <= 2.0 / 255.0, "{ink} gray {v}: got {g}, want {}", want[0]);
        }
        assert!(got[GRAYS.len() - 1] > 253.0 / 255.0, "{ink}: white stays white, got {got:?}");

        let st = s.active().unwrap();
        assert_eq!((st.doc.mode, &st.doc.duotone), (ColorMode::Grayscale, &None), "{ink}");
        assert_eq!(st.history.entries().len(), entries + 1, "{ink}");
        assert_eq!(st.history.undo_label(), Some("Grayscale"), "{ink}");
        results.push(got);

        s.execute("edit.undo", json!({})).unwrap();
        let back = &s.active().unwrap().doc;
        assert_eq!((back.mode, &back.duotone), (ColorMode::Duotone, &before.duotone), "{ink}");
        assert_eq!(pixels(&s), gray, "{ink}");
    }
    assert_ne!(results[0], results[1], "the ink colour must change the gray");
}
