//! #26483: Save for Web's GIF Lossy, 0..100. Above 0 it makes a photo-like GIF smaller, with the preview showing the
//! pixels the file holds; 0 writes the lossless GIF; PNG-8 has no Lossy.

use super::*;

/// A photo-like 96 × 64 image: smooth gradients with a little deterministic grain, as a photo has.
fn photo() -> Vec<[f32; 4]> {
    let mut seed = 0x2545_f491_u32;
    let mut grain = move || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 24) as f32 / 255.0 * 0.08 - 0.04
    };
    (0..64)
        .flat_map(|y| (0..96).map(move |x| (x, y)))
        .map(|(x, y)| {
            let (u, v) = (x as f32 / 95.0, y as f32 / 63.0);
            [u, 0.3 + 0.4 * v, 1.0 - 0.6 * u * v, 1.0]
        })
        .map(|[r, g, b, a]| [(r + grain()).clamp(0.0, 1.0), (g + grain()).clamp(0.0, 1.0), (b + grain()).clamp(0.0, 1.0), a])
        .collect()
}

fn encode(px: &[[f32; 4]], p: Value) -> Optimized {
    let st = WebSettings::from_params(&p, "test").unwrap();
    optimize(px, 96, Rect::new(0, 0, 96, 64), &st, None, None, None, 72.0, true).unwrap()
}

#[test]
fn lossy_is_clamped_to_0_through_100_and_written_back() {
    assert_eq!(WebSettings::from_params(&json!({"format": "gif"}), "test").unwrap().lossy, 0, "Lossy starts at 0");
    for (given, kept) in [(json!(500), 100), (json!(-5), 0), (json!(37), 37), (json!(100), 100)] {
        let st = WebSettings::from_params(&json!({"format": "gif", "lossy": given}), "test").unwrap();
        assert_eq!(st.lossy, kept, "lossy {given}");
        assert_eq!(WebSettings::from_params(&st.to_params(), "test").unwrap(), st, "to_params keeps lossy {given}");
    }
}

#[test]
fn lossy_makes_a_photo_like_gif_smaller_and_the_preview_shows_the_file() {
    let px = photo();
    let base = json!({"format": "gif", "colors": 128, "dither": "diffusion", "matte": "none"});
    let lossless = encode(&px, base.clone());
    let mut p = base.clone();
    p["lossy"] = json!(0);
    assert_eq!(encode(&px, p).bytes, lossless.bytes, "Lossy 0 writes the lossless GIF byte for byte");

    let mut p = base;
    p["lossy"] = json!(60);
    let lossy = encode(&px, p);
    assert!(lossy.bytes.len() < lossless.bytes.len(), "Lossy 60 gives {} bytes, lossless {}", lossy.bytes.len(), lossless.bytes.len());
    assert_ne!(lossy.preview, lossless.preview, "the preview follows Lossy");
    let decoded = photocraft_codecs::decode(&lossy.bytes).unwrap().convert(photocraft_codecs::ChannelLayout::Rgba, photocraft_codecs::SampleType::U8);
    assert_eq!(decoded.data(), lossy.preview.as_slice(), "the preview shows the pixels the file holds");
}

#[test]
fn lossy_leaves_png8_and_transparency_alone() {
    let px = photo();
    let png8 = json!({"format": "png8", "colors": 128, "dither": "diffusion", "matte": "none"});
    let mut lossy = png8.clone();
    lossy["lossy"] = json!(100);
    assert_eq!(encode(&px, lossy).bytes, encode(&px, png8).bytes, "PNG-8 has no Lossy");

    // A transparent stripe across every row stays transparent and keeps its neighbours from joining across it.
    let mut px = px;
    for (at, pixel) in px.iter_mut().enumerate() {
        if (40..48).contains(&(at % 96)) {
            pixel[3] = 0.0;
        }
    }
    let gif = encode(&px, json!({"format": "gif", "colors": 64, "dither": "none", "matte": "none", "lossy": 100}));
    let t = gif.transparent_index.expect("a transparent index") as u8;
    for (at, index) in gif.indices.iter().enumerate() {
        assert_eq!((40..48).contains(&(at % 96)), *index == t, "pixel {at}");
    }
}

/// A run ends at a transparent pixel: the near red after it keeps its own index, though the same red right after the
/// first one joins it.
#[test]
fn lossy_does_not_join_pixels_across_transparency() {
    let px = vec![[1.0, 0.0, 0.0, 1.0], [0.96, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0, 0.0], [0.96, 0.0, 0.0, 1.0]];
    let run = |lossy: u8| {
        let p = json!({"format": "gif", "colorTable": ["#ff0000", "#f50000", "#00ff00"], "dither": "none", "matte": "none", "lossy": lossy});
        let st = WebSettings::from_params(&p, "test").unwrap();
        optimize(&px, 4, Rect::new(0, 0, 4, 1), &st, None, None, None, 72.0, true).unwrap()
    };
    let (plain, lossy) = (run(0), run(60));
    assert_ne!(plain.indices[0], plain.indices[1], "the two reds have their own indices");
    assert_eq!(plain.indices[1], plain.indices[3], "the same red on both sides of the transparent pixel");
    assert_eq!(lossy.indices[1], lossy.indices[0], "Lossy 60 joins the near red to the red before it");
    assert_eq!(lossy.indices[2], plain.indices[2], "the transparent pixel stays transparent");
    assert_eq!(lossy.indices[3], plain.indices[3], "the red after the transparent pixel does not join the run before it");
}

/// A colour-table edit only recolours: Lossy joins runs by the colours the encode chose, so the dialog's cached
/// indices and size still describe the file after a table colour is shifted.
#[test]
fn a_color_table_edit_does_not_change_which_pixels_lossy_joins() {
    // Two near reds, which Lossy 60 joins, then a far colour. The edit moves the second red far from the first.
    let px = vec![[1.0, 0.0, 0.0, 1.0], [0.96, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0], [0.96, 0.0, 0.0, 1.0]];
    let run = |p: Value| {
        let st = WebSettings::from_params(&p, "test").unwrap();
        optimize(&px, 4, Rect::new(0, 0, 4, 1), &st, None, None, None, 72.0, true).unwrap()
    };
    let table = json!({"format": "gif", "colorTable": ["#ff0000", "#f50000", "#00ff00"], "dither": "none", "matte": "none"});
    let mut p = table.clone();
    p["lossy"] = json!(60);
    let plain = run(p.clone());
    assert_ne!(plain.indices, run(table).indices, "Lossy 60 joins the near reds");
    p["colorTableEdits"] = json!({"1": "#0000ff"});
    let edited = run(p);
    assert_eq!(edited.indices, plain.indices, "the edit must not change which pixels Lossy joins");
    assert_eq!(edited.bytes.len(), plain.bytes.len(), "the size the dialog shows is the file's");
    let decoded = photocraft_codecs::decode(&edited.bytes).unwrap().convert(photocraft_codecs::ChannelLayout::Rgba, photocraft_codecs::SampleType::U8);
    assert_eq!(decoded.data(), edited.preview.as_slice(), "the preview shows the pixels the file holds");
    assert_eq!(edited.indices[3], 1, "the last pixel keeps the edited table entry");
    assert_eq!(&decoded.data()[12..16], &[0, 0, 255, 255], "the edited colour reaches the file");
}

/// The command takes `lossy` and the written file follows it.
#[test]
fn the_export_command_writes_a_smaller_gif_with_lossy() {
    let dir = tmp("gif-lossy");
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 96, "height": 64, "depth": 8, "name": "photo.psd"})).unwrap();
    let px = photo();
    s.edit("paint", |doc, active| {
        let fmt = doc.pixel_format();
        let mut l = Layer::raster("Photo", fmt);
        let surf = l.surface_mut().unwrap();
        for (at, pixel) in px.iter().enumerate() {
            let (x, y) = ((at % 96) as i32, (at / 96) as i32);
            surf.fill_rect(Rect::new(x, y, x + 1, y + 1), &photocraft_raster::from_rgba(&fmt, *pixel));
        }
        let id = doc.insert_above(None, l);
        *active = Some(id);
        Ok(())
    })
    .unwrap();
    let mut sizes = Vec::new();
    for lossy in [0, 80] {
        let path = format!("{dir}/{lossy}.gif");
        s.execute("file.export.saveForWebLegacy", json!({"format": "gif", "colors": 128, "lossy": lossy, "path": path})).unwrap();
        assert_eq!(decode(&path).dimensions(), (96, 64));
        sizes.push(std::fs::metadata(&path).unwrap().len());
    }
    assert!(sizes[1] < sizes[0], "Lossy 80 writes {} bytes, Lossy 0 {}", sizes[1], sizes[0]);
}
