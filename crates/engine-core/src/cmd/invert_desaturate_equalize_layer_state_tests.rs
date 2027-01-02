//! Invert, Desaturate and Equalize are greyed on a hidden pixel layer and on a pixel layer whose
//! image pixels (or everything) are locked, as in the reference application (#30384). A
//! transparency or position lock leaves them available, and a targeted alpha channel or Quick Mask
//! keeps today's behaviour.

use serde_json::{Value, json};

use crate::Session;

const IDS: [&str; 3] = ["image.adjustments.invert", "image.adjustments.desaturate", "image.adjustments.equalize"];

/// A white Background and an active pixel layer "Paint" half covered with a translucent colour.
fn session() -> (Session, photocraft_doc::LayerId, photocraft_doc::LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    let background = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.layer", json!({"name": "Paint"})).unwrap();
    let paint = s.active().unwrap().active_layer.unwrap();
    s.edit("paint", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surf.fill_rect(photocraft_geom::Rect::new(0, 0, 4, 8), &[0.8, 0.3, 0.1, 0.6]);
        surf.fill_rect(photocraft_geom::Rect::new(4, 0, 8, 8), &[0.2, 0.5, 0.9, 1.0]);
        Ok(())
    })
    .unwrap();
    (s, background, paint)
}

fn pixel(s: &Session, layer: photocraft_doc::LayerId, x: i32, y: i32) -> Vec<f32> {
    s.active().unwrap().doc.layer(layer).unwrap().surface().unwrap().pixel(x, y)
}

/// Every entry is greyed with a reason containing `why`, and the call is refused without changing
/// the document or adding a history state.
fn assert_refused(s: &mut Session, params: &Value, why: &str, case: &str) {
    for id in IDS {
        let reason = s.disabled_reason_with(id, params).unwrap_or_default();
        assert!(reason.contains(why), "{case}: {id} greyed with a reason about {why:?}: {reason:?}");
        let (doc, steps) = s.active().map(|st| (st.doc.clone(), st.history.past_len())).unwrap();
        let result = s.execute(id, params.clone());
        assert!(matches!(&result, Err(crate::EngineError::Disabled(_, _))), "{case}: {id}: {result:?}");
        let after = s.active().unwrap();
        assert_eq!(after.doc, doc, "{case}: {id} changes nothing");
        assert_eq!(after.history.past_len(), steps, "{case}: {id} adds no history state");
    }
}

#[test]
fn a_hidden_pixel_layer_greys_the_three_entries() {
    let (mut s, _, _) = session();
    s.execute("layer.setProps", json!({"visible": false})).unwrap();
    assert_refused(&mut s, &Value::Null, "hidden", "hidden layer");
}

#[test]
fn locked_image_pixels_or_lock_all_grey_the_three_entries() {
    for lock in [json!({"pixels": true}), json!({"all": true})] {
        let (mut s, _, _) = session();
        s.execute("layer.lockLayers", lock.clone()).unwrap();
        assert_refused(&mut s, &Value::Null, "locked", &format!("{lock}"));
    }
}

#[test]
fn a_transparency_or_position_lock_keeps_them_available() {
    for lock in [json!({"transparency": true}), json!({"position": true})] {
        let (mut s, _, paint) = session();
        s.execute("layer.lockLayers", lock.clone()).unwrap();
        for id in IDS {
            assert!(s.is_enabled(id), "{lock}: {id}: {:?}", s.disabled_reason(id));
        }
        let alpha = pixel(&s, paint, 1, 1)[3];
        s.execute("image.adjustments.invert", json!({})).unwrap();
        let px = pixel(&s, paint, 1, 1);
        assert!((px[3] - alpha).abs() < 1e-6, "{lock}: Invert keeps the transparency: {px:?}");
        assert!((px[0] - 0.2).abs() < 0.01, "{lock}: and inverts the colour: {px:?}");
        for id in &IDS[1..] {
            s.execute(id, json!({})).unwrap_or_else(|e| panic!("{lock}: {id}: {e}"));
        }
    }
}

#[test]
fn a_call_naming_a_hidden_or_locked_layer_is_refused_and_one_naming_a_shown_layer_is_not() {
    let (mut s, background, paint) = session();
    s.execute("layer.setProps", json!({"visible": false})).unwrap();
    s.execute("layer.select", json!({"layer": background.0})).unwrap();
    assert_refused(&mut s, &json!({"layer": paint.0}), "hidden", "named hidden layer");
    s.execute("layer.select", json!({"layer": paint.0})).unwrap();
    for id in IDS {
        let named = json!({"layer": background.0});
        assert!(s.is_enabled_with(id, &named), "{id} naming the shown Background: {:?}", s.disabled_reason_with(id, &named));
    }
    s.execute("image.adjustments.invert", json!({"layer": background.0})).unwrap();
    assert_eq!(pixel(&s, background, 0, 0)[..3], [0.0, 0.0, 0.0], "the named Background is inverted");
    for id in &IDS[1..] {
        s.execute(id, json!({"layer": background.0})).unwrap_or_else(|e| panic!("{id} naming the shown Background: {e}"));
    }
}

#[test]
fn a_call_naming_a_locked_layer_is_refused_while_the_active_layer_is_free() {
    let (mut s, background, paint) = session();
    s.execute("layer.lockLayers", json!({"pixels": true})).unwrap();
    s.execute("layer.select", json!({"layer": background.0})).unwrap();
    assert_refused(&mut s, &json!({"layer": paint.0}), "locked", "named locked layer");
    for id in IDS {
        let named = json!({"layer": background.0});
        assert!(s.is_enabled_with(id, &named), "{id} naming the free Background: {:?}", s.disabled_reason_with(id, &named));
    }
}

/// A colour-channel target is the layer's own pixels, so a hidden or locked layer greys it as it
/// greys the composite (not measured separately in the reference application).
#[test]
fn a_colour_channel_target_over_a_hidden_or_locked_layer_is_greyed_like_the_pixels() {
    for target in [json!({"target": {"color": 0}}), json!({"target": {"colors": [0, 2]}})] {
        let (mut s, _, _) = session();
        s.execute("layer.setProps", json!({"visible": false})).unwrap();
        assert_refused(&mut s, &target, "hidden", &format!("hidden, {target}"));
        let (mut s, _, _) = session();
        s.execute("layer.lockLayers", json!({"pixels": true})).unwrap();
        assert_refused(&mut s, &target, "locked", &format!("locked, {target}"));
    }
}

/// An alpha channel or the Quick Mask targeted over a hidden or locked layer keeps today's
/// behaviour: the commands edit it.
#[test]
fn an_alpha_channel_or_the_quick_mask_keeps_todays_behaviour() {
    for (state, change) in [("hidden", json!({"visible": false})), ("locked", json!({}))] {
        let (mut s, _, _) = session();
        if state == "hidden" {
            s.execute("layer.setProps", change).unwrap();
        } else {
            s.execute("layer.lockLayers", json!({"all": true})).unwrap();
        }
        s.execute("channel.new", json!({"name": "Alpha", "fill": "white"})).unwrap();
        s.execute("channel.target", json!({"channel": 0})).unwrap();
        for id in IDS {
            assert!(s.is_enabled(id), "{state}: {id} on an alpha channel: {:?}", s.disabled_reason(id));
            s.execute(id, json!({})).unwrap_or_else(|e| panic!("{state}: {id} on an alpha channel: {e}"));
        }
        s.execute("channel.target", json!({"channel": "composite"})).unwrap();
        s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
        for id in IDS {
            assert!(s.is_enabled(id), "{state}: {id} on the Quick Mask: {:?}", s.disabled_reason(id));
            s.execute(id, json!({})).unwrap_or_else(|e| panic!("{state}: {id} on the Quick Mask: {e}"));
        }
    }
}

/// A call naming a layer id the document does not have is judged on the active layer, as before,
/// and fails with the missing layer, not "no active layer" (autocraft-bot on #34709).
#[test]
fn a_missing_layer_id_is_not_reported_as_no_active_layer() {
    let (mut s, _, _) = session();
    let p = json!({"layer": 999});
    for id in IDS {
        if let Some(why) = s.disabled_reason_with(id, &p) {
            assert!(!why.contains("no active layer"), "{id}: {why}");
        }
        let steps = s.active().unwrap().history.past_len();
        let err = s.execute(id, p.clone()).expect_err("no layer 999").to_string();
        assert!(!err.contains("no active layer"), "{id}: {err}");
        assert!(err.contains("999"), "{id}: the error names the missing layer: {err}");
        assert_eq!(s.active().unwrap().history.past_len(), steps, "{id}");
    }
}
