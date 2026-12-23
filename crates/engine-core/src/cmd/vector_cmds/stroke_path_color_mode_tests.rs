//! #29339: `path.stroke` refuses the Spot Healing Brush, Dodge, Burn and Sponge in 32-bit RGB documents, and the two
//! healing tools in Bitmap documents, before anything is painted. This crate has no `paint.*` commands, so the cases
//! that are left to them only check that Stroke Path's refusal is not what answers.

use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{Document, Size};
use serde_json::{Value, json};

use super::*;

const BIT32: &str = "it does not work with 32 bit per channel images (convert image to 8 or 16 bit per channel to edit).";
const BITMAP: &str = "it does not work with Bitmap images (convert image to Grayscale mode to edit).";

/// A 64 × 48 white document in `mode` at `depth` with a saved path "Path 1".
fn session(mode: ColorMode, depth: SampleType) -> Session {
    let mut s = crate::session();
    s.add_document(Document::with_background("meadow", Size::new(64, 48), mode, depth, Color::WHITE), None);
    let line = json!({"closed": false, "knots": [[10.0, 10.0], [50.0, 30.0]]});
    s.execute("path.set", json!({"name": "Path 1", "path": {"subpaths": [line]}})).unwrap();
    s
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn stroke(s: &mut Session, tool: &str, target: Option<Value>) -> Result<Value> {
    let mut p = json!({"name": "Path 1", "tool": tool});
    if let Some(t) = target {
        p["target"] = t;
    }
    s.execute("path.stroke", p)
}

#[test]
fn stroke_path_refuses_tools_in_32_bit_and_bitmap_documents() {
    let cases = [
        (ColorMode::Rgb, SampleType::F32, "spotHealingBrush", "spot healing brush", BIT32),
        (ColorMode::Rgb, SampleType::F32, "dodge", "dodge tool", BIT32),
        (ColorMode::Rgb, SampleType::F32, "burn", "burn tool", BIT32),
        (ColorMode::Rgb, SampleType::F32, "sponge", "sponge tool", BIT32),
        (ColorMode::Bitmap, SampleType::U8, "healingBrush", "healing brush", BITMAP),
        (ColorMode::Bitmap, SampleType::U8, "spotHealingBrush", "spot healing brush", BITMAP),
    ];
    for (mode, depth, tool, name, why) in cases {
        for target in [None, Some(json!("pixels")), Some(Value::Null)] {
            let mut s = session(mode, depth);
            let before = steps(&s);
            let err = stroke(&mut s, tool, target).unwrap_err();
            assert_eq!(err.to_string(), format!("Could not use the {name} because {why}"));
            assert_eq!(steps(&s), before, "{tool}: no History step");
        }
    }
}

#[test]
fn other_stroke_path_cases_are_not_refused_here() {
    let cases = [
        (ColorMode::Rgb, SampleType::U8, "dodge", None),
        (ColorMode::Rgb, SampleType::U16, "spotHealingBrush", None),
        (ColorMode::Rgb, SampleType::F32, "healingBrush", None),
        (ColorMode::Rgb, SampleType::F32, "dodge", Some(json!("mask"))),
        (ColorMode::Rgb, SampleType::F32, "dodge", Some(json!({"color": 0}))),
        (ColorMode::Grayscale, SampleType::F32, "burn", None),
    ];
    for (mode, depth, tool, target) in cases {
        let mut s = session(mode, depth);
        let message = stroke(&mut s, tool, target).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(!message.contains("does not work with"), "{mode:?} {depth:?} {tool}: {message}");
    }
}
