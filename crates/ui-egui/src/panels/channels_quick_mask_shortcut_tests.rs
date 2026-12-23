//! #17800: in an RGB document without alpha channels the Quick Mask row of the Channels panel shows the next channel
//! shortcut after Blue, Ctrl+6; the other rows keep the numbers the panel gives them, and the cases the reference
//! application was not measured in (other modes, an alpha channel before Quick Mask) keep no number.

use serde_json::json;

use super::{Row, rows};
use crate::PhotocraftApp;
use crate::panels::QUICK_MASK;

/// The host-given shortcut number of each row of a new `mode` document with `alphas` alpha channels, in Quick Mask.
fn numbers(mode: &str, alphas: usize) -> Vec<(Row, Option<u8>)> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 20, "height": 10, "mode": mode})).unwrap();
    for _ in 0..alphas {
        app.run("channel.new", json!({})).unwrap();
    }
    app.run(QUICK_MASK, json!({})).unwrap();
    rows(&app).into_iter().map(|row| (row.key, row.shortcut_number)).collect()
}

fn quick_mask(rows: &[(Row, Option<u8>)]) -> Option<u8> {
    let (_, number) = rows.iter().find(|(key, _)| *key == Row::QuickMask).expect("a Quick Mask row in Quick Mask");
    *number
}

#[test]
fn the_quick_mask_row_of_an_rgb_document_shows_ctrl_6() {
    let rgb = numbers("rgb", 0);
    // RGB, Red, Green and Blue take Ctrl+2 to Ctrl+5 from the panel; Quick Mask is the next one.
    let colour_rows = rgb.iter().filter(|(key, _)| matches!(key, Row::Color(_))).count();
    assert_eq!(colour_rows, 3, "RGB has three colour rows");
    assert_eq!(quick_mask(&rgb), Some(6), "Quick Mask shows Ctrl+6 after Blue's Ctrl+5");
    for (key, number) in rgb.iter().filter(|(key, _)| *key != Row::QuickMask) {
        assert_eq!(*number, None, "{key:?} keeps the panel's own number");
    }
}

#[test]
fn unmeasured_cases_keep_the_quick_mask_row_without_a_number() {
    assert_eq!(quick_mask(&numbers("rgb", 1)), None, "an alpha channel before Quick Mask: not measured");
    for mode in ["cmyk", "lab", "grayscale"] {
        assert_eq!(quick_mask(&numbers(mode, 0)), None, "{mode}: not measured");
    }
}
