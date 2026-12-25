//! #12006: a live Gradient drag (`gradient.fill.create`) makes a fill layer that keeps the Smooth
//! interpolation method, renders with it, keeps it through `.pcraft` and PSD, and reports it.

use photocraft_doc::{Document, Fill, LayerContent};
use serde_json::json;

use super::{CREATE, GET, LayerId, SET};
use crate::Session;

/// An 800x600 white document with a black to white live drag from (100,300) to (700,300).
fn dragged() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 600, "depth": 8, "background": "white"})).unwrap();
    let r = s.execute(CREATE, json!({"from": [100, 300], "to": [700, 300], "stops": [[0, "#000000"], [1, "#ffffff"]], "dither": false})).unwrap();
    (s, LayerId(r["layer"].as_u64().unwrap()))
}

/// Red (0..255) of the flattened document at (x, 300).
fn red(doc: &Document, x: usize) -> f32 {
    photocraft_compose::flatten(doc).px[300 * doc.size.width as usize + x][0] * 255.0
}

fn fill(doc: &Document, id: LayerId) -> &Fill {
    match &doc.layer(id).unwrap().content {
        LayerContent::Fill(f) => f,
        other => panic!("not a fill layer: {other:?}"),
    }
}

/// Verifies that the live drag follows the Smooth curve: darker than a straight ramp before the
/// middle, lighter after it, and black and white at the handles.
#[test]
fn live_drag_renders_the_smooth_method() {
    let (s, _) = dragged();
    let doc = &s.active().unwrap().doc;
    // Measured in the reference application: 29 / 99 / 179 / 255 (a straight ramp gives 64 / 128 / 191 / 255).
    for (x, want) in [(250, 29.0), (400, 99.0), (550, 179.0), (700, 255.0)] {
        let got = red(doc, x);
        assert!((got - want).abs() <= 2.0, "x {x}: R {got}, want {want}");
    }
}

/// Verifies that `gradient.fill.get` reports the Smooth method of a live drag's fill layer.
#[test]
fn get_reports_the_method() {
    let (mut s, id) = dragged();
    let v = s.execute(GET, json!({"layer": id.0})).unwrap();
    assert_eq!(v["method"], "smooth", "{v}");
    assert_eq!(v["stops"].as_array().map(Vec::len), Some(2), "the editors see the two stops, not the baked ones: {v}");
}

/// Verifies that an unknown method name is refused and leaves the fill as it was.
#[test]
fn set_with_an_unknown_method_is_an_error() {
    let (mut s, id) = dragged();
    let before = fill(&s.active().unwrap().doc, id).clone();
    for bad in [json!("bogus"), json!(""), json!(3), json!({"a": 1})] {
        assert!(s.execute(SET, json!({"layer": id.0, "method": bad})).is_err(), "method {bad}");
    }
    assert_eq!(fill(&s.active().unwrap().doc, id), &before);
}

/// Verifies that `.pcraft` save and load keep the method and the pixels.
#[test]
fn pcraft_keeps_the_method() {
    let (s, id) = dragged();
    let doc = &s.active().unwrap().doc;
    let bytes = photocraft_format::save_to_bytes(doc, &Default::default()).unwrap();
    let back = photocraft_format::load_from_bytes(&bytes).unwrap();
    let Fill::Gradient { interpolation, .. } = fill(&back, id) else { panic!("not a gradient fill") };
    assert_eq!(interpolation.as_ref().map(|i| i.method.as_str()), Some("smooth"));
    assert_eq!(fill(&back, id), fill(doc, id));
    assert_eq!(red(&back, 250).round(), red(doc, 250).round());
}

/// Verifies that a PSD round trip keeps the Smooth method and gives the same pixels, also in
/// Grayscale and CMYK documents, whose fills hold their baked stops in the document's mode.
#[test]
fn psd_keeps_the_method_and_the_pixels() {
    for mode in ["rgb", "gray", "cmyk"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 800, "height": 600, "depth": 8, "mode": mode, "background": "white"})).unwrap();
        s.execute(CREATE, json!({"from": [100, 300], "to": [700, 300], "stops": [[0, "#000000"], [1, "#ffffff"]], "dither": false})).unwrap();
        let doc = &s.active().unwrap().doc;
        let out = photocraft_io::export(doc, "x.psd", &photocraft_io::ExportOptions::default()).unwrap();
        let back = photocraft_io::import("x.psd", &out.bytes).unwrap().document;
        let layer = back.layers.iter().find(|l| matches!(l.content, LayerContent::Fill(Fill::Gradient { .. }))).expect("the fill layer comes back");
        let Fill::Gradient { interpolation, stops, .. } = fill(&back, layer.id) else { panic!("not a gradient fill") };
        assert_eq!(interpolation.as_ref().map(|i| i.method.as_str()), Some("smooth"), "{mode}");
        assert!(stops.len() > 2, "{mode}: the Smooth curve is baked again on open");
        for x in [250, 400, 550] {
            assert!((red(&back, x) - red(doc, x)).abs() <= 1.0, "{mode} x {x}: {} after the round trip, {} before", red(&back, x), red(doc, x));
        }
    }
}

/// Verifies that in Grayscale and CMYK documents the live drag also follows the Smooth curve and
/// its baked stops stay in the document's mode.
#[test]
fn other_modes_keep_the_method_in_the_document_mode() {
    for (mode, want) in [("gray", photocraft_color::ColorMode::Grayscale), ("cmyk", photocraft_color::ColorMode::Cmyk)] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 800, "height": 600, "depth": 8, "mode": mode, "background": "white"})).unwrap();
        let r = s.execute(CREATE, json!({"from": [100, 300], "to": [700, 300], "stops": [[0, "#000000"], [1, "#ffffff"]], "dither": false})).unwrap();
        let id = LayerId(r["layer"].as_u64().unwrap());
        let doc = &s.active().unwrap().doc;
        let Fill::Gradient { stops, interpolation, .. } = fill(doc, id) else { panic!("not a gradient fill") };
        assert!(stops.len() > 2, "{mode}: the Smooth curve is baked into stops");
        assert!(stops.iter().all(|(_, c)| c.mode == want), "{mode}: stops in the document's mode");
        assert_eq!(interpolation.as_ref().map(|i| i.method.as_str()), Some("smooth"), "{mode}");
        let mid = stops.iter().min_by(|a, b| (a.0 - 0.25).abs().total_cmp(&(b.0 - 0.25).abs())).unwrap();
        assert!(mid.1.to_rgba8()[0] < 50, "{mode}: a quarter along is darker than a straight ramp's 64: {:?}", mid.1.to_rgba8());
    }
}

/// #32934: in a Grayscale document red to blue runs evenly between the grays Edit > Fill paints the two colours with, as
/// measured in the reference application, and setting the stops the editors read changes nothing.
#[test]
fn a_grayscale_document_blends_the_tones_of_the_colours() {
    const MEASURED: [f32; 11] = [129.0, 124.0, 118.0, 111.0, 105.0, 99.0, 93.0, 87.0, 81.0, 75.0, 71.0];
    for depth in [8, 16] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 800, "height": 600, "depth": depth, "mode": "gray", "background": "white"})).unwrap();
        let stops = json!([[0, "#ff0000"], [1, "#0000ff"]]);
        let r = s.execute(CREATE, json!({"from": [100, 300], "to": [700, 300], "stops": stops, "dither": false})).unwrap();
        let id = LayerId(r["layer"].as_u64().unwrap());
        let doc = &s.active().unwrap().doc;
        let got: Vec<f32> = (0..11).map(|i| red(doc, 100 + i * 60)).collect();
        assert!(got.iter().zip(MEASURED).all(|(g, m)| (g - m).abs() <= 2.0), "Gray {depth}: {got:?}, measured {MEASURED:?}");
        assert!(got.windows(2).all(|w| w[1] <= w[0]), "Gray {depth} never gets lighter: {got:?}");
        let before = fill(doc, id).clone();
        let read = s.execute(GET, json!({"layer": id.0})).unwrap();
        s.execute(SET, json!({"layer": id.0, "stops": read["stops"]})).unwrap();
        assert_eq!(fill(&s.active().unwrap().doc, id), &before, "Gray {depth}");
        // So does setting the colours it was made with again, without a History step.
        let steps = s.active().unwrap().history.entries().len();
        s.execute(SET, json!({"layer": id.0, "stops": stops})).unwrap();
        assert_eq!(s.active().unwrap().history.entries().len(), steps, "Gray {depth}: the same colours change nothing");
        // A colour set later takes its tone too.
        s.execute(SET, json!({"layer": id.0, "stops": [[0, "#0000ff"], [1, "#ff0000"]]})).unwrap();
        let swapped = red(&s.active().unwrap().doc, 100);
        assert!((swapped - got[10]).abs() <= 1.0, "Gray {depth}: blue is {swapped} as the first stop, {} as the last", got[10]);
    }
}

/// #32934: a layer from a file made before keeps its tones when a stop moves; only a new colour gets the new tone.
#[test]
fn an_edit_keeps_the_tones_of_the_colours_a_gray_layer_has() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 600, "mode": "gray", "background": "white"})).unwrap();
    let create = json!({"from": [100, 300], "to": [700, 300], "stops": [[0, "#000000"], [1, "#ffffff"]], "dither": false});
    let id = LayerId(s.execute(CREATE, create).unwrap()["layer"].as_u64().unwrap());
    s.edit("As an older file has it", |doc, _| {
        let mode = doc.mode;
        let layer = doc.layer_mut(id).unwrap();
        let LayerContent::Fill(Fill::Gradient { stops, interpolation: Some(src), .. }) = &mut layer.content else { panic!("a kept gradient") };
        src.stops = vec![(0.0, photocraft_color::Color::rgb(1.0, 0.0, 0.0)), (1.0, photocraft_color::Color::rgb(0.0, 0.0, 1.0))];
        *stops = photocraft_io::gradient_bake::bake_interpolation(src).into_iter().map(|(t, c)| (t, c.in_mode(mode))).collect();
        Ok(())
    })
    .unwrap();
    let old = red(&s.active().unwrap().doc, 100);
    s.execute(SET, json!({"layer": id.0, "stops": [[0, "#ff0000"], [0.8, "#0000ff"]]})).unwrap();
    assert_eq!(red(&s.active().unwrap().doc, 100), old, "a moved blue leaves red alone");
    s.execute(super::STOP, json!({"layer": id.0, "action": "color", "index": 1, "color": "#00ff00"})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert_eq!(red(doc, 100), old, "a new second colour leaves red alone");
    let mut filled = crate::session();
    filled.execute("file.new", json!({"width": 8, "height": 8, "mode": "gray", "background": "white"})).unwrap();
    let green = crate::color_cmds::swatch_in_doc(&filled, [0.0, 1.0, 0.0, 1.0])[0] * 255.0;
    assert!((red(doc, 640) - green).abs() <= 1.0, "green is {}, Edit > Fill's {green}", red(doc, 640));
}
