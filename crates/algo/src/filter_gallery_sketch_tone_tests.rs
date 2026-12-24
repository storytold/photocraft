//! Which gray value the Sketch filters of the Filter Gallery read from a color (#28778).

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

fn run_flat(filter: GalleryFilter, rgb: [f32; 3]) -> Vec<f32> {
    let b = Rect::new(0, 0, 32, 32);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    s.fill_rect(b, &[rgb[0], rgb[1], rgb[2], 1.0]);
    let fp = FilterParams::FilterGallery { effects: vec![GalleryEffect::new(filter)] };
    apply_tiled(&s, &fp, b, b, None, 256, Some(b)).read_region(b)
}

fn worst_difference(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max)
}

fn color_and_its_average(color: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let rgb = color.map(|v| v / 255.0);
    (rgb, [(rgb[0] + rgb[1] + rgb[2]) / 3.0; 3])
}

#[test]
fn sketch_filters_read_a_color_as_the_average_of_its_channels() {
    use GalleryFilter as G;
    let filters = [G::HalftonePattern, G::ConteCrayon, G::GraphicPen, G::NotePaper, G::Plaster, G::TornEdges, G::Reticulation, G::Stamp, G::ChalkCharcoal];
    for filter in filters {
        for color in [[200.0, 50.0, 50.0], [50.0, 200.0, 50.0], [50.0, 50.0, 200.0], [255.0, 128.0, 0.0]] {
            let (rgb, gray) = color_and_its_average(color);
            let worst = worst_difference(&run_flat(filter, rgb), &run_flat(filter, gray));
            assert!(worst < 1e-3, "{}: {color:?} differs from the gray of its average by {worst}", filter.key());
        }
    }
}

#[test]
fn the_other_toned_sketch_filters_still_read_weighted_luminance() {
    use GalleryFilter as G;
    let (blue, gray) = color_and_its_average([50.0, 50.0, 200.0]);
    for filter in [G::BasRelief, G::Charcoal, G::Chrome, G::Photocopy] {
        let worst = worst_difference(&run_flat(filter, blue), &run_flat(filter, gray));
        assert!(worst > 0.02, "{}: blue came out like the gray of its average ({worst})", filter.key());
    }
}
