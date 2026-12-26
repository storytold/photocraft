use super::*;

const LAST: &str = "filter.lastFilter";

fn picture() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 36, "height": 24})).unwrap();
    crate::tests::fill_active(&mut s, Some(Rect::new(4, 5, 24, 16)), "#cc6633");
    s
}

fn pixels(s: &Session) -> Surface {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().clone()
}

#[test]
fn lens_correction_repeats_its_values_even_after_an_earlier_filter() {
    for earlier in [false, true] {
        let mut s = picture();
        if earlier {
            s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
        }
        let params = json!({"distortion": -25, "vignetteAmount": -40, "edge": "edgeExtension"});
        s.execute(LENS, params.clone()).unwrap();
        assert!(s.is_enabled(LAST));
        let before = pixels(&s);
        let steps = s.active().unwrap().history.past_len();
        s.execute(LAST, json!({})).unwrap();
        let repeated = pixels(&s);
        assert_ne!(before, repeated);
        assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
        assert_eq!(s.active().unwrap().history.undo_label(), Some("Lens Correction"));
        s.undo();
        s.execute(LENS, params).unwrap();
        assert_eq!(pixels(&s), repeated);
    }
}

#[test]
fn lens_repeat_refuses_a_mask_or_channel() {
    for mask in [true, false] {
        let mut s = picture();
        s.execute(LENS, json!({"distortion": -25})).unwrap();
        if mask {
            s.execute("layer.layerMask.revealAll", json!({})).unwrap();
            s.execute("channel.target", json!({"channel":"mask"})).unwrap();
        } else {
            s.execute("channel.new", json!({"fill":"black"})).unwrap();
            s.execute("channel.target", json!({"channel":0})).unwrap();
        }
        let before = s.active().unwrap().doc.clone();
        let steps = s.active().unwrap().history.past_len();
        assert!(!s.is_enabled(LAST));
        assert!(s.execute(LAST, json!({})).is_err());
        assert_eq!(s.active().unwrap().doc, before);
        assert_eq!(s.active().unwrap().history.past_len(), steps);
    }
}
