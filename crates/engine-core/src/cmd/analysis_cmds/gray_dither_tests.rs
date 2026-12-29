//! #30399: in an 8-bit colour document the recorded gray values are the whole levels of the
//! dithered grayscale conversion; 16 and 32 bits and Grayscale documents keep their values.

use serde_json::{Value, json};

use crate::Session;

fn session(mode: &str, depth: u32, size: (u32, u32), color: &str, dither: bool) -> Session {
    let mut s = crate::session();
    s.execute("edit.colorSettings", json!({"workingGray": "gray-gamma-2.2", "dither": dither})).unwrap();
    s.execute("file.new", json!({"width": size.0, "height": size.1, "mode": mode, "depth": depth})).unwrap();
    crate::tests::fill_active(&mut s, None, color);
    s
}

/// The first row's values of Record Measurements over the whole document.
fn record(s: &mut Session) -> Value {
    let reply = s.execute("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
    reply["rows"][0]["values"].clone()
}

fn value(values: &Value, field: &str) -> f64 {
    values[field].as_f64().unwrap_or_else(|| panic!("{field}: {values}"))
}

/// The levels Image > Mode > Grayscale stores for the same document.
fn converted_levels(s: &mut Session) -> Vec<u8> {
    s.execute("image.mode.grayscale", json!({})).unwrap();
    let doc = &s.active().unwrap().doc;
    let surface = doc.layers[0].surface().unwrap();
    surface.read_region(doc.bounds()).chunks_exact(surface.channels()).map(|px| (px[0] * 255.0).round() as u8).collect()
}

#[test]
fn eight_bit_red_records_the_levels_of_the_dithered_conversion() {
    let mut s = session("rgb", 8, (100, 50), "#ff0000", true);
    let values = record(&mut s);
    assert_eq!((value(&values, "grayMin"), value(&values, "grayMax"), value(&values, "grayMedian")), (128.0, 129.0, 129.0), "{values}");
    let mean = value(&values, "grayMean");
    assert!((mean - 128.76).abs() < 0.1, "{mean}");
    // The same pixels as the conversion: Integrated Density is the sum of its whole levels.
    let levels = converted_levels(&mut s);
    let sum: u64 = levels.iter().map(|l| u64::from(*l)).sum();
    assert_eq!(value(&values, "integratedDensity"), sum as f64, "{values}");
    assert_eq!(mean, (sum as f64 / levels.len() as f64 * 10_000.0).round() / 10_000.0);
}

#[test]
fn eight_bit_flat_colours_give_the_measured_whole_levels() {
    // (colour, minimum, maximum, median, measured mean); the dither pattern is free, so the mean is checked within 0.1.
    // 128,128,128 measured 126 to 127, but the conversion itself gives 127.03 for it (#16502), so its levels are 127
    // to 128 here and only its mean is checked.
    let table = [
        ("#00ff00", Some((219.0, 220.0, 219.0)), 219.1875),
        ("#0000ff", Some((71.0, 72.0, 71.0)), 71.27),
        ("#808080", None, 126.9925),
        ("#c86432", Some((128.0, 129.0, 129.0)), 128.5825),
        ("#000000", Some((0.0, 0.0, 0.0)), 0.0),
        ("#ffffff", Some((255.0, 255.0, 255.0)), 255.0),
    ];
    for (color, levels, mean) in table {
        let values = record(&mut session("rgb", 8, (20, 20), color, true));
        let got = (value(&values, "grayMin"), value(&values, "grayMax"), value(&values, "grayMedian"));
        assert!(got.0.fract() == 0.0 && got.1.fract() == 0.0 && got.2.fract() == 0.0, "{color}: {values}");
        if let Some(levels) = levels {
            assert_eq!(got, levels, "{color}: {values}");
        }
        assert!((value(&values, "grayMean") - mean).abs() < 0.1, "{color}: {values}");
    }
}

#[test]
fn eight_bit_cmyk_and_lab_record_whole_levels_and_repeat() {
    for mode in ["rgb", "cmyk", "lab"] {
        let mut s = session(mode, 8, (100, 50), "#ff0000", true);
        let first = record(&mut s);
        for field in ["grayMin", "grayMax", "grayMedian"] {
            let v = value(&first, field);
            assert!(v.fract() == 0.0 && (0.0..=255.0).contains(&v), "{mode} {field}: {first}");
        }
        assert!(value(&first, "grayMin") < value(&first, "grayMax"), "{mode}: a flat colour mixes two levels: {first}");
        let second = record(&mut s);
        for field in ["grayMin", "grayMax", "grayMean", "grayMedian", "integratedDensity"] {
            assert_eq!(first[field], second[field], "{mode} {field}");
        }
    }
}

/// Pins unchanged behaviour: deeper documents, Grayscale documents and Dither switched off stay flat.
#[test]
fn deeper_grayscale_and_undithered_documents_keep_one_value() {
    for (mode, depth, dither) in [("rgb", 16, true), ("rgb", 32, true), ("grayscale", 8, true), ("rgb", 8, false)] {
        let values = record(&mut session(mode, depth, (20, 20), "#ff0000", dither));
        assert_eq!(values["grayMin"], values["grayMax"], "{mode} {depth} dither {dither}: {values}");
    }
}
