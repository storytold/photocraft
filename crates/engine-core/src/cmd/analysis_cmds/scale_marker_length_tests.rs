use super::*;

const PLACE: &str = "image.analysis.placeScaleMarker";

fn document() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":400,"height":300,"resolution":72,"background":"white"})).unwrap();
    s
}

#[test]
fn the_label_counts_scale_units_even_when_the_bar_is_clipped() {
    let mut s = document();
    let cases = [(2.0, 3, "6 mm"), (2.0, 16, "32 mm"), (0.1, 3, "0.3 mm"), (1e-10, 3, "0.0000000003 mm"), (1.1e20, 3, "330000000000000000000 mm")];
    for (logical_length, length, expected) in cases {
        s.execute("image.analysis.setMeasurementScale", json!({"pixelLength": 50, "logicalLength": logical_length, "units": "mm"})).unwrap();
        let placed = s.execute(PLACE, json!({"length": length})).unwrap();
        let doc = &s.active().unwrap().doc;
        let bar = doc.layer(LayerId(placed["bar"].as_u64().unwrap())).unwrap().surface().unwrap().content_bounds();
        assert_eq!(bar.x0, 20);
        assert_eq!(bar.x1, (bar.x0 + length * 50).min(doc.bounds().x1));
        assert_eq!(placed["pixels"].as_f64(), Some(f64::from(length * 50)));
        let caption = doc.layer(LayerId(placed["text"].as_u64().unwrap())).unwrap();
        let photocraft_doc::LayerContent::Text(t) = &caption.content else { panic!("missing marker text") };
        assert_eq!(caption.name, expected);
        assert_eq!(t.text, expected);
        assert_eq!(placed["label"], expected);
    }
}

#[test]
fn a_fractional_bar_has_a_partial_last_pixel_and_a_decimal_caption() {
    let mut s = document();
    let placed = s.execute(PLACE, json!({"length":2.5})).unwrap();
    assert_eq!(placed["label"], "2.5 pixels");
    let bar = s.active().unwrap().doc.layer(LayerId(placed["bar"].as_u64().unwrap())).unwrap().surface().unwrap();
    let bounds = bar.content_bounds();
    let alpha = |offset| bar.pixel(bounds.x0 + offset, bounds.y0)[3];
    assert!(alpha(1) > alpha(2) && alpha(2) > alpha(3));
}

#[test]
fn a_subpixel_bar_has_one_opaque_column() {
    let mut s = document();
    let placed = s.execute(PLACE, json!({"length": 0.0001, "displayText": false})).unwrap();
    assert_eq!(placed["pixels"], 0.0001);
    let bar = s.active().unwrap().doc.layer(LayerId(placed["bar"].as_u64().unwrap())).unwrap().surface().unwrap();
    let bounds = bar.content_bounds();
    assert_eq!(bounds.width(), 1);
    assert_eq!(bar.pixel(bounds.x0, bounds.y0)[3], 1.0);
}

#[test]
fn near_integer_bar_widths_have_only_opaque_columns() {
    let mut s = document();
    s.execute("image.analysis.setMeasurementScale", json!({"pixelLength": 100})).unwrap();
    for (length, width) in [(0.07, 7), (0.29, 29)] {
        let placed = s.execute(PLACE, json!({"length": length, "displayText": false})).unwrap();
        let rect = &placed["barRect"];
        assert_eq!(rect[2].as_i64().unwrap() - rect[0].as_i64().unwrap(), width);
        let bar = s.active().unwrap().doc.layer(LayerId(placed["bar"].as_u64().unwrap())).unwrap().surface().unwrap();
        let bounds = bar.content_bounds();
        assert_eq!(i64::from(bounds.width()), width);
        assert_eq!(bar.pixel(bounds.x1 - 1, bounds.y0)[3], 1.0);
    }
}

#[test]
fn a_null_length_means_the_default_length() {
    let mut s = document();
    let omitted = s.execute(PLACE, json!({})).unwrap();
    let null = s.execute(PLACE, json!({"length": null})).unwrap();
    assert_eq!(null["barRect"], omitted["barRect"]);
    assert_eq!(null["label"], omitted["label"]);
}

#[test]
fn invalid_multipliers_never_place_a_marker() {
    let mut s = document();
    s.execute("image.analysis.setMeasurementScale", json!({"pixelLength": 50, "logicalLength": 1e-10, "units": "mm"})).unwrap();
    let before = s.active().unwrap().history.past_len();
    // Not a positive number, a pixel length that overflows and a logical length that underflows to zero.
    for length in [json!(0.0), json!(-1.0), json!(1e308), json!(1e-320), json!("3")] {
        assert!(s.execute(PLACE, json!({"length": length})).is_err(), "{length}");
    }
    assert_eq!(s.active().unwrap().history.past_len(), before);
}
