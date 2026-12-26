//! #13699: Contact Sheet II cells split the page (columns by rows), each image is fitted in a box
//! inset by the spacing and centred, and the caption goes under the box. The reference bounds are
//! the issue's measurements of the epic's test folder, with its 3 px tolerance.

use super::tests::{images, tmp};
use super::*;
use photocraft_doc::Document;
use photocraft_geom::Rect;

/// The epic's test folder: a_red 200x100, b_green 100x200, c_blue 150x150, d gray 120x80, then
/// e_yellow 80x80 and f_cyan 60x90 when `all` is set.
fn folder(name: &str, all: bool) -> String {
    let dir = tmp(name);
    let sizes = [("a_red", 200, 100), ("b_green", 100, 200), ("c_blue", 150, 150), ("d gray", 120, 80), ("e_yellow", 80, 80), ("f_cyan", 60, 90)];
    for (file, w, h) in sizes.into_iter().take(if all { 6 } else { 4 }) {
        let made = images(&dir, 1, w, h);
        std::fs::rename(&made[0], format!("{dir}/{file}.png")).unwrap();
    }
    dir
}

/// Runs the command with Flatten All Layers off, so each image and caption stays a layer of its own.
fn sheet(dir: &str, extra: Value) -> Document {
    let mut p = json!({"input": dir, "flatten": false});
    if let (Some(p), Value::Object(extra)) = (p.as_object_mut(), extra) {
        p.extend(extra);
    }
    let mut s = crate::session();
    let r = s.execute("file.automate.contactSheetII", p).unwrap();
    let idx = r["documents"][0].as_u64().unwrap() as usize;
    (*s.documents()[idx].doc).clone()
}

/// A caption is a text layer named after its source file, extension included; the image keeps the stem.
fn bounds(d: &Document, name: &str, text: bool) -> Rect {
    let l = d
        .layers
        .iter()
        .find(|l| {
            matches!(l.content, LayerContent::Text(_)) == text
                && if text { l.name.strip_prefix(name).is_some_and(|rest| rest.starts_with('.')) } else { l.name == name }
        })
        .unwrap();
    l.surface().unwrap().content_bounds()
}

fn assert_near(d: &Document, expected: &[(&str, [i32; 4])]) {
    for (name, [x0, y0, x1, y1]) in expected {
        let b = bounds(d, name, false);
        let off = [b.x0 - x0, b.y0 - y0, b.x1 - x1, b.y1 - y1];
        assert!(off.iter().all(|o| o.abs() <= 3), "{name}: {b:?}, reference {x0},{y0} to {x1},{y1}");
    }
}

#[test]
fn a_400_px_two_by_two_sheet_matches_the_reference_bounds() {
    let dir = folder("geometry-400", false);
    let d = sheet(&dir, json!({"units": "pixels", "width": 400, "height": 400, "resolution": 72, "columns": 2, "rows": 2}));
    assert_near(&d, &[("a_red", [2, 45, 198, 143]), ("b_green", [254, 2, 346, 185]), ("c_blue", [9, 202, 192, 385]), ("d gray", [202, 228, 398, 359])]);
    let (a, c) = (bounds(&d, "a_red", true), bounds(&d, "c_blue", true));
    assert!((a.y0 - 186).abs() <= 3 && a.y1 <= 198 + 3, "a_red caption {a:?}, reference y 186..198");
    assert!((c.y0 - 386).abs() <= 3 && c.y1 <= 398 + 3, "c_blue caption {c:?}, reference y 386..398");
    assert!(c.y0 >= bounds(&d, "c_blue", false).y1, "c_blue caption {c:?} under its image");
}

#[test]
fn the_default_sheet_matches_the_reference_bounds() {
    let dir = folder("geometry-default", true);
    let d = sheet(&dir, json!({}));
    assert_eq!((d.size.width, d.size.height), (2400, 3000));
    assert_near(
        &d,
        &[
            ("a_red", [5, 106, 474, 341]),
            ("b_green", [609, 5, 828, 442]),
            ("c_blue", [979, 6, 1416, 441]),
            ("d gray", [1442, 69, 1911, 378]),
            ("e_yellow", [1936, 8, 2375, 439]),
            ("f_cyan", [93, 506, 386, 939]),
        ],
    );
}

#[test]
fn manual_spacing_down_first_with_rotation_matches_the_reference_bounds() {
    let dir = folder("geometry-manual", false);
    let p = json!({"units": "pixels", "width": 500, "height": 600, "resolution": 100, "columns": 3, "rows": 4, "placeAcrossFirst": false,
        "autoSpacing": false, "vertical": 20, "horizontal": 10, "rotateForBestFit": true, "fontSize": 20});
    let d = sheet(&dir, p);
    assert_near(&d, &[("a_red", [5, 20, 161, 98]), ("b_green", [5, 170, 161, 248]), ("c_blue", [35, 310, 132, 407]), ("d gray", [10, 460, 156, 557])]);
    let (a, b) = (bounds(&d, "a_red", true), bounds(&d, "b_green", true));
    assert!((a.y0 - 112).abs() <= 3 && a.y1 <= 138 + 3, "a_red caption {a:?}, reference y 112..138");
    assert!((b.y0 - 262).abs() <= 3 && b.y1 <= 288 + 3, "b_green caption {b:?}, reference y 262..288");
    assert!(a.y0 >= bounds(&d, "a_red", false).y1, "a_red caption {a:?} under its image");
}

#[test]
fn unmeasured_sizes_keep_every_image_and_caption_apart_on_the_page() {
    let dir = folder("geometry-unmeasured", true);
    let runs = [
        json!({"units": "pixels", "width": 900, "height": 500, "resolution": 72, "columns": 3, "rows": 2, "fontSize": 10}),
        json!({"units": "cm", "width": 10, "height": 10, "resolution": 150, "columns": 4, "rows": 4, "autoSpacing": false, "horizontal": 0, "vertical": 0}),
        // Whole-point cells would leave about 300 px of this page empty, so the cells stay exact.
        json!({"units": "pixels", "width": 2400, "height": 300, "resolution": 300, "columns": 100, "rows": 1, "caption": false}),
        // Whole points (20.83 px) would put the sixth image's centre left of its 24 px cell.
        json!({"units": "pixels", "width": 144, "height": 100, "resolution": 300, "columns": 6, "rows": 1, "caption": false}),
        // Spacing wider than a cell still leaves a box inside it.
        json!({"units": "pixels", "width": 600, "height": 600, "resolution": 72, "columns": 3, "rows": 2, "autoSpacing": false, "horizontal": 5000, "vertical": 5000, "caption": false}),
    ];
    for p in runs {
        let d = sheet(&dir, p.clone());
        let page = d.bounds();
        // Each image's centre lies in its cell of the exact page / columns by page / rows grid, row by row.
        let (cols, rows) = (p["columns"].as_i64().unwrap() as i32, p["rows"].as_i64().unwrap() as i32);
        let images = d.layers.iter().filter(|l| matches!(l.content, LayerContent::Raster(_))).skip(1);
        for (n, l) in images.enumerate() {
            let (b, n) = (l.surface().unwrap().content_bounds(), n as i32);
            let (cx, cy) = ((b.x0 + b.x1) / 2, (b.y0 + b.y1) / 2);
            let (w, h) = (d.size.width as i32 / cols, d.size.height as i32 / rows);
            assert!(cx / w == n % cols && cy / h == n / cols, "{p}: {} centred at {cx},{cy}, outside its cell", l.name);
        }
        let placed: Vec<Rect> = d.layers.iter().skip(1).map(|l| l.surface().unwrap().content_bounds()).collect();
        assert_eq!(placed.len(), if p["caption"] == false { 6 } else { 12 }, "{p}");
        // With captions, a rounded image edge and an antialiased glyph edge may share one pixel row; more is an overlap or an escape.
        let grown = Rect::new(page.x0 - 1, page.y0 - 1, page.x1 + 1, page.y1 + 1);
        for (i, a) in placed.iter().enumerate() {
            assert!(!a.is_empty() && grown.contains_rect(a), "{p}: {a:?} outside the page");
            for b in &placed[i + 1..] {
                let shared = a.intersect(b);
                assert!(shared.is_empty() || (p["caption"] != false && shared.y1 - shared.y0 <= 1), "{p}: {a:?} overlaps {b:?}");
            }
        }
    }
}

/// A vertical spacing wider than a cell leaves room for the caption: each caption stays in its cell, the last row's on
/// the page (a 20 px cell with a 17.6 px caption strip).
#[test]
fn a_wide_vertical_spacing_keeps_the_captions_in_their_cells() {
    let dir = tmp("geometry-wide-vertical");
    images(&dir, 10, 40, 40);
    let p = json!({"units": "pixels", "width": 400, "height": 100, "resolution": 72, "columns": 2, "rows": 5, "autoSpacing": false, "vertical": 20, "fontSize": 16});
    let d = sheet(&dir, p);
    for k in 0..10 {
        let b = bounds(&d, &format!("img{k}"), true);
        let bottom = (k / 2 + 1) * 20;
        assert!(!b.is_empty() && b.y1 <= bottom, "img{k} caption {b:?}, cell bottom {bottom}");
    }
}

fn image(dir: &std::path::Path, name: &str, w: u32, h: u32, color: &str) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":w,"height":h,"background":color})).unwrap();
    let path = dir.join(format!("{name}.png"));
    crate::file_cmds::save_doc(&s.active().unwrap().doc, path.to_str().unwrap(), None).unwrap();
}

#[test]
fn large_accented_caption_has_no_ink_in_its_thumbnail() {
    let dir = tempfile::Builder::new().prefix("geometry-large-ink").tempdir().unwrap();
    image(dir.path(), "Ág", 150, 150, "#808080");
    let d = sheet(
        dir.path().to_str().unwrap(),
        json!({"units":"pixels","width":400,"height":400,"resolution":72,
        "columns":2,"rows":2,"autoSpacing":false,"horizontal":0,"vertical":0,"fontSize":36}),
    );
    let (image, ink) = (bounds(&d, "Ág", false), bounds(&d, "Ág", true));
    assert!(!ink.is_empty() && ink.y0 >= image.y1, "caption ink {ink:?} overlaps its image {image:?}");
    assert!(Rect::new(0, 0, 200, 200).contains_rect(&ink), "caption ink {ink:?} leaves its cell");
}

#[test]
fn a_descender_does_not_push_its_thumbnail_above_a_fractional_row() {
    let plain = tempfile::tempdir().unwrap();
    let descender = tempfile::tempdir().unwrap();
    for (dir, label) in [(plain.path(), "B"), (descender.path(), "ZÁg")] {
        image(dir, "A", 40, 40, "#c03030");
        image(dir, label, 40, 40, "#30c030");
    }
    let options = json!({
        "units":"pixels","width":100,"height":100,"resolution":35,"columns":1,"rows":3,
        "font":"Inter","fontStyle":"Regular","fontSize":4,"autoSpacing":false,"horizontal":0,"vertical":0
    });
    let plain = sheet(plain.path().to_str().unwrap(), options.clone());
    let descender = sheet(descender.path().to_str().unwrap(), options);
    let image = bounds(&descender, "ZÁg", false);
    let ink = bounds(&descender, "ZÁg", true);
    assert!(image.y0 >= 34, "the second row starts at ceil(100/3): {image:?}");
    assert!(!ink.is_empty() && ink.y0 >= image.y1, "caption {ink:?} must stay below thumbnail {image:?}");
    assert!(ink.y1 <= 66, "caption stays inside the physical row: {ink:?}");
    assert!(image.y1 <= 66, "the second row ends at floor(200/3): {image:?}");
    for text in [false, true] {
        let first = bounds(&descender, "A", text);
        assert_eq!(first, bounds(&plain, "A", text), "the first row is unaffected");
        assert!(first.y1 <= image.y0, "the second thumbnail must not intrude on the previous row");
    }
}

#[test]
fn oversized_caption_ink_does_not_escape_dense_rows_or_the_page() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["Ág", "Éy"] {
        image(dir.path(), name, 40, 40, "#808080");
    }
    let mut s = crate::session();
    let params = json!({"input":dir.path(),"flatten":false,"units":"pixels","width":100,"height":100,"resolution":72,"columns":1,"rows":2,
            "font":"Inter","fontStyle":"Regular","fontSize":72,"autoSpacing":false,"horizontal":0,"vertical":0});
    let reply = s.execute("file.automate.contactSheetII", params.clone()).unwrap();
    assert_eq!(reply["images"], 2);
    assert_eq!(reply["errors"], json!([]));
    assert_eq!(reply["captionWarnings"].as_array().unwrap().len(), 2);
    let d = &s.active().unwrap().doc;
    for (name, row) in [("Ág", Rect::new(0, 0, 100, 50)), ("Éy", Rect::new(0, 50, 100, 100))] {
        assert!(row.contains_rect(&bounds(d, name, false)), "thumbnail must stay in {row:?}");
        assert!(!d.layers.iter().any(|l| l.name == format!("{name}.png") && matches!(l.content, LayerContent::Text(_))));
        assert!(
            reply["captionWarnings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|w| { w["reason"] == "captionDoesNotFitRow" && w["file"].as_str().is_some_and(|path| stem(path) == name) })
        );
    }
    for (caption, size, flatten) in [(false, 72, true), (true, 12, false)] {
        let mut control = params.clone();
        control["caption"] = json!(caption);
        control["fontSize"] = json!(size);
        control["flatten"] = json!(flatten);
        let reply = s.execute("file.automate.contactSheetII", control).unwrap();
        assert_eq!(reply["images"], 2);
        assert_eq!(reply["errors"], json!([]));
        assert!(reply.get("captionWarnings").is_none());
        let d = &s.active().unwrap().doc;
        if flatten {
            assert_eq!(d.layers.len(), 1);
        } else {
            assert_eq!(d.layers.iter().filter(|l| matches!(l.content, LayerContent::Text(_))).count(), 2);
        }
    }
}
