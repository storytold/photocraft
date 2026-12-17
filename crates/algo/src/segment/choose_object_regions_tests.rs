//! The Adjustment Brush's "Choose an object" regions ([`choose_object_at`]): an object inside
//! another is part of it, a textured area is one object, and a flat image is one object covering
//! the whole canvas. Object Selection's own finder ([`object_at`]) is left as it is, so where
//! these rules do not apply the two give the same region.
//!
//! The scene is our own, drawn in code after the shapes the issue lists: an 800 Ã— 600 light grey
//! canvas with a dark blue disc holding a yellow square, an orange square with a red one over its
//! lower right corner, and a strip of mono Gaussian noise along the bottom.

use photocraft_geom::Rect;

use crate::segment::grabcut::{OBJECT_AT_WORK_PX, choose_object_at, object_at};
use crate::segment::{ImageSampler, Region, RgbImage, Rng};

const W: usize = 800;
const H: usize = 600;
const LIGHT_GREY: [f32; 3] = [220.0 / 255.0, 220.0 / 255.0, 215.0 / 255.0];
const BLUE: [f32; 3] = [0.12, 0.16, 0.47];
const YELLOW: [f32; 3] = [0.94, 0.82, 0.12];
const ORANGE: [f32; 3] = [1.0, 0.647, 0.0];
const RED: [f32; 3] = [1.0, 0.0, 0.0];
/// The disc: centre and radius, inside the box 130..370 Ã— 180..420.
const DISC: (f32, f32, f32) = (250.0, 300.0, 120.0);
/// Where the noise strip starts.
const STRIP_TOP: usize = 480;

fn canvas() -> Rect {
    Rect::new(0, 0, W as i32, H as i32)
}

fn inside(x: usize, y: usize, x0: usize, y0: usize, x1: usize, y1: usize) -> bool {
    (x0..x1).contains(&x) && (y0..y1).contains(&y)
}

/// The scene, in colour.
fn scene() -> RgbImage {
    let mut rng = Rng::new(20044);
    RgbImage::from_fn(W, H, |x, y| {
        let (dx, dy) = (x as f32 + 0.5 - DISC.0, y as f32 + 0.5 - DISC.1);
        if y >= STRIP_TOP {
            // Mono noise: one offset for all three channels.
            let n = rng.normal() * 0.16;
            LIGHT_GREY.map(|c| (c + n).clamp(0.0, 1.0))
        } else if inside(x, y, 220, 260, 300, 340) {
            YELLOW
        } else if dx * dx + dy * dy <= DISC.2 * DISC.2 {
            BLUE
        } else if inside(x, y, 650, 350, 750, 450) {
            RED
        } else if inside(x, y, 500, 200, 700, 400) {
            ORANGE
        } else {
            LIGHT_GREY
        }
    })
}

/// The scene in grey (R = G = B), each colour at its Rec.601 luma. The app's Grayscale mode
/// converts through its grey profile and gives other greys (the app fixture in ui-egui covers
/// those); what matters here is that the squares are flat greys of low contrast to each other.
fn grey_scene() -> RgbImage {
    let mut img = scene();
    for p in &mut img.px {
        let l = 0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2];
        *p = [l; 3];
    }
    img
}

fn choose(img: &RgbImage, x: f32, y: f32) -> Option<Region> {
    choose_object_at(&ImageSampler { img, origin: (0, 0) }, canvas(), x, y, OBJECT_AT_WORK_PX)
}

fn plain(img: &RgbImage, x: f32, y: f32) -> Option<Region> {
    object_at(&ImageSampler { img, origin: (0, 0) }, canvas(), x, y, OBJECT_AT_WORK_PX)
}

fn on(r: &Region, x: i32, y: i32) -> bool {
    r.at(x, y) >= 0.5
}

/// Each side of `got` within `px` of `want`'s.
fn near(got: Rect, want: Rect, px: i32) -> bool {
    [(got.x0, want.x0), (got.y0, want.y0), (got.x1, want.x1), (got.y1, want.y1)].iter().all(|(a, b)| (a - b).abs() <= px)
}

fn assert_whole_disc(r: &Region, what: &str) {
    assert!(near(r.bbox, Rect::new(130, 180, 370, 420), 4), "{what}: the disc's box, got {:?}", r.bbox);
    for (x, y) in [(260, 300), (225, 265), (295, 335), (160, 300), (250, 190), (250, 410), (360, 300)] {
        assert!(on(r, x, y), "{what}: ({x}, {y}) of the disc or its square is part of the object");
    }
    for (x, y) in [(50, 50), (135, 185), (450, 300), (250, 440)] {
        assert!(!on(r, x, y), "{what}: ({x}, {y}) outside the disc is not");
    }
}

#[test]
fn the_plain_finder_leaves_the_square_out_of_the_disc() {
    // What Object Selection gives and keeps giving: the square alone, and the disc with a hole.
    let img = scene();
    let square = plain(&img, 260.0, 300.0).expect("the square");
    assert!(!on(&square, 160, 300), "the square alone");
    let ring = plain(&img, 160.0, 300.0).expect("the ring");
    assert!(!on(&ring, 260, 300), "the ring with a hole where the square is");
}

#[test]
fn a_click_on_the_inner_square_or_the_ring_gives_the_whole_disc() {
    let img = scene();
    let square = choose(&img, 260.5, 300.5).expect("an object at the square");
    assert_whole_disc(&square, "the square");
    let ring = choose(&img, 160.5, 300.5).expect("an object at the ring");
    assert_whole_disc(&ring, "the ring");
}

#[test]
fn overlapping_squares_keep_the_plain_finders_regions() {
    let img = scene();
    let red = choose(&img, 720.5, 430.5).expect("the red square");
    assert!(on(&red, 660, 360) && on(&red, 740, 440), "the red square, its covered corner included");
    assert!(!on(&red, 550, 250) && !on(&red, 690, 250), "and not the orange one");
    let orange = choose(&img, 550.5, 250.5).expect("the orange square");
    assert!(on(&orange, 510, 390) && on(&orange, 690, 210), "the orange square's visible part");
    assert!(!on(&orange, 680, 380) && !on(&orange, 720, 430), "without the red square over it");
    // Neither is nested, so nothing changes from Object Selection's region.
    for (x, y, what) in [(720.5, 430.5, "red"), (550.5, 250.5, "orange")] {
        let p = plain(&img, x, y).expect("the plain finder finds it too");
        let c = choose(&img, x, y).expect("found");
        assert_eq!((c.bbox, &c.mask), (p.bbox, &p.mask), "{what}: the same region as Object Selection's");
    }
}

#[test]
fn a_click_on_the_noise_strip_gives_the_whole_strip() {
    let img = scene();
    assert!(plain(&img, 400.5, 540.5).is_none(), "the plain finder finds nothing on the texture");
    let strip = choose(&img, 400.5, 540.5).expect("the textured strip");
    assert!(near(strip.bbox, Rect::new(0, STRIP_TOP as i32, W as i32, H as i32), 16), "the strip's box, got {:?}", strip.bbox);
    for (x, y) in [(400, 540), (10, 500), (790, 590), (400, 490)] {
        assert!(on(&strip, x, y), "({x}, {y}) on the strip is part of it");
    }
    assert!(!on(&strip, 400, 440) && !on(&strip, 50, 50), "the smooth grey above it is not");
}

#[test]
fn a_flat_image_is_one_object_covering_the_canvas() {
    for colour in [[0.71f32; 3], LIGHT_GREY, [0.0; 3], [1.0; 3]] {
        let img = RgbImage::from_fn(W, H, |_, _| colour);
        assert!(plain(&img, 400.5, 300.5).is_none(), "the plain finder finds nothing on {colour:?}");
        let r = choose(&img, 400.5, 300.5).expect("the whole canvas");
        assert_eq!(r.bbox, canvas());
        assert!(r.mask.len() == W * H && r.mask.iter().all(|m| *m == 255), "every pixel fully covered on {colour:?}");
    }
}

#[test]
fn smooth_backdrop_and_points_off_the_canvas_find_nothing() {
    let img = scene();
    assert!(choose(&img, 50.5, 50.5).is_none(), "plain light grey");
    assert!(choose(&img, 450.5, 150.5).is_none(), "plain light grey between the shapes");
    assert!(choose(&img, -5.0, 50.0).is_none() && choose(&img, 50.0, 700.0).is_none(), "off the canvas");
    assert!(choose(&img, f32::NAN, 50.0).is_none());
}

#[test]
fn plain_backdrop_near_the_noise_strip_finds_nothing() {
    // A fine window that reaches the strip must not return the backdrop cut off at its edges.
    for img in [scene(), grey_scene()] {
        for (x, y) in [(362.5, 362.5), (112.5, 362.5), (450.5, 380.5), (50.5, 440.5), (600.5, 460.5), (450.5, 150.5)] {
            assert!(plain(&img, x, y).is_none(), "the plain finder finds nothing at ({x}, {y})");
            let got = choose(&img, x, y);
            assert!(got.is_none(), "({x}, {y}) is plain backdrop, got a box {:?}", got.map(|r| r.bbox));
        }
    }
}

#[test]
fn a_grey_scene_gives_the_same_objects() {
    let img = grey_scene();
    let disc = choose(&img, 260.5, 300.5).expect("the disc");
    assert_whole_disc(&disc, "the grey square");
    let strip = choose(&img, 400.5, 540.5).expect("the strip");
    assert!(near(strip.bbox, Rect::new(0, STRIP_TOP as i32, W as i32, H as i32), 16), "the strip's box, got {:?}", strip.bbox);
    // The orange square is only a little darker than the backdrop: the plain finder's smoothed
    // growth runs out over it, "Choose an object" still finds it.
    assert!(plain(&img, 550.5, 250.5).is_none(), "Object Selection's finder misses the grey orange square");
    let red = choose(&img, 720.5, 430.5).expect("the grey red square");
    assert!(near(red.bbox, Rect::new(650, 350, 750, 450), 4), "the red square's box, got {:?}", red.bbox);
    assert!(!on(&red, 550, 250), "the red square alone");
    let orange = choose(&img, 550.5, 250.5).expect("the grey orange square");
    assert!(near(orange.bbox, Rect::new(500, 200, 700, 400), 4), "the orange square's box, got {:?}", orange.bbox);
    assert!(on(&orange, 510, 390) && on(&orange, 690, 210) && !on(&orange, 680, 380), "its visible part, without the red square");
}

#[test]
fn a_gradient_inside_a_low_contrast_edge_finds_nothing() {
    // Not measured, so as before: the fine pass stops at the square's faint edge, but what it
    // finds is a ramp, not one flat colour, so it is not taken.
    let img = RgbImage::from_fn(W, H, |x, y| if inside(x, y, 300, 200, 500, 400) { [0.55 + 0.1 * (x - 300) as f32 / 200.0; 3] } else { [0.82; 3] });
    assert!(plain(&img, 400.5, 300.5).is_none(), "the plain finder runs out over the faint edge");
    assert!(choose(&img, 400.5, 300.5).is_none(), "and Choose an object keeps that");
}

fn gradient_scene() -> RgbImage {
    RgbImage::from_fn(W, H, |x, _| [0.1 + 0.8 * x as f32 / W as f32, 0.4, 0.5])
}

#[test]
fn a_gradient_still_finds_nothing() {
    // Not measured, so as before: a smooth ramp has no flat area for the fine pass to take.
    let img = gradient_scene();
    for (x, y) in [(400.5, 300.5), (100.5, 500.5)] {
        assert!(plain(&img, x, y).is_none(), "the plain finder finds nothing at ({x}, {y})");
        assert!(choose(&img, x, y).is_none(), "nor does Choose an object at ({x}, {y})");
    }
}

#[test]
fn a_transparent_hole_stays_open() {
    // A ring on its own layer, transparent inside, over an opaque backdrop: nothing shows in the
    // hole, so it is not part of the object (a click there finds nothing).
    let img = RgbImage::from_fn(W, H, |_, _| LIGHT_GREY);
    let smp = Holed { img: &img };
    let r = choose_object_at(&smp, canvas(), 300.5, 300.5, OBJECT_AT_WORK_PX).expect("the ring");
    assert!(on(&r, 300, 300) && !on(&r, 400, 300), "the transparent centre is left out");
    assert!(choose_object_at(&smp, canvas(), 400.5, 300.5, OBJECT_AT_WORK_PX).is_none(), "and a click in it finds nothing");
}

/// A blue ring (radius 60..140 around 400, 300) with a transparent centre, on `img` elsewhere.
struct Holed<'a> {
    img: &'a RgbImage,
}

impl crate::segment::Sampler for Holed<'_> {
    fn rgba(&self, r: Rect) -> Vec<[f32; 4]> {
        let mut out = Vec::with_capacity(r.width() as usize * r.height() as usize);
        for y in r.y0..r.y1 {
            for x in r.x0..r.x1 {
                let (dx, dy) = (x as f32 + 0.5 - 400.0, y as f32 + 0.5 - 300.0);
                let d2 = dx * dx + dy * dy;
                out.push(if d2 < 60.0 * 60.0 {
                    [0.0, 0.0, 0.0, 0.0]
                } else if d2 <= 140.0 * 140.0 {
                    [BLUE[0], BLUE[1], BLUE[2], 1.0]
                } else {
                    let p = self.img.px[y as usize * W + x as usize];
                    [p[0], p[1], p[2], 1.0]
                });
            }
        }
        out
    }
}

#[test]
fn one_speck_makes_an_image_not_flat() {
    // The working copy averages blocks of pixels, which hides a faint speck; it still counts.
    let img = RgbImage::from_fn(W, H, |x, y| if (x, y) == (601, 437) { LIGHT_GREY.map(|c| c - 0.15) } else { LIGHT_GREY });
    assert!(choose(&img, 100.5, 100.5).is_none_or(|r| r.bbox != canvas()), "not the whole canvas");
}

#[test]
fn a_hole_showing_the_backdrop_stays_open() {
    // Not measured, so as before: a ring around backdrop is a ring, not a disc.
    let img = RgbImage::from_fn(W, H, |x, y| {
        let (dx, dy) = (x as f32 + 0.5 - 400.0, y as f32 + 0.5 - 300.0);
        let d2 = dx * dx + dy * dy;
        if (60.0 * 60.0..=140.0 * 140.0).contains(&d2) { BLUE } else { LIGHT_GREY }
    });
    let r = choose(&img, 300.5, 300.5).expect("the ring");
    assert!(on(&r, 300, 300) && !on(&r, 400, 300), "the backdrop inside the ring is not part of it");
    let p = plain(&img, 300.5, 300.5).expect("the plain finder's ring");
    assert_eq!((r.bbox, &r.mask), (p.bbox, &p.mask), "the same region as Object Selection's");
}

// The first pass and the flat-image fallback use the same whole-canvas working copy.
// Finer searches must still sample their own windows.
#[test]
fn choose_reuses_the_whole_canvas_sample_without_skipping_finer_windows() {
    use crate::segment::Sampler;
    use std::sync::Mutex;

    struct Recording<'a> {
        image: ImageSampler<'a>,
        calls: Mutex<Vec<(Rect, usize)>>,
    }

    impl Sampler for Recording<'_> {
        fn rgba(&self, r: Rect) -> Vec<[f32; 4]> {
            self.image.rgba(r)
        }

        fn rgba_scaled(&self, r: Rect, step: usize) -> Vec<[f32; 4]> {
            self.calls.lock().unwrap().push((r, step));
            self.image.rgba_scaled(r, step)
        }
    }

    let img = gradient_scene();
    let canvas = canvas();
    let step = crate::segment::scale_for(canvas, OBJECT_AT_WORK_PX);
    let sampler = Recording { image: ImageSampler { img: &img, origin: (0, 0) }, calls: Mutex::new(Vec::new()) };
    assert!(choose_object_at(&sampler, canvas, 400.5, 300.5, OBJECT_AT_WORK_PX).is_none());
    let calls = sampler.calls.lock().unwrap();
    assert_eq!(calls.iter().filter(|(r, s)| *r == canvas && *s == step).count(), 1, "{calls:?}");
    assert!(calls.iter().any(|(r, s)| *r != canvas && *s < step), "{calls:?}");
}
