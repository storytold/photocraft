//! #28530: a Gradient fill layer in a CMYK document gets the inks of the document's own profile.
//! Its stops become the colours the profile can print, are blended there, and are then separated.

use std::sync::Arc;

use craft_cms::Builtin;
use photocraft_color::convert::{CmykSpace, cmyk_to_rgb, rgb_to_cmyk, with_cmyk_space};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Fill, Layer, LayerContent, LayerId};
use serde_json::json;

use super::{CREATE, GET, SET, STOP};
use crate::Session;

const METHODS: [&str; 3] = ["smooth", "perceptual", "linear"];
const PAIRS: [[&str; 2]; 3] = [["#000000", "#ffffff"], ["#accbee", "#e7f0fd"], ["#ff0000", "#0000ff"]];

fn fogra39() -> Option<Arc<Vec<u8>>> {
    Some(Builtin::CoatedFogra39.profile().to_bytes())
}

fn session(mode: &str, depth: u32, profile: Option<Arc<Vec<u8>>>) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 4, "mode": mode, "depth": depth, "background": "transparent"})).unwrap();
    Arc::make_mut(s.active_mut().unwrap().doc_mut()).icc_profile = profile;
    s
}

/// A fill layer from `x` 0 to 800 with `colors`, evenly spaced, and `method`.
fn fill_layer(s: &mut Session, colors: &[&str], method: &str) -> LayerId {
    let stops: Vec<_> = colors.iter().enumerate().map(|(i, c)| json!([i as f64 / (colors.len() - 1) as f64, c])).collect();
    let id = s.execute(CREATE, json!({"from": [0, 2], "to": [800, 2], "stops": stops, "dither": false})).unwrap()["layer"].as_u64().unwrap();
    s.execute(SET, json!({"layer": id, "method": method, "smoothness": 100})).unwrap();
    LayerId(id)
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn fill(d: &Document, id: LayerId) -> &Fill {
    let LayerContent::Fill(f) = &d.layer(id).unwrap().content else { panic!("not a fill layer") };
    f
}

/// The inks (or RGB) of the composited row, unrounded.
fn row(d: &Document) -> Vec<Vec<f32>> {
    let s = photocraft_compose::composite_to_surface(d, d.bounds(), PixelFormat::new(d.mode, SampleType::F32, true), None);
    (0..800).map(|x| s.pixel(x, 2).to_vec()).collect()
}

fn far(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
}

/// The measured rule: the same gradient between the printable colours in an RGB document, every
/// pixel separated with the document's profile.
#[test]
fn every_pixel_is_the_ramp_of_the_printable_colours_through_the_profile() {
    let icc = fogra39();
    let space = CmykSpace::for_profile(icc.as_ref());
    let printable = |hex: &str| {
        let c = u32::from_str_radix(&hex[1..], 16).unwrap();
        let rgb = [16, 8, 0].map(|shift| ((c >> shift) & 255) as f32 / 255.0);
        let [r, g, b] = with_cmyk_space(space.as_ref(), || cmyk_to_rgb(rgb_to_cmyk(rgb))).map(|v| (v * 255.0).round() as u8);
        format!("#{r:02x}{g:02x}{b:02x}")
    };
    for depth in [8, 16] {
        for (colors, method) in [&PAIRS[1][..], &PAIRS[2], &["#ff0000", "#00c800", "#0000ff"]].into_iter().flat_map(|c| METHODS.map(|m| (c, m))) {
            let mut cmyk = session("cmyk", depth, icc.clone());
            fill_layer(&mut cmyk, colors, method);
            let mut rgb = session("rgb", 16, None);
            let stops: Vec<_> = colors.iter().map(|c| printable(c)).collect();
            fill_layer(&mut rgb, &stops.iter().map(String::as_str).collect::<Vec<_>>(), method);
            for (x, (inks, c)) in row(doc(&cmyk)).iter().zip(row(doc(&rgb))).enumerate() {
                let want = with_cmyk_space(space.as_ref(), || rgb_to_cmyk([c[0], c[1], c[2]]));
                assert!(far(inks, &want) < 0.015, "{depth} bit {colors:?} {method} x {x}: {inks:?}, want {want:?}");
            }
        }
    }
}

/// Black starts with the inks a painted black has.
#[test]
fn a_black_stop_has_the_inks_of_painted_black() {
    let space = CmykSpace::for_profile(fogra39().as_ref());
    let want = with_cmyk_space(space.as_ref(), || rgb_to_cmyk([0.0; 3]));
    for method in METHODS {
        let mut s = session("cmyk", 16, fogra39());
        fill_layer(&mut s, &PAIRS[0], method);
        let got = row(doc(&s))[0].clone();
        assert!(far(&got, &want) < 0.015, "{method}: {got:?}, painted {want:?}");
    }
}

/// The middle of a red to blue ramp, C, M, Y, K % measured in the reference
/// application with a Coated FOGRA39 profile. Ours is only fitted to the same press data: its inks
/// are up to 4.7 points off here, the built-in conversion's 31 points.
#[test]
fn the_inks_are_the_measured_ones() {
    let want = [42.0, 73.3, 32.2, 18.0];
    let mut s = session("cmyk", 8, fogra39());
    fill_layer(&mut s, &PAIRS[2], "smooth");
    let got = row(doc(&s))[400].iter().map(|v| v * 100.0).collect::<Vec<_>>();
    assert!(far(&got, &want) < 5.0, "{got:?}, measured {want:?}");
}

/// Opening and confirming the gradient, as its editors do, doesn't move the stops or the inks.
#[test]
fn confirming_the_gradient_keeps_its_stops() {
    for (colors, method) in PAIRS.into_iter().flat_map(|c| METHODS.map(|m| (c, m))) {
        let mut s = session("cmyk", 16, fogra39());
        let id = fill_layer(&mut s, &colors, method);
        let first = fill(doc(&s), id).clone();
        for _ in 0..2 {
            let g = s.execute(GET, json!({"layer": id.0})).unwrap();
            s.execute(SET, json!({"layer": id.0, "stops": g["stops"], "method": method, "smoothness": 100, "angle": 30})).unwrap();
            s.execute(SET, json!({"layer": id.0, "angle": 0})).unwrap();
        }
        let (Fill::Gradient { stops: a, interpolation: ka, .. }, Fill::Gradient { stops: b, interpolation: kb, .. }) = (&first, fill(doc(&s), id)) else {
            panic!("not gradients")
        };
        assert_eq!((a, ka), (b, kb), "{colors:?} {method}");
    }
}

#[test]
fn a_save_keeps_the_method_and_the_inks() {
    for method in METHODS {
        let mut s = session("cmyk", 8, fogra39());
        fill_layer(&mut s, &PAIRS[2], method);
        let out = photocraft_io::export(doc(&s), "x.psd", &photocraft_io::ExportOptions::default()).unwrap();
        let back = photocraft_io::import("x.psd", &out.bytes).unwrap().document;
        let kept = back.layers.iter().find_map(|l| match &l.content {
            LayerContent::Fill(Fill::Gradient { interpolation, .. }) => interpolation.as_ref().map(|i| i.method.clone()),
            _ => None,
        });
        assert_eq!(kept.as_deref(), Some(method));
        for (x, (a, b)) in row(doc(&s)).iter().zip(row(&back)).enumerate() {
            assert!(far(a, &b) < 0.015, "{method} x {x}: {a:?} saved, {b:?} opened");
        }
    }
}

/// Leaving CMYK converts the gradient from the inks of the document's own profile, as it converts a
/// solid fill of those inks, and a save still finds it baked.
#[test]
fn a_mode_change_converts_the_kept_gradient() {
    for (target, mode) in [(Builtin::SGray, ColorMode::Grayscale), (Builtin::Srgb, ColorMode::Rgb)] {
        let mut s = session("cmyk", 16, fogra39());
        let id = fill_layer(&mut s, &PAIRS[2], "smooth");
        let mut d = doc(&s).clone();
        let Fill::Gradient { interpolation: Some(src), .. } = fill(&d, id) else { panic!("not a kept gradient") };
        let space = CmykSpace::for_profile(fogra39().as_ref());
        let inks = with_cmyk_space(space.as_ref(), || src.stops[0].1.in_mode(ColorMode::Cmyk));
        d.layers.push(Layer::new("Inks", LayerContent::Fill(Fill::Solid(inks))));
        crate::color_cmds::convert_document(&mut d, target.profile(), craft_cms::Intent::RelativeColorimetric, true).unwrap();
        let Fill::Gradient { stops, opacity_stops, interpolation: Some(src), .. } = fill(&d, id) else { panic!("the kept gradient is gone") };
        assert!(src.stops.iter().all(|(_, c)| c.mode == mode), "{mode:?}: {:?}", src.stops);
        assert!(photocraft_io::gradient_bake::interpolation_matches(src, stops, opacity_stops), "{mode:?}: a save would drop the method");
        let LayerContent::Fill(Fill::Solid(solid)) = &d.layers.last().unwrap().content else { panic!("not a solid fill") };
        assert!(far(&src.stops[0].1.to_rgb(), &solid.to_rgb()) < 0.005, "{mode:?}: {:?}, the same inks {solid:?}", src.stops[0]);
    }
}

/// So does a fill that keeps no gradient, as Layer > New Fill Layer makes it with the Classic method (#28532).
#[test]
fn a_mode_change_converts_a_fill_without_a_kept_gradient() {
    let mut s = session("cmyk", 16, fogra39());
    let made = s.execute("layer.newFillLayer.gradient", json!({"from": "#ff0000", "to": "#0000ff", "angle": 0, "dither": false, "method": "classic"})).unwrap();
    let id = LayerId(made["layer"].as_u64().unwrap());
    let Fill::Gradient { stops, interpolation: None, .. } = fill(doc(&s), id) else { panic!("a gradient is kept") };
    let space = CmykSpace::for_profile(fogra39().as_ref());
    let inks = with_cmyk_space(space.as_ref(), || stops[0].1.in_mode(ColorMode::Cmyk));
    let mut d = doc(&s).clone();
    d.layers.push(Layer::new("Inks", LayerContent::Fill(Fill::Solid(inks))));
    crate::color_cmds::convert_document(&mut d, Builtin::SGray.profile(), craft_cms::Intent::RelativeColorimetric, true).unwrap();
    let Fill::Gradient { stops, .. } = fill(&d, id) else { panic!("not a gradient") };
    assert!(stops.iter().all(|(_, c)| c.mode == ColorMode::Grayscale), "{stops:?}");
    let LayerContent::Fill(Fill::Solid(solid)) = &d.layers.last().unwrap().content else { panic!("not a solid fill") };
    assert!(far(&stops[0].1.to_rgb(), &solid.to_rgb()) < 0.005, "{:?}, the same inks {solid:?}", stops[0]);
}

/// Gradients whose stops were stored through the built-in conversion (Classic, and every method in a
/// document that got its profile later) are found baked when the document leaves CMYK (#28530).
#[test]
fn a_mode_change_keeps_a_gradient_stored_with_the_built_in_conversion() {
    for method in ["classic", "smooth", "perceptual", "linear"] {
        for command in [false, true] {
            let mut s = session("cmyk", 8, None);
            let id = fill_layer(&mut s, &PAIRS[2], method);
            Arc::make_mut(s.active_mut().unwrap().doc_mut()).icc_profile = fogra39();
            let d = if command {
                s.execute("edit.convertToProfile", json!({"profile": "sgray", "flatten": false, "dither": true})).unwrap();
                doc(&s).clone()
            } else {
                let mut d = doc(&s).clone();
                crate::color_cmds::convert_document(&mut d, Builtin::SGray.profile(), craft_cms::Intent::RelativeColorimetric, true).unwrap();
                d
            };
            let Fill::Gradient { stops, opacity_stops, interpolation: Some(src), .. } = fill(&d, id) else { panic!("the kept gradient is gone") };
            let gray = |c: &photocraft_color::Color| far(&c.to_rgb(), &[c.to_rgb()[1]; 3]) < 0.01;
            assert!(src.stops.iter().chain(stops).all(|(_, c)| gray(c)), "{method}, command {command}: {:?}", src.stops);
            assert!(
                photocraft_io::gradient_bake::interpolation_matches(src, stops, opacity_stops),
                "{method}, command {command}: a save would drop the method"
            );
        }
    }
}

/// A gradient whose colours are inks already (CMYK kept stops, or RGB ones rendered from CMYK stops by the
/// built-in conversion) keeps its inks when the document has its profile and an edit changes only the angle.
#[test]
fn a_geometry_edit_keeps_the_inks_of_a_gradient_stored_with_the_built_in_conversion() {
    for method in ["smooth", "perceptual", "linear"] {
        let mut s = session("cmyk", 8, None);
        let id = fill_layer(&mut s, &PAIRS[2], method);
        Arc::make_mut(s.active_mut().unwrap().doc_mut()).icc_profile = fogra39();
        let (first, pixels) = (fill(doc(&s), id).clone(), row(doc(&s)));
        s.execute(SET, json!({"layer": id.0, "angle": 30})).unwrap();
        s.execute(SET, json!({"layer": id.0, "angle": 0})).unwrap();
        assert_eq!(fill(doc(&s), id), &first, "{method}: stops");
        let after = row(doc(&s));
        assert!(pixels.iter().zip(&after).all(|(a, b)| far(a, b) < 1e-4), "{method}: pixels");
    }
}

/// The RGB stops are separated also when the document lost its own profile, or got the built-in one.
#[test]
fn a_mode_change_converts_the_kept_gradient_after_the_profile_changed() {
    for profile in ["none", "coated-cmyk"] {
        let mut s = session("cmyk", 16, fogra39());
        let id = fill_layer(&mut s, &PAIRS[2], "smooth");
        s.execute("edit.assignProfile", json!({"profile": profile})).unwrap();
        s.execute("image.mode.grayscale", json!({})).unwrap();
        let Fill::Gradient { stops, interpolation: Some(src), .. } = fill(doc(&s), id) else { panic!("the kept gradient is gone") };
        assert!(src.stops.iter().all(|(_, c)| c.mode == ColorMode::Grayscale), "{profile}: {:?}", src.stops);
        assert!(stops.iter().all(|(_, c)| far(&c.to_rgb(), &[c.to_rgb()[1]; 3]) < 0.01), "{profile}: {:?}", stops[0]);
    }
}

/// Dither, Smoothness, transparency and a further stop follow the same measured rule, so changing
/// them leaves the stops the profile prints.
#[test]
fn other_settings_keep_the_printable_stops() {
    let mut s = session("cmyk", 16, fogra39());
    let id = fill_layer(&mut s, &PAIRS[2], "perceptual");
    let kept = |s: &Session| {
        let Fill::Gradient { interpolation: Some(src), .. } = fill(doc(s), id) else { panic!("not a kept gradient") };
        src.stops.clone()
    };
    let first = kept(&s);
    for change in [json!({"dither": true}), json!({"smoothness": 40}), json!({"transparency": [[0, 100], [1, 0]]})] {
        let mut p = change.clone();
        p["layer"] = json!(id.0);
        s.execute(SET, p).unwrap();
        assert_eq!(kept(&s), first, "{change}");
    }
    s.execute(STOP, json!({"layer": id.0, "action": "add", "location": 0.5, "color": "#00c800"})).unwrap();
    let three = kept(&s);
    assert_eq!([three[0], three[2]], [first[0], first[1]]);
    assert!(far(&three[1].1.to_rgb(), &[0.0, 200.0 / 255.0, 0.0]) > 0.05, "the new stop is printable: {three:?}");
}

/// Two stops less than a level apart stay two colours.
#[test]
fn nearly_equal_stops_are_not_merged() {
    let mut s = session("cmyk", 16, None);
    let id = fill_layer(&mut s, &["#666666", "#666666"], "smooth");
    s.execute(SET, json!({"layer": id.0, "stops": [[0, [0.4, 0.4, 0.4, 1]], [1, [0.401, 0.401, 0.401, 1]]]})).unwrap();
    let kept = |s: &Session| {
        let Fill::Gradient { interpolation: Some(src), .. } = fill(doc(s), id) else { panic!("not a kept gradient") };
        src.stops.clone()
    };
    let first = kept(&s);
    assert_ne!(first[0].1, first[1].1);
    Arc::make_mut(s.active_mut().unwrap().doc_mut()).icc_profile = fogra39();
    s.execute(STOP, json!({"layer": id.0, "action": "add", "location": 0.5, "color": "#00c800"})).unwrap();
    let three = kept(&s);
    assert_eq!([three[0], three[2]], [first[0], first[1]]);
    // A colour given that close to the one it replaces is an edit too.
    s.execute(STOP, json!({"layer": id.0, "action": "color", "index": 0, "color": [0.4015, 0.4015, 0.4015, 1]})).unwrap();
    assert_ne!(kept(&s)[0].1, first[0].1);
}

/// A ramp stored before the document had a profile stays in its inks until a colour or the method changes.
#[test]
fn an_edit_of_the_angle_keeps_a_ramp_stored_in_inks() {
    let mut s = session("cmyk", 16, None);
    let id = fill_layer(&mut s, &PAIRS[2], "smooth");
    let ramp = |s: &Session| {
        let Fill::Gradient { stops, .. } = fill(doc(s), id) else { panic!("not a gradient") };
        stops.clone()
    };
    let first = ramp(&s);
    Arc::make_mut(s.active_mut().unwrap().doc_mut()).icc_profile = fogra39();
    s.execute(SET, json!({"layer": id.0, "angle": 30})).unwrap();
    assert_eq!(ramp(&s), first);
}

/// Classic chosen before Smoothness 100 reaches the same inks as both at once, also on a layer made
/// by Layer > New Fill Layer with Classic, which keeps no gradient.
#[test]
fn classic_then_smoothness_is_the_same_as_both_at_once() {
    let create = json!({"from": [0, 2], "to": [800, 2], "stops": [[0, "#000000"], [1, "#ffffff"]], "dither": false});
    let menu = json!({"from": "#000000", "to": "#ffffff", "angle": 0, "dither": false, "method": "classic"});
    for (command, params) in [(CREATE, create), ("layer.newFillLayer.gradient", menu)] {
        let [once, twice] = [false, true].map(|apart| {
            let mut s = session("cmyk", 16, fogra39());
            let id = s.execute(command, params.clone()).unwrap()["layer"].clone();
            if apart {
                s.execute(SET, json!({"layer": id, "method": "classic"})).unwrap();
                s.execute(SET, json!({"layer": id, "smoothness": 100})).unwrap();
            } else {
                s.execute(SET, json!({"layer": id, "method": "classic", "smoothness": 100})).unwrap();
            }
            row(doc(&s))
        });
        for (x, (a, b)) in once.iter().zip(&twice).enumerate() {
            assert!(far(a, b) < 0.001, "{command} x {x}: {a:?} at once, {b:?} apart");
        }
    }
}

/// Rasterizing keeps the inks on screen, also of a layer reopened with its saved pixels.
#[test]
fn rasterizing_keeps_the_inks() {
    for (method, reopened) in ["smooth", "classic"].into_iter().flat_map(|m| [false, true].map(|r| (m, r))) {
        let mut s = session("cmyk", 16, fogra39());
        let mut id = fill_layer(&mut s, &PAIRS[0], method);
        if reopened {
            let out = photocraft_io::export(doc(&s), "x.psd", &photocraft_io::ExportOptions::default()).unwrap();
            let back = photocraft_io::import("x.psd", &out.bytes).unwrap().document;
            id = back.layers.iter().find(|l| l.fill_cache.is_some()).expect("the saved pixels came back").id;
            *Arc::make_mut(s.active_mut().unwrap().doc_mut()) = back;
        }
        let before = row(doc(&s));
        s.execute("layer.rasterize.fillContent", json!({"layer": id.0})).unwrap();
        assert!(doc(&s).layers.iter().all(|l| !matches!(l.content, LayerContent::Fill(_))));
        for (x, (a, b)) in before.iter().zip(row(doc(&s))).enumerate() {
            assert!(far(a, &b) < 0.001, "{method}, reopened {reopened}, x {x}: {a:?} before, {b:?} after");
        }
    }
}

/// Stops sent back as they are don't count as a change in the History name.
#[test]
fn unchanged_stops_keep_the_propertys_history_name() {
    let mut s = session("cmyk", 16, fogra39());
    let id = fill_layer(&mut s, &PAIRS[0], "smooth");
    let g = s.execute(GET, json!({"layer": id.0})).unwrap();
    s.execute(SET, json!({"layer": id.0, "stops": g["stops"], "reverse": true})).unwrap();
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Gradient reverse on"));
}

/// Confirming a gradient, or a stop's colour, as it is records no History state; an edit records one.
#[test]
fn confirming_an_unchanged_gradient_records_no_state() {
    let states = |s: &Session| s.active().unwrap().history.past_len();
    for (colors, method) in PAIRS.into_iter().flat_map(|c| METHODS.map(|m| (c, m))) {
        let mut s = session("cmyk", 16, fogra39());
        let id = fill_layer(&mut s, &colors, method);
        let before = states(&s);
        let g = s.execute(GET, json!({"layer": id.0})).unwrap();
        s.execute(SET, json!({"layer": id.0, "stops": g["stops"], "method": method, "smoothness": 100})).unwrap();
        s.execute(STOP, json!({"layer": id.0, "action": "color", "index": 0, "color": g["stops"][0][1]})).unwrap();
        assert_eq!(states(&s), before, "{colors:?} {method}: nothing changed");
        s.execute(STOP, json!({"layer": id.0, "action": "color", "index": 0, "color": "#30a040"})).unwrap();
        assert_eq!(states(&s), before + 1, "{colors:?} {method}: a new colour");
    }
}

/// Without a profile of its own a document keeps the built-in conversion and the stops as given.
#[test]
fn no_profile_keeps_the_built_in_conversion() {
    let mut s = session("cmyk", 8, None);
    let id = fill_layer(&mut s, &PAIRS[2], "smooth");
    let Fill::Gradient { interpolation: Some(src), .. } = fill(doc(&s), id) else { panic!("not a kept gradient") };
    assert_eq!(src.stops[0].1.to_rgb(), [1.0, 0.0, 0.0]);
    let want = with_cmyk_space(None, || rgb_to_cmyk([1.0, 0.0, 0.0]));
    assert!(far(&row(doc(&s))[0], &want) < 0.015);
    let mut own = session("cmyk", 8, fogra39());
    fill_layer(&mut own, &PAIRS[2], "smooth");
    assert!(far(&row(doc(&own))[400], &row(doc(&s))[400]) > 0.05, "another profile, other inks");
}
