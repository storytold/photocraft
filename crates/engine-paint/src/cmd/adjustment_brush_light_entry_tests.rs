//! The Adjustment Brush's Light entry (#25441), as measured in the reference application: outside 8 and 16 bit
//! RGB it makes a classic Brightness/Contrast layer, in those a Light layer (#6543), and an active
//! Brightness/Contrast layer counts as Light in every document.

use photocraft_doc::{Adjustment, LayerContent};
use serde_json::{Value, json};

use super::adjustment_brush_cmds::{NEW_LAYER_LABEL, NO_MASK_ERROR, STROKE_LABEL, active_kind, offered_now};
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

/// 8 and 16 bit RGB: a Light layer with the measured values; the next stroke paints into its mask. A
/// Brightness/Contrast layer counts as Light, so without a mask it refuses the stroke (#31669).
#[test]
fn in_8_and_16_bit_rgb_light_makes_a_light_layer_and_then_paints_into_it() {
    let light = Adjustment::Light { exposure: 0.0, contrast: 25.0, highlights: 15.0, shadows: 15.0, whites: 10.0, blacks: -10.0 };
    for convert in [None, Some("image.mode.bits16")] {
        for maskless in [false, true] {
            let what = format!("{convert:?} maskless {maskless}");
            let mut s = doc(convert);
            if maskless {
                s.execute("layer.newAdjustmentLayer.brightnessContrast", json!({"brightness": 20})).unwrap();
                s.execute("layer.layerMask.delete", json!({})).unwrap();
                assert!(active(&s).mask.is_none());
            }
            let (layers, states) = counts(&s);
            if maskless {
                let e = s.execute(CMD, dab(50, false)).unwrap_err().to_string();
                assert!(e.contains(NO_MASK_ERROR), "{what}: {e}");
                assert_eq!(counts(&s), (layers, states), "{what}: nothing changes");
                continue;
            }
            let r = s.execute(CMD, dab(50, false)).unwrap_or_else(|e| panic!("{what}: {e}"));
            assert_eq!(r["created"], json!(true), "{what}");
            assert_eq!(counts(&s), (layers + 1, states + 1), "{what}: one layer, one state");
            assert_eq!(undo_label(&s), Some(NEW_LAYER_LABEL), "{what}");
            assert_eq!(active(&s).name, "Light 1", "{what}");
            assert!(active(&s).content == LayerContent::Adjustment(light.clone()), "{what}");
            assert_eq!((mask_at(&s, 50), mask_at(&s, 150)), (1.0, 0.0), "{what}: black plus the dab");
            assert_eq!(active_kind(&s), Some("light"), "{what}");

            let r = s.execute(CMD, dab(150, false)).unwrap();
            assert_eq!(r["created"], json!(false), "{what}");
            assert_eq!(counts(&s), (layers + 1, states + 2), "{what}: no second layer");
            assert_eq!(undo_label(&s), Some(STROKE_LABEL), "{what}");
            assert_eq!((mask_at(&s, 50), mask_at(&s, 150)), (1.0, 1.0), "{what}");
            assert!(active(&s).content == LayerContent::Adjustment(light.clone()), "{what}: values unchanged");
        }
    }
}

/// A stroke that names no adjustment takes Light where the document can have one, else what it offers.
#[test]
fn a_stroke_without_a_kind_takes_what_the_document_offers() {
    let mut p = dab(50, false);
    p.as_object_mut().unwrap().remove("kind");
    let mut s = doc(None);
    s.execute(CMD, p.clone()).unwrap();
    assert_eq!(active_kind(&s), Some("light"));

    let mut s = doc(Some("image.mode.multichannel"));
    assert!(!offered_now(&s, "light"));
    s.execute(CMD, p).unwrap();
    assert!(active_kind(&s).is_some_and(|k| k != "light"), "{:?}", active_kind(&s));
}

/// Changing the document's mode takes a brush Light layer along: 16 bit keeps it, the modes without Light
/// keep its Contrast in a classic layer.
#[test]
fn converting_the_document_converts_a_light_layer() {
    for (convert, keeps) in [("image.mode.bits16", true), ("image.mode.cmyk", false), ("image.mode.grayscale", false), ("image.mode.lab", false)] {
        let mut s = doc(None);
        s.execute(CMD, dab(50, false)).unwrap();
        let before = active(&s).content.clone();
        s.execute(convert, json!({})).unwrap();
        let light = s.active().unwrap().doc.walk().into_iter().map(|(_, _, l)| l).find(|l| l.name == "Light 1").expect("the layer is kept");
        assert!(light.mask.is_some(), "{convert}");
        if keeps {
            assert!(light.content == before, "{convert}");
        } else {
            let classic = Adjustment::BrightnessContrast { brightness: 0.0, contrast: 25.0, legacy: false };
            assert!(light.content == LayerContent::Adjustment(classic), "{convert}");
        }
    }
}
