//! #26477: Save for Web writes at most 8192 pixels per side and takes Percent 0.01 to 4096, as in the reference
//! application: a larger requested size is made smaller with its proportions kept, and 0 gives 1 pixel.

use super::*;

const COMMAND: &str = "file.export.saveForWebLegacy";

fn document(width: u32, height: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": width, "height": height, "background": "white"})).unwrap();
    s
}

/// Writes a JPEG with `size` (the size parameters) and reads back the written file's width and height.
fn written(s: &mut Session, name: &str, size: Value) -> (u32, u32) {
    let dir = std::env::temp_dir().join(format!("photocraft-web-limit-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}.jpg"));
    let mut p = json!({"preset": "JPEG High", "path": path.to_string_lossy()});
    for (key, value) in size.as_object().unwrap() {
        p[key] = value.clone();
    }
    s.execute(COMMAND, p).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let doc = photocraft_io::import("x.jpg", &bytes).unwrap().document;
    (doc.size.width, doc.size.height)
}

/// The size an estimate (no destination) reports for `p`.
fn estimated(s: &mut Session, p: Value) -> (u64, u64) {
    let r = s.execute(COMMAND, p).unwrap();
    (r["width"].as_u64().unwrap(), r["height"].as_u64().unwrap())
}

#[test]
fn a_width_over_the_limit_writes_8192_with_the_height_in_proportion() {
    // 200 x 2 rather than the issue's 200 x 150 keeps the written file small; the proportion is the same check.
    let mut s = document(200, 2);
    let (w, h) = written(&mut s, "wide", json!({"width": 9000}));
    assert_eq!(w, 8192, "the width stops at the limit");
    assert_eq!(f64::from(h), (8192.0_f64 * 2.0 / 200.0).round(), "the height follows in proportion");
}

#[test]
fn a_single_side_whose_other_side_would_pass_the_limit_is_fitted_with_proportions_kept() {
    // A 2 x 200 document asked for a width of 9000 would be 9000 x 900000: both sides come down until the longer fits.
    let mut s = document(2, 200);
    let (w, h) = estimated(&mut s, json!({"preset": "PNG-24", "width": 9000}));
    assert_eq!(h, 8192, "the longer side stops at the limit");
    assert!((1..200).contains(&w), "the shorter side follows: {w} x {h}");
}

#[test]
fn percent_zero_writes_one_pixel() {
    let mut s = document(200, 150);
    assert_eq!(written(&mut s, "zero", json!({"percent": 0})), (1, 1), "Percent 0 is 0.01 %");
}

#[test]
fn a_zero_side_gives_one_pixel() {
    let mut s = document(200, 150);
    let (w, h) = estimated(&mut s, json!({"preset": "PNG-24", "width": 0, "height": 0}));
    assert_eq!((w, h), (1, 1));
}

#[test]
fn a_percent_over_the_range_stops_where_the_longer_side_reaches_the_limit() {
    let mut s = document(200, 2);
    let (w, h) = estimated(&mut s, json!({"preset": "PNG-24", "percent": 5000}));
    assert_eq!(w, 8192, "5000 % would be 10000 wide");
    assert!((3..100).contains(&h), "the height stays in proportion: {w} x {h}");
}

#[test]
fn a_document_over_the_limit_at_its_full_percent_is_written_fitted() {
    let mut s = document(9000, 3);
    let (w, h) = estimated(&mut s, json!({"preset": "PNG-24", "percent": 100}));
    assert_eq!(w, 8192, "what the dialog opens with for a document over the limit");
    assert!((1..=3).contains(&h), "{w} x {h}");
}

#[test]
fn without_a_requested_size_the_document_keeps_its_own_size() {
    // Quick Export and the other callers of the Save for Web pipeline ask for no size.
    let mut s = document(9000, 1);
    let (w, _) = estimated(&mut s, json!({"preset": "PNG-24"}));
    assert_eq!(w, 9000);
}
