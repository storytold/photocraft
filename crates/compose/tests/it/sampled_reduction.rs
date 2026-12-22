//! A canvas texture read sampled instead of averaged (#9831): a zoomed-out picture of only black and white pixels
//! stays black and white, each texel one of the document's own pixels.
use photocraft_color::{ColorMode, SampleType};
use photocraft_compose::{render, render_reduced_by, render_sampled_by};
use photocraft_doc::{Document, Effect, Layer};
use photocraft_geom::{Rect, Size};

/// A `w`×`h` document of black and white one-pixel stripes, a fine binary texture as Threshold leaves it.
fn stripes(w: u32, h: u32, depth: SampleType) -> Document {
    let mut doc = Document::new("stripes", Size::new(w, h), ColorMode::Rgb, depth);
    let mut layer = Layer::raster("stripes", doc.pixel_format());
    let surface = layer.surface_mut().unwrap();
    surface.fill_rect(doc.bounds(), &[0.0, 0.0, 0.0, 1.0]);
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            if (x * 3 + y * 5) % 7 < 3 {
                surface.fill_rect(Rect::from_xywh(x, y, 1, 1), &[1.0, 1.0, 1.0, 1.0]);
            }
        }
    }
    doc.layers.push(layer);
    doc
}

#[test]
fn sampled_texels_are_the_documents_own_pixels() {
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        let doc = stripes(41, 37, depth);
        let full = render(&doc, doc.bounds());
        let at = |x: i32, y: i32| full.px[(y * 41 + x) as usize];
        // Whole-document and region reads, regions starting off the factor grid as a detail region may.
        for (region, factor) in [(doc.bounds(), 2), (doc.bounds(), 6), (Rect::new(3, 5, 40, 30), 4), (Rect::new(1, 2, 9, 3), 3)] {
            let sampled = render_sampled_by(&doc, region, factor);
            let k = factor as i32;
            let (w, h) = ((region.width() as i32 + k - 1) / k, (region.height() as i32 + k - 1) / k);
            assert_eq!((sampled.rect.width() as i32, sampled.rect.height() as i32), (w, h), "{depth:?} {region:?} by {factor}");
            assert_eq!(sampled.rect, render_reduced_by(&doc, region, factor).rect, "the same cells as the averaged read");
            for ty in 0..h {
                for tx in 0..w {
                    let want = at(region.x0 + tx * k, region.y0 + ty * k);
                    assert_eq!(sampled.px[(ty * w + tx) as usize], want, "{depth:?} {region:?} by {factor}: texel ({tx}, {ty})");
                }
            }
        }
        // The averaged read of the same texture shows grey; the sampled one never does.
        let grey = |b: &photocraft_compose::Buffer| b.px.iter().any(|p| p[0] > 0.01 && p[0] < 0.99);
        assert!(grey(&render_reduced_by(&doc, doc.bounds(), 6)), "{depth:?}: averaging mixes the stripes");
        assert!(!grey(&render_sampled_by(&doc, doc.bounds(), 6)), "{depth:?}: sampling keeps black and white");
    }
}

/// A layer effect reaches past the rows the read samples: each sampled texel is still the full composite's pixel, as
/// the area is composited in whole bands with the effect maps built for the band, not per sampled row.
#[test]
fn sampled_texels_keep_layer_effects() {
    let mut doc = stripes(300, 260, SampleType::U8);
    let mut square = Layer::raster("square", doc.pixel_format());
    square.surface_mut().unwrap().fill_rect(Rect::new(60, 50, 200, 180), &[0.2, 0.4, 0.9, 1.0]);
    square.effects.items.push(Effect::default_drop_shadow());
    doc.layers.push(square);
    let full = render(&doc, doc.bounds());
    for (region, factor) in [(doc.bounds(), 1), (doc.bounds(), 5), (Rect::new(7, 11, 290, 251), 3), (Rect::new(150, 170, 260, 230), 16)] {
        let sampled = render_sampled_by(&doc, region, factor);
        let k = factor as i32;
        let w = sampled.rect.width() as i32;
        for ty in 0..sampled.rect.height() as i32 {
            for tx in 0..w {
                let want = full.px[((region.y0 + ty * k) * 300 + region.x0 + tx * k) as usize];
                assert_eq!(sampled.px[(ty * w + tx) as usize], want, "{region:?} by {factor}: texel ({tx}, {ty})");
            }
        }
    }
}
