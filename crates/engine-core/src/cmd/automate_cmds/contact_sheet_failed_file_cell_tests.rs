//! #30903: an unreadable file does not use up a Contact Sheet II cell; the next image takes it,
//! and a new sheet starts only when the current one is full of placed images.

use super::tests::tmp;
use super::*;

/// Writes the named 24 × 24 PNGs (solid grey) and unreadable "PNG"s (text) into a fresh folder.
fn folder(name: &str, good: &[&str], bad: &[&str]) -> String {
    let dir = tmp(name);
    for stem in good {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 24, "height": 24, "background": "#808080"})).unwrap();
        crate::file_cmds::save_doc(&s.active().unwrap().doc, &format!("{dir}/{stem}.png"), None).unwrap();
    }
    for stem in bad {
        std::fs::write(format!("{dir}/{stem}.png"), "not an image").unwrap();
    }
    dir
}

/// A thumbnail layer's name with its top-left corner.
type Thumb = (String, i32, i32);

/// Runs Contact Sheet II (400 × 400 px, 72 ppi, `cols` × `rows`, no captions, layers kept) and
/// returns the reply and, per sheet, each thumbnail layer's name with its top-left corner.
fn run(dir: &str, cols: u32, rows: u32, across: bool) -> (Value, Vec<Vec<Thumb>>) {
    let mut s = crate::session();
    let p = json!({"input": dir, "units": "pixels", "width": 400, "height": 400, "resolution": 72, "columns": cols, "rows": rows,
        "placeAcrossFirst": across, "caption": false, "flatten": false});
    let r = s.execute("file.automate.contactSheetII", p).unwrap();
    let sheets = r["documents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| {
            let d = &s.documents()[i.as_u64().unwrap() as usize].doc;
            d.layers
                .iter()
                .filter(|l| !d.is_background(l.id))
                .filter_map(|l| {
                    let b = l.surface()?.content_bounds();
                    Some((l.name.clone(), b.x0, b.y0))
                })
                .collect()
        })
        .collect();
    (r, sheets)
}

/// The cell (column, row) of a thumbnail's corner on the 2 × 2 sheet of 200 px cells.
fn cell(x: i32, y: i32) -> (i32, i32) {
    (x / 200, y / 200)
}

fn cells(sheet: &[Thumb]) -> Vec<(&str, (i32, i32))> {
    sheet.iter().map(|(n, x, y)| (n.as_str(), cell(*x, *y))).collect()
}

#[test]
fn the_next_image_takes_a_failed_files_cell_across_first() {
    let dir = folder("cs-failed-across", &["a_red", "c_blue"], &["bad"]);
    let (r, sheets) = run(&dir, 2, 2, true);
    assert_eq!((r["pages"].as_u64(), r["images"].as_u64()), (Some(1), Some(2)), "{r}");
    assert_eq!(cells(&sheets[0]), [("a_red", (0, 0)), ("c_blue", (1, 0))]);
    assert_eq!(r["errors"].as_array().unwrap().len(), 1);
}

#[test]
fn the_next_image_takes_a_failed_files_cell_down_first() {
    let dir = folder("cs-failed-down", &["a_red", "c_blue"], &["bad"]);
    let (_, sheets) = run(&dir, 2, 2, false);
    assert_eq!(cells(&sheets[0]), [("a_red", (0, 0)), ("c_blue", (0, 1))]);
}

#[test]
fn a_good_file_after_two_failed_ones_is_in_cell_one() {
    let dir = folder("cs-two-failed", &["z_good"], &["a_bad", "b_bad"]);
    let (r, sheets) = run(&dir, 2, 2, true);
    assert_eq!(cells(&sheets[0]), [("z_good", (0, 0))]);
    assert_eq!(r["errors"].as_array().unwrap().len(), 2);
}

#[test]
fn failed_files_alone_never_add_a_sheet() {
    // Five unreadable files and one good one on a 2 × 2 sheet: one sheet, not two.
    let dir = folder("cs-many-failed", &["f_good"], &["a_bad", "b_bad", "c_bad", "d_bad", "e_bad"]);
    let (r, sheets) = run(&dir, 2, 2, true);
    assert_eq!((r["pages"].as_u64(), r["images"].as_u64()), (Some(1), Some(1)), "{r}");
    assert_eq!(cells(&sheets[0]), [("f_good", (0, 0))]);
    assert_eq!(r["errors"].as_array().unwrap().len(), 5);
}

#[test]
fn a_full_sheet_starts_the_next_one_with_the_next_good_image() {
    let dir = folder("cs-full", &["a", "b", "d", "e", "f"], &["c_bad"]);
    let (r, sheets) = run(&dir, 2, 2, true);
    assert_eq!((r["pages"].as_u64(), r["images"].as_u64()), (Some(2), Some(5)), "{r}");
    assert_eq!(sheets[0].len(), 4);
    assert_eq!(cells(&sheets[1]), [("f", (0, 0))]);
}

#[test]
fn a_failed_file_after_a_full_sheet_adds_no_sheet() {
    let dir = folder("cs-full-then-bad", &["a", "b", "c", "d"], &["e_bad"]);
    let (r, _) = run(&dir, 2, 2, true);
    assert_eq!((r["pages"].as_u64(), r["images"].as_u64()), (Some(1), Some(4)), "{r}");
}

#[test]
fn only_unreadable_files_still_give_one_blank_sheet() {
    let dir = folder("cs-only-bad", &[], &["a_bad", "b_bad", "c_bad"]);
    let (r, sheets) = run(&dir, 2, 2, true);
    assert_eq!((r["pages"].as_u64(), r["images"].as_u64()), (Some(1), Some(0)), "{r}");
    assert!(sheets[0].is_empty());
    assert_eq!(r["errors"].as_array().unwrap().len(), 3);
}

#[test]
fn more_unreadable_files_than_cells_still_give_one_blank_sheet() {
    let dir = folder("cs-only-bad-many", &[], &["a_bad", "b_bad", "c_bad", "d_bad", "e_bad"]);
    let (r, sheets) = run(&dir, 2, 2, true);
    assert_eq!((r["pages"].as_u64(), r["images"].as_u64()), (Some(1), Some(0)), "{r}");
    assert!(sheets[0].is_empty());
    assert_eq!(r["errors"].as_array().unwrap().len(), 5);
}

#[test]
fn a_folder_of_only_unreadable_files_keeps_its_own_white_sheet_when_grouped_by_folder() {
    let dir = folder("cs-grouped-bad", &["a_good"], &[]);
    let sub = format!("{dir}/b_folder");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(format!("{sub}/x_bad.png"), "not an image").unwrap();
    std::fs::write(format!("{sub}/y_bad.png"), "not an image").unwrap();
    let mut s = crate::session();
    let p = json!({"input": dir, "groupByFolder": true, "units": "pixels", "width": 400, "height": 400, "resolution": 72, "columns": 2, "rows": 2,
        "caption": false, "flatten": false});
    let r = s.execute("file.automate.contactSheetII", p).unwrap();
    assert_eq!((r["pages"].as_u64(), r["images"].as_u64()), (Some(2), Some(1)), "{r}");
    let failed: Vec<&str> = r["errors"].as_array().unwrap().iter().map(|e| e["file"].as_str().unwrap()).collect();
    assert_eq!(failed.len(), 2, "{r}");
    assert!(failed.iter().all(|f| f.contains("b_folder")), "{r}");
    // The placed image is on the first sheet; the folder of unreadable files has a blank white sheet.
    let docs = r["documents"].as_array().unwrap();
    let names = |d: &photocraft_doc::Document| d.layers.iter().filter(|l| !d.is_background(l.id)).map(|l| l.name.clone()).collect::<Vec<_>>();
    let first = &s.documents()[docs[0].as_u64().unwrap() as usize].doc;
    let second = &s.documents()[docs[1].as_u64().unwrap() as usize].doc;
    assert_eq!(names(first), ["a_good"], "{r}");
    assert!(names(second).is_empty(), "{r}");
    let background = second.background().expect("the blank sheet keeps its Background");
    let surface = background.surface().unwrap();
    for (x, y) in [(0, 0), (100, 100), (200, 200), (399, 399)] {
        let px = surface.pixel(x, y);
        assert!(px.iter().all(|v| *v > 0.999), "({x}, {y}) is not white: {px:?}");
    }
}
