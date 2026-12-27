//! #27718: a scripted Crystallize with a size out of 3 to 300, or with a fraction, runs with the closest allowed whole
//! number, as in the reference application, and its reply holds the size it used.

use std::sync::Arc;

use photocraft_doc::LayerContent;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::{EngineError, Session};

const CRYSTALLIZE: &str = "filter.pixelate.crystallize";
const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 48, y1: 32 };

/// A layer on which cells of another size give other colours.
fn session(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 32, "depth": depth})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("pattern", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for (x, y) in (0..32).flat_map(|y| (0..48).map(move |x| (x, y))) {
            surface.write_pixel(x, y, &[x as f32 / 47.0, y as f32 / 31.0, (x % 7) as f32 / 6.0, 1.0]);
        }
        Ok(())
    })
    .unwrap();
    s
}

/// Runs Crystallize at `size` with a fixed seed on a new document: the size in the reply and the layer's pixels.
fn run(depth: u32, size: Value) -> (Option<f64>, Vec<f32>) {
    let mut s = session(depth);
    let reply = s.execute(CRYSTALLIZE, json!({"cellSize": size, "seed": 7})).unwrap_or_else(|e| panic!("{size}: {e}"));
    let st = s.active().unwrap();
    let pixels = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(CANVAS);
    (reply["filter"]["cellSize"].as_f64(), pixels)
}

#[test]
fn a_size_out_of_range_runs_as_the_closest_allowed_one() {
    for (given, used) in [(json!(0), 3), (json!(2), 3), (json!(-5), 3), (json!(-1e300), 3), (json!(301), 300), (json!(1000), 300), (json!(1e300), 300)] {
        let (reply, pixels) = run(8, given.clone());
        assert_eq!(reply, Some(f64::from(used)), "{given}: the reply shows the size used");
        assert_eq!(pixels, run(8, json!(used)).1, "{given}");
    }
}

#[test]
fn a_fraction_runs_as_the_nearest_whole_size_at_every_depth() {
    for depth in [8, 16, 32] {
        // 5.49999999 is 5.5 as a 32-bit float: it is rounded before it becomes one.
        for (given, used) in [(10.6, 11), (10.4, 10), (2.6, 3), (300.4, 300), (5.499_999_99, 5)] {
            let (reply, pixels) = run(depth, json!(given));
            assert_eq!(reply, Some(f64::from(used)), "{given} at {depth} bit");
            assert_eq!(pixels, run(depth, json!(used)).1, "{given} at {depth} bit");
        }
    }
}

#[test]
fn a_smart_filter_remembers_the_cell_size_it_used() {
    for given in [json!(1000), json!(-5), json!(8.7)] {
        let mut s = session(8);
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        let reply = s.execute(CRYSTALLIZE, json!({"cellSize": given})).unwrap();
        let st = s.active().unwrap();
        let Some(LayerContent::Smart(sm)) = st.doc.layer(st.active_layer.unwrap()).map(|l| &l.content) else { panic!("a smart object") };
        let stored = &sm.smart_filters[0].params["cellSize"];
        assert!(stored.is_u64(), "{given}: the editor needs a whole size");
        assert_eq!(stored.as_f64(), reply["filter"]["cellSize"].as_f64(), "{given}");
    }
}

#[test]
fn a_size_that_is_not_a_number_is_refused_and_changes_nothing() {
    let mut s = session(8);
    let (doc, journal) = (s.active().unwrap().doc.clone(), s.journal.clone());
    for size in [json!("10"), json!(true), Value::Null, json!([10]), json!({"value": 10})] {
        let error = s.execute(CRYSTALLIZE, json!({"cellSize": size})).unwrap_err();
        assert!(matches!(error, EngineError::BadParams { .. }) && error.to_string().contains("cellSize"), "{size}: {error}");
        assert!(Arc::ptr_eq(&s.active().unwrap().doc, &doc), "{size}: the document is unchanged");
        assert_eq!(s.journal, journal, "{size}");
    }
}

#[test]
fn the_neighbouring_cell_filters_still_refuse_sizes_out_of_range() {
    let mut s = session(8);
    for (id, size) in [("filter.pixelate.mosaic", 1), ("filter.pixelate.mosaic", 201), ("filter.pixelate.pointillize", 2), ("filter.pixelate.pointillize", 301)]
    {
        assert!(matches!(s.execute(id, json!({"cellSize": size})), Err(EngineError::BadParams { .. })), "{id} {size}");
    }
}
