//! Field Blur's "Save Mask to Channels" (#29925): OK adds a masked-areas alpha channel "Blur Mask" that holds the blur at
//! each pixel over the largest blur of the pins, 255 for the strongest and 0 for none.

use photocraft_doc::ColorIndicates;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const FIELD: &str = "filter.blurGallery.fieldBlur";
const W: i32 = 400;
const H: i32 = 300;

/// A 400 x 300 px RGB document of `depth` bits with a striped pixel layer, so a blur changes it.
fn session(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": H, "depth": depth})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("stripes", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for x in (0..W).step_by(8) {
            surface.fill_rect(Rect::from_xywh(x, 0, 4, H as u32), &[1.0, 0.0, 0.0, 1.0]);
        }
        Ok(())
    })
    .unwrap();
    s
}

/// Pins given as (x, y, blur in px) on the canvas, as the command's fractions of it.
fn pins(list: &[(f32, f32, f32)]) -> Value {
    Value::Array(list.iter().map(|&(x, y, blur)| json!({"x": x / W as f32, "y": y / H as f32, "blur": blur})).collect())
}

fn mask_channel(s: &Session) -> Option<&photocraft_doc::AlphaChannel> {
    s.active().unwrap().doc.channels.iter().find(|c| c.name == "Blur Mask")
}

/// The channel's values in 0..255 along row `y` at x = 0, 25, ... 375 and 399.
fn row(s: &Session, y: i32) -> Vec<f32> {
    let ch = mask_channel(s).expect("a Blur Mask channel");
    let plane = ch.surface.read_region(Rect::from_xywh(0, y, W as u32, 1));
    (0..W).step_by(25).chain([W - 1]).map(|x| plane[x as usize] * 255.0).collect()
}

fn layer_pixels(s: &Session) -> Vec<f32> {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(st.doc.bounds())
}

fn assert_row(got: &[f32], want: &[f32], tolerance: f32, what: &str) {
    assert_eq!(got.len(), want.len(), "{what}");
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        assert!((g.round() - w).abs() <= tolerance, "{what}: sample {i} is {g}, measured {w} (all: {got:?})");
    }
}

/// Pins as (x, y, blur in px), the row read, and its measured levels at x = 0, 25, ... 375 and 399.
type MeasuredRow = (&'static [(f32, f32, f32)], i32, [f32; 17]);

/// The issue's measured table, in 8 and 16 bits.
#[test]
fn the_mask_matches_the_measured_rows() {
    let table: [MeasuredRow; 4] = [
        (&[(200.0, 150.0, 10.0)], 150, [255.0; 17]),
        (
            &[(50.0, 150.0, 10.0), (350.0, 150.0, 20.0)],
            150,
            [128., 128., 129., 139., 148., 160., 170., 180., 191., 203., 212., 223., 234., 245., 255., 255., 255.],
        ),
        (&[(50.0, 150.0, 0.0), (350.0, 150.0, 20.0)], 150, [0., 0., 0., 22., 42., 64., 85., 106., 127., 150., 170., 191., 213., 234., 255., 255., 255.]),
        (&[(100.0, 150.0, 0.0), (300.0, 150.0, 20.0)], 50, [0., 0., 0., 0., 0., 32., 63., 96., 127., 159., 192., 223., 255., 255., 255., 255., 255.]),
    ];
    for depth in [8, 16] {
        for (list, y, want) in &table {
            let mut s = session(depth);
            let colors = s.active().unwrap().doc.channels.len();
            s.execute(FIELD, json!({"pins": pins(list), "saveMask": true})).unwrap();
            let doc = &s.active().unwrap().doc;
            assert_eq!(doc.channels.len(), colors + 1, "one channel more at {depth} bits");
            let ch = doc.channels.last().unwrap();
            assert_eq!(ch.name, "Blur Mask");
            assert_eq!(ch.indicates, ColorIndicates::MaskedAreas);
            assert_eq!(ch.surface.format(), crate::channel_cmds::channel_format(doc), "the document's depth");
            assert_row(&row(&s, *y), want, 1.0, &format!("{list:?} row {y} at {depth} bits"));
        }
    }
}

/// 8-bit levels at the pins: 128 at the 10 px pin and 255 at the 20 px pin, within one level.
#[test]
fn the_levels_at_the_pins_are_within_one() {
    let mut s = session(8);
    s.execute(FIELD, json!({"pins": pins(&[(50.0, 150.0, 10.0), (350.0, 150.0, 20.0)]), "saveMask": true})).unwrap();
    let ch = mask_channel(&s).unwrap();
    let level = |x: i32| ch.surface.read_region(Rect::from_xywh(x, 150, 1, 1))[0] * 255.0;
    assert!((level(50) - 128.0).abs() <= 1.0, "{}", level(50));
    assert!((level(350) - 255.0).abs() <= 1.0, "{}", level(350));
}

/// One pin gives 255 everywhere, outside the selection too, and the channel covers the whole canvas.
#[test]
fn one_pin_fills_the_canvas_outside_a_selection_too() {
    let mut s = session(8);
    s.execute("select.rect", json!({"x": 100, "y": 50, "width": 80, "height": 60})).unwrap();
    s.execute(FIELD, json!({"pins": [{"x": 0.5, "y": 0.5, "blur": 12.0}], "saveMask": true})).unwrap();
    let doc = &s.active().unwrap().doc;
    let plane = mask_channel(&s).unwrap().surface.read_region(doc.bounds());
    assert!(plane.iter().all(|v| (v - 1.0).abs() < 1e-6), "not 255 everywhere");
}

/// Two pins in a selection are fractions of its bounds, as the blur takes them; the mask still covers the canvas.
#[test]
fn pins_in_a_selection_use_its_bounds() {
    let mut s = session(8);
    s.execute("select.rect", json!({"x": 100, "y": 0, "width": 200, "height": 300})).unwrap();
    s.execute(FIELD, json!({"pins": [{"x": 0.0, "y": 0.5, "blur": 0.0}, {"x": 1.0, "y": 0.5, "blur": 20.0}], "saveMask": true})).unwrap();
    let ch = mask_channel(&s).unwrap();
    let level = |x: i32| ch.surface.read_region(Rect::from_xywh(x, 150, 1, 1))[0] * 255.0;
    assert!(level(0) < 1.0 && level(99) < 1.0, "{} {}", level(0), level(99));
    assert!((level(200) - 128.0).abs() <= 1.5, "{}", level(200));
    assert!(level(300) > 254.0 && level(399) > 254.0, "{} {}", level(300), level(399));
}

/// One undo takes back the blur and the channel together.
#[test]
fn one_undo_removes_the_blur_and_the_channel() {
    let mut s = session(8);
    let (pixels, channels) = (layer_pixels(&s), s.active().unwrap().doc.channels.len());
    s.execute(FIELD, json!({"pins": pins(&[(200.0, 150.0, 10.0)]), "saveMask": true})).unwrap();
    assert_ne!(layer_pixels(&s), pixels, "the layer is blurred");
    s.undo();
    assert_eq!(s.active().unwrap().doc.channels.len(), channels);
    assert_eq!(layer_pixels(&s), pixels);
}

/// Off (and left out) adds no channel and blurs exactly as before.
#[test]
fn off_adds_nothing_and_blurs_the_same() {
    let params = |save: Option<bool>| {
        let mut p = json!({"pins": pins(&[(50.0, 150.0, 4.0), (350.0, 150.0, 8.0)])});
        if let Some(save) = save {
            p["saveMask"] = json!(save);
        }
        p
    };
    let run = |save: Option<bool>| {
        let mut s = session(8);
        let channels = s.active().unwrap().doc.channels.len();
        s.execute(FIELD, params(save)).unwrap();
        (s.active().unwrap().doc.channels.len() - channels, layer_pixels(&s))
    };
    let (added_without, without) = run(None);
    let (added_off, off) = run(Some(false));
    let (added_on, on) = run(Some(true));
    assert_eq!((added_without, added_off, added_on), (0, 0, 1));
    assert_eq!(without, off);
    assert_eq!(without, on, "saving the mask leaves the blur as it is");
}

/// Only 0 px pins fail nothing: the channel says no pixel is blurred.
#[test]
fn zero_pins_fail_nothing() {
    for list in [json!([{"x": 0.2, "y": 0.5, "blur": 0.0}, {"x": 0.8, "y": 0.5, "blur": 0.0}]), json!([{"x": 0.5, "y": 0.5, "blur": 0.0}])] {
        let mut s = session(16);
        s.execute(FIELD, json!({"pins": list, "saveMask": true})).unwrap_or_else(|e| panic!("{list}: {e}"));
        let doc = &s.active().unwrap().doc;
        let plane = mask_channel(&s).unwrap().surface.read_region(doc.bounds());
        assert!(plane.iter().all(|v| *v == 0.0), "{list}");
    }
}

/// Where no channel can be saved, the command says so instead of leaving it out.
#[test]
fn a_smart_object_or_a_targeted_channel_is_refused_clearly() {
    let mut s = session(8);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let err = s.execute(FIELD, json!({"saveMask": true})).unwrap_err().to_string();
    assert!(err.contains("Save Mask to Channels"), "{err}");
    assert!(s.execute(FIELD, json!({})).is_ok(), "without it the smart filter is added as before");

    let mut s = session(8);
    s.execute("channel.target", json!({"channel": "Red"})).unwrap();
    let channels = s.active().unwrap().doc.channels.len();
    let err = s.execute(FIELD, json!({"saveMask": true})).unwrap_err().to_string();
    assert!(err.contains("Save Mask to Channels"), "{err}");
    assert_eq!(s.active().unwrap().doc.channels.len(), channels);
}

/// The parameter is listed, off by default, and takes only a boolean.
#[test]
fn the_parameter_is_listed_and_checked() {
    // The session installs the commands, so the test also runs alone.
    let mut s = session(8);
    let spec = crate::registry::find(FIELD).unwrap();
    assert!(spec.params.contains("\"saveMask\":bool"), "{}", spec.params);
    assert!(s.execute(FIELD, json!({"saveMask": "yes"})).is_err());
    assert!(mask_channel(&s).is_none());
}

/// The new channel counts towards the channels a document can have (#29077): a full document refuses it and keeps its
/// pixels.
#[test]
fn a_full_document_refuses_the_mask() {
    let mut s = session(8);
    while s.execute("channel.new", json!({})).is_ok() {}
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    let (pixels, channels) = (layer_pixels(&s), s.active().unwrap().doc.channels.len());
    let err = s.execute(FIELD, json!({"pins": pins(&[(200.0, 150.0, 10.0)]), "saveMask": true})).unwrap_err().to_string();
    assert!(err.contains("maximum"), "{err}");
    assert_eq!((layer_pixels(&s), s.active().unwrap().doc.channels.len()), (pixels, channels));
}

/// A refused Save Mask leaves a floating selection floating: the refusal comes before the piece drops, so nothing moves
/// and no Move step is added.
#[test]
fn a_refused_mask_leaves_a_floating_selection_floating() {
    let mut s = session(8);
    s.execute("select.rect", json!({"x": 4, "y": 4, "width": 40, "height": 40})).unwrap();
    s.execute("select.float", json!({"dx": 3})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    let err = s.execute(FIELD, json!({"saveMask": true, "target": {"color": 0}})).unwrap_err().to_string();
    assert!(err.contains("Save Mask to Channels"), "{err}");
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "the piece still floats");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "no step is added");
}

/// The stripes of [`session`] on white, so the layer is opaque.
fn opaque_session() -> Session {
    let mut s = session(8);
    s.edit("white under the stripes", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for x in (4..W).step_by(8) {
            surface.fill_rect(Rect::from_xywh(x, 0, 4, H as u32), &[1.0, 1.0, 1.0, 1.0]);
        }
        Ok(())
    })
    .unwrap();
    s
}

/// A target that names every colour channel saves the mask too: on an opaque layer the pixels and the mask are those of
/// the call without a target. Two of the three colour channels are still refused.
#[test]
fn a_target_of_every_colour_channel_saves_the_mask() {
    let p = json!({"pins": pins(&[(100.0, 150.0, 0.0), (300.0, 150.0, 20.0)]), "saveMask": true});
    let mut plain = opaque_session();
    plain.execute(FIELD, p.clone()).unwrap();
    let mut all = opaque_session();
    let mut with_target = p.clone();
    with_target["target"] = json!({"colors": [0, 1, 2]});
    all.execute(FIELD, with_target).unwrap();
    assert_eq!(layer_pixels(&all), layer_pixels(&plain), "the pixels of the composite call");
    assert_eq!(row(&all, 150), row(&plain, 150), "and its mask");
    let mut two = opaque_session();
    let mut partial = p.clone();
    partial["target"] = json!({"colors": [0, 1]});
    let err = two.execute(FIELD, partial).unwrap_err().to_string();
    assert!(err.contains("Save Mask to Channels"), "{err}");
    assert!(mask_channel(&two).is_none());
}

/// A Smart Object's stored Field Blur refuses Save Mask when its settings are edited too, with the same message, and a
/// value that is not a boolean; off still edits.
#[test]
fn a_smart_filter_edit_refuses_the_mask() {
    let mut s = session(8);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute(FIELD, json!({"pins": pins(&[(200.0, 150.0, 10.0)])})).unwrap();
    let err = s.execute("layer.smartFilter.setParams", json!({"index": 0, "params": {"saveMask": true}})).unwrap_err().to_string();
    assert!(err.contains("Save Mask to Channels"), "{err}");
    assert!(s.execute("layer.smartFilter.setParams", json!({"index": 0, "params": {"saveMask": "yes"}})).is_err());
    assert!(mask_channel(&s).is_none());
    s.execute("layer.smartFilter.setParams", json!({"index": 0, "params": {"saveMask": false}})).unwrap();
}
