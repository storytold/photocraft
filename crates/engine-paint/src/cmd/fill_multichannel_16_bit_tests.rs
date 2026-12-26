//! #25358: Edit › Fill works in a 16-bit Multichannel document as it does at 8 bit: a colour fill writes its one grey
//! into every ink channel, the same level at both depths. A 32-bit document still asks for one channel to be targeted
//! (`multichannel_fill_tests`).

use super::*;
use serde_json::json;

/// A 16x16 RGB document at `depth` bits with Color Settings `settings`, turned into Multichannel (Cyan, Magenta,
/// Yellow), with a selection.
fn session(settings: &Value, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("edit.colorSettings", settings.clone()).unwrap();
    s.execute("file.new", json!({"width": 16, "height": 16, "mode": "rgb", "depth": depth, "background": "white"})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 16, "height": 16})).unwrap();
    s
}

/// The tone (0..255, 255 = no ink) of every ink channel at (8, 8).
fn tones(s: &Session) -> Vec<i32> {
    let st = s.active().unwrap();
    st.doc.channels.iter().filter(|c| c.spot.is_some()).map(|c| ((1.0 - c.surface.read_region(Rect::new(8, 8, 9, 9))[0]) * 255.0).round() as i32).collect()
}

#[test]
fn a_16_bit_colour_fill_writes_the_same_grey_into_every_channel_as_at_8_bit() {
    for settings in [json!({"reset": true}), json!({"workingGray": "gray-gamma-2.2"})] {
        for hex in ["#3366cc", "#ff8000"] {
            let mut at_8 = session(&settings, 8);
            let mut at_16 = session(&settings, 16);
            assert!(at_16.is_enabled("edit.fill"), "16-bit fill is greyed");
            for s in [&mut at_8, &mut at_16] {
                s.execute("edit.fill", json!({"contents": "color", "color": hex})).unwrap();
            }
            let (want, got) = (tones(&at_8), tones(&at_16));
            assert!(want.len() == 3 && want.iter().all(|v| *v < 255), "{hex}: the 8-bit fill put ink in every channel: {want:?}");
            assert!(got.len() == 3 && got.iter().zip(&want).all(|(g, w)| (g - w).abs() <= 1), "{hex}: 16-bit channels {got:?}, 8-bit {want:?}");
        }
    }
}
