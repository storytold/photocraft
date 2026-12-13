//! #12956: measured below-100% Smudge transport, using synthetic native RGB pixels.

use crate::retouch::{Smudge, apply_dab_stroke};
use crate::{BrushSettings, Stroke, StrokePoint};
use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::Surface;

fn fixture() -> Surface {
    let mut surface = Surface::new(PixelFormat::RGBA8);
    surface.fill_rect(Rect::new(0, 0, 800, 600), &[1.0; 4]);
    surface.fill_rect(Rect::new(0, 0, 400, 450), &[0.0, 0.0, 0.0, 1.0]);
    surface.fill_rect(Rect::new(0, 450, 400, 600), &[200.0 / 255.0, 40.0 / 255.0, 40.0 / 255.0, 1.0]);
    surface.fill_rect(Rect::new(400, 450, 800, 600), &[40.0 / 255.0, 40.0 / 255.0, 200.0 / 255.0, 1.0]);
    surface
}

fn stroke(x: f64, y: f64) -> Stroke {
    Stroke {
        brush: BrushSettings { size: 20.0, hardness: 1.0, spacing: 0.25, pressure_size: false, ..Default::default() },
        points: (0..=20).map(|i| StrokePoint::without_pressure(x + f64::from(i * 5), y)).collect(),
    }
}

fn paint(surface: &mut Surface, stroke: &Stroke, strength: f32, finger: Option<Vec<f32>>) {
    let mut smudge =
        Smudge::new(strength, finger, stroke.brush.size).with_alpha(Some(3)).with_stroke_decay(Some(Rect::new(0, 0, 800, 600)), stroke.brush.hardness == 1.0);
    apply_dab_stroke(surface, stroke, None, false, 0, |work, footprint| smudge.dab(work, footprint)).unwrap();
}

fn channel(surface: &Surface, x: i32, y: i32, channel: usize) -> i32 {
    (surface.pixel(x, y)[channel] * 255.0).round() as i32
}

fn close(got: i32, wanted: i32, tolerance: i32, sample: impl std::fmt::Debug) {
    assert!((got - wanted).abs() <= tolerance, "{sample:?}: {got}, expected {wanted} +/- {tolerance}");
}

#[test]
fn hard_tip_strengths_match_the_measured_decay_distances() {
    let mut half = fixture();
    paint(&mut half, &stroke(350.0, 300.0), 0.5, None);
    let mut quarter = fixture();
    paint(&mut quarter, &stroke(350.0, 300.0), 0.25, None);
    let mut one = fixture();
    paint(&mut one, &stroke(350.0, 300.0), 0.01, None);
    eprintln!("S50 row300 x400..440 {:?}", (400..=440).map(|x| channel(&half, x, 300, 0)).collect::<Vec<_>>());
    eprintln!("S50 row292 x400..440 {:?}", (400..=440).map(|x| channel(&half, x, 292, 0)).collect::<Vec<_>>());
    eprintln!("S25 row300 x399..412 {:?}", (399..=412).map(|x| channel(&quarter, x, 300, 0)).collect::<Vec<_>>());
    eprintln!("S1 row300 x399..406 {:?}", (399..=406).map(|x| channel(&one, x, 300, 0)).collect::<Vec<_>>());
    let mut soft = fixture();
    let mut soft_stroke = stroke(350.0, 300.0);
    soft_stroke.brush.size = 13.0;
    soft_stroke.brush.hardness = 0.0;
    paint(&mut soft, &soft_stroke, 0.5, None);
    eprintln!("13px soft S50 x399..415 {:?}", (399..=415).map(|x| channel(&soft, x, 300, 0)).collect::<Vec<_>>());
    for x in 350..=405 {
        assert!(channel(&half, x, 300, 0) <= 3, "S50 must still be black at {x}");
    }
    close(channel(&half, 419, 300, 0), 128, 10, "S50 x419");
    assert!(channel(&half, 434, 300, 0) >= 245, "S50 must have faded by x434");

    for x in 350..=399 {
        assert!(channel(&quarter, x, 300, 0) <= 3, "S25 must still be black at {x}");
    }
    close(channel(&quarter, 406, 300, 0), 128, 10, "S25 x406");

    for x in 403..500 {
        assert_eq!(channel(&one, x, 300, 0), 255, "S1 must not change x{x}");
    }
}

#[test]
fn half_strength_does_not_repeat_five_pixel_steps() {
    let mut surface = fixture();
    paint(&mut surface, &stroke(350.0, 300.0), 0.5, None);
    for x in 400..=440 {
        assert!(channel(&surface, x, 300, 0) + 3 >= channel(&surface, x - 1, 300, 0), "the row darkens at {x}");
    }
}

#[test]
fn coloured_pixels_mix_at_the_measured_distances() {
    let mut surface = fixture();
    paint(&mut surface, &stroke(350.0, 520.0), 0.5, None);
    eprintln!("colour x400,410,420,430,440,455 {:?}", [400, 410, 420, 430, 440, 455].map(|x| [0, 1, 2].map(|c| channel(&surface, x, 520, c))));
    for (x, expected) in [(400, [200, 40, 40]), (410, [191, 40, 48]), (420, [108, 40, 133]), (430, [49, 40, 191]), (440, [42, 40, 197]), (455, [41, 40, 200])] {
        for (c, expected) in expected.into_iter().enumerate() {
            close(channel(&surface, x, 520, c), expected, 6, (x, c));
        }
    }
}

#[test]
fn finger_painting_does_not_reinforce_its_initial_colour() {
    let mut surface = fixture();
    paint(&mut surface, &stroke(500.0, 300.0), 0.5, Some(vec![0.0, 160.0 / 255.0, 0.0, 1.0]));
    eprintln!("Finger x490,500,508,512,515,545 {:?}", [490, 500, 508, 512, 515, 545].map(|x| [0, 1, 2].map(|c| channel(&surface, x, 300, c))));
    for x in 490..=512 {
        for (c, expected) in [127, 207, 127].into_iter().enumerate() {
            close(channel(&surface, x, 300, c), expected, 4, (x, c));
        }
    }
    for x in 0..800 {
        let green = channel(&surface, x, 300, 1);
        assert!(green - channel(&surface, x, 300, 0) <= 84 && green - channel(&surface, x, 300, 2) <= 84, "the foreground intensified at {x}");
    }
}

#[test]
fn alpha_fades_without_a_long_weak_tail_or_dark_colour() {
    let mut surface = Surface::new(PixelFormat::RGBA8);
    surface.fill_rect(Rect::new(600, 100, 700, 200), &[1.0, 0.0, 0.0, 1.0]);
    paint(&mut surface, &stroke(650.0, 150.0), 0.5, None);
    eprintln!("alpha x702,706,710,714,718,722,726,730,735 {:?}", [702, 706, 710, 714, 718, 722, 726, 730, 735].map(|x| channel(&surface, x, 150, 3)));
    for (x, expected) in [(702, 254), (706, 252), (710, 239), (714, 200), (718, 138), (722, 77), (726, 44), (730, 17), (735, 3)] {
        close(channel(&surface, x, 150, 3), expected, 8, (x, "alpha"));
        if channel(&surface, x, 150, 3) > 0 {
            assert_eq!(channel(&surface, x, 150, 0), 255, "red remains red at {x}");
        }
    }
}

#[test]
fn full_strength_and_plain_click_keep_the_existing_results() {
    let mut surface = fixture();
    paint(&mut surface, &stroke(350.0, 300.0), 1.0, None);
    assert_eq!(channel(&surface, 450, 300, 0), 0, "full strength carries the start colour");
    let mut click = stroke(350.0, 300.0);
    click.points.truncate(1);
    let mut clicked = fixture();
    let before = clicked.read_region(Rect::new(330, 280, 380, 320));
    paint(&mut clicked, &click, 0.5, None);
    assert_eq!(clicked.read_region(Rect::new(330, 280, 380, 320)), before, "a plain click changes nothing");
    let mut finger = fixture();
    paint(&mut finger, &stroke(500.0, 300.0), 1.0, Some(vec![0.0, 160.0 / 255.0, 0.0, 1.0]));
    for x in 500..=600 {
        assert_eq!(finger.rgba(x, 300), [0.0, 160.0 / 255.0, 0.0, 1.0]);
    }
}

#[test]
fn large_jumps_and_edge_neighbourhoods_keep_the_old_dab_path() {
    use crate::retouch::{Region, footprint};
    for centers in [[(350.0, 300.0), (450.0, 300.0)], [(395.0, 2.0), (405.0, 2.0)]] {
        let bounds = Rect::new(0, 0, 800, 600);
        let original = fixture();
        let mut old = Region::read(&original, bounds);
        let mut new = old.clone();
        let mut legacy = Smudge::new(0.5, None, 20.0).with_alpha(Some(3));
        let mut transport = legacy.clone().with_stroke_decay(Some(bounds), false);
        for (index, (x, y)) in centers.into_iter().enumerate() {
            let fp = footprint(&crate::Dab::round(photocraft_geom::Point::new(x, y), 10.0, 1.0), index, 1.0);
            legacy.dab(&mut old, &fp);
            transport.dab(&mut new, &fp);
        }
        assert_eq!(old, new, "large jumps do not bridge unpainted gaps and edges keep their old pickup");
    }
}

#[test]
fn initial_hard_finger_loading_is_separate_from_transport_and_keeps_soft_and_full_strength() {
    for (hardness, strength) in [(1.0, 0.5), (0.0, 0.5), (1.0, 1.0), (0.0, 1.0)] {
        let mut stroke = stroke(500.0, 300.0);
        stroke.points.truncate(1);
        stroke.brush.hardness = hardness;
        if hardness == 0.0 {
            stroke.brush.size = 13.0;
        }
        let finger = Some(vec![0.0, 160.0 / 255.0, 0.0, 1.0]);
        let mut legacy = Smudge::new(strength, finger.clone(), stroke.brush.size).with_alpha(Some(3));
        let mut transport = legacy.clone().with_stroke_decay(Some(Rect::new(0, 0, 800, 600)), false);
        let mut old = fixture();
        let mut plain_transport = old.clone();
        let mut loaded = old.clone();
        apply_dab_stroke(&mut old, &stroke, None, false, 0, |w, fp| legacy.dab(w, fp)).unwrap();
        apply_dab_stroke(&mut plain_transport, &stroke, None, false, 0, |w, fp| transport.dab(w, fp)).unwrap();
        paint(&mut loaded, &stroke, strength, finger);
        let bounds = Rect::new(470, 280, 530, 320);
        assert_eq!(old.read_region(bounds), plain_transport.read_region(bounds), "transport alone retains the initial tip coverage");
        if hardness == 1.0 && strength == 0.5 {
            close(channel(&loaded, 490, 300, 0), 127, 4, "initial hard edge");
            assert!(channel(&old, 490, 300, 0) > 150, "the original shoulder is the independent failing control");
            assert_eq!(loaded.pixel(487, 300), old.pixel(487, 300), "outside the nominal disc keeps the original shoulder");
        } else {
            assert_eq!(loaded.read_region(bounds), old.read_region(bounds), "soft and 100% initial dabs are unchanged");
        }
    }
}

#[test]
#[ignore = "explicit hot-path comparison on a synthetic 24 MP surface"]
fn smudge_decay_hot_path_timing() {
    let mut base = Surface::new(PixelFormat::RGBA8);
    base.fill_rect(Rect::new(0, 0, 6000, 4000), &[1.0; 4]);
    base.fill_rect(Rect::new(0, 0, 3000, 4000), &[0.0, 0.0, 0.0, 1.0]);
    for size in [20.0, 300.0] {
        for enabled in [false, true] {
            let mut samples = Vec::new();
            for _ in 0..3 {
                let mut surface = base.clone();
                let mut stroke = stroke(2500.0, 2000.0);
                stroke.brush.size = size;
                stroke.points = vec![StrokePoint::without_pressure(2500.0, 2000.0), StrokePoint::without_pressure(4500.0, 2000.0)];
                let mut smudge = Smudge::new(0.5, None, size).with_alpha(Some(3)).with_stroke_decay(enabled.then_some(Rect::new(0, 0, 6000, 4000)), true);
                let now = std::time::Instant::now();
                apply_dab_stroke(&mut surface, &stroke, None, false, Smudge::sampling_radius(size), |w, fp| smudge.dab(w, fp)).unwrap();
                samples.push(now.elapsed().as_micros());
                std::hint::black_box(surface.pixel(3100, 2000));
            }
            samples.sort_unstable();
            eprintln!("24MP size={size} transport={enabled} median_us={} samples={samples:?}", samples[1]);
        }
    }
}
