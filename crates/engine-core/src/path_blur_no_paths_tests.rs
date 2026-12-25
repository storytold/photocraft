//! #31526: Path Blur with an empty list of paths leaves the picture as it is, and keeps the empty list.

use photocraft_doc::LayerContent;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const ID: &str = "filter.blurGallery.pathBlur";

/// A document whose active layer has black and white stripes, which any blur along the default path changes.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 20, "background": "white"})).unwrap();
    s.edit("stripes", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for x in (0..60).step_by(8) {
            surface.fill_rect(Rect::new(x, 0, x + 4, 20), &[0.0, 0.0, 0.0, 1.0]);
        }
        Ok(())
    })
    .unwrap();
    s
}

fn pixels(s: &Session) -> Vec<f32> {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(Rect::new(0, 0, 60, 20))
}

/// Runs the filter, which adds one step, and returns the paths its reply names.
fn run(s: &mut Session, params: Value) -> Value {
    let past = s.active().unwrap().history.past_len();
    let reply = s.execute(ID, params).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), past + 1, "one step");
    reply["filter"]["paths"].clone()
}

#[test]
fn an_empty_list_of_paths_changes_no_pixel() {
    for smart in [false, true] {
        for params in [json!({"paths": []}), json!({"paths": [], "speed": 80, "startX": 0.1, "endX": 0.9})] {
            let mut s = session();
            if smart {
                s.execute("filter.convertForSmartFilters", json!({})).unwrap();
            }
            let before = pixels(&s);
            assert_eq!(run(&mut s, params.clone()), json!([]), "{params}");
            assert_eq!(pixels(&s), before, "smart object {smart}: {params}");
        }
    }
}

#[test]
fn without_a_list_or_a_valid_path_in_it_the_default_path_blurs() {
    for params in [json!({}), json!({"paths": ["no path"]})] {
        let mut s = session();
        let before = pixels(&s);
        assert_eq!(run(&mut s, params.clone()).as_array().map(Vec::len), Some(1), "{params}");
        assert_ne!(pixels(&s), before, "{params}");
    }
}

#[test]
fn a_smart_filter_keeps_the_empty_list_in_the_file() {
    let mut s = session();
    s.execute("filter.convertForSmartFilters", json!({})).unwrap();
    run(&mut s, json!({"paths": []}));
    let file = photocraft_format::save_to_bytes(&s.active().unwrap().doc, &Default::default()).unwrap();
    let doc = photocraft_format::load_from_bytes(&file).unwrap();
    let LayerContent::Smart(smart) = &doc.layers[0].content else { panic!("a smart object") };
    assert_eq!(smart.smart_filters[0].params["paths"], json!([]));
}
