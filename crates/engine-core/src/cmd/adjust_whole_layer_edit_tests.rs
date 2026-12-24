//! The adjustments that work on a whole layer at once (Match Color, Shadows/Highlights, Replace
//! Color) read and write it on every core, with the bytes of one pass and nothing kept of a refusal.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::{Surface, to_rgba};
use serde_json::json;

use super::process_surface;

/// The edit as one pass over the whole region.
fn in_one_pass(surf: &mut Surface, selection: Option<&Surface>, f: &mut dyn FnMut(&mut Vec<[f32; 4]>, Rect)) {
    let (r, fmt) = (surf.content_bounds(), surf.format());
    let orig: Vec<[f32; 4]> = surf.read_region(r).chunks_exact(fmt.channels()).map(|q| to_rgba(&fmt, q)).collect();
    let mut px = orig.clone();
    f(&mut px, r);
    surf.write_region(r, &crate::pixels::mix_through_selection(&fmt, r, &orig, &px, selection));
}

/// Content off the tile grid, over several tiles, with a gap no tile covers.
fn layer(fmt: PixelFormat) -> Surface {
    let mut s = Surface::new(fmt);
    for r in [Rect::new(-37, -300, 290, 41), Rect::new(1100, 500, 1207, 533)] {
        let n = fmt.channels();
        let data: Vec<f32> = (0..r.width() as usize * r.height() as usize * n).map(|i| ((i * 7919) % 1009) as f32 / 1008.0).collect();
        s.write_region(r, &data);
    }
    s
}

#[test]
fn every_format_gets_the_bytes_of_one_pass() {
    let mut selection = Surface::new(PixelFormat::GRAY8);
    let area = Rect::new(-10, -200, 1150, 520);
    let cover: Vec<f32> = (0..area.width() as usize * area.height() as usize).map(|i| (i % 256) as f32 / 255.0).collect();
    selection.write_region(area, &cover);
    // Uses the position and the whole buffer, as Shadows/Highlights and the statistics do.
    let mut edit = |px: &mut Vec<[f32; 4]>, r: Rect| {
        assert_eq!(px.len(), r.width() as usize * r.height() as usize);
        let first = px[0];
        for (i, q) in px.iter_mut().enumerate() {
            *q = [q[1] * 1.3 - 0.1, first[0], q[0] + (i % 13) as f32 / 40.0, q[3]];
        }
    };
    for mode in [ColorMode::Rgb, ColorMode::Grayscale, ColorMode::Cmyk, ColorMode::Lab] {
        for sample in [SampleType::U8, SampleType::U16, SampleType::F32] {
            for alpha in [true, false] {
                for sel in [None, Some(&selection)] {
                    let fmt = PixelFormat { mode, sample, alpha };
                    let (mut got, mut want) = (layer(fmt), layer(fmt));
                    process_surface(&mut got, sel, &mut edit).unwrap();
                    in_one_pass(&mut want, sel, &mut edit);
                    let r = want.tile_bounds();
                    assert_eq!(got.tile_bounds(), r, "{fmt:?}");
                    assert_eq!(got.tile_count(), want.tile_count(), "{fmt:?}");
                    assert!(got.to_interleaved(r) == want.to_interleaved(r), "{fmt:?}, selection {}", sel.is_some());
                }
            }
        }
    }
}

#[test]
fn a_refused_match_color_leaves_the_document_and_history_alone() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 600, "height": 300, "background": "white"})).unwrap();
    s.execute("select.rect", json!({"x": 20, "y": 30, "width": 300, "height": 200})).unwrap();
    s.edit("Paint", |doc, _| {
        doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(10, 10, 400, 280), &[0.75, 0.25, 0.125, 1.0]);
        Ok(())
    })
    .unwrap();
    let before = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.entries().len();
    // The source's render, then the pixels, the list of tiles, and the tiles.
    for skip in 0..4 {
        crate::allocation::fail_after_for_test(skip);
        let error = s.execute("image.adjustments.matchColor", json!({"source": 0, "neutralize": true})).unwrap_err().to_string();
        assert!(error.contains("not enough memory"), "{skip}: {error}");
        assert!(s.active().unwrap().doc == before, "{skip}");
        assert_eq!(s.active().unwrap().history.entries().len(), steps, "{skip}");
    }
    s.execute("image.adjustments.matchColor", json!({"neutralize": true})).unwrap();
    assert!(s.active().unwrap().doc != before);
}

#[test]
fn an_edit_that_loses_pixels_is_refused_and_writes_nothing() {
    let mut s = layer(PixelFormat::RGBA8);
    let before = s.to_interleaved(s.tile_bounds());
    let error = process_surface(&mut s, None, &mut |px, _| px.truncate(9)).unwrap_err().to_string();
    assert!(error.contains("changed the number of pixels"), "{error}");
    assert!(s.to_interleaved(s.tile_bounds()) == before);
}
