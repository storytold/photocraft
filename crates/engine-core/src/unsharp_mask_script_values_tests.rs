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
    // The upper radius limit is read from the parsed and the stored settings: a run this far reads thousands of pixels around the layer.
    let settings = |radius| crate::filters::params_for(ID, &json!({"radius": radius})).unwrap();
    assert!(settings(1001) == settings(1000) && settings(1000) != settings(999));
    crate::install().unwrap();
    let mut stored = json!({"radius": 1001}).as_object().unwrap().clone();
    crate::filters::clamp_to_limits(ID, &mut stored);
    assert_eq!(stored["radius"].as_f64(), Some(1000.0), "the reply and a smart filter hold what runs");
    for (given, used) in [
        (json!({"amount":600, "radius":3, "threshold":-5}), json!({"amount":500, "radius":3, "threshold":0})),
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
