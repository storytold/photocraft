//! Scripted Unsharp Mask uses the nearest dialog limit, including on smart objects (#32368).

use photocraft_doc::LayerContent;
use photocraft_geom::Rect;
use serde_json::json;

const ID: &str = "filter.sharpen.unsharpMask";

fn image() -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 4, "background": "transparent"})).unwrap();
    s.edit("edge", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(0, 0, 4, 4), &[0.3, 0.4, 0.5, 1.0]);
        surface.fill_rect(Rect::new(4, 0, 8, 4), &[0.6, 0.7, 0.8, 1.0]);
        Ok(())
    })
    .unwrap();
    s
}

#[test]
fn scripted_limits_match_the_reply_pixels_and_smart_filter() {
    let run = |params| {
        let mut s = image();
        let reply = s.execute(ID, params).unwrap();
        let d = s.active().unwrap();
        (reply["filter"].clone(), d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().read_region(d.doc.bounds()))
    };
    for (given, used) in [
        (json!({"amount":600, "radius":1001, "threshold":-5}), json!({"amount":500, "radius":1000, "threshold":0})),
        (json!({"amount":-50, "radius":0, "threshold":300}), json!({"amount":1, "radius":0.1, "threshold":255})),
    ] {
        let (reply, pixels) = run(given.clone());
        assert_eq!((reply.clone(), pixels), run(used.clone()));
        let mut s = image();
        s.execute("filter.convertForSmartFilters", json!({})).unwrap();
        s.execute(ID, given).unwrap();
        let d = s.active().unwrap();
        let LayerContent::Smart(sm) = &d.doc.layer(d.active_layer.unwrap()).unwrap().content else { panic!() };
        for key in ["amount", "radius", "threshold"] {
            let expected = used[key].as_f64().unwrap() as f32;
            assert_eq!(reply[key].as_f64().unwrap() as f32, expected);
            assert_eq!(sm.smart_filters[0].params[key].as_f64().unwrap() as f32, expected);
        }
    }
    assert_eq!(run(json!({"amount":0})), run(json!({"amount":1})));
    assert_ne!(run(json!({"amount":1})).1, run(json!({"amount":500})).1);
}

/// Amount and Threshold run and are stored as whole numbers, halves to even as the dialog shows
/// them, while Radius stays fractional: the reply, a smart filter and a filter layer agree.
#[test]
fn fractional_amount_and_threshold_are_stored_as_the_whole_numbers_that_run() {
    let stored_in_layer = |given: serde_json::Value| {
        let mut s = image();
        let made = s.execute("layer.newFilterLayer.sharpen.unsharpMask", given).unwrap();
        let d = s.active().unwrap();
        let LayerContent::Filter(f) = &d.doc.layer(photocraft_doc::LayerId(made["layer"].as_u64().unwrap())).unwrap().content else { panic!() };
        f.params.clone()
    };
    for (given, used) in [
        (json!({"amount":37.4, "radius":1.5, "threshold":3.4}), json!({"amount":37, "radius":1.5, "threshold":3})),
        (json!({"amount":32.5, "radius":1.5, "threshold":0.5}), json!({"amount":32, "radius":1.5, "threshold":0})),
        (json!({"amount":33.5, "radius":1.5, "threshold":2.5}), json!({"amount":34, "radius":1.5, "threshold":2})),
    ] {
        let mut s = image();
        let reply = s.execute(ID, given.clone()).unwrap()["filter"].clone();
        let mut whole = image();
        assert_eq!(reply, whole.execute(ID, used.clone()).unwrap()["filter"]);
        let pixels = |s: &crate::Session| {
            let d = s.active().unwrap();
            d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().read_region(d.doc.bounds())
        };
        assert_eq!(pixels(&s), pixels(&whole));

        let mut smart = image();
        smart.execute("filter.convertForSmartFilters", json!({})).unwrap();
        smart.execute(ID, given.clone()).unwrap();
        let d = smart.active().unwrap();
        let LayerContent::Smart(sm) = &d.doc.layer(d.active_layer.unwrap()).unwrap().content else { panic!() };
        let layer = stored_in_layer(given);
        for key in ["amount", "radius", "threshold"] {
            let expected = used[key].as_f64().unwrap();
            assert_eq!(sm.smart_filters[0].params[key].as_f64(), Some(expected), "smart filter {key}");
            assert_eq!(layer[key].as_f64(), Some(expected), "filter layer {key}");
            assert_eq!(reply[key].as_f64(), Some(expected), "reply {key}");
        }
    }
}
