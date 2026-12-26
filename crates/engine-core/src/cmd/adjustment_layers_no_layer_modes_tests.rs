//! #28272: Indexed Color, Bitmap and Multichannel documents take no adjustment layer. The kinds here had no check for
//! some of these modes; the others have tests of their own.

use serde_json::json;

fn document(mode: &str, convert: &str, params: serde_json::Value) -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "background": "white"})).unwrap();
    s.execute(convert, params).unwrap();
    s
}

#[test]
fn indexed_bitmap_and_multichannel_refuse_the_layer_and_change_nothing() {
    let documents = [
        (document("rgb", "image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"})), "Indexed Color"),
        (document("grayscale", "image.mode.bitmap", json!({"method": "threshold"})), "Bitmap"),
        (document("cmyk", "image.mode.multichannel", json!({})), "Multichannel"),
    ];
    for (mut s, mode) in documents {
        let (doc, steps) = s.active().map(|st| (st.doc.clone(), st.history.past_len())).unwrap();
        for kind in ["channelMixer", "clarityDehaze", "grain", "light", "brightnessContrast", "levels", "curves", "exposure"] {
            let command = format!("layer.newAdjustmentLayer.{kind}");
            assert!(!s.is_enabled(&command), "{mode} {kind}");
            let result = s.execute(&command, json!({}));
            assert!(matches!(&result, Err(crate::EngineError::Disabled(_, why)) if why.contains(mode)), "{mode} {kind}: {result:?}");
            let after = s.active().unwrap();
            assert_eq!(after.doc, doc, "{mode} {kind}");
            assert_eq!(after.history.past_len(), steps, "{mode} {kind}");
        }
    }
}
