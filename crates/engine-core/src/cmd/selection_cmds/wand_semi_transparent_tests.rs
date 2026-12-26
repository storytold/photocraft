//! #33312: on a layer's own pixels the Magic Wand goes by colour, not by opacity.

use photocraft_geom::Rect;
use serde_json::json;

/// Which of the five 10 px patches a click on patch `at` selects.
fn clicked(s: &mut crate::Session, at: i32, tolerance: u32, all_layers: bool) -> [bool; 5] {
    s.execute("select.magicWand", json!({"x": at * 10 + 5, "y": 5, "tolerance": tolerance, "contiguous": false, "sampleAllLayers": all_layers})).unwrap();
    let mask = s.active().unwrap().doc.selection.as_ref().unwrap();
    [0, 1, 2, 3, 4].map(|k| mask.sample_channel(k * 10 + 5, 5, 0) == 1.0)
}

#[test]
fn the_wand_takes_every_visible_pixel_of_the_colour() {
    // RGB compares the 8-bit picture, Lab the document's own channels: two separate fills.
    for mode in ["rgb", "lab"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 50, "height": 10, "mode": mode, "depth": 8, "background": "white"})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        s.edit("paint", |doc, _| {
            let surface = doc.layers.last_mut().unwrap().surface_mut().unwrap();
            // One colour at 100, 50 and 10 % opacity, a far colour at 50 %, then nothing.
            for (k, (v, alpha)) in [(0.2, 1.0), (0.2, 0.5), (0.2, 0.1), (0.8, 0.5)].into_iter().enumerate() {
                let x = k as i32 * 10;
                surface.fill_rect(Rect::new(x, 0, x + 10, 10), &[v, 0.5, 0.5, alpha]);
            }
            Ok(())
        })
        .unwrap();
        for tolerance in [0, 32] {
            for at in [0, 2] {
                assert_eq!(clicked(&mut s, at, tolerance, false), [true, true, true, false, false], "{mode}, tolerance {tolerance}, patch {at}");
                // The far colour beside the 10 % patch gets its fringe by colour alone: the two
                // opacities would leave it at most half as strong.
                let fringe = s.active().unwrap().doc.selection.as_ref().unwrap().sample_channel(30, 5, 0);
                assert!((0.25..1.0).contains(&fringe), "{mode}, tolerance {tolerance}, patch {at}: fringe {fringe}");
            }
            assert_eq!(clicked(&mut s, 4, tolerance, false), [false, false, false, false, true], "{mode}, tolerance {tolerance}, transparent");
        }
        // The composite over white shows the half opaque patch as another colour.
        assert_eq!(clicked(&mut s, 0, 32, true), [true, false, false, false, false], "{mode}, Sample All Layers");
    }
}
