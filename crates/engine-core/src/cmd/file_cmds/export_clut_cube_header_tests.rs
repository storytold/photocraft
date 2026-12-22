//! The exported CUBE file's comment layout and 1/32768 steps (#13750).

use super::*;

fn session(depth: u32) -> Session {
    let mut s = crate::session();
    // Invert layers are refused in RGB 32-bit, so a 32-bit document gets its Invert by converting an 8-bit one.
    let initial_depth = if depth == 32 { 8 } else { depth };
    s.execute("file.new", json!({"width": 8, "height": 8, "depth": initial_depth})).unwrap();
    s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    if depth == 32 {
        s.execute("image.mode.bits32", json!({})).unwrap();
    }
    s
}

fn cube(s: &mut Session, size: u32) -> String {
    s.execute("file.export.colorLookupTables", json!({"size": size, "title": "My Look"})).unwrap()["cube"].as_str().unwrap().to_string()
}

fn data_lines(cube: &str) -> Vec<&str> {
    cube.lines().filter(|l| l.chars().next().is_some_and(|c| c.is_ascii_digit())).collect()
}

fn values(cube: &str) -> Vec<String> {
    data_lines(cube).iter().flat_map(|l| l.split(' ').map(str::to_string)).collect()
}

#[test]
fn header_follows_the_reference_comment_layout() {
    let mut s = session(8);
    let text = cube(&mut s, 7);
    let head: Vec<&str> = text.lines().take(12).collect();
    assert_eq!(
        head,
        [
            "#Created by: PhotoCraft",
            "TITLE \"My Look\"",
            "",
            "#LUT size",
            "LUT_3D_SIZE 7",
            "",
            "#data domain",
            "DOMAIN_MIN 0.0 0.0 0.0",
            "DOMAIN_MAX 1.0 1.0 1.0",
            "",
            "#LUT data points",
            data_lines(&text)[0],
        ]
    );
    assert_eq!(text.lines().count(), 11 + 343);
}

#[test]
fn eight_and_sixteen_bit_values_sit_on_1_32768_steps() {
    for depth in [8, 16] {
        let mut s = session(depth);
        // Inverted size-7 lattice: 1 - k/6 gives 5/6 and 1/6.
        let v = values(&cube(&mut s, 7));
        assert!(v.contains(&"0.833344".to_string()), "depth {depth}");
        assert!(v.contains(&"0.166656".to_string()), "depth {depth}");
        assert!(!v.contains(&"0.833333".to_string()), "depth {depth}");
        // Inverted size-52 lattice: 1 - 19/51 = 32/51 = 160/255.
        let v = values(&cube(&mut s, 52));
        assert!(v.contains(&"0.627441".to_string()), "depth {depth}");
        for x in v {
            let f: f64 = x.parse().unwrap();
            assert!((f * 32768.0 - (f * 32768.0).round()).abs() < 32768.0 * 1e-6 + 1e-9, "{x}");
        }
    }
}

#[test]
fn thirty_two_bit_values_are_not_quantised() {
    let mut s = session(32);
    let v = values(&cube(&mut s, 7));
    assert!(v.contains(&"0.833333".to_string()));
    assert!(v.contains(&"0.166667".to_string()));
    assert!(!v.contains(&"0.833344".to_string()));
}

#[test]
fn exported_text_parses_back_with_the_same_values() {
    for depth in [8, 32] {
        let mut s = session(depth);
        let text = cube(&mut s, 8);
        let lut = craft_cms::lutfile::parse_cube(&text).unwrap();
        assert_eq!(lut.size, 8);
        assert_eq!(lut.title, "My Look");
        let written: Vec<f32> = values(&text).iter().map(|x| x.parse().unwrap()).collect();
        assert_eq!(lut.data.len(), written.len());
        for (a, b) in lut.data.iter().zip(&written) {
            assert!((a - b).abs() < 1e-6, "{a} vs {b}");
        }
    }
}

#[test]
fn shared_writer_keeps_empty_and_quoted_titles_and_red_fastest_order() {
    let mut s = session(32);
    for (title, escaped) in [("", ""), ("A \"look\"", "A 'look'")] {
        let result = s.execute("file.export.colorLookupTables", json!({"size": 7, "title": title})).unwrap();
        let text = result["cube"].as_str().unwrap();
        assert_eq!(text.lines().nth(1).unwrap(), format!("TITLE \"{escaped}\""));
        // The Invert of a 7-point lattice, red changing fastest: the first seven rows walk red from
        // 1 down to 0 in 1/6 steps with green and blue held, and row eight is where green steps.
        assert_eq!(
            &data_lines(text)[..8],
            [
                "1.000000 1.000000 1.000000",
                "0.833333 1.000000 1.000000",
                "0.666667 1.000000 1.000000",
                "0.500000 1.000000 1.000000",
                "0.333333 1.000000 1.000000",
                "0.166667 1.000000 1.000000",
                "0.000000 1.000000 1.000000",
                "1.000000 0.833333 1.000000",
            ]
        );
    }
}

#[test]
fn optional_copyright_adds_only_one_cube_comment() {
    let mut s = session(8);
    let export = |s: &mut Session, p: Value| s.execute("file.export.colorLookupTables", p).unwrap()["cube"].as_str().unwrap().to_owned();
    let base = json!({"size": 7, "title": "My Look"});
    let plain = export(&mut s, base.clone());
    for empty in [Value::Null, json!(""), json!("   ")] {
        let mut p = base.clone();
        p["copyright"] = empty;
        assert_eq!(export(&mut s, p), plain);
    }
    let mut p = base;
    p["copyright"] = json!("  Studio & Co. \"Éditions\"  ");
    let year_before = chrono::Local::now().format("%Y").to_string();
    let tagged = export(&mut s, p);
    let year_after = chrono::Local::now().format("%Y").to_string();
    let (creator, payload) = plain.split_once('\n').unwrap();
    let (tagged_creator, rest) = tagged.split_once('\n').unwrap();
    let (comment, tagged_payload) = rest.split_once('\n').unwrap();
    assert_eq!(tagged_creator, creator);
    assert_eq!(tagged_payload, payload);
    assert!([year_before, year_after].iter().any(|year| comment == format!("#Copyright: (C) Copyright {year} Studio & Co. \"Éditions\"")), "{comment:?}");
    assert_eq!(craft_cms::lutfile::parse_cube(&tagged).unwrap().title, "My Look");
}

#[test]
fn invalid_copyright_does_not_write_the_cube() {
    let mut s = session(8);
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("metadata.cube");
    for invalid in [json!(42), json!("Owner\nLUT_3D_SIZE 2"), json!("Owner\u{2028}TITLE test"), json!("Owner\0")] {
        let err = s.execute("file.export.colorLookupTables", json!({"size": 7, "path": target, "copyright": invalid})).unwrap_err();
        assert!(err.to_string().contains("copyright"), "{err}");
        assert!(!target.exists());
    }
}
