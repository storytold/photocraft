//! #32032: Smart Sharpen accepts 0 for Amount and Radius, leaving every pixel unchanged in 8, 16 and 32 bits.

use photocraft_geom::Rect;
use serde_json::json;

const COMMAND: &str = "filter.sharpen.smartSharpen";

fn patterned_session(depth: u32) -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "depth": depth})).unwrap();
    s.edit("pattern", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(0, 0, 4, 8), &[0.25, 0.35, 0.45, 1.0]);
        surface.fill_rect(Rect::new(4, 0, 8, 8), &[0.75, 0.65, 0.55, 1.0]);
        if depth == 32 {
            // Positive alpha below the sharpening kernel's unpremultiply cutoff.
            surface.fill_rect(Rect::new(0, 0, 1, 1), &[0.25, -0.0, 0.45, 1e-8]);
        }
        Ok(())
    })
    .unwrap();
    s
}

fn pixels(s: &crate::Session) -> Vec<f32> {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().read_region(d.doc.bounds())
}

#[test]
fn zero_amount_or_zero_radius_leaves_every_pixel_unchanged_at_every_depth() {
    for depth in [8, 16, 32] {
        for params in [
            json!({"amount": 0, "radius": 2.0, "reduceNoise": 50}),
            json!({"amount": 200, "radius": 0, "reduceNoise": 50}),
            json!({"amount": 0, "radius": 0, "reduceNoise": 100}),
        ] {
            let mut s = patterned_session(depth);
            let before = pixels(&s);
            let steps = s.active().unwrap().history.past_len();
            s.execute(COMMAND, params.clone()).unwrap_or_else(|e| panic!("{depth}-bit {params}: {e}"));
            assert!(pixels(&s).into_iter().map(f32::to_bits).eq(before.into_iter().map(f32::to_bits)), "{depth}-bit {params} changed pixels");
            assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "{depth}-bit {params} should record one history step");
        }

        // Sanity check: non-zero amount and radius actually sharpen the edge.
        let mut s = patterned_session(depth);
        let before = pixels(&s);
        s.execute(COMMAND, json!({"amount": 200, "radius": 2.0, "reduceNoise": 0})).unwrap();
        assert_ne!(pixels(&s), before, "{depth}-bit non-zero sharpen should change the edge");
    }
}

#[test]
fn negative_amount_and_radius_are_still_refused() {
    for depth in [8, 16, 32] {
        let mut s = patterned_session(depth);
        let before = pixels(&s);
        for params in [json!({"amount": -5, "radius": 1.0}), json!({"amount": 100, "radius": -0.5})] {
            assert!(s.execute(COMMAND, params.clone()).is_err(), "{depth}-bit {params} should be refused");
            assert_eq!(pixels(&s), before, "{depth}-bit {params} should not modify pixels");
        }
    }
}
