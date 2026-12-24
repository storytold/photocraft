//! #28476: in Quick Mask of a Multichannel document the Brush paints a colour's grey in the working
//! gray space, and no ink changes.

use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

const COLORS: [[u8; 3]; 6] = [[220, 30, 30], [0, 200, 0], [0, 0, 255], [128, 128, 128], [0, 0, 0], [255, 255, 255]];

/// Paints one dab of `color` in Quick Mask of a document of `mode` and returns the levels in its
/// middle, 0 to 255.
fn dab(mode: &str, working_gray: &str, color: [u8; 3]) -> Vec<f32> {
    let mut s: Session = crate::session();
    s.execute("edit.colorSettings", json!({"workingGray": working_gray})).unwrap();
    s.execute("file.new", json!({"width": 64, "height": 32, "background": "white"})).unwrap();
    s.execute(&format!("image.mode.{mode}"), json!({})).ok();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    let inks = |s: &Session| {
        let doc = &s.active().unwrap().doc;
        doc.channels.iter().map(|channel| channel.surface.read_region(doc.bounds())).collect::<Vec<_>>()
    };
    let before = inks(&s);
    s.tools.foreground = [color[0], color[1], color[2], 255].map(|v| f32::from(v) / 255.0);
    let stroke = json!({"target": "quickMask", "points": [[16, 16]], "size": 13, "hardness": 1, "opacity": 1, "flow": 1, "seed": 3});
    s.execute("paint.stroke", stroke).unwrap();
    assert!(inks(&s) == before, "{mode}: no ink changes");
    let mask = &s.active().unwrap().doc.quick_mask.as_ref().unwrap().surface;
    mask.read_region(Rect::new(13, 13, 20, 20)).iter().map(|v| v * 255.0).collect()
}

#[test]
fn a_multichannel_quick_mask_takes_the_working_gray_level() {
    for (gray, levels) in [("gray-gamma-2.2", [114.0, 171.0, 71.0, 127.0, 0.0, 255.0]), ("dot-gain-20-compat", [92.0, 153.0, 51.0, 105.0, 0.0, 255.0])] {
        for (color, want) in COLORS.into_iter().zip(levels) {
            let got = dab("multichannel", gray, color);
            assert!(got.iter().all(|v| (v - want).abs() <= 1.01 && *v == got[0]), "{gray}, {color:?}: {got:?}, not {want}");
        }
    }
}

/// Quick Mask in other modes does not follow the working gray.
#[test]
fn other_modes_keep_their_level() {
    for mode in ["rgb", "cmyk", "lab"] {
        assert_eq!(dab(mode, "gray-gamma-2.2", [0, 200, 0]), dab(mode, "dot-gain-20-compat", [0, 200, 0]), "{mode}");
    }
}
