//! #13691: Contact Sheet II holds its page size to 100..29000 px, its resolution to 35..1200 ppi and its columns and
//! rows to 1..100, as the reference application does. A number past a range, zero and negative ones included, takes
//! the closest end; a missing or non-numeric one keeps the default.

use super::tests::{images, tmp};
use super::*;

/// Runs Contact Sheet II on `dir` (no captions, layers kept) with `extra` over a 300 x 200 px, 72 ppi, 2 x 2 sheet,
/// and returns the answer and the first sheet's resolution.
fn sheet(dir: &str, extra: Value) -> Result<(Value, f32)> {
    let mut p = json!({"input": dir, "units": "pixels", "width": 300, "height": 200, "resolution": 72, "columns": 2, "rows": 2, "caption": false});
    if let (Some(p), Value::Object(extra)) = (p.as_object_mut(), extra) {
        p.extend(extra);
    }
    let mut s = crate::session();
    let r = s.execute("file.automate.contactSheetII", p)?;
    let first = r["documents"][0].as_u64().unwrap() as usize;
    let ppi = s.documents()[first].doc.resolution_dpi;
    Ok((r, ppi))
}

fn size(r: &Value) -> (u64, u64) {
    (r["width"].as_u64().unwrap(), r["height"].as_u64().unwrap())
}

#[test]
fn the_page_size_takes_the_closest_end_of_100_to_29000_px() {
    let dir = tmp("ranges-size");
    images(&dir, 1, 20, 10);
    for (w, h, want) in [
        (json!(99), json!(150), (100, 150)),
        (json!(0), json!(150), (100, 150)),
        (json!(-50), json!(150), (100, 150)),
        (json!(1e12), json!(100), (29_000, 100)),
        (json!(100), json!(29_001), (100, 29_000)),
        (json!(100), json!(29_000), (100, 29_000)),
        (json!(250), json!(140), (250, 140)),
    ] {
        let (r, _) = sheet(&dir, json!({"width": w, "height": h, "columns": 1, "rows": 1})).unwrap();
        assert_eq!(size(&r), want, "{w} x {h} px");
    }
}

#[test]
fn inches_convert_at_the_resolution_before_the_pixel_range() {
    let dir = tmp("ranges-inches");
    images(&dir, 1, 20, 10);
    // 0.1 in at 300 ppi is 30 px; 200 in is 60000 px.
    for (w, want) in [(0.1, 100), (0.0, 100), (-1.0, 100), (200.0, 29_000), (1.0, 300)] {
        let (r, _) = sheet(&dir, json!({"units": "inches", "width": w, "height": 0.5, "resolution": 300, "columns": 1, "rows": 1})).unwrap();
        assert_eq!(size(&r), (want, 150), "{w} in");
    }
}

#[test]
fn the_resolution_takes_the_closest_end_of_35_to_1200_ppi() {
    let dir = tmp("ranges-ppi");
    images(&dir, 1, 20, 10);
    for (ppi, want) in
        [(json!(1), 35.0), (json!(0), 35.0), (json!(-300), 35.0), (json!(34.9), 35.0), (json!(1201), 1200.0), (json!(10_000), 1200.0), (json!(150), 150.0)]
    {
        let (_, got) = sheet(&dir, json!({"resolution": ppi, "columns": 1, "rows": 1})).unwrap();
        assert_eq!(got, want, "{ppi} ppi");
    }
}

#[test]
fn columns_and_rows_take_the_closest_end_of_1_to_100() {
    let dir = tmp("ranges-grid");
    images(&dir, 3, 20, 10);
    // Three images: one per page on a 1 x 1 grid, all on the first page of a larger one.
    for (cols, rows, pages) in
        [(json!(0), json!(0), 3), (json!(-4), json!(1), 3), (json!(1), json!(-1), 3), (json!(500), json!(1), 1), (json!(1), json!(1e9), 1)]
    {
        let (r, _) = sheet(&dir, json!({"columns": cols, "rows": rows})).unwrap();
        assert_eq!(r["pages"], pages, "{cols} x {rows}");
    }
}

#[test]
fn a_value_that_is_no_number_keeps_the_default() {
    let dir = tmp("ranges-default");
    images(&dir, 1, 20, 10);
    let (r, ppi) = sheet(&dir, json!({"units": "inches", "width": "wide", "height": null, "resolution": "high"})).unwrap();
    assert_eq!(size(&r), (2400, 3000), "8 x 10 in at 300 ppi");
    assert_eq!(ppi, 300.0);
}
