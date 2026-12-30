//! #26478: the GIF Restrictive preset is undithered and keeps only the web colours the image uses
//! (Colors reads Auto in the dialog), as measured in the reference application. The other presets
//! keep their values.

use super::*;

/// A web-safe colour: every channel on the web cube's 51-level steps.
fn web_safe(c: [u8; 3]) -> bool {
    c.iter().all(|v| v % 51 == 0)
}

fn settings(p: Value) -> WebSettings {
    WebSettings::from_params(&p, "test").unwrap()
}

fn restrictive() -> WebSettings {
    settings(json!({"preset": "GIF Restrictive"}))
}

/// `rows` identical rows of a red-to-blue ramp, `width` wide.
fn ramp(width: usize, rows: usize) -> Vec<[f32; 4]> {
    let row: Vec<[f32; 4]> = (0..width).map(|x| x as f32 / (width - 1) as f32).map(|t| [1.0 - t, 0.35, t, 1.0]).collect();
    row.iter().copied().cycle().take(width * rows).collect()
}

fn encode(px: &[[f32; 4]], width: usize, st: &WebSettings) -> Optimized {
    let rows = (px.len() / width) as i32;
    optimize(px, width, Rect::new(0, 0, width as i32, rows), st, None, None, None, 72.0, true).unwrap()
}

#[test]
fn the_gif_restrictive_preset_does_not_dither() {
    let (width, rows) = (64, 8);
    let out = encode(&ramp(width, rows), width, &restrictive());
    let pixels = out.preview.as_chunks::<4>().0;
    // Undithered, a column of one source colour comes out as one colour; error diffusion would
    // scatter neighbouring web colours down it.
    for x in 0..width {
        let column: std::collections::BTreeSet<[u8; 4]> = (0..rows).map(|y| pixels[y * width + x]).collect();
        assert_eq!(column.len(), 1, "column {x} holds one colour: {column:?}");
    }
    // The same ramp through the dithered preset of the same format does scatter them.
    let dithered = encode(&ramp(width, rows), width, &settings(json!({"preset": "GIF 128 Dithered", "palette": "restrictive"})));
    let scattered = (0..width).any(|x| {
        let column: std::collections::BTreeSet<[u8; 4]> = (0..rows).map(|y| dithered.preview.as_chunks::<4>().0[y * width + x]).collect();
        column.len() > 1
    });
    assert!(scattered, "the check above would see dithering");
}

#[test]
fn the_gif_restrictive_preset_keeps_only_the_web_colours_the_image_uses() {
    let (width, rows) = (64, 4);
    let out = encode(&ramp(width, rows), width, &restrictive());
    let used: std::collections::BTreeSet<[u8; 3]> = out.preview.as_chunks::<4>().0.iter().map(|p| [p[0], p[1], p[2]]).collect();
    let table: std::collections::BTreeSet<[u8; 3]> = out.color_table.iter().copied().collect();
    assert!(out.color_table.iter().all(|c| web_safe(*c)), "web colours only: {:?}", out.color_table);
    assert_eq!(table, used, "the table holds exactly the colours the image shows");
    assert_eq!(table.len(), out.color_table.len(), "no colour twice");
    assert_eq!(out.colors, Some(out.color_table.len()), "the file's palette is the table");
    // With a typed count instead of Auto, Restrictive offers the whole web palette.
    let counted = encode(&ramp(width, rows), width, &settings(json!({"preset": "GIF Restrictive", "autoColors": false})));
    assert!(out.color_table.len() < counted.color_table.len(), "Auto drops the unused web colours");
}

#[test]
fn automatic_colours_keep_transparency_last_and_the_file_matches_the_preview() {
    let px = [[1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 1.0], [1.0, 0.0, 0.0, 1.0]];
    let out = encode(&px, 4, &restrictive());
    let mut table = out.color_table.clone();
    table.sort_unstable();
    assert_eq!(table, vec![[0, 0, 255], [255, 0, 0]], "red and blue, the colours the image uses");
    assert_eq!(out.transparent_index, Some(out.color_table.len()), "the transparent entry follows the opaque ones");
    let decoded = photocraft_codecs::decode(&out.bytes).unwrap().convert(photocraft_codecs::ChannelLayout::Rgba, photocraft_codecs::SampleType::U8);
    for (file, preview) in decoded.data().as_chunks::<4>().0.iter().zip(out.preview.as_chunks::<4>().0) {
        assert_eq!(file[3], preview[3]);
        if preview[3] != 0 {
            assert_eq!(file, preview);
        }
    }
}

/// The dialog exports with the table its preview built from the whole web palette; the file still
/// keeps only the colours the full image uses.
#[test]
fn automatic_colours_also_trim_a_given_web_table() {
    let web: Vec<String> = quantize::web_palette().into_iter().map(rgb_hex).collect();
    let (width, rows) = (64, 4);
    let out = encode(&ramp(width, rows), width, &settings(json!({"preset": "GIF Restrictive", "colorTable": web})));
    let used: std::collections::BTreeSet<[u8; 3]> = out.preview.as_chunks::<4>().0.iter().map(|p| [p[0], p[1], p[2]]).collect();
    assert_eq!(out.color_table.iter().copied().collect::<std::collections::BTreeSet<_>>(), used);
    assert!(out.color_table.len() < web.len());
}

#[test]
fn automatic_colours_apply_edits_to_the_original_table_indices() {
    let px = [[1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]];
    let st = settings(json!({"preset": "GIF Restrictive", "colorTable": ["#000000", "#ff0000", "#0000ff"], "colorTableEdits": {"2": "#00ff00"}}));
    let out = encode(&px, 2, &st);
    assert_eq!(out.preview.as_slice(), &[255, 0, 0, 255, 0, 255, 0, 255]);
    assert_eq!(out.colors, Some(2));
}

#[test]
fn gif_restrictive_through_the_engine_holds_only_the_documents_colours() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    let estimate = s.execute("file.export.saveForWebLegacy", json!({"preset": "GIF Restrictive"})).unwrap();
    assert_eq!(estimate["colorTable"], json!(["#ffffff"]), "{estimate}");
    assert_eq!(estimate["colors"], json!(1), "{estimate}");
}

#[test]
fn the_other_presets_keep_a_counted_palette() {
    for name in PRESETS.iter().filter(|name| **name != "GIF Restrictive") {
        let st = preset_settings(name).unwrap();
        assert!(!st.auto_colors, "{name} keeps its colour count");
        assert_ne!(st.palette, PaletteKind::Web, "{name}");
    }
}
