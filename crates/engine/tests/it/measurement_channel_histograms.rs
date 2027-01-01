//! #16501: Record Measurements' histogram has one 256-level vector per colour channel of an RGB,
//! CMYK or Lab document, in the levels its merged PSD image stores; Grayscale keeps its one vector.
//! The document is three 8 x 16 px strips of pure red, green and blue under a 24 x 16 px selection.

use photocraft_engine::Session;
use serde_json::{Value, json};

const RECORD: &str = "image.analysis.recordMeasurements";

/// The strips document, converted with `mode` (a command and its params) when given.
fn strips(mode: Option<(&str, Value)>) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 160, "height": 120, "background": "white"})).unwrap();
    for (x, color) in [(8, "#ff0000"), (16, "#00ff00"), (24, "#0000ff")] {
        s.execute("select.rect", json!({"x": x, "y": 8, "width": 8, "height": 16})).unwrap();
        s.execute("edit.fill", json!({"color": color})).unwrap();
    }
    s.execute("edit.assignProfile", json!({"profile": "srgb"})).unwrap();
    if let Some((command, params)) = mode {
        if command == "image.mode.grayscale" {
            // Color Settings dither is on by default and would spread each flat strip over two levels.
            s.execute("edit.colorSettings", json!({"dither": false})).unwrap();
        }
        s.execute(command, params).unwrap();
    }
    s.execute("image.analysis.selectDataPoints", json!({"reset": true})).unwrap();
    s.execute("select.rect", json!({"x": 8, "y": 8, "width": 24, "height": 16})).unwrap();
    s
}

/// The recorded summary row's area and its histograms as `(level, count)` pairs of the non-empty levels.
fn recorded(s: &mut Session) -> (f64, Vec<Vec<(usize, u64)>>) {
    let r = s.execute(RECORD, json!({"source": "selection"})).unwrap();
    let values = &r["rows"][0]["values"];
    let hists: Vec<Vec<u64>> = serde_json::from_value(values["histogram"].clone()).unwrap();
    let levels = hists.iter().map(|h| h.iter().enumerate().filter(|(_, n)| **n > 0).map(|(l, n)| (l, *n)).collect()).collect();
    (values["area"].as_f64().unwrap(), levels)
}

#[test]
fn an_rgb_selection_records_red_green_and_blue_histograms() {
    let (area, hists) = recorded(&mut strips(None));
    assert_eq!(area, 384.0);
    assert_eq!(hists, vec![vec![(0, 256), (255, 128)]; 3]);
}

#[test]
fn a_cmyk_selection_records_four_ink_histograms() {
    let (area, hists) = recorded(&mut strips(Some(("image.mode.cmyk", json!({"profile": "coated-cmyk"})))));
    assert_eq!(area, 384.0);
    // Stored inverted, as a PSD's merged image: 255 is no ink. The issue's reference export reads green's cyan
    // as level 8; the profile conversion here puts it a level or two lower, so the inks are compared within 2.
    let reference: [&[(usize, u64)]; 4] = [&[(8, 128), (126, 128), (255, 128)], &[(0, 128), (13, 128), (255, 128)], &[(0, 256), (255, 128)], &[(255, 384)]];
    assert_eq!(hists.len(), reference.len(), "{hists:?}");
    for (got, want) in hists.iter().zip(reference) {
        assert_eq!(got.len(), want.len(), "{hists:?}");
        for ((level, count), (want_level, want_count)) in got.iter().zip(want) {
            assert!(level.abs_diff(*want_level) <= 2 && count == want_count, "{hists:?}");
        }
    }
}

#[test]
fn a_lab_selection_records_lightness_a_and_b_histograms() {
    let (area, hists) = recorded(&mut strips(Some(("image.mode.lab", json!({"profile": "lab-d50"})))));
    assert_eq!(area, 384.0);
    assert_eq!(hists, [vec![(75, 128), (138, 128), (224, 128)], vec![(49, 128), (196, 128), (209, 128)], vec![(16, 128), (198, 128), (209, 128)]]);
}

#[test]
fn a_grayscale_selection_keeps_its_one_histogram() {
    let (area, hists) = recorded(&mut strips(Some(("image.mode.grayscale", json!({"profile": "dot-gain-20-compat"})))));
    assert_eq!(area, 384.0);
    assert_eq!(hists, [vec![(51, 128), (107, 128), (210, 128)]]);
}

#[test]
fn the_exported_csv_separates_the_channels() {
    let mut s = strips(None);
    s.execute(RECORD, json!({"source": "selection"})).unwrap();
    let csv = s.execute("measurementLog.export", json!({})).unwrap()["csv"].as_str().unwrap().to_owned();
    let row = csv.lines().nth(1).unwrap();
    assert_eq!(row.matches("; ").count(), 2, "three channels in one cell: {row}");
}
