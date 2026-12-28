//! #33968: the Healing Brush's blend modes. The source blends with the target first and that result
//! heals in, so a plain area stays as it is in every mode.

use super::*;

/// Mode, and the reference's measured levels in a dark and in a light cell of the healed checker.
const MEASURED: [(&str, [i32; 3], [i32; 3]); 6] = [
    ("multiply", [29, 118, 44], [51, 205, 77]),
    ("screen", [0, 135, 9], [102, 188, 116]),
    ("darken", [40, 112, 60], [40, 212, 60]),
    ("lighten", [0, 141, 0], [113, 181, 133]),
    ("color", [40, 160, 60], [40, 160, 60]),
    ("luminosity", [0, 89, 0], [106, 237, 128]),
];

#[test]
fn each_mode_heals_the_blended_source_and_leaves_plain_areas_alone() {
    // A checker, plain green and plain grey side by side, 48 px each.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 144, "height": 48, "depth": 8, "mode": "rgb"})).unwrap();
    let mut fill = |x: i32, y: i32, size: i32, color: &str| {
        s.execute("select.rect", json!({"x": x, "y": y, "width": size, "height": size})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": color})).unwrap();
    };
    // 10 px cells with a corner at the source point 24, 24.
    for (cx, cy) in (0..6).flat_map(|cy| (0..6).map(move |cx| (cx, cy))) {
        fill(10 * cx - 6, 10 * cy - 6, 10, if (cx + cy) % 2 == 0 { "#3c3c3c" } else { "#c8c8c8" });
    }
    fill(48, 0, 48, "#28a03c");
    fill(96, 0, 48, "#808080");
    s.execute("select.deselect", json!({})).unwrap();
    let level = |s: &Session, x: i32| {
        let px = s.active().unwrap().doc.layers[0].surface().unwrap().rgba(x, 24);
        [px[0], px[1], px[2]].map(|v| (v * 255.0).round() as i32)
    };
    let near = |got: [i32; 3], want: [i32; 3]| got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 6);
    for (mode, dark, light) in MEASURED {
        let heal = |s: &mut Session, at: i32, source: i32| {
            s.execute("paint.healingBrush", json!({"points": [[at, 24]], "source": [source, 24], "size": 40, "hardness": 100, "mode": mode})).unwrap();
        };
        heal(&mut s, 120, 72);
        assert_eq!(level(&s, 120), [128; 3], "{mode}: green over plain grey");
        heal(&mut s, 72, 24);
        let got = [level(&s, 57), level(&s, 67)];
        assert!(near(got[0], dark) && near(got[1], light), "{mode}: {got:?}, measured {dark:?} and {light:?}");
        assert!(s.undo() && s.undo());
    }
}
