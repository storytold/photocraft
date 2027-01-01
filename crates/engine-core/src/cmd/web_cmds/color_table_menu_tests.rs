//! The Save for Web colour table menu's edits through the command parameters (#26518): `"transparent"` entries of
//! `colorTableEdits`, and a `colorTable` with entries deleted, added or reordered.
use super::*;

/// Opaque red, blue, and a purple nearer blue than red, one pixel each.
const PX: [[f32; 4]; 3] = [[1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0], [0.4, 0.0, 0.6, 1.0]];

fn encode(p: &Value) -> Optimized {
    let settings = WebSettings::from_params(p, "test").unwrap();
    optimize(&PX, 3, Rect::new(0, 0, 3, 1), &settings, None, None, None, 72.0, true).unwrap()
}

/// The file's pixels as straight RGBA8.
fn file_pixels(encoded: &Optimized) -> Vec<[u8; 4]> {
    let image = photocraft_codecs::decode(&encoded.bytes).unwrap().convert(photocraft_codecs::ChannelLayout::Rgba, photocraft_codecs::SampleType::U8);
    image.data().as_chunks::<4>().0.to_vec()
}

fn preview_pixels(encoded: &Optimized) -> Vec<[u8; 4]> {
    encoded.preview.as_chunks::<4>().0.to_vec()
}

#[test]
fn a_transparent_entry_clears_its_pixels_in_the_preview_and_the_file() {
    for format in ["gif", "png8"] {
        for dither in ["none", "diffusion"] {
            let opaque = json!({"format": format, "colorTable": ["#ff0000", "#0000ff"], "dither": dither, "matte": "none"});
            let mut mapped = opaque.clone();
            mapped["colorTableEdits"] = json!({"1": "transparent"});
            let settings = WebSettings::from_params(&mapped, "test").unwrap();
            assert_eq!(WebSettings::from_params(&settings.to_params(), "test").unwrap(), settings, "the edit round-trips");

            let before = encode(&opaque);
            let after = encode(&mapped);
            assert!(preview_pixels(&before).iter().all(|px| px[3] == 255), "{format}: an opaque image without the edit stays opaque");
            for (old, new) in preview_pixels(&before).iter().zip(preview_pixels(&after)) {
                if old[..3] == [0, 0, 255] {
                    assert_eq!(new[3], 0, "{format}/{dither}: a blue pixel becomes transparent");
                } else {
                    assert_eq!(new, *old, "{format}/{dither}: a red pixel stays");
                }
            }
            assert!(preview_pixels(&after).iter().any(|px| px[3] == 0) && preview_pixels(&after).iter().any(|px| px[3] == 255));
            for (file, preview) in file_pixels(&after).iter().zip(preview_pixels(&after)) {
                assert_eq!(file[3], preview[3], "{format}/{dither}: the file matches the preview");
                if preview[3] != 0 {
                    assert_eq!(*file, preview);
                }
            }
            assert_eq!(after.color_table, before.color_table, "the mapped entry stays in the table");
        }
    }
}

#[test]
fn a_deleted_entry_leaves_the_table_and_its_pixels_take_the_nearest_left() {
    let full = encode(&json!({"format": "gif", "colorTable": ["#ff0000", "#0000ff", "#000000"], "dither": "none"}));
    let deleted = encode(&json!({"format": "gif", "colorTable": ["#ff0000", "#000000"], "dither": "none"}));
    assert!(!deleted.color_table.contains(&[0, 0, 255]));
    assert!(file_pixels(&full).iter().any(|px| px[..3] == [0, 0, 255]));
    assert!(file_pixels(&deleted).iter().all(|px| px[..3] != [0, 0, 255]), "no pixel keeps the deleted colour");
    assert!(file_pixels(&deleted).iter().any(|px| px[..3] == [0, 0, 0]), "the blue pixels take black, the nearest colour left");
}

#[test]
fn an_added_entry_joins_the_table() {
    let two = encode(&json!({"format": "png8", "colorTable": ["#ff0000", "#0000ff"], "dither": "none"}));
    let three = encode(&json!({"format": "png8", "colorTable": ["#ff0000", "#0000ff", "#660099"], "dither": "none"}));
    assert!(three.color_table.contains(&[0x66, 0x00, 0x99]));
    assert!(three.color_table.len() > two.color_table.len());
    assert!(file_pixels(&three).iter().any(|px| px[..3] == [0x66, 0x00, 0x99]), "the purple pixel takes the new, nearer entry");
}

#[test]
fn a_reordered_table_keeps_every_pixel() {
    for format in ["gif", "png8"] {
        for dither in ["none", "diffusion", "pattern", "noise"] {
            let unsorted = encode(&json!({"format": format, "colorTable": ["#ff0000", "#0000ff", "#660099"], "dither": dither}));
            let sorted = encode(&json!({"format": format, "colorTable": ["#660099", "#ff0000", "#0000ff"], "dither": dither}));
            assert_ne!(sorted.color_table, unsorted.color_table, "the order changed");
            assert_eq!(preview_pixels(&sorted), preview_pixels(&unsorted), "{format}/{dither}: the preview is unchanged");
            assert_eq!(file_pixels(&sorted), file_pixels(&unsorted), "{format}/{dither}: the file's pixels are unchanged");
        }
    }
}

#[test]
fn a_transparent_edit_outside_the_table_or_misspelled_is_refused() {
    for edits in [json!({"2": "transparent"}), json!({"0": "clear"})] {
        let p = json!({"format": "gif", "colorTable": ["#ff0000", "#0000ff"], "colorTableEdits": edits});
        assert!(WebSettings::from_params(&p, "test").is_err(), "{p}");
    }
}

#[test]
fn palette_edits_must_have_distinct_numeric_indices() {
    let mut p = json!({"format": "gif", "colorTable": ["#ff0000", "#0000ff"]});
    for edits in [
        json!({"0": "#ffffff", "00": "transparent"}),
        json!({"0": "transparent", "00": "#ffffff"}),
        json!({"0": "#ffffff", "00": "#000000"}),
        json!({"0": "transparent", "00": "transparent"}),
    ] {
        p["colorTableEdits"] = edits;
        assert!(WebSettings::from_params(&p, "test").is_err(), "{p}");
    }
    p["colorTableEdits"] = json!({"00": "#ffffff", "1": "transparent"});
    let settings = WebSettings::from_params(&p, "test").unwrap();
    let saved = settings.to_params();
    assert_eq!(saved["colorTableEdits"], json!({"0": "#ffffff", "1": "transparent"}));
    assert_eq!(WebSettings::from_params(&saved, "test").unwrap(), settings);
}

#[test]
fn a_pixel_equally_near_two_entries_takes_the_same_colour_in_every_order() {
    // Green and red are exactly as far from this olive pixel.
    let px = [[128.0 / 255.0, 128.0 / 255.0, 0.0, 1.0]];
    for format in ["gif", "png8"] {
        let run = |table: [&str; 2]| {
            let settings = WebSettings::from_params(&json!({"format": format, "colorTable": table, "dither": "none"}), "test").unwrap();
            file_pixels(&optimize(&px, 1, Rect::new(0, 0, 1, 1), &settings, None, None, None, 72.0, true).unwrap())
        };
        assert_eq!(run(["#00ff00", "#ff0000"]), run(["#ff0000", "#00ff00"]), "{format}: a reordered table keeps the tied pixel's colour");
    }
}
