//! Plaster lighting spans the image, starting at the selection (#28814).
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const B: Rect = Rect::new(0, 0, 160, 96);

fn gray() -> Surface {
    Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false))
}

fn draw(s: &Surface, e: &GalleryEffect, selection: Option<&Surface>, tile: i32) -> Vec<f32> {
    let f = FilterParams::FilterGallery { effects: vec![e.clone()] };
    let area = selection.map_or(B, Surface::content_bounds);
    let bounds = if f.sizes_by_canvas() { B } else { area };
    apply_tiled(s, &f, area, bounds, selection, tile, Some(B)).read_region(B)
}

#[test]
fn the_light_reverses_across_the_canvas_and_starts_again_at_a_selection() {
    let mut s = gray();
    let mut e = GalleryEffect::new(GalleryFilter::Plaster);
    e.set("imageBalance", 0.);
    let top = draw(&s, &e, None, 160);
    s.fill_rect(B, &[1.]);
    assert!(top == draw(&s, &e, None, 27));
    e.set_choice("light", "bottom");
    let bottom = draw(&s, &e, None, 160);
    e.set_choice("light", "left");
    let left = draw(&s, &e, None, 160);
    for y in 0..96 {
        for x in 0..160 {
            let i = y * 160 + x;
            assert!((top[i] - (1. - y as f32 / 95.)).abs() < 0.005);
            assert!((bottom[i] - y as f32 / 95.).abs() < 0.005);
            assert!((left[i] - (1. - x as f32 / 159.)).abs() < 0.005);
        }
    }
    let mut mask = gray();
    mask.fill_rect(Rect::new(32, 24, 128, 72), &[1.]);
    e.set_choice("light", "top");
    let selected = draw(&s, &e, Some(&mask), 17);
    for y in 0..96 {
        for x in 0..160 {
            let expected = if (32..128).contains(&x) && (24..72).contains(&y) { top[(y - 24) * 160 + x] } else { 1. };
            assert_eq!(selected[y * 160 + x], expected);
        }
    }
}

#[test]
fn shadow_is_solid_and_the_rim_changes_side_with_the_light() {
    let mut s = gray();
    s.fill_rect(Rect::new(0, 24, 160, 72), &[1.]);
    let mut e = GalleryEffect::new(GalleryFilter::Plaster);
    for (light, sign) in [("top", 1.), ("bottom", -1.)] {
        e.set_choice("light", light);
        let shape = draw(&s, &e, None, 160);
        assert!(shape == draw(&s, &e, None, 23));
        let mut paper = e.clone();
        paper.set("imageBalance", 0.);
        let ramp = draw(&s, &paper, None, 160);
        let rim = |y: usize| sign * (shape[y * 160 + 80] - ramp[y * 160 + 80]);
        assert_eq!(shape[8 * 160 + 80], 0.);
        assert_eq!(shape[48 * 160 + 80], ramp[48 * 160 + 80]);
        assert!((26..32).any(|y| rim(y) < -0.1) && (64..70).any(|y| rim(y) > 0.1), "{light}");
    }
}

#[test]
fn the_split_is_sharp_and_even_the_rims_stay_between_the_two_colours() {
    let mut s = Surface::new(PixelFormat::RGBA8);
    for x in 0..160 {
        let v = x as f32 / 159.;
        s.fill_rect(Rect::new(x, 0, x + 1, 96), &[v, v, v, 0.5]);
    }
    let input = s.read_region(B);
    let mut e = GalleryEffect::new(GalleryFilter::Plaster);
    e.foreground = [0.2, 0.8, 0.4, 1.];
    e.background = [0.8, 0.2, 0.4, 1.];
    let out = draw(&s, &e, None, 160);
    for (i, p) in out.as_chunks::<4>().0.iter().enumerate() {
        assert_eq!(p[3], input[i * 4 + 3]);
        assert!((0.2..=0.8).contains(&p[0]) && (p[0] + p[1] - 1.).abs() < 0.005 && (p[2] - 0.4).abs() < 0.005);
    }
    let row = &out.as_chunks::<4>().0[20 * 160..21 * 160];
    assert!(row[45][0] < 0.21 && row[76][0] > 0.6 && row[76] == row[140]);
    assert!(row.iter().filter(|p| p[0] > 0.21 && p[0] < 0.6).count() < 6);
    e.set("imageBalance", 50.);
    let high = draw(&s, &e, None, 160);
    let row = &high.as_chunks::<4>().0[20 * 160..21 * 160];
    assert!(row[140][0] < 0.21 && row[159][0] > 0.6);
    e.background = e.foreground;
    let flat = draw(&s, &e, None, 160);
    assert!(flat.as_chunks::<4>().0.iter().all(|p| p[..3] == e.foreground[..3]));
}

#[test]
fn the_ramp_keeps_its_slope_after_a_whole_image_effect() {
    let mut s = gray();
    s.fill_rect(B, &[0.5]);
    let mut mask = gray();
    let area = Rect::new(32, 24, 128, 72);
    mask.fill_rect(area, &[1.]);
    let mut e = GalleryEffect::new(GalleryFilter::Plaster);
    e.set("imageBalance", 0.);
    let expected = draw(&s, &e, Some(&mask), 160);
    let params = FilterParams::FilterGallery { effects: vec![GalleryEffect::new(GalleryFilter::Cutout), e] };
    let result = apply_tiled(&s, &params, area, B, Some(&mask), 19, Some(B));
    assert!(result.read_region(B) == expected);
}

#[test]
fn a_selection_past_the_canvas_keeps_its_own_edge_as_the_start() {
    let mut s = gray();
    s.fill_rect(B, &[1.]);
    let sel = Rect::new(-32, -24, 128, 72);
    let mut mask = gray();
    mask.fill_rect(sel, &[1.]);
    let mut e = GalleryEffect::new(GalleryFilter::Plaster);
    e.set("imageBalance", 0.);
    let f = FilterParams::FilterGallery { effects: vec![e] };
    assert_eq!(f.gallery_bounds(B, || Some(sel)), sel);
    assert_eq!(f.gallery_bounds(B, || Some(Rect::EMPTY)), B);
    assert_eq!(f.gallery_bounds(B, || None), B);
    let blur = FilterParams::FilterGallery { effects: vec![GalleryEffect::new(GalleryFilter::Cutout)] };
    let scanned = std::cell::Cell::new(false);
    assert_eq!(
        blur.gallery_bounds(B, || {
            scanned.set(true);
            Some(sel)
        }),
        B
    );
    assert!(!scanned.get(), "a stack without Plaster must not scan the selection");
    let out = apply_tiled(&s, &f, sel.intersect(&B), B, Some(&mask), 17, Some(B)).read_region(B);
    for y in 0..72 {
        for x in 0..128 {
            assert!((out[y * 160 + x] - (1. - (y as f32 + 24.) / 95.)).abs() < 0.005);
        }
    }
}

#[test]
fn a_cutout_stack_writes_and_admits_the_whole_selection() {
    let sel = Rect::new(-32, -24, 128, 72);
    let plaster = GalleryEffect::new(GalleryFilter::Plaster);
    let params = FilterParams::FilterGallery { effects: vec![GalleryEffect::new(GalleryFilter::Cutout), plaster.clone()] };
    assert_eq!(crate::output_area(&params, B, B, Some(sel)), sel);
    assert_eq!(crate::output_area(&params, B, B, None), B);
    let small = Rect::new(8, 8, 24, 24);
    let huge = Rect::new(0, 0, 20_000, 20_000);
    let read = params.gallery_bounds(huge, || Some(small));
    assert!(crate::working_bytes(&params, small, read, 4) < crate::working_bytes(&params, small, huge, 4));
    // Without Cutout the area stays the layer's content grown by the reach, clipped to the selection.
    let reach = crate::artistic_fx::reach(std::slice::from_ref(&plaster));
    let plain = FilterParams::FilterGallery { effects: vec![plaster] };
    assert_eq!(crate::output_area(&plain, B, B, Some(sel)), sel.intersect(&B.inflate(reach)));
}
