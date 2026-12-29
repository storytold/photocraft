//! #32026: Smart Sharpen's Amount defaults to 200 %, as in the reference application. A new run without an amount uses
//! 200 and stores it; an amount that is named is kept, and a smart filter or an action step stored without one keeps the
//! 100 it was made with.

use photocraft_algo::FilterParams;
use photocraft_doc::LayerContent;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;
use crate::actions_cmds::playback_params;
use crate::filters::params_for;

const SHARPEN: &str = "filter.sharpen.smartSharpen";

/// A session whose active layer has an edge to sharpen.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({ "width": 16, "height": 12 })).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("pattern", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(4, 4, 8, 8), &[0.2, 0.6, 0.8, 1.0]);
        Ok(())
    })
    .unwrap();
    s
}

fn amount(params: &FilterParams) -> f32 {
    match params {
        FilterParams::SmartSharpen { amount, .. } => *amount,
        other => panic!("not Smart Sharpen: {other:?}"),
    }
}

/// The amount a run used, from the command's reply.
fn ran_with(s: &mut Session, params: Value) -> f32 {
    let reply = s.execute(SHARPEN, params).unwrap();
    amount(&serde_json::from_value(reply["filter"].clone()).unwrap())
}

#[test]
fn a_new_run_without_an_amount_uses_200_and_records_it() {
    crate::install().unwrap();
    let spec = crate::commands::find(SHARPEN).expect("Smart Sharpen is a command");
    assert!(spec.params.contains(r#""amount":1..500=200"#), "{}", spec.params);
    let mut s = session();
    for missing in [json!({}), json!({ "radius": 2 })] {
        assert_eq!(ran_with(&mut s, missing.clone()), 200.0, "{missing}");
        let (id, recorded) = s.journal.last().unwrap();
        assert_eq!((id.as_str(), recorded["amount"].as_f64()), (SHARPEN, Some(200.0)), "a recorded step plays what ran");
    }
    assert_eq!(ran_with(&mut s, json!({ "amount": 65 })), 65.0, "a named amount is kept");
}

#[test]
fn a_new_smart_filter_stores_200_and_an_old_one_without_an_amount_renders_with_100() {
    let mut s = session();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute(SHARPEN, json!({})).unwrap();
    let st = s.active().unwrap();
    let LayerContent::Smart(sm) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a smart object") };
    assert_eq!(sm.smart_filters[0].params["amount"].as_f64(), Some(200.0), "the new smart filter stores 200");
    assert_eq!(amount(&params_for(SHARPEN, &json!({ "radius": 3 })).unwrap()), 100.0);
}

#[test]
fn a_new_filter_layer_without_an_amount_stores_200() {
    let mut s = session();
    s.execute("layer.newFilterLayer.sharpen.smartSharpen", json!({ "radius": 2 })).unwrap();
    assert_eq!(s.journal.last().unwrap().1["amount"].as_f64(), Some(200.0));
}

#[test]
fn a_step_stored_without_an_amount_still_plays_with_100() {
    let mut s = session();
    let old = playback_params(&s, SHARPEN, &json!({ "radius": 2 })).unwrap();
    assert_eq!(ran_with(&mut s, old), 100.0);
    let named = playback_params(&s, SHARPEN, &json!({ "amount": 65 })).unwrap();
    assert_eq!(ran_with(&mut s, named), 65.0);
}
