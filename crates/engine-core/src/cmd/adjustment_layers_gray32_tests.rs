//! #28271: Invert, Posterize, Threshold and Gradient Map adjustment layers are refused in 32-bit Grayscale documents.

use serde_json::json;

#[test]
fn only_32_bit_grayscale_refuses_the_four_layers_and_changes_nothing() {
    const REFUSED: [&str; 4] = ["invert", "posterize", "threshold", "gradientMap"];
    const KEPT: [&str; 4] = ["levels", "curves", "exposure", "brightnessContrast"];
    for depth in [8, 16, 32] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 4, "height": 4, "mode": "grayscale", "depth": depth, "background": "white"})).unwrap();
        for kind in REFUSED.into_iter().chain(KEPT) {
            let id = format!("layer.newAdjustmentLayer.{kind}");
            let refused = depth == 32 && REFUSED.contains(&kind);
            let before = s.active().unwrap();
            let (doc, steps) = (before.doc.clone(), before.history.past_len());
            assert_eq!(s.is_enabled(&id), !refused, "{kind} {depth}");
            let result = s.execute(&id, json!({}));
            let after = s.active().unwrap();
            if refused {
                assert!(matches!(result, Err(crate::EngineError::Disabled(..))), "{kind} {depth}: {result:?}");
                assert_eq!(after.doc, doc, "{kind} {depth}");
                assert_eq!(after.history.past_len(), steps, "{kind} {depth}");
            } else {
                assert!(result.is_ok(), "{kind} {depth}: {result:?}");
                assert_eq!(after.doc.layers.len(), doc.layers.len() + 1, "{kind} {depth}");
            }
        }
    }
}
