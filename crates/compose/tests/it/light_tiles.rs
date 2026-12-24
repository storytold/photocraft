//! A Light layer's Contrast, Highlights, Shadows and Whites read the whole image (#6543). Tiles,
//! bands and a render of part of the canvas must still give what one render of the whole canvas
//! gives, and a reduced preview the look of the full-size image.
use photocraft_color::{ColorMode, SampleType};
use photocraft_compose::{Buffer, forget_haze, render, render_bands, render_reduced, render_tiled};
use photocraft_doc::{Adjustment, Document, Layer, LayerContent, LayerMask};
use photocraft_geom::{Rect, Size};

const ALL_SIX: Adjustment = Adjustment::Light { exposure: 0.4, contrast: 40.0, highlights: -60.0, shadows: 70.0, whites: 30.0, blacks: -40.0 };

/// Squares of 60 px, darker on the left half and lighter on the right one, under `adj`.
fn halves(depth: SampleType, adj: Option<Adjustment>) -> Document {
    let mut doc = Document::new("light", Size::new(600, 420), ColorMode::Rgb, depth);
    let mut layer = Layer::raster("photo", doc.pixel_format());
    let surface = layer.surface_mut().unwrap();
    for y in 0..7 {
        for x in 0..10 {
            let base = if x < 5 { 0.12 } else { 0.7 };
            let v = base + 0.04 * ((x + 2 * y) % 5) as f32;
            surface.fill_rect(Rect::from_xywh(x * 60, y * 60, 60, 60), &[v, v * 0.95, v * 0.85, 1.0]);
        }
    }
    doc.layers.push(layer);
    if let Some(adj) = adj {
        doc.layers.push(Layer::new("Light 1", LayerContent::Adjustment(adj)));
    }
    doc
}

fn max_diff(a: &Buffer, b: &Buffer) -> f32 {
    assert_eq!(a.rect, b.rect);
    a.px.iter().zip(&b.px).flat_map(|(p, q)| p.iter().zip(q).map(|(x, y)| (x - y).abs())).fold(0.0, f32::max)
}

/// The pixels of `whole` inside `r`.
fn part(whole: &Buffer, r: Rect) -> Buffer {
    let mut out = Buffer::transparent(r);
    let w = r.width() as i32;
    for y in r.y0..r.y1 {
        for x in r.x0..r.x1 {
            out.px[((y - r.y0) * w + x - r.x0) as usize] = whole.get(x, y);
        }
    }
    out
}

/// `doc` rendered in bands of one tile row each.
fn banded(doc: &Document) -> Buffer {
    let bounds = doc.bounds();
    let mut out = Buffer::transparent(bounds);
    render_bands(doc, bounds, 256, |band| -> Result<(), ()> {
        for y in band.rect.y0..band.rect.y1 {
            for x in band.rect.x0..band.rect.x1 {
                out.px[(y * bounds.width() as i32 + x) as usize] = band.get(x, y);
            }
        }
        Ok(())
    })
    .unwrap();
    out
}

#[test]
fn tiles_bands_and_parts_agree_with_the_whole_canvas() {
    for depth in [SampleType::U8, SampleType::U16] {
        let doc = halves(depth, Some(ALL_SIX));
        let whole = render_tiled(&doc, doc.bounds(), 1024);
        // Each render finds the image's tones anew.
        forget_haze(doc.id);
        assert_eq!(max_diff(&render_tiled(&doc, doc.bounds(), 100), &whole), 0.0, "{depth:?}: 100 px tiles");
        forget_haze(doc.id);
        assert_eq!(max_diff(&banded(&doc), &whole), 0.0, "{depth:?}: bands");
        for r in [Rect::new(230, 190, 290, 300), Rect::new(0, 0, 60, 60), Rect::new(500, 300, 600, 420)] {
            forget_haze(doc.id);
            assert_eq!(max_diff(&render(&doc, r), &part(&whole, r)), 0.0, "{depth:?}: only {r:?}");
        }
    }
}

/// Each slider changes the picture, and all at 0 leave it alone.
#[test]
fn each_setting_changes_the_composite() {
    let light = |v: [f32; 6]| Adjustment::Light { exposure: v[0], contrast: v[1], highlights: v[2], shadows: v[3], whites: v[4], blacks: v[5] };
    for depth in [SampleType::U8, SampleType::U16] {
        let bounds = Rect::new(0, 0, 600, 420);
        let plain = render(&halves(depth, None), bounds);
        assert!(max_diff(&render(&halves(depth, Some(light([0.0; 6]))), bounds), &plain) <= 1e-4, "{depth:?}: all at 0");
        for i in 0..6 {
            for sign in [1.0, -1.0] {
                let mut v = [0.0; 6];
                v[i] = sign * if i == 0 { 1.0 } else { 80.0 };
                assert!(max_diff(&render(&halves(depth, Some(light(v))), bounds), &plain) > 0.01, "{depth:?}: {v:?} changed nothing");
            }
        }
    }
}

/// The tones come from what lies beneath the layer in the whole canvas, also when the part drawn
/// is far from what sets them and when the layer's mask hides it over most of the canvas.
#[test]
fn a_masked_layer_reads_the_whole_image() {
    let mut doc = halves(SampleType::U8, Some(ALL_SIX));
    let mut mask = LayerMask::hide_all();
    let shown = Rect::new(20, 20, 200, 200);
    mask.surface.fill_rect(shown, &[1.0]);
    doc.layers[1].mask = Some(mask);
    let masked = render_tiled(&doc, doc.bounds(), 1024);
    let open = render(&halves(SampleType::U8, Some(ALL_SIX)), doc.bounds());
    assert_eq!(max_diff(&part(&masked, shown), &part(&open, shown)), 0.0, "where the mask shows it, the layer is the unmasked one");
    forget_haze(doc.id);
    assert_eq!(max_diff(&render(&doc, shown), &part(&masked, shown)), 0.0, "drawn on its own");

    // Another picture on the far side is other tones here.
    let mut other = doc.clone();
    other.layers[0].surface_mut().unwrap().fill_rect(Rect::new(300, 0, 600, 420), &[0.05, 0.05, 0.05, 1.0]);
    assert!(max_diff(&render(&other, shown), &part(&masked, shown)) > 0.005);
}

/// A Light layer above another one reads what the lower one gives.
#[test]
fn stacked_layers_agree_in_tiles() {
    let mut doc = halves(SampleType::U8, Some(ALL_SIX));
    let second = Adjustment::Light { exposure: 0.0, contrast: -50.0, highlights: 40.0, shadows: -30.0, whites: 0.0, blacks: 20.0 };
    doc.layers.push(Layer::new("Light 2", LayerContent::Adjustment(second)));
    let whole = render_tiled(&doc, doc.bounds(), 1024);
    forget_haze(doc.id);
    assert_eq!(max_diff(&render_tiled(&doc, doc.bounds(), 128), &whole), 0.0);
}

/// A reduced preview shows the full-size image's look: the middle of every square is as bright.
#[test]
fn a_reduced_render_looks_like_the_full_one() {
    let doc = halves(SampleType::U8, Some(ALL_SIX));
    let full = render(&doc, doc.bounds());
    forget_haze(doc.id);
    let small = render_reduced(&doc, 150, 105);
    for y in 0..7 {
        for x in 0..10 {
            let (a, b) = (full.get(x * 60 + 30, y * 60 + 30), small.get(x * 15 + 7, y * 15 + 7));
            assert!((0..3).all(|c| (a[c] - b[c]).abs() < 0.02), "square {x},{y}: {a:?} full size, {b:?} reduced");
        }
    }
}
