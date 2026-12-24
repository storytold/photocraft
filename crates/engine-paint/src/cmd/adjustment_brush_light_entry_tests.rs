//! The Adjustment Brush's Light entry (#25441), as measured in the reference application: outside 8 and 16 bit
//! RGB it makes a classic Brightness/Contrast layer, and an active Brightness/Contrast layer counts as Light
//! in every document. A new layer in 8 and 16 bit RGB waits for the Light adjustment layer (#6543).

use photocraft_doc::{Adjustment, ColorMode, LayerContent, SampleType};
use serde_json::{Value, json};

use super::adjustment_brush_cmds::{NEW_LAYER_LABEL, STROKE_LABEL, active_kind, enabled_in, offered_now};
use crate::Session;

const CMD: &str = "paint.adjustmentBrush";

fn doc(convert: Option<&str>) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 150, "background": "white"})).unwrap();
    if let Some(cmd) = convert {
        s.execute(cmd, json!({})).unwrap();
    }
    s
}

fn dab(x: i32, subtract: bool) -> Value {
    json!({"kind": "light", "subtract": subtract, "points": [[x, 75, 1.0]], "size": 30, "hardness": 1.0, "opacity": 1.0, "flow": 1.0})
}

fn active(s: &Session) -> &photocraft_doc::Layer {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap()
}

fn mask_at(s: &Session, x: i32) -> f32 {
    active(s).mask.as_ref().expect("a layer mask").surface.sample_channel(x, 75, 0)
}

/// Layers and history states.
fn counts(s: &Session) -> (usize, usize) {
    let st = s.active().unwrap();
    (st.doc.walk().len(), st.history.past_len())
}

fn undo_label(s: &Session) -> Option<&str> {
    s.active().unwrap().history.undo_label()
}

#[test]
fn outside_8_and_16_bit_rgb_light_makes_a_classic_layer_and_then_paints_into_it() {
    for cmd in ["image.mode.grayscale", "image.mode.cmyk", "image.mode.lab", "image.mode.bits32"] {
        let mut s = doc(Some(cmd));
        assert!(offered_now(&s, "light"), "{cmd}: offered");
        let (layers, states) = counts(&s);
        let r = s.execute(CMD, dab(50, false)).unwrap_or_else(|e| panic!("{cmd}: {e}"));
        assert_eq!(r["created"], json!(true), "{cmd}");
        assert_eq!(counts(&s), (layers + 1, states + 1), "{cmd}: one layer, one state");
        assert_eq!(undo_label(&s), Some(NEW_LAYER_LABEL), "{cmd}");
        assert_eq!(active(&s).name, "Light 1", "{cmd}");
        let classic = LayerContent::Adjustment(Adjustment::BrightnessContrast { brightness: 50.0, contrast: 50.0, legacy: false });
        assert!(active(&s).content == classic, "{cmd}");
        assert_eq!((mask_at(&s, 50), mask_at(&s, 150)), (1.0, 0.0), "{cmd}: black plus the dab");

        let r = s.execute(CMD, dab(150, false)).unwrap();
        assert_eq!(r["created"], json!(false), "{cmd}");
        assert_eq!(counts(&s), (layers + 1, states + 2), "{cmd}: no second layer");
        assert_eq!(undo_label(&s), Some(STROKE_LABEL), "{cmd}");
        assert_eq!((mask_at(&s, 50), mask_at(&s, 150)), (1.0, 1.0), "{cmd}");
        assert!(active(&s).content == classic, "{cmd}: values unchanged");
    }
}

#[test]
fn an_active_brightness_contrast_layer_counts_as_light_in_every_document() {
    for (convert, legacy) in [(None, false), (None, true), (Some("image.mode.bits16"), false), (Some("image.mode.cmyk"), false)] {
        let mut s = doc(convert);
        s.execute("layer.newAdjustmentLayer.brightnessContrast", json!({"brightness": 20, "contrast": 10, "legacy": legacy})).unwrap();
        assert_eq!(active_kind(&s), Some("light"), "{convert:?}");
        assert!(offered_now(&s, "light"), "{convert:?}");
        let (layers, states) = counts(&s);
        let r = s.execute(CMD, dab(50, true)).unwrap_or_else(|e| panic!("{convert:?}: {e}"));
        assert_eq!(r["created"], json!(false), "{convert:?}");
        assert_eq!(counts(&s), (layers, states + 1), "{convert:?}");
        assert_eq!(undo_label(&s), Some(STROKE_LABEL), "{convert:?}");
        assert_eq!((mask_at(&s, 50), mask_at(&s, 150)), (0.0, 1.0), "{convert:?}");
        let kept = LayerContent::Adjustment(Adjustment::BrightnessContrast { brightness: 20.0, contrast: 10.0, legacy });
        assert!(active(&s).content == kept, "{convert:?}: values and mode unchanged");
    }
}

/// No Light layer in 8 and 16 bit RGB yet: the stroke says so and leaves nothing behind, also over a
/// Brightness/Contrast layer without a mask to paint into.
#[test]
fn in_8_and_16_bit_rgb_a_new_light_layer_is_refused() {
    for (convert, depth) in [(None, SampleType::U8), (Some("image.mode.bits16"), SampleType::U16)] {
        let mut s = doc(convert);
        assert!(!enabled_in("light", ColorMode::Rgb, depth));
        for maskless in [false, true] {
            if maskless {
                s.execute("layer.newAdjustmentLayer.brightnessContrast", json!({"brightness": 20})).unwrap();
                s.execute("layer.layerMask.delete", json!({})).unwrap();
                assert!(active(&s).mask.is_none());
            }
            assert!(!offered_now(&s, "light"), "{depth:?}");
            let before = counts(&s);
            let e = s.execute(CMD, dab(50, false)).unwrap_err().to_string();
            assert!(e.contains("is not available yet"), "{depth:?}: {e}");
            assert_eq!(counts(&s), before, "{depth:?}");
        }
    }
}
