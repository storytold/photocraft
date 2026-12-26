//! #31302: what Oil Paint starts with, and what a call, a recorded step or an older smart filter that leaves values out
//! runs with.

use photocraft_doc::{LayerContent, SmartFilter};
use serde_json::{Value, json};

use crate::Session;
use crate::actions_cmds::{Action, ActionStep, ActionsExt};

const OIL: &str = "filter.stylize.oilPaint";

/// The measured start values.
fn start() -> Value {
    json!({"stylization": 4.0, "cleanliness": 2.3, "scale": 0.8, "bristleDetail": 10.0, "lighting": true, "angle": -60.0, "shine": 1.3})
}

/// The start values before #31302.
fn old_start() -> Value {
    json!({"stylization": 4.0, "cleanliness": 5.0, "scale": 1.0, "bristleDetail": 5.0, "lighting": true, "angle": -60.0, "shine": 1.0})
}

/// A layer with clouds, as pixels or as a Smart Object.
fn session(smart: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 32})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("filter.render.clouds", json!({"seed": 5})).unwrap();
    if smart {
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    }
    s
}

fn pixels(s: &Session) -> Vec<[f32; 4]> {
    photocraft_compose::flatten(&s.active().unwrap().doc).into_px()
}

fn painted(params: Value) -> Vec<[f32; 4]> {
    let mut s = session(false);
    s.execute(OIL, params).unwrap();
    pixels(&s)
}

fn smart_filter(s: &Session) -> SmartFilter {
    let st = s.active().unwrap();
    match &st.doc.layer(st.active_layer.unwrap()).unwrap().content {
        LayerContent::Smart(smart) => smart.smart_filters[0].clone(),
        _ => panic!("not a smart object"),
    }
}

#[test]
fn a_call_takes_the_start_value_for_each_value_it_leaves_out() {
    let want = painted(start());
    assert!(want != painted(old_start()));
    assert!(painted(Value::Null) == want);
    for key in start().as_object().unwrap().keys() {
        let mut params = start();
        params.as_object_mut().unwrap().remove(key);
        assert!(painted(params) == want, "without {key}");
    }
    // A value that is given stays.
    assert!(painted(json!({"cleanliness": 5.0, "scale": 1.0, "bristleDetail": 5.0, "shine": 1.0})) == painted(old_start()));
}

/// The dialog reads its start values from the description of the parameters.
#[test]
fn the_dialog_starts_with_the_same_values() {
    let mut s = session(true);
    s.execute(OIL, json!({})).unwrap();
    let ran = smart_filter(&s).params;
    let described = crate::commands::find(OIL).unwrap().params;
    for (key, value) in start().as_object().unwrap().iter().filter(|(key, _)| *key != "lighting") {
        let text = described.split(&format!("\"{key}\":")).nth(1).unwrap().split(['=', ',', '}']).nth(1).unwrap();
        assert_eq!(text.parse::<f64>().ok(), value.as_f64(), "{key} in the dialog");
        assert_eq!(ran[key].as_f64(), value.as_f64(), "{key} of a smart filter added without values");
    }
}

#[test]
fn a_smart_filter_saved_without_values_keeps_its_look() {
    let look = |params: Value| {
        let mut s = session(true);
        s.execute(OIL, start()).unwrap();
        s.execute("layer.smartFilter.setParams", json!({"index": 0, "params": params, "replace": true})).unwrap();
        (pixels(&s), smart_filter(&s).params)
    };
    let (old, _) = look(old_start());
    let (saved, params) = look(json!({}));
    assert!(saved == old);
    assert!(look(start()).0 != old);
    // Its editor opens with what it renders with.
    let shown = |params: &Value| crate::filters_ext::oil_paint_filter_params(params.as_object().unwrap());
    let mut all = Value::Object(shown(&params));
    all["lighting"] = json!(true);
    assert_eq!(all, old_start());
    let broken = json!({"cleanliness": null, "scale": "big", "shine": 7.0});
    assert!(look(broken.clone()).0 == look(json!({"shine": 7.0})).0);
    assert_eq!(shown(&broken), shown(&json!({"shine": 7.0})));
}

#[test]
fn an_exported_step_writes_the_start_values() {
    let action = Action::new("Paint", vec![ActionStep::new(OIL, json!({}))]);
    let (atn, _) = crate::atn_cmds::export("Set", &[&action], &[], false).unwrap();
    let mut s = crate::session();
    s.execute("actions.load", json!({"data": photocraft_paint::tile::b64_encode(&atn)})).unwrap();
    let step = s.actions().list.actions().iter().find(|a| a.name == "Paint").unwrap().steps[0].clone();
    for (key, value) in start().as_object().unwrap() {
        match value.as_f64() {
            Some(n) => assert!((step.params[key].as_f64().unwrap() - n).abs() < 1e-6, "{key}: {}", step.params),
            None => assert_eq!(&step.params[key], value, "{key}"),
        }
    }
}
