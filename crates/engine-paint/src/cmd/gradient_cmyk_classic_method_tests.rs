//! #28532: with the Classic method a CMYK document's gradient takes its two stops to inks, and
//! each ink then runs on its own between them.

use std::sync::Arc;

use craft_cms::Builtin;
use photocraft_color::convert::{CmykSpace, rgb_to_cmyk, with_cmyk_space};
use photocraft_color::{Color, ColorMode, PixelFormat, SampleType};
use serde_json::{Value, json};

use crate::Session;

const PAIRS: [[&str; 2]; 3] = [["#000000", "#ffffff"], ["#accbee", "#e7f0fd"], ["#ff0000", "#0000ff"]];
/// The reference application's weights at t = 0, 0.1, …, 1, the same for every ink.
const WEIGHTS: [f32; 11] = [0.0, 0.064, 0.152, 0.258, 0.376, 0.5, 0.624, 0.742, 0.848, 0.936, 1.0];

type Icc = Option<Arc<Vec<u8>>>;

fn fogra39() -> Icc {
    Some(Builtin::CoatedFogra39.profile().to_bytes())
}

/// An 800x100 CMYK document with an empty layer, tagged with `profile`.
fn session(depth: u32, profile: Icc) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 100, "mode": "cmyk", "depth": depth, "background": "transparent"})).unwrap();
    Arc::make_mut(s.active_mut().unwrap().doc_mut()).icc_profile = profile;
    s
}

/// A Classic gradient draw from x 100 to 700 with `extra` params.
fn drag(s: &mut Session, extra: &Value) {
    let mut p = json!({"from": [100, 50], "to": [700, 50], "method": "classic", "classic": true, "dither": false});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    s.execute("paint.gradient", p).unwrap();
}

/// A Gradient fill layer from x 100 to 700 with `extra` settings.
fn fill_layer(s: &mut Session, colors: [&str; 2], extra: &Value) {
    let stops = json!([[0, colors[0]], [1, colors[1]]]);
    let id = s.execute("gradient.fill.create", json!({"from": [100, 50], "to": [700, 50], "stops": stops, "dither": false})).unwrap()["layer"].clone();
    let mut p = json!({"layer": id, "method": "classic", "smoothness": 100});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    s.execute("gradient.fill.set", p).unwrap();
}

/// The composited row, unrounded: C, M, Y, K, alpha.
fn row(s: &Session) -> Vec<Vec<f32>> {
    let d = &s.active().unwrap().doc;
    let out = photocraft_compose::composite_to_surface(d, d.bounds(), PixelFormat::new(d.mode, SampleType::F32, true), None);
    (0..800).map(|x| out.pixel(x, 50).to_vec()).collect()
}

fn far(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
}

/// Every ink at the measured positions, and in the range of its two ends everywhere.
fn assert_per_ink(row: &[Vec<f32>], what: &str) {
    let (a, b) = (row[0].clone(), row[799].clone());
    for (k, w) in WEIGHTS.iter().enumerate() {
        let want: Vec<f32> = (0..4).map(|i| a[i] + (b[i] - a[i]) * w).collect();
        let got = &row[100 + 60 * k];
        assert!(far(got, &want) < 0.006, "{what}, weight {w}: {got:?}, want {want:?}");
    }
    for (x, px) in row.iter().enumerate() {
        assert!((0..4).all(|i| px[i] >= a[i].min(b[i]) - 1e-3 && px[i] <= a[i].max(b[i]) + 1e-3), "{what} x {x}: {px:?} leaves {a:?}..{b:?}");
    }
}

#[test]
fn each_ink_runs_on_its_own_between_the_stops() {
    let icc = fogra39();
    let space = CmykSpace::for_profile(icc.as_ref());
    assert!(space.is_some());
    for (depth, colors) in [8, 16].into_iter().flat_map(|d| PAIRS.map(|c| (d, c))) {
        let inks = colors.map(|hex| {
            let c = u32::from_str_radix(&hex[1..], 16).unwrap();
            with_cmyk_space(space.as_ref(), || rgb_to_cmyk([16, 8, 0].map(|shift| ((c >> shift) & 255) as f32 / 255.0)))
        });
        let mut drawn = session(depth, icc.clone());
        drag(&mut drawn, &json!({"colors": colors}));
        let mut filled = session(depth, icc.clone());
        fill_layer(&mut filled, colors, &json!({}));
        // A fill layer's stops go to the inks and back first, which costs a point or two.
        for (s, what, step) in [(&drawn, "Classic gradient", 0.003), (&filled, "fill layer", 0.03)] {
            let what = format!("{what}, {depth} bit {colors:?}");
            let row = row(s);
            assert!(far(&row[0], &inks[0]) < step && far(&row[799], &inks[1]) < step, "{what}: {:?} to {:?}, want {inks:?}", row[0], row[799]);
            assert_per_ink(&row, &what);
        }
    }
}

/// K 100 to no ink, and C 100 to Y 100: a foreground and background picked as CMYK.
#[test]
fn stops_picked_as_inks_keep_them() {
    let picks = [([0.0, 0.0, 0.0, 1.0], [0.0; 4]), ([1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0])];
    let ways = [json!({}), json!({"stops": [[0, "foreground"], [1, "background"]]})];
    for ((fg, bg), way) in picks.into_iter().flat_map(|p| ways.clone().map(|w| (p, w))) {
        let mut s = session(16, fogra39());
        s.execute("tools.setColors", json!({"foregroundCmyk": fg, "backgroundCmyk": bg})).unwrap();
        drag(&mut s, &way);
        let row = row(&s);
        assert!(far(&row[0], &fg) < 0.001 && far(&row[799], &bg) < 0.001, "{way}: {:?} to {:?}", row[0], row[799]);
        assert_per_ink(&row, &format!("{fg:?} to {bg:?}, {way}"));
    }
}

/// A fixed stop is its RGB colour, also when the foreground was picked as inks with the same RGB.
#[test]
fn a_fixed_stop_does_not_take_the_foregrounds_inks() {
    for way in [json!({"stops": [[0, "#000000"], [1, "#ffffff"]]}), json!({"colors": PAIRS[0]})] {
        let mut s = session(16, fogra39());
        drag(&mut s, &way);
        let black = row(&s)[0].clone();
        let mut s = session(16, fogra39());
        s.execute("tools.setColors", json!({"foreground": "#000000", "foregroundCmyk": [0.0, 0.0, 0.0, 1.0]})).unwrap();
        drag(&mut s, &way);
        assert!(black[0] > 0.5 && row(&s)[0] == black, "{way}: {:?}, want {black:?}", row(&s)[0]);
    }
}

/// On an empty layer a lower Opacity changes the alpha, not the inks, and Reverse swaps the ends.
#[test]
fn opacity_and_reverse_keep_the_inks() {
    let draw = |extra: Value| {
        let mut s = session(16, fogra39());
        s.execute("tools.setColors", json!({"foregroundCmyk": [0.0, 0.0, 0.0, 1.0], "backgroundCmyk": [0.0, 0.0, 0.0, 0.0]})).unwrap();
        drag(&mut s, &extra);
        row(&s)
    };
    let (full, half, reversed) = (draw(json!({})), draw(json!({"opacity": 60})), draw(json!({"reverse": true})));
    for x in [0, 250, 400, 600] {
        assert!(far(&half[x][..4], &full[x][..4]) < 0.001 && half[x][4] < full[x][4], "x {x}: {:?} at 60 %, {:?}", half[x], full[x]);
    }
    assert!(reversed[0][3] < 0.001 && reversed[799][3] > 0.999, "{:?} to {:?}", reversed[0], reversed[799]);
}

/// The other methods don't keep a stop's inks: they blend its RGB colour.
#[test]
fn the_other_methods_do_not_keep_picked_inks() {
    for method in ["smooth", "perceptual", "linear"] {
        let mut s = session(16, fogra39());
        s.execute("tools.setColors", json!({"foregroundCmyk": [0.0, 0.0, 0.0, 1.0], "backgroundCmyk": [0.0, 0.0, 0.0, 0.0]})).unwrap();
        drag(&mut s, &json!({"method": method}));
        assert!(row(&s)[0][0] > 0.2, "{method}: {:?}", row(&s)[0]);
    }
}

/// Whether red to blue blends per ink: through RGB its middle has some black or loses all yellow.
fn per_ink(s: &Session) -> bool {
    let row = row(s);
    let middle: Vec<f32> = (0..4).map(|i| (row[0][i] + row[799][i]) / 2.0).collect();
    far(&row[400], &middle) < 0.02
}

/// Not measured, so the blend stays in RGB.
#[test]
fn gradients_that_were_not_measured_blend_in_rgb() {
    let red_blue = PAIRS[2];
    let mut s = session(8, fogra39());
    drag(&mut s, &json!({"colors": red_blue}));
    assert!(per_ink(&s), "the check itself: the measured case is per ink");
    for extra in [json!({"dither": true}), json!({"smoothness": 50}), json!({"classic": false})] {
        let mut s = session(8, fogra39());
        let mut p = json!({"colors": red_blue});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        drag(&mut s, &p);
        assert!(!per_ink(&s), "Classic gradient, {extra}");
    }
    for extra in [json!({"dither": true}), json!({"smoothness": 50}), json!({"method": "smooth"})] {
        let mut s = session(8, fogra39());
        fill_layer(&mut s, red_blue, &extra);
        assert!(!per_ink(&s), "fill layer, {extra}");
    }
    for (depth, profile) in [(8, None), (32, fogra39())] {
        let mut drawn = session(depth, profile.clone());
        drag(&mut drawn, &json!({"colors": red_blue}));
        let mut filled = session(depth, profile);
        fill_layer(&mut filled, red_blue, &json!({}));
        assert!(!per_ink(&drawn) && !per_ink(&filled), "{depth} bit");
    }
}

/// Dither off again brings the ink blend back, and a saved fill layer reopens with it.
#[test]
fn a_fill_layer_keeps_the_ink_blend_through_edits_and_a_save() {
    let mut s = session(8, fogra39());
    fill_layer(&mut s, PAIRS[2], &json!({}));
    assert!(per_ink(&s));
    let before = row(&s);
    for dither in [true, false] {
        s.execute("gradient.fill.set", json!({"dither": dither})).unwrap();
    }
    assert_eq!(row(&s), before);
    let out = photocraft_io::export(&s.active().unwrap().doc, "x.psd", &photocraft_io::ExportOptions::default()).unwrap();
    let mut back = photocraft_io::import("x.psd", &out.bytes).unwrap().document;
    // Rendered from the kept gradient, not from the saved pixels.
    back.layers.iter_mut().for_each(|l| l.fill_cache = None);
    let d = photocraft_compose::composite_to_surface(&back, back.bounds(), PixelFormat::new(back.mode, SampleType::F32, true), None);
    for (x, want) in before.iter().enumerate() {
        assert!(far(&d.pixel(x as i32, 50), want) < 0.01, "x {x}: {:?} opened, {want:?} saved", d.pixel(x as i32, 50));
    }
}

/// Stops a file gives in inks were not measured, so an unrelated edit leaves their inks alone.
#[test]
fn an_edit_keeps_stops_given_in_inks() {
    use photocraft_doc::{Fill, LayerContent};
    fn gradient(s: &mut Session) -> &mut Fill {
        let doc = Arc::make_mut(s.active_mut().unwrap().doc_mut());
        doc.layers.iter_mut().find_map(|l| if let LayerContent::Fill(f) = &mut l.content { Some(f) } else { None }).unwrap()
    }
    for method in ["classic", "smooth", "perceptual", "linear"] {
        let mut s = session(16, fogra39());
        fill_layer(&mut s, PAIRS[0], &json!({"method": method}));
        let inks = [[0.0, 0.0, 0.0, 1.0], [0.0; 4]].map(|c| Color { mode: ColorMode::Cmyk, c, ..Color::BLACK });
        let Fill::Gradient { stops, interpolation: Some(src), .. } = gradient(&mut s) else { panic!("no kept gradient") };
        src.stops.iter_mut().zip(inks).for_each(|(stop, ink)| stop.1 = ink);
        *stops = photocraft_io::gradient_bake::bake_interpolation(src).into_iter().map(|(t, c)| (t, c.in_mode(ColorMode::Cmyk))).collect();
        s.execute("gradient.fill.set", json!({"angle": 30})).unwrap();
        let Fill::Gradient { angle, interpolation: Some(src), .. } = gradient(&mut s) else { panic!("{method}: the kept gradient is gone") };
        assert!((*angle - 30.0).abs() < 0.01, "{method}: the edit itself, {angle}");
        assert!(src.stops.iter().zip(inks).all(|(stop, ink)| stop.1 == ink), "{method}: {:?}", src.stops);
    }
}
