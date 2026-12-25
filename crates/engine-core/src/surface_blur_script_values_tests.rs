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
