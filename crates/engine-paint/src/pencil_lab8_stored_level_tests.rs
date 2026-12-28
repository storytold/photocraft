//! #28550: the Pencil and Edit › Fill store an 8-bit Lab colour as the reference application does, and Pencil Auto
//! Erase compares with the nearest level. The levels are measured there; written as L byte, a, b.

use serde_json::{Value, json};

use crate::Session;
use crate::brush_cmds::LiveStroke;

type Lab = [i32; 3];

/// RGB, the stored levels, and whether a second Auto Erase click paints the background colour.
const COLOURS: [([u8; 3], Lab, bool); 11] = [
    ([255, 0, 0], [138, 80, 69], false),
    ([0, 255, 0], [224, -79, 80], false),
    ([30, 120, 200], [124, -4, -50], false),
    ([0, 255, 255], [232, -51, -15], false),
    ([255, 0, 255], [154, 93, -61], false),
    ([176, 181, 128], [185, -9, 26], false),
    ([200, 100, 50], [138, 38, 46], true),
    ([0, 0, 255], [75, 68, -112], true),
    ([64, 64, 64], [69, 0, 0], true),
    ([255, 255, 255], [255, 0, 0], true),
    ([0, 0, 0], [0, 0, 0], true),
];

fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// A Lab document with an empty layer, the background colour `bg`.
fn session(depth: u32, bg: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 24, "height": 24, "mode": "lab", "depth": depth, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("tools.setColors", json!({"background": bg})).unwrap();
    s
}

fn lab(px: &[f32]) -> Lab {
    let byte = |i: usize| (px[i] * 255.0).round() as i32;
    [byte(0), byte(1) - 128, byte(2) - 128]
}

fn samples(s: &Session, x: i32) -> Vec<f32> {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().pixel(x, 12)
}

fn at(s: &Session, x: i32) -> Lab {
    lab(&samples(s, x))
}

fn click(fg: [u8; 3], auto_erase: bool) -> Value {
    json!({"points": [[12, 12]], "size": 9, "color": hex(fg), "autoErase": auto_erase, "smoothing": 0.0})
}

/// The pixel a click would leave, from the live preview, which must agree with the commit.
fn clicked(s: &mut Session, p: Value) -> Lab {
    let id = s.active().unwrap().active_layer.unwrap();
    let preview = lab(&LiveStroke::begin_with(s, "paint.pencil", &p).unwrap().doc.layer(id).unwrap().surface().unwrap().pixel(12, 12));
    s.execute("paint.pencil", p).unwrap();
    let painted = at(s, 12);
    assert_eq!(preview, painted, "the live preview agrees");
    painted
}

/// The active layer's surface with every pixel set to `px`.
fn set_levels(s: &mut Session, [l, a, b]: Lab) {
    let id = s.active().unwrap().active_layer.unwrap();
    let sample = |v: i32| v as f32 / 255.0;
    s.edit("levels", |doc, _| {
        let bounds = doc.bounds();
        doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(bounds, &[sample(l), sample(a + 128), sample(b + 128), 1.0]);
        Ok(())
    })
    .unwrap();
}

#[test]
fn pencil_and_fill_store_the_measured_levels() {
    for (rgb, stored, _) in COLOURS {
        let mut s = session(8, "#ffffff");
        assert_eq!(clicked(&mut s, click(rgb, false)), stored, "Pencil {rgb:?}");
        assert_eq!(samples(&s, 1)[3], 0.0, "outside the tip nothing is painted");

        s.execute("tools.setColors", json!({"foreground": hex(rgb)})).unwrap();
        // One covered tile part, and a whole tile that becomes one shared solid tile.
        for size in [24, 256] {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": size, "height": size, "mode": "lab", "depth": 8, "background": "white"})).unwrap();
            s.execute("tools.setColors", json!({"foreground": hex(rgb)})).unwrap();
            s.execute("edit.fill", json!({"contents": "foreground"})).unwrap();
            assert_eq!(at(&s, 12), stored, "Fill {rgb:?} over {size} px");
        }
    }
}

#[test]
fn auto_erase_misses_its_own_pixel_when_the_stored_level_is_not_the_nearest() {
    const GREEN: ([u8; 3], Lab) = ([0, 255, 0], [224, -79, 80]);
    for (rgb, stored, toggles) in COLOURS.into_iter().filter(|(rgb, ..)| *rgb != GREEN.0) {
        // The background colour is stored by the same rule.
        let mut s = session(8, &hex(GREEN.0));
        assert_eq!(clicked(&mut s, click(rgb, true)), stored, "first click {rgb:?}");
        assert_eq!(clicked(&mut s, click(rgb, true)), if toggles { GREEN.1 } else { stored }, "second click {rgb:?}");
    }
}

#[test]
fn auto_erase_matches_only_the_nearest_level() {
    let red = [255, 0, 0];
    for (pixel, painted) in [([138, 81, 70], [255, 0, 0]), ([138, 80, 69], [138, 80, 69]), ([138, 81, 69], [138, 80, 69]), ([139, 81, 70], [138, 80, 69])] {
        let mut s = session(8, "#ffffff");
        set_levels(&mut s, pixel);
        assert_eq!(clicked(&mut s, click(red, true)), painted, "on {pixel:?}");
    }
    // Magenta's neighbours lie outside sRGB, where levels can read as the same RGB.
    for (pixel, background) in [([153, 94, -60], true), ([153, 95, -60], false), ([153, 94, -61], false)] {
        let mut s = session(8, "#ffffff");
        set_levels(&mut s, pixel);
        assert_eq!(clicked(&mut s, click([255, 0, 255], true)) == [255, 0, 0], background, "on {pixel:?}");
    }
}

/// Not measured in the reference application, so rounded as before: 255,0,0 is nearest to 138,81,70.
#[test]
fn other_tools_and_partial_coverage_round_to_the_nearest_level() {
    const NEAREST: Lab = [138, 81, 70];
    let red = json!({"foreground": "#ff0000", "background": "#ff0000"});

    // The Eraser's Pencil mode paints the background colour on the Background layer.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 24, "height": 24, "mode": "lab", "depth": 8, "background": "white"})).unwrap();
    s.execute("tools.setColors", red.clone()).unwrap();
    s.execute("paint.pencil", json!({"points": [[12, 12]], "size": 9, "erase": true})).unwrap();
    assert_eq!(at(&s, 12), NEAREST, "Eraser");

    // A pixel painted at half opacity on an empty layer keeps the colour's nearest level.
    let mut s = session(8, "#ffffff");
    let mut p = click([255, 0, 0], false);
    p["opacity"] = json!(0.5);
    assert_eq!(clicked(&mut s, p), NEAREST, "Pencil at 50 %");
    let mut s = session(8, "#ffffff");
    s.execute("tools.setColors", red).unwrap();
    s.execute("edit.fill", json!({"contents": "foreground", "opacity": 0.5})).unwrap();
    assert_eq!(at(&s, 12), NEAREST, "Fill at 50 %");
}

#[test]
fn a_deeper_document_keeps_the_exact_colour() {
    // Auto Erase compares 8-bit levels there (#32220): for the first four colours the pixel's own level misses the
    // foreground's, as in 8 bit, so the second click paints the foreground again; for the others it switches.
    const CASES: [([u8; 3], bool); 8] = [
        ([255, 0, 0], false),
        ([0, 255, 0], false),
        ([255, 0, 255], false),
        ([30, 120, 200], false),
        ([200, 100, 50], true),
        ([0, 255, 255], true),
        ([64, 64, 64], true),
        ([0, 0, 255], true),
    ];
    for (rgb, toggles) in CASES {
        let mut s = session(16, "#ffffff");
        let exact = photocraft_raster::from_rgba(
            &photocraft_color::PixelFormat::new(photocraft_color::ColorMode::Lab, photocraft_color::SampleType::U16, true),
            [f32::from(rgb[0]) / 255.0, f32::from(rgb[1]) / 255.0, f32::from(rgb[2]) / 255.0, 1.0],
        );
        clicked(&mut s, click(rgb, true));
        assert!(samples(&s, 12).iter().zip(&exact).all(|(got, want)| (got - want).abs() < 1e-4));
        let expected = if toggles { [255, 0, 0] } else { lab(&exact) };
        assert_eq!(clicked(&mut s, click(rgb, true)), expected, "the second click with {rgb:?}");
    }
}
