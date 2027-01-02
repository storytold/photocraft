//! #30872: Mezzotint draws a new pattern on every run, as in the reference application, unless the call names a nonzero
//! seed. `crystallize_seed_tests` checks the rule itself; these check that Mezzotint follows it.

use photocraft_doc::LayerContent;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const MEZZOTINT: &str = "filter.pixelate.mezzotint";
const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 48, y1: 32 };

/// A layer of an even middle grey, where the pattern alone decides what turns black or white.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 32})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("grey", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(CANVAS, &[0.5, 0.5, 0.5, 1.0]);
        Ok(())
    })
    .unwrap();
    s
}

fn pixels(s: &Session) -> Vec<f32> {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(CANVAS)
}

/// Runs `id` with `params`, returns the pixels it gave and undoes it, so that every run starts from the same state.
fn drawn(s: &mut Session, id: &str, params: Value) -> Vec<f32> {
    s.execute(id, params.clone()).unwrap_or_else(|e| panic!("{id} {params}: {e}"));
    let out = pixels(s);
    s.execute("edit.undo", json!({})).unwrap();
    out
}

#[test]
fn every_run_without_a_seed_draws_a_new_pattern_and_a_nonzero_seed_repeats_one() {
    let mut s = session();
    for kind in ["fineDots", "longStrokes"] {
        for params in [json!({"type": kind}), json!({"type": kind, "seed": 0})] {
            let first = drawn(&mut s, MEZZOTINT, params.clone());
            assert_ne!(drawn(&mut s, MEZZOTINT, params.clone()), first, "{params}: a second run from the same state");
            assert_ne!(drawn(&mut s, "filter.lastFilter", json!({})), first, "{params}: Last Filter");
        }
        let seeded = json!({"type": kind, "seed": 37});
        let first = drawn(&mut s, MEZZOTINT, seeded.clone());
        assert_eq!(drawn(&mut s, MEZZOTINT, seeded.clone()), first, "{seeded}");
        // The dialog sends the seed it drew for its preview beside the Seed field's 0.
        assert_eq!(drawn(&mut s, MEZZOTINT, json!({"type": kind, "seed": 0, "_drawnSeed": 37})), first, "OK applies the previewed {kind}");
    }
}

#[test]
fn a_new_smart_filter_keeps_its_pattern_and_an_older_one_without_a_seed_too() {
    let mut s = session();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute(MEZZOTINT, json!({"type": "fineDots"})).unwrap();
    let pattern = pixels(&s);
    let st = s.active().unwrap();
    let LayerContent::Smart(smart) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a smart object") };
    assert!(smart.smart_filters[0].params["seed"].as_u64().is_some_and(|seed| seed != 0), "it records its seed");
    // Hidden and shown again: both render the object anew.
    for visible in [false, true] {
        s.execute("layer.smartFilter.setVisible", json!({"index": 0, "visible": visible})).unwrap();
    }
    assert_eq!(pixels(&s), pattern);
    let mut render = |params: Value| {
        s.execute("layer.smartFilter.setParams", json!({"index": 0, "params": params, "replace": true})).unwrap();
        pixels(&s)
    };
    let older = render(json!({"type": "fineDots"}));
    assert_ne!(render(json!({"type": "fineDots", "seed": 5})), older);
    assert_eq!(render(json!({"type": "fineDots", "seed": 0})), older);
}
