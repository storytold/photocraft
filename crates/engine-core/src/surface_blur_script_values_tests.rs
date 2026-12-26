//! #32145: a scripted Surface Blur runs with values past its dialog's ranges, as in the reference application.

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::{EngineError, Session};

const SURFACE_BLUR: &str = "filter.blur.surfaceBlur";

/// 40 x 20 px, gray 100 on the left half and 200 on the right.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 20, "background": "#c8c8c8"})).unwrap();
    s.edit("left half", |doc, _| {
        let gray = 100.0 / 255.0;
        doc.background_mut().unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 20, 20), &[gray, gray, gray, 1.0]);
        Ok(())
    })
    .unwrap();
    s
}

fn row(s: &Session) -> Vec<i32> {
    let picture = photocraft_compose::flatten(&s.active().unwrap().doc);
    (0..40).map(|x| (picture.px[10 * 40 + x][0] * 255.0).round() as i32).collect()
}

/// The filter that the reply names, and the row y = 10 after it.
fn run(params: Value) -> (Value, Vec<i32>) {
    let mut s = session();
    let steps = s.active().unwrap().history.past_len();
    let reply = s.execute(SURFACE_BLUR, params.clone()).unwrap_or_else(|e| panic!("{params}: {e}"));
    let history = &s.active().unwrap().history;
    assert_eq!((history.past_len(), history.undo_label()), (steps + 1, Some("Surface Blur")), "{params}");
    (reply["filter"].clone(), row(&s))
}

#[track_caller]
fn assert_near(got: &[i32], want: &[i32]) {
    assert!(got.len() == want.len() && got.iter().zip(want).all(|(a, b)| (a - b).abs() <= 1), "{got:?}, not {want:?}");
}

#[test]
fn a_radius_past_the_dialog_blurs_as_measured() {
    let (_, dialog) = run(json!({"radius": 100, "threshold": 255}));
    let (_, past) = run(json!({"radius": 101, "threshold": 255}));
    assert_near(&past[17..=22], &[145, 145, 146, 154, 155, 155]);
    assert!(past[19] != dialog[19] && past[20] != dialog[20], "not the row of 100");
    let (filter, far) = run(json!({"radius": 500, "threshold": 255}));
    let left = [143, 143, 144, 144, 144, 144, 145, 145, 145, 145, 145, 146];
    assert_near(&far[8..20], &left);
    assert_near(&far[20..32], &[154, 155, 155, 155, 155, 155, 156, 156, 156, 156, 157, 157]);
    assert_eq!(run(json!({"radius": 1e9, "threshold": 255})), (filter, far), "no radius goes further");
}

#[test]
fn a_radius_of_nothing_changes_nothing_and_thresholds_take_the_closest_value() {
    for radius in [0, -5] {
        let (filter, after) = run(json!({"radius": radius, "threshold": 255}));
        assert_eq!(after, row(&session()), "radius {radius}");
        assert!(filter.to_string().contains("\"radius\":0"), "the reply holds what was used: {filter}");
    }
    for (given, used) in [(300, 255), (0, 2), (1, 2)] {
        assert_eq!(run(json!({"radius": 10, "threshold": given})), run(json!({"radius": 10, "threshold": used})), "threshold {given}");
    }
}

/// A smart filter and a filter layer store their values, and the dialog could not show these.
#[test]
fn stored_values_and_wrong_types_are_refused() {
    let refused = |s: &mut Session, command: &str, params: Value, key: &str| {
        let (doc, steps) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
        let error = s.execute(command, params.clone()).expect_err(&format!("{command} {params}"));
        assert!(matches!(&error, EngineError::BadParams { .. }) && error.to_string().contains(key), "{command} {params}: {error}");
        let st = s.active().unwrap();
        assert!(std::sync::Arc::ptr_eq(&st.doc, &doc) && st.history.past_len() == steps, "{command} {params}: nothing changes");
    };
    let mut s = session();
    for key in ["radius", "threshold"] {
        for value in [json!("3"), json!(true), Value::Null, json!([3]), json!({"value": 3})] {
            refused(&mut s, SURFACE_BLUR, json!({key: value}), key);
        }
        refused(&mut s, "layer.newFilterLayer.blur.surfaceBlur", json!({key: 500}), key);
    }
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    for (key, value) in [("radius", 101), ("radius", 0), ("threshold", 300), ("threshold", 1)] {
        refused(&mut s, SURFACE_BLUR, json!({key: value}), key);
    }
    s.execute(SURFACE_BLUR, json!({"radius": 100, "threshold": 255})).unwrap();
}

/// The runner itself, called without the session's admission, stores no value the dialog could not show.
#[test]
fn the_runner_stores_no_value_past_the_dialog() {
    let mut s = session();
    let spec = crate::registry::spec(SURFACE_BLUR).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let (doc, steps) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
    for (key, value) in [("radius", 101), ("radius", 0), ("threshold", 300), ("threshold", 1)] {
        let error = (spec.run)(&mut s, &json!({key: value})).expect_err(key);
        assert!(matches!(&error, EngineError::BadParams { .. }) && error.to_string().contains(key), "{key} {value}: {error}");
        let st = s.active().unwrap();
        assert!(std::sync::Arc::ptr_eq(&st.doc, &doc) && st.history.past_len() == steps, "{key} {value}: nothing changes");
    }
    (spec.run)(&mut s, &json!({"radius": 100, "threshold": 255})).unwrap();
}

/// A call that names a smart object and goes past its ranges is refused before a floating selection on the active layer drops.
#[test]
fn a_refused_call_leaves_a_floating_selection_floating() {
    let mut s = session();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let smart = s.active().unwrap().active_layer.unwrap().0;
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 10, 10), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.float", json!({"dx": 1})).unwrap();
    let st = s.active().unwrap();
    let (steps, revision) = (st.history.past_len(), st.revision);
    let error = s.execute(SURFACE_BLUR, json!({"layer": smart, "radius": 500})).expect_err("a smart object keeps the dialog's range");
    assert!(error.to_string().contains("radius"), "{error}");
    let st = s.active().unwrap();
    assert_eq!((st.history.past_len(), st.revision), (steps, revision), "no Move step");
    assert!(crate::float_cmds::floating(st).is_some(), "the selection still floats");
}

/// A call whose target the runner would refuse (a locked or unfit layer, a mask or channel it can't write) is refused before
/// a floating selection on the active layer drops, so the redo states stay.
#[test]
fn a_refused_target_leaves_a_floating_selection_and_the_redo_states() {
    let mut s = session();
    let new_layer = |s: &mut Session, command: &str| {
        s.execute(command, json!({})).unwrap();
        s.active().unwrap().active_layer.unwrap()
    };
    let pixel_locked = new_layer(&mut s, "layer.new.layer");
    let all_locked = new_layer(&mut s, "layer.new.layer");
    let fill = new_layer(&mut s, "layer.newFillLayer.solidColor");
    new_layer(&mut s, "layer.new.layer");
    s.edit("set up", |doc, active| {
        doc.layer_mut(pixel_locked).unwrap().locks.pixels = true;
        let layer = doc.layer_mut(all_locked).unwrap();
        layer.locks.all = true;
        layer.mask = Some(photocraft_doc::LayerMask::reveal_all());
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 10, 10), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    s.execute("select.float", json!({"dx": 1})).unwrap();
    let st = s.active().unwrap();
    assert!(st.history.can_redo());
    let (steps, revision) = (st.history.past_len(), st.revision);
    for (params, why) in [
        (json!({"layer": pixel_locked.0}), "locked"),
        (json!({"layer": all_locked.0}), "locked"),
        (json!({"layer": all_locked.0, "target": "mask"}), "locked"),
        (json!({"layer": fill.0}), "not a pixel layer"),
        (json!({"layer": 9999}), "9999"),
        (json!({"target": {"channel": 3}}), "channel"),
    ] {
        let mut params = params;
        params["radius"] = json!(500);
        let error = s.execute(SURFACE_BLUR, params.clone()).expect_err(why);
        assert!(error.to_string().contains(why), "{params}: {error}");
        let st = s.active().unwrap();
        assert_eq!((st.history.past_len(), st.revision), (steps, revision), "{params}: no Move step");
        assert!(st.history.can_redo() && crate::float_cmds::floating(st).is_some(), "{params}");
    }
}
