//! #29519: empty Displace targets fail before map resolution or a floating-selection drop.

use crate::Session;
use crate::filters::{DISPLACE_EMPTY, last_filter};
use photocraft_doc::LayerId;
use serde_json::{Value, json};

const DISPLACE: &str = "filter.distort.displace";

fn layers() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":16,"height":16,"background":"white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(photocraft_geom::Rect::new(1, 1, 10, 10), &[0.5, 0.25, 0.125, 1.0]);
        Ok(())
    })
    .unwrap();
    let paint = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let empty = s.active().unwrap().active_layer.unwrap();
    (s, paint, empty)
}

fn refused(s: &mut Session, id: &str, params: Value) {
    let st = s.active().unwrap();
    let (doc, history, last) = (st.doc.clone(), st.history.past_len(), last_filter(s));
    let error = s.execute(id, params).unwrap_err().to_string();
    assert!(error.ends_with(DISPLACE_EMPTY), "{error}");
    let st = s.active().unwrap();
    assert!(std::sync::Arc::ptr_eq(&doc, &st.doc));
    assert_eq!(st.history.past_len(), history);
    assert_eq!(last_filter(s), last);
}

#[test]
fn the_named_layer_wins_and_an_empty_one_takes_priority_over_the_map() {
    let (mut s, paint, empty) = layers();
    s.execute("filter.blur.gaussianBlur", json!({"layer":paint.0, "radius":1})).unwrap();
    for params in [json!({}), json!({"mapPath":"missing-displacement-map.psd"}), json!({"mapDocument":0})] {
        refused(&mut s, DISPLACE, params);
    }
    s.execute(DISPLACE, json!({"layer":paint.0, "mapDocument":0})).unwrap();
    assert_eq!(last_filter(&s).unwrap().0, DISPLACE);
    s.execute("layer.select", json!({"layer":empty.0})).unwrap();
    refused(&mut s, "filter.lastFilter", json!({}));

    s.execute("layer.select", json!({"layer":paint.0})).unwrap();
    s.execute("select.rect", json!({"x":2,"y":2,"width":5,"height":5})).unwrap();
    s.execute("select.float", json!({"dx":1})).unwrap();
    refused(&mut s, DISPLACE, json!({"layer":empty.0, "mapDocument":0}));
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some());
}

#[test]
fn the_empty_layers_masks_and_alpha_channel_can_still_be_displaced() {
    let (mut s, _, _) = layers();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute(DISPLACE, json!({"target":"mask","mapDocument":0})).unwrap();
    s.execute("select.rect", json!({"x":2,"y":2,"width":5,"height":5})).unwrap();
    s.execute("select.saveSelection", json!({"name":"Alpha 1"})).unwrap();
    s.execute(DISPLACE, json!({"target":{"channel":0},"mapDocument":0})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    s.execute(DISPLACE, json!({"target":"quickMask","mapDocument":0})).unwrap();
}
