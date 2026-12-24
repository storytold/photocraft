//! #25416: Duotone, Bitmap and Indexed Color are disabled in a 16-bit Grayscale document
//! (Duotone exists in 8 bit only) and stay enabled in 8-bit Grayscale.

use photocraft_color::{ColorMode, SampleType};
use serde_json::json;

use crate::{EngineError, Session};

const CMDS: [&str; 3] = ["image.mode.duotone", "image.mode.bitmap", "image.mode.indexedColor"];

fn gray(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "mode": "gray", "depth": depth, "background": "white"})).unwrap();
    s
}

#[test]
fn gray16_disables_and_refuses_the_three_commands() {
    let mut s = gray(16);
    assert_eq!(s.active().unwrap().doc.mode, ColorMode::Grayscale);
    assert_eq!(s.active().unwrap().doc.depth, SampleType::U16);
    for cmd in CMDS {
        let why = s.disabled_reason(cmd);
        assert!(why.as_deref().is_some_and(|w| w.contains("8 Bits/Channel")), "{cmd}: got {why:?}");
        assert!(!s.is_enabled(cmd), "{cmd}: stays enabled");

        let doc_before = s.active().unwrap().doc.clone();
        let hist_before = s.active().unwrap().history.entries();
        let err = s.execute(cmd, json!({})).unwrap_err();
        assert!(matches!(err, EngineError::Disabled(..)), "{cmd}: got {err:?}");
        assert!(std::sync::Arc::ptr_eq(&doc_before, &s.active().unwrap().doc), "{cmd}: touched document");
        assert_eq!(s.active().unwrap().history.entries(), hist_before, "{cmd}: touched History");
    }
}

#[test]
fn gray8_keeps_the_three_commands_enabled() {
    let s = gray(8);
    for cmd in CMDS {
        assert!(s.is_enabled(cmd), "{cmd}: {:?}", s.disabled_reason(cmd));
    }
}
