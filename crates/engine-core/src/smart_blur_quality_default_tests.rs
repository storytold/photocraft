//! #31994: Smart Blur's Quality lists Low, Medium, High and defaults to Low, as in the reference application. A new
//! run without a quality uses Low and a new smart filter stores it; a quality that is named is kept, and a smart filter
//! stored without one still renders as High, as it did.

use photocraft_algo::{BlurQuality, FilterParams};
use photocraft_doc::LayerContent;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;
use crate::filters::params_for;

const SMART_BLUR: &str = "filter.blur.smartBlur";

/// A session whose active layer has an edge for Smart Blur to keep.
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

fn quality(params: &FilterParams) -> BlurQuality {
    match params {
        FilterParams::SmartBlur { quality, .. } => *quality,
        other => panic!("not Smart Blur: {other:?}"),
    }
}

/// The quality a run used, from the command's reply.
fn ran_with(reply: &Value) -> BlurQuality {
    quality(&serde_json::from_value(reply["filter"].clone()).unwrap())
}

#[test]
fn the_quality_menu_lists_low_medium_high_and_opens_at_low() {
    crate::install().unwrap();
    let spec = crate::commands::find(SMART_BLUR).expect("Smart Blur is a command");
    assert!(spec.params.contains(r#""quality":"low|medium|high"="low""#), "{}", spec.params);
}

#[test]
fn a_new_run_without_a_quality_uses_low_and_a_named_one_is_kept() {
    assert_eq!(ran_with(&session().execute(SMART_BLUR, json!({})).unwrap()), BlurQuality::Low, "no quality");
    for (name, want) in [("low", BlurQuality::Low), ("medium", BlurQuality::Medium), ("high", BlurQuality::High)] {
        assert_eq!(ran_with(&session().execute(SMART_BLUR, json!({ "quality": name })).unwrap()), want, "{name}");
    }
}

#[test]
fn a_new_smart_filter_stores_low_and_an_old_one_without_a_quality_renders_high() {
    let mut s = session();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute(SMART_BLUR, json!({})).unwrap();
    let st = s.active().unwrap();
    let LayerContent::Smart(sm) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a smart object") };
    assert_eq!(sm.smart_filters[0].params["quality"], json!("low"), "the new smart filter stores Low");
    // A smart filter saved before this change without a quality keeps its look.
    assert_eq!(quality(&params_for(SMART_BLUR, &json!({ "radius": 3 })).unwrap()), BlurQuality::High);
}
