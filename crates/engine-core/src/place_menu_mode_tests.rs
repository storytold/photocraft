//! #30968: `file.placeEmbedded` and `file.placeLinked` are disabled in Indexed Color and Bitmap
//! documents with a reason naming the mode, stay enabled in RGB, Grayscale, CMYK and Lab, and
//! keep the Indexed Color canvas-drop refusal.

use photocraft_color::ColorMode;
use serde_json::json;

use crate::Session;
use crate::file_cmds::{place_bytes, place_refusal};

const PLACE_CMDS: [&str; 2] = ["file.placeEmbedded", "file.placeLinked"];

fn command_list_row(s: &mut Session, id: &str) -> serde_json::Value {
    let listed = s.execute("command.list", json!({})).unwrap();
    listed.as_array().unwrap().iter().find(|row| row["id"] == id).cloned().unwrap_or_else(|| panic!("{id} missing from command.list"))
}

fn assert_place_disabled(s: &mut Session, mode_name: &str) {
    for cmd in PLACE_CMDS {
        let reason = s.disabled_reason(cmd).unwrap_or_else(|| panic!("{cmd} should be disabled in {mode_name}"));
        assert!(reason.contains(mode_name), "{cmd}: expected reason naming {mode_name:?}, got {reason:?}");
        assert!(!s.is_enabled(cmd), "{cmd} should report disabled in {mode_name}");
        let row = command_list_row(s, cmd);
        assert_eq!(row["enabled"], json!(false), "{cmd} in command.list ({mode_name})");
        assert!(row["disabledReason"].as_str().is_some_and(|r| r.contains(mode_name)), "{cmd} command.list reason should name {mode_name:?}, got {row}");
    }
}

#[test]
fn place_commands_are_disabled_in_bitmap_and_indexed_documents() {
    let mut bitmap = crate::session();
    bitmap.execute("file.new", json!({"width": 64, "height": 64, "mode": "bitmap", "depth": 1, "background": "white"})).unwrap();
    assert_eq!(bitmap.active().unwrap().doc.mode, ColorMode::Bitmap);
    assert_place_disabled(&mut bitmap, "Bitmap");

    let mut indexed = crate::session();
    indexed.execute("file.new", json!({"width": 64, "height": 64, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
    indexed.execute("image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "forced": "none"})).unwrap();
    assert_eq!(indexed.active().unwrap().doc.mode, ColorMode::Indexed);
    assert_place_disabled(&mut indexed, "Indexed Color");

    // Canvas drop onto an Indexed Color document still goes through place_refusal / place_bytes.
    let refusal = place_refusal(&indexed.active().unwrap().doc).expect("Indexed Color keeps its drop refusal");
    assert!(refusal.contains("Indexed Color"), "unexpected refusal: {refusal:?}");
    let img = photocraft_codecs::Image::from_u8(8, 8, photocraft_codecs::ChannelLayout::Rgb, vec![128; 8 * 8 * 3]).unwrap();
    let png = photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap();
    let err = place_bytes(&mut indexed, "drop.png", png, None, &json!({})).unwrap_err().to_string();
    assert!(err.contains("Indexed Color"), "expected Indexed Color drop refusal, got {err:?}");
}

#[test]
fn place_commands_stay_enabled_in_rgb_grayscale_cmyk_and_lab_and_disabled_without_a_document() {
    let empty = crate::session();
    for cmd in PLACE_CMDS {
        assert!(empty.disabled_reason(cmd).is_some(), "{cmd} should be disabled with no document");
    }

    for (mode, depths) in [("rgb", &[8, 16, 32][..]), ("grayscale", &[8, 16, 32]), ("cmyk", &[8, 16]), ("lab", &[8, 16])] {
        for &depth in depths {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 64, "height": 64, "mode": mode, "depth": depth, "background": "white"})).unwrap();
            for cmd in PLACE_CMDS {
                assert_eq!(s.disabled_reason(cmd), None, "{cmd} should stay enabled in {mode} {depth}-bit");
                let row = command_list_row(&mut s, cmd);
                assert_eq!(row["enabled"], json!(true), "{cmd} should be enabled in command.list for {mode} {depth}-bit");
            }
        }
    }
}
