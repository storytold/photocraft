//! #11735: each Color Sampler reads in a mode and range of its own. The expected values were measured in the
//! reference application.

use super::*;

/// A document of 20 × 10 pixels, red on the left half and gray 115 on the right one, with a sampler on each.
fn session(params: Value) -> Session {
    let mut s = crate::session();
    let mut new = json!({"width": 20, "height": 10});
    new.as_object_mut().unwrap().extend(params.as_object().cloned().unwrap());
    s.execute("file.new", new).unwrap();
    for (x, color) in [(0, "#dc1e1e"), (10, "#737373")] {
        s.execute("select.rect", json!({"x": x, "y": 0, "width": 10, "height": 10})).unwrap();
        s.execute("edit.fill", json!({"color": color})).unwrap();
        s.execute("view.colorSamplers.add", json!({"x": x + 5, "y": 5})).unwrap();
    }
    s
}

fn list(s: &mut Session) -> Vec<Value> {
    s.execute("view.colorSamplers.list", json!({})).unwrap()["samplers"].as_array().unwrap().clone()
}

fn values(s: &mut Session, index: usize) -> Value {
    list(s)[index]["readout"]["values"].clone()
}

fn set(s: &mut Session, params: Value) -> Value {
    s.execute("view.colorSamplers.setReadout", params).unwrap()
}

fn modes(s: &mut Session) -> Vec<String> {
    list(s).iter().map(|p| p["mode"].as_str().unwrap().to_owned()).collect()
}

#[test]
fn a_new_sampler_reads_in_the_documents_own_mode() {
    for (params, space, red, gray) in [
        (json!({}), "rgb", json!([220, 30, 30]), json!([115, 115, 115])),
        (json!({"depth": 16}), "rgb", json!([220, 30, 30]), json!([115, 115, 115])),
        (json!({"depth": 32}), "rgb", json!([182, 3, 3]), json!([44, 44, 44])),
    ] {
        let mut s = session(params);
        let points = list(&mut s);
        assert_eq!((&points[0]["mode"], &points[0]["range"], &points[0]["readout"]["space"]), (&json!("actual"), &json!(8), &json!(space)));
        assert_eq!((values(&mut s, 0), values(&mut s, 1)), (red, gray));
    }

    let mut s = session(json!({}));
    s.execute("image.mode.indexedColor", json!({"palette": "exact"})).unwrap();
    assert_eq!(list(&mut s)[0]["readout"], json!({"space": "rgb", "values": [220, 30, 30]}), "Indexed Color reads R, G and B");

    // Stored values, so the numbers do not depend on a profile.
    for (mode, color, space, expected) in [
        ("cmyk", vec![0.05, 0.97, 0.93, 0.01, 1.0], "cmyk", json!([5, 97, 93, 1])),
        ("lab", vec![0.48, (69.0 + 128.0) / 255.0, (53.0 + 128.0) / 255.0, 1.0], "lab", json!([48, 69, 53])),
        ("grayscale", vec![115.0 / 255.0, 1.0], "gray", json!([55])),
    ] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 4, "height": 4, "mode": mode})).unwrap();
        s.edit("Fill", |doc, _| {
            doc.layers[0].surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 4, 4), &color);
            Ok(())
        })
        .unwrap();
        s.execute("view.colorSamplers.add", json!({"x": 1, "y": 1})).unwrap();
        assert_eq!(list(&mut s)[0]["readout"], json!({"space": space, "values": expected}), "{mode}");
    }
}

#[test]
fn a_picked_mode_and_range_change_only_that_samplers_values() {
    let mut s = session(json!({}));
    let steps = s.active().unwrap().history.past_len();
    for (mode, range, expected) in [
        ("hsl", 8, json!([0, 76, 49])),
        ("hsb", 8, json!([0, 86, 86])),
        ("web", 8, json!(["DC", "1E", "1E"])),
        ("gray", 8, json!([66])),
        ("gray", 16, json!([11180])),
        ("lab", 8, json!([48, 69, 52])),
        ("rgb", 16, json!([28270, 3855, 3855])),
        ("rgb", 32, json!([0.863, 0.118, 0.118])),
    ] {
        assert_eq!(set(&mut s, json!({"index": 0, "mode": mode, "range": range})), json!({"index": 0, "mode": mode, "range": range}));
        assert_eq!(values(&mut s, 0), expected, "{mode} {range}");
        assert_eq!(values(&mut s, 1), json!([115, 115, 115]));
    }
    for mode in ["cmyk", "proof"] {
        set(&mut s, json!({"index": 0, "mode": mode}));
        assert_eq!(list(&mut s)[0]["readout"], json!({"space": "cmyk", "values": list(&mut s)[0]["cmyk"]}), "{mode}");
    }
    set(&mut s, json!({"index": 0, "mode": "totalInk"}));
    let point = list(&mut s)[0].clone();
    let inks: i64 = point["cmyk"].as_array().unwrap().iter().map(|v| v.as_i64().unwrap()).sum();
    assert_eq!((&point["readout"]["values"], &point["range"]), (&json!([inks]), &json!(32)), "a mode alone keeps the range");

    for wrong in [json!({"index": 2, "mode": "rgb"}), json!({"index": 0}), json!({"index": 0, "mode": "nope"}), json!({"index": 0, "range": 12})] {
        assert!(s.execute("view.colorSamplers.setReadout", wrong.clone()).is_err(), "{wrong}");
    }
    assert_eq!(list(&mut s)[0], point);
    assert_eq!(s.active().unwrap().history.past_len(), steps, "no History step");
}

/// A 32-bit Grayscale document's value above white stays visible in the 32-bit range; the 8-bit range still clips.
#[test]
fn a_32_bit_grayscale_reading_keeps_values_above_white() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 4, "mode": "grayscale", "depth": 32})).unwrap();
    s.edit("Fill", |doc, _| {
        doc.layers[0].surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 4, 4), &[2.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("view.colorSamplers.add", json!({"x": 1, "y": 1})).unwrap();
    set(&mut s, json!({"index": 0, "mode": "gray", "range": 32}));
    assert_eq!(values(&mut s, 0), json!([2.0]));
    set(&mut s, json!({"index": 0, "range": 8}));
    assert_eq!(values(&mut s, 0), json!([0]));
}

/// The readout belongs to the sampler, not to its number: it follows it when others go, and Undo does not take it back.
#[test]
fn a_readout_stays_with_its_sampler() {
    let mut s = session(json!({}));
    s.execute("view.colorSamplers.add", json!({"x": 18, "y": 8})).unwrap();
    set(&mut s, json!({"index": 1, "mode": "hsl"}));
    s.execute("view.colorSamplers.move", json!({"index": 1, "x": 12, "y": 3})).unwrap();
    s.execute("view.colorSamplers.delete", json!({"index": 0})).unwrap();
    assert_eq!(modes(&mut s), ["hsl", "actual"]);
    set(&mut s, json!({"index": 1, "mode": "lab"}));
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(modes(&mut s), ["actual", "hsl", "lab"], "the deleted sampler is back, and no pick is undone");
    // The first two samplers lie outside the crop.
    s.execute("image.crop", json!({"x": 14, "y": 6, "width": 6, "height": 4})).unwrap();
    assert_eq!(modes(&mut s), ["lab"]);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(modes(&mut s), ["actual", "hsl", "lab"]);
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(modes(&mut s), ["lab"]);
}

/// The kept sampler lands on the pixel the dropped one had, so the points alone look unchanged.
#[test]
fn a_perspective_crop_keeps_the_readout_of_the_sampler_it_keeps() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
    for (x, mode) in [(5, "hsl"), (55, "lab")] {
        s.execute("view.colorSamplers.add", json!({"x": x, "y": 5})).unwrap();
        let index = list(&mut s).len() - 1;
        set(&mut s, json!({"index": index, "mode": mode}));
    }
    s.execute("image.perspectiveCrop", json!({"corners": [[50, 0], [100, 0], [100, 100], [50, 100]]})).unwrap();
    assert_eq!(modes(&mut s), ["lab"]);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(modes(&mut s), ["hsl", "lab"]);
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(modes(&mut s), ["lab"]);
}

/// An untagged document's composite is in the working space, so its Lab numbers follow that.
#[test]
fn lab_of_an_untagged_document_reads_through_the_working_space() {
    let mut s = session(json!({}));
    s.edit("Untag", |doc, _| {
        doc.icc_profile = None;
        Ok(())
    })
    .unwrap();
    set(&mut s, json!({"index": 0, "mode": "lab"}));
    let srgb = values(&mut s, 0);
    s.execute("edit.colorSettings", json!({"workingRgb": "adobe-rgb-compat"})).unwrap();
    assert_ne!(values(&mut s, 0), srgb);
}
