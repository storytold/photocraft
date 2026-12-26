//! Large Dodge, Burn and Sponge dabs work their rows on several threads. Each pixel must come out as
//! when the same dab is laid in pieces small enough to stay on one thread.

use photocraft_geom::Point;
use photocraft_paint::StrokePoint;

use super::*;

/// `fp` cut into pieces of at most `side` pixels each way.
fn pieces(fp: &Footprint, side: i32) -> Vec<Footprint> {
    let mut out = Vec::new();
    for y0 in (fp.rect.y0..fp.rect.y1).step_by(side as usize) {
        for x0 in (fp.rect.x0..fp.rect.x1).step_by(side as usize) {
            let rect = Rect::new(x0, y0, x0 + side, y0 + side).intersect(&fp.rect);
            let cov = (rect.y0..rect.y1).flat_map(|y| (rect.x0..rect.x1).map(move |x| fp.at(x, y))).collect();
            out.push(Footprint { rect, cov, ..fp.clone() });
        }
    }
    out
}

#[test]
fn a_large_dab_tones_each_pixel_as_its_small_pieces_do() {
    let brush = BrushSettings { size: 150.0, hardness: 0.3, ..BrushSettings::default() };
    let template = photocraft_paint::dabs(&Stroke { points: vec![StrokePoint::new(0.0, 0.0, 1.0)], brush })[0];
    let range = ToneRange::Midtones;
    let tone = |burn| DabTool::Tone { burn, range, exposure: 0.6, protect: true, single: false, rgb_colour: true, alt_swap: false };
    let sponge = DabTool::Sponge { saturate: true, vibrance: true, flow: 0.7, single: false };
    let fmt = PixelFormat::RGBA8;
    // Left of and above the origin, and cut off by the working copy on three sides.
    let area = Rect::new(-90, -70, 120, 95);
    let mut before = Region::new(area, fmt.channels());
    for (i, v) in before.data.iter_mut().enumerate() {
        *v = ((i * 73 + i / 840 * 19) % 113) as f32 / 112.0;
    }
    // The last dabs are ones the airbrush's clock lays on pixels the stroke has filled.
    let laid = [(-20.0, 5.0, false), (45.0, 30.0, false), (0.0, 10.0, true), (0.0, 10.0, true), (0.0, 10.0, true)];
    for (name, tool) in [("dodge", tone(false)), ("burn", tone(true)), ("sponge", sponge)] {
        let (mut whole, mut cut) = (before.clone(), before.clone());
        let (mut on_whole, mut on_cut) = (tool.effect(fmt, 0.25, true), tool.effect(fmt, 0.25, true));
        for (index, (x, y, timed)) in laid.into_iter().enumerate() {
            let dab = photocraft_paint::Dab { center: Point::new(x, y), timed, ..template };
            let fp = photocraft_paint::retouch::footprint(&dab, index, 0.3);
            assert!(worth_threads(fp.rect.intersect(&area)), "{name}: the dab is a large one");
            on_whole(&mut whole, &fp);
            for piece in pieces(&fp, 40) {
                assert!(!worth_threads(piece.rect));
                on_cut(&mut cut, &piece);
            }
        }
        assert_ne!(whole, before, "{name}: the dabs change pixels");
        assert!(whole == cut, "{name}: a large dab differs from its pieces");
    }
}

/// A synthetic CMYK profile with heavy dot gain, other than the built-in coated one.
fn cmyk_space(name: &str, gain: f64) -> std::sync::Arc<photocraft_color::convert::CmykSpace> {
    let params =
        craft_cms::synth::CmykParams { description: name.into(), tvi: [gain, gain, gain, gain + 0.04], grid_a2b: 5, grid_b2a: 9, ..Default::default() };
    let bytes = std::sync::Arc::new(craft_cms::synth::cmyk_profile(&params).unwrap().to_bytes());
    photocraft_color::convert::CmykSpace::for_profile(Some(&bytes)).expect("a CMYK profile other than the built-in one")
}

/// The CMYK profile is thread-local, so the tasks of a large dab must enter the caller's: a worker
/// that is inside another task's profile (a nested compositor job it picked up while waiting) must not
/// convert its rows through that one.
#[test]
fn a_large_cmyk_dab_converts_every_row_through_the_callers_profile() {
    use photocraft_color::convert::with_cmyk_space;
    use std::sync::atomic::{AtomicBool, Ordering};

    const WORKERS: usize = 4;
    let brush = BrushSettings { size: 150.0, hardness: 0.3, ..BrushSettings::default() };
    let template = photocraft_paint::dabs(&Stroke { points: vec![StrokePoint::new(0.0, 0.0, 1.0)], brush })[0];
    let tone = |burn| DabTool::Tone { burn, range: ToneRange::Midtones, exposure: 0.6, protect: true, single: false, rgb_colour: false, alt_swap: false };
    let sponge = DabTool::Sponge { saturate: true, vibrance: true, flow: 0.7, single: false };
    let fmt = PixelFormat::CMYKA8;
    let area = Rect::new(-90, -70, 120, 95);
    let mut before = Region::new(area, fmt.channels());
    for (i, v) in before.data.iter_mut().enumerate() {
        *v = if i % fmt.channels() == 4 { 1.0 } else { ((i * 73 + i / 840 * 19) % 113) as f32 / 112.0 };
    }
    let laid = [(-20.0, 5.0, false), (45.0, 30.0, false), (0.0, 10.0, true), (0.0, 10.0, true)];
    let (other, document) = (cmyk_space("Other task", 0.10), cmyk_space("Document", 0.30));
    let pool = rayon::ThreadPoolBuilder::new().num_threads(WORKERS).build().unwrap();
    // The caller has no profile (the built-in conversion) or the document's.
    for caller in [None, Some(&document)] {
        for (name, tool) in [("dodge", tone(false)), ("burn", tone(true)), ("sponge", sponge.clone())] {
            let (mut whole, mut cut) = (before.clone(), before.clone());
            let (mut on_whole, mut on_cut) = (tool.effect(fmt, 0.25, true), tool.effect(fmt, 0.25, true));
            // The small pieces stay on the calling thread, under the caller's profile.
            with_cmyk_space(caller, || {
                for (index, (x, y, timed)) in laid.into_iter().enumerate() {
                    let dab = photocraft_paint::Dab { center: Point::new(x, y), timed, ..template };
                    let fp = photocraft_paint::retouch::footprint(&dab, index, 0.3);
                    for piece in pieces(&fp, 40) {
                        on_cut(&mut cut, &piece);
                    }
                }
            });
            // Every worker sits inside another task's profile and takes jobs while it waits.
            let (entered, done) = (std::sync::Barrier::new(WORKERS + 1), AtomicBool::new(false));
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    pool.broadcast(|_| {
                        with_cmyk_space(Some(&other), || {
                            entered.wait();
                            while !done.load(Ordering::Acquire) {
                                rayon::yield_now();
                            }
                        })
                    })
                });
                entered.wait();
                // Releases the workers when the closure ends, also when an assertion panics.
                struct Release<'a>(&'a AtomicBool);
                impl Drop for Release<'_> {
                    fn drop(&mut self) {
                        self.0.store(true, Ordering::Release);
                    }
                }
                let _release = Release(&done);
                pool.install(|| {
                    with_cmyk_space(caller, || {
                        for (index, (x, y, timed)) in laid.into_iter().enumerate() {
                            let dab = photocraft_paint::Dab { center: Point::new(x, y), timed, ..template };
                            let fp = photocraft_paint::retouch::footprint(&dab, index, 0.3);
                            assert!(worth_threads(fp.rect.intersect(&area)), "{name}: the dab is a large one");
                            on_whole(&mut whole, &fp);
                        }
                    })
                });
            });
            assert_ne!(whole, before, "{name}: the dabs change pixels");
            assert!(whole == cut, "{name}: a large CMYK dab differs from its pieces, caller profile set: {}", caller.is_some());
        }
    }
}
