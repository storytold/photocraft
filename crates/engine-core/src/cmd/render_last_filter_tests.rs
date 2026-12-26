//! Last Filter repeats Flame (#30312), Picture Frame (#31609) and Tree (#32289).

use std::sync::Arc;

use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;
use crate::actions_cmds::ActionsExt;

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 160, y1: 120 };
const LAST: &str = "filter.lastFilter";

fn filters() -> [(&'static str, Value); 3] {
    [
        ("filter.render.flame", json!({"width": 30, "length": 60, "seed": 4})),
        ("filter.render.pictureFrame", json!({"frame": "roses", "margin": 10, "seed": 4})),
        ("filter.render.tree", json!({"baseTreeType": 7, "leavesAmount": 80, "seed": 4})),
    ]
}

/// A document with an empty layer above the Background, which is active.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": CANVAS.x1, "height": CANVAS.y1})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s
}

/// Puts a red block on the active layer.
fn paint(s: &mut Session) {
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(5, 5, 40, 30), &[0.9, 0.2, 0.1, 1.0]);
        Ok(())
    })
    .unwrap();
}

fn active(s: &Session) -> LayerId {
    s.active().unwrap().active_layer.unwrap()
}

fn pixels(s: &Session, layer: LayerId) -> Vec<f32> {
    s.active().unwrap().doc.layer(layer).unwrap().surface().unwrap().read_region(CANVAS)
}

fn steps(s: &Session) -> Vec<String> {
    s.active().unwrap().history.entries().iter().map(|name| name.to_string()).collect()
}

#[test]
fn a_repeat_draws_the_same_again_in_one_step() {
    for (id, params) in filters() {
        let mut s = session();
        paint(&mut s);
        assert!(!s.is_enabled(LAST), "{id}: no filter has run");
        s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
        s.execute(id, params).unwrap();
        let (layer, drawn, after) = (active(&s), pixels(&s, active(&s)), steps(&s));
        s.execute("edit.undo", json!({})).unwrap();
        assert!(pixels(&s, layer) != drawn);
        assert!(s.is_enabled(LAST), "{id}");
        s.execute(LAST, json!({})).unwrap();
        assert!(pixels(&s, layer) == drawn, "{id}: the filter that ran last, with its values");
        assert_eq!(steps(&s), after, "{id}: one step with the name of the filter");
    }
}

#[test]
fn another_layer_takes_the_repeat_and_the_first_one_stays() {
    for (id, mut params) in filters() {
        // Also when the first run made a layer of its own.
        for new_layer in [false, true] {
            let mut s = session();
            params["newLayer"] = json!(new_layer);
            s.execute(id, params.clone()).unwrap();
            let first = active(&s);
            let drawn = pixels(&s, first);
            s.execute("layer.new.layer", json!({})).unwrap();
            let (second, layers) = (active(&s), s.active().unwrap().doc.layer_count());
            s.execute(LAST, json!({})).unwrap();
            assert!(pixels(&s, second) == drawn && pixels(&s, first) == drawn, "{id}, new layer {new_layer}");
            assert_eq!((active(&s), s.active().unwrap().doc.layer_count()), (second, layers), "{id}, new layer {new_layer}");
        }
    }
}

#[test]
fn a_layer_without_pixels_and_a_locked_one_refuse_it() {
    for (id, params) in filters() {
        for kind in ["smart object", "group", "locked"] {
            let mut s = session();
            s.execute(id, params.clone()).unwrap();
            s.execute("layer.new.layer", json!({})).unwrap();
            match kind {
                "smart object" => {
                    // An empty layer cannot be converted.
                    paint(&mut s);
                    s.execute("layer.smartObjects.convertToSmartObject", json!({}))
                }
                "group" => s.execute("layer.groupLayers", json!({})),
                _ => s.edit("lock", |doc, active| {
                    doc.layer_mut(active.unwrap()).unwrap().locks.all = true;
                    Ok(Value::Null)
                }),
            }
            .unwrap();
            let (doc, before) = (s.active().unwrap().doc.clone(), steps(&s));
            assert!(s.execute(LAST, json!({})).is_err(), "{id} on a {kind}");
            assert!(kind == "locked" || !s.is_enabled(LAST), "{id} on a {kind}");
            assert!(Arc::ptr_eq(&s.active().unwrap().doc, &doc) && steps(&s) == before, "{id} on a {kind} changes nothing");
        }
    }
}

/// #31609 measured it for Picture Frame only.
#[test]
fn a_hidden_layer_takes_no_repeated_picture_frame() {
    for (id, params) in filters() {
        let mut s = session();
        s.execute(id, params).unwrap();
        s.execute("layer.setProps", json!({"visible": false})).unwrap();
        let doc = s.active().unwrap().doc.clone();
        let refused = id == "filter.render.pictureFrame";
        assert_eq!(s.is_enabled(LAST), !refused, "{id}");
        assert_eq!(s.execute(LAST, json!({})).is_err(), refused, "{id}");
        assert_eq!(Arc::ptr_eq(&s.active().unwrap().doc, &doc), refused, "{id}");
    }
}

#[test]
fn an_action_holds_the_filter_with_its_values_and_a_later_filter_takes_its_place() {
    for (id, params) in filters() {
        let mut s = session();
        s.execute(id, params.clone()).unwrap();
        s.execute("actions.record", json!({"name": "Again"})).unwrap();
        s.execute(LAST, json!({})).unwrap();
        s.execute("actions.stop", json!({})).unwrap();
        let action = s.actions().list.actions().iter().find(|action| action.name == "Again").unwrap();
        assert_eq!((action.steps[0].command.as_str(), &action.steps[0].params), (id, &params));
        s.execute("filter.stylize.solarize", json!({})).unwrap();
        assert_eq!(crate::filters::last_filter(&s).unwrap().0, "filter.stylize.solarize");
    }
}

#[test]
fn a_mask_or_channel_target_is_refused_not_ignored() {
    for (id, params) in filters() {
        let mut s = session();
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        s.execute(id, params).unwrap();
        let (doc, before) = (s.active().unwrap().doc.clone(), steps(&s));
        // The caller names the mask: the call is greyed as it is refused.
        assert!(!s.is_enabled_with(LAST, &json!({"target": "mask"})), "{id}: the target of the call");
        assert!(s.is_enabled_with(LAST, &json!({"target": "pixels"})), "{id}: the pixels named");
        assert!(s.execute(LAST, json!({"target": "mask"})).is_err(), "{id}: the target of the call");
        // The Channels panel targets it.
        s.execute("channel.target", json!({"channel": "mask"})).unwrap();
        assert!(!s.is_enabled(LAST), "{id}: the targeted mask");
        assert!(s.execute(LAST, json!({})).is_err(), "{id}: the targeted mask");
        assert!(Arc::ptr_eq(&s.active().unwrap().doc, &doc) && steps(&s) == before, "{id}: nothing changes");
        // The layer's pixels again.
        s.execute("channel.target", json!({"channel": "composite"})).unwrap();
        assert!(s.is_enabled(LAST), "{id}: the pixels");
    }
}

#[test]
fn a_type_layer_with_its_mask_targeted_is_refused_before_it_is_rasterized() {
    for (id, params) in filters() {
        let mut s = session();
        s.execute(id, params).unwrap();
        s.execute("type.create", json!({"x": 10, "y": 40, "text": "Hello"})).unwrap();
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        let why = s.disabled_reason_with(LAST, &json!({"target": "mask"})).unwrap_or_default();
        assert!(why.contains("mask or channel"), "{id}: {why}");
        assert!(!why.contains("active layer is a Type layer"), "{id}: {why}");
    }
}

#[test]
fn a_hidden_type_layer_is_refused_before_it_is_rasterized() {
    for (id, params) in filters() {
        let mut s = session();
        s.execute(id, params).unwrap();
        s.execute("type.create", json!({"x": 10, "y": 40, "text": "Hello"})).unwrap();
        s.execute("layer.setProps", json!({"visible": false})).unwrap();
        let why = s.disabled_reason(LAST);
        // Only Picture Frame is refused on a hidden layer; the others keep the Type-layer refusal.
        assert_eq!(why.as_deref().is_some_and(|why| why.contains("hidden")), id == "filter.render.pictureFrame", "{id}: {why:?}");
    }
}

#[test]
fn the_layer_a_call_names_is_judged_not_the_active_one() {
    for (id, params) in filters() {
        let mut s = session();
        s.execute(id, params).unwrap();
        let pixel = active(&s);
        s.execute("type.create", json!({"x": 10, "y": 40, "text": "Hello"})).unwrap();
        let text = active(&s);
        // Pixels named while a Type layer is active: the repeat runs there.
        for named in [json!({"layer": pixel.0}), json!({"layer": pixel.0, "target": "pixels"})] {
            assert!(s.is_enabled_with(LAST, &named), "{id}: {named}");
            s.execute(LAST, named).unwrap();
        }
        // A group named while a Type layer is active: not refused in the words that offer to rasterize the Type layer.
        s.execute("layer.new.group", json!({})).unwrap();
        let group = active(&s);
        s.execute("layer.select", json!({"layer": text.0})).unwrap();
        for named in [json!({"layer": group.0}), json!({"layer": group.0, "target": "pixels"})] {
            let why = s.disabled_reason_with(LAST, &named).unwrap_or_default();
            assert!(!why.is_empty() && !why.contains("active layer is a Type layer"), "{id}: {named}: {why}");
        }
        // A group named while pixels are active: greyed as it is refused.
        s.execute("layer.select", json!({"layer": pixel.0})).unwrap();
        assert!(!s.is_enabled_with(LAST, &json!({"layer": group.0})), "{id}");
        assert!(s.execute(LAST, json!({"layer": group.0})).is_err(), "{id}");
    }
}

#[test]
fn a_refused_repeat_leaves_a_floating_selection_floating() {
    for (id, params) in filters() {
        // Locked pixels and a group, each as the active layer and as one the call names.
        for (kind, named) in [("locked", false), ("locked", true), ("group", true)] {
            let mut s = session();
            paint(&mut s);
            s.execute(id, params.clone()).unwrap();
            let first = active(&s);
            let refused = if kind == "group" {
                s.execute("layer.new.group", json!({})).unwrap();
                active(&s)
            } else {
                s.edit("lock", |doc, _| {
                    doc.layer_mut(first).unwrap().locks.pixels = true;
                    Ok(())
                })
                .unwrap();
                first
            };
            let mut call = json!({});
            let mut floated = first;
            if named {
                // Another layer floats, so only the named one can refuse.
                s.execute("layer.new.layer", json!({})).unwrap();
                paint(&mut s);
                floated = active(&s);
                call = json!({"layer": refused.0});
            }
            s.execute("layer.select", json!({"layer": floated.0})).unwrap();
            s.execute("select.rect", json!({"x": 5, "y": 5, "width": 20, "height": 20})).unwrap();
            s.execute("select.float", json!({"dx": 5})).unwrap();
            let (doc, before) = (s.active().unwrap().doc.clone(), steps(&s));
            assert!(s.execute(LAST, call).is_err(), "{id}, {kind}, named {named}");
            assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "{id}, {kind}, named {named}: still floating");
            assert!(Arc::ptr_eq(&s.active().unwrap().doc, &doc) && steps(&s) == before, "{id}, {kind}, named {named}: nothing changes");
        }
    }
}

#[test]
fn a_call_naming_the_pixels_repeats_while_the_panel_targets_a_mask_or_channel() {
    for (id, params) in filters() {
        for panel in ["mask", "Alpha 1"] {
            let mut s = session();
            s.execute("layer.layerMask.revealAll", json!({})).unwrap();
            s.execute("channel.new", json!({"name": "Alpha 1", "fill": "black"})).unwrap();
            s.execute(id, params.clone()).unwrap();
            let layer = active(&s);
            let drawn = pixels(&s, layer);
            s.execute("edit.undo", json!({})).unwrap();
            s.execute("channel.target", json!({"channel": panel})).unwrap();
            let named = json!({"target": "pixels"});
            assert!(!s.is_enabled(LAST), "{id}, {panel}: the panel's target alone is refused");
            assert!(s.is_enabled_with(LAST, &named), "{id}, {panel}: the pixels named");
            s.execute(LAST, named).unwrap();
            assert!(pixels(&s, layer) == drawn, "{id}, {panel}: drawn on the layer's pixels");
        }
    }
}
