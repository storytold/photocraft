//! Twirl (#32301) and Unsharp Mask (#32357) run a fraction as the whole number next to it, and Median (#30815) as the one below.

use photocraft_algo::FilterParams;
use photocraft_doc::LayerContent;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const TWIRL: &str = "filter.distort.twirl";
const UNSHARP: &str = "filter.sharpen.unsharpMask";
const MEDIAN: &str = "filter.noise.median";

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("pattern", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for (x, y) in (0..48).step_by(3).flat_map(|y| (0..64).step_by(4).map(move |x| (x, y))) {
            let level = ((x * 7 + y * 5) % 23) as f32 / 22.0;
            surface.fill_rect(Rect::new(x, y, x + 4, y + 3), &[level, 1.0 - level, 0.5, 1.0]);
        }
        Ok(())
    })
    .unwrap();
    s
}

fn run(id: &str, params: &Value) -> Vec<[f32; 4]> {
    let mut s = session();
    s.execute(id, params.clone()).unwrap();
    photocraft_compose::flatten(&s.active().unwrap().doc).into_px()
}

#[test]
fn a_fraction_runs_as_the_number_next_to_it() {
    for (id, given, whole, other) in [
        (TWIRL, json!({"angle": 12.5}), json!({"angle": 13}), json!({"angle": 12})),
        (TWIRL, json!({"angle": -12.5}), json!({"angle": -13}), json!({"angle": -12})),
        (TWIRL, json!({"angle": 12.4}), json!({"angle": 12}), json!({"angle": 13})),
        (UNSHARP, json!({"amount": 37.4, "radius": 2}), json!({"amount": 37, "radius": 2}), json!({"amount": 38, "radius": 2})),
        (UNSHARP, json!({"amount": 37.6, "radius": 2}), json!({"amount": 38, "radius": 2}), json!({"amount": 37, "radius": 2})),
        (
            UNSHARP,
            json!({"amount": 200, "radius": 2, "threshold": 3.4}),
            json!({"amount": 200, "radius": 2, "threshold": 3}),
            json!({"amount": 200, "radius": 2, "threshold": 60}),
        ),
        (MEDIAN, json!({"radius": 1.5}), json!({"radius": 1}), json!({"radius": 2})),
        (MEDIAN, json!({"radius": 2.6}), json!({"radius": 2}), json!({"radius": 3})),
        // The radius keeps its fraction.
        (UNSHARP, json!({"amount": 200, "radius": 1.6}), json!({"amount": 200, "radius": 1.6}), json!({"amount": 200, "radius": 2})),
    ] {
        let got = run(id, &given);
        assert!(got == run(id, &whole) && got != run(id, &other), "{id} {given} is {whole}, not {other}");
    }
}

#[test]
fn a_filter_layer_holds_the_whole_number() {
    let mut s = session();
    let angle = |s: &Session| {
        let st = s.active().unwrap();
        let LayerContent::Filter(filter) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a filter layer") };
        filter.params["angle"].as_f64()
    };
    s.execute("layer.newFilterLayer.distort.twirl", json!({"angle": 12.5})).unwrap();
    assert_eq!(angle(&s), Some(13.0));
    s.execute("layer.setFilterLayer", json!({"params": {"angle": -20.4}})).unwrap();
    assert_eq!(angle(&s), Some(-20.0));
}

#[test]
fn a_new_smart_filter_holds_the_whole_number_and_an_old_one_keeps_its_fraction() {
    let mut s = session();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute(TWIRL, json!({"angle": 12.5})).unwrap();
    s.execute(MEDIAN, json!({"radius": 2.6})).unwrap();
    let state = s.active().unwrap();
    let LayerContent::Smart(smart) = &state.doc.layer(state.active_layer.unwrap()).unwrap().content else { panic!("a smart object") };
    let stored = |id: &str, key: &str| smart.smart_filters.iter().find(|filter| filter.command == id).and_then(|filter| filter.params[key].as_f64());
    assert_eq!((stored(TWIRL, "angle"), stored(MEDIAN, "radius")), (Some(13.0), Some(2.0)));
    // What a smart filter renders with. Median reads a fraction there as a script does.
    assert_eq!(crate::filters::params_for(TWIRL, &json!({"angle": 12.5})), Some(FilterParams::Twirl { angle: 12.5 }));
    assert_eq!(crate::filters::params_for(MEDIAN, &json!({"radius": 2.6})), Some(FilterParams::Median { radius: 2.0 }));
}
