//! #25358: Edit › Fill works in a 16-bit Multichannel document as it does at 8 bit: a colour fill writes its one grey
//! into every ink channel (3366cc gives 82 and ff8000 145 with the default working Gray Dot Gain 20 %, 104 and 164 with
//! Gray Gamma 2.2). A 32-bit document still asks for one channel to be targeted (`multichannel_fill_tests`).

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
    for (settings, hex, want) in [
        (json!({"reset": true}), "#3366cc", 82),
        (json!({"reset": true}), "#ff8000", 145),
        (json!({"workingGray": "gray-gamma-2.2"}), "#3366cc", 104),
        (json!({"workingGray": "gray-gamma-2.2"}), "#ff8000", 164),
    ] {
        for depth in [8, 16] {
            let mut s = session(&settings, depth);
            assert!(s.is_enabled("edit.fill"), "{depth}-bit fill is greyed");
            s.execute("edit.fill", json!({"contents": "color", "color": hex})).unwrap();
            let got = tones(&s);
            assert!(got.len() == 3 && got.iter().all(|v| (v - want).abs() <= 1), "{depth}-bit {hex}: channels {got:?}, want {want} ± 1 in each");
        }
    }
}
