use super::tests::paint_halves;
use super::*;

fn painted() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 4, "mode": "cmyk"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    paint_halves(&mut s);
    s
}

#[test]
fn invalid_widths_refuse_without_an_edit() {
    let mut s = painted();
    let before = s.active().unwrap().doc.clone();
    let history = s.active().unwrap().history.past_len();
    for width in [json!(0), json!(0.4), json!(-0.4), json!(-1), json!(-5), json!("abc"), json!(null), json!(true), json!({"pt": 1})] {
        let result = s.execute("image.trap", json!({"width": width}));
        assert!(matches!(result, Err(EngineError::BadParams { .. })), "width {width}: {result:?}");
        let d = s.active().unwrap();
        assert_eq!(d.doc, before, "width {width}: document unchanged");
        assert_eq!(d.history.past_len(), history, "width {width}: no history edit");
    }
}

#[test]
fn invalid_width_does_not_settle_a_floating_selection() {
    let mut s = painted();
    s.execute("select.rect", json!({"x": 1, "y": 1, "width": 3, "height": 2})).unwrap();
    s.execute("select.float", json!({"dx": 1, "dy": 0})).unwrap();
    assert!(s.active().unwrap().floating.is_some());
    let history = s.active().unwrap().history.past_len();
    for width in [json!(0.4), json!("abc")] {
        let params = json!({"width": width});
        assert!(s.precheck("image.trap", &params).is_err());
        assert!(s.execute("image.trap", params).is_err());
        let d = s.active().unwrap();
        assert!(d.floating.is_some());
        assert_eq!(d.history.past_len(), history);
    }
}

#[test]
fn default_and_large_positive_widths_still_trap() {
    for (params, expected) in [(json!({}), 1), (json!({"width": 0.5}), 1), (json!({"width": 11}), 11)] {
        let mut s = painted();
        let before = s.active().unwrap().doc.clone();
        let history = s.active().unwrap().history.past_len();
        let result = s.execute("image.trap", params).unwrap();
        assert_eq!(result, json!({"trapped": true, "width": expected}));
        assert_ne!(s.active().unwrap().doc, before);
        assert_eq!(s.active().unwrap().history.past_len(), history + 1);
    }
}
