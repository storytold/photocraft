//! The Photomerge option that fills transparent areas stops when it is cancelled. Its merged layer (#14096) is checked in
//! `photomerge_history_tests`, the selection it leaves in `tests::photomerge_cylindrical_with_fill`.

use super::*;

#[test]
fn photomerge_edge_fill_observes_cancellation_during_the_solver() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let canvas = Rect::new(0, 0, 192, 144);
    let mut composite = Surface::new(PixelFormat::RGBA8);
    composite.fill_rect(canvas, &[0.25, 0.5, 0.75, 1.0]);
    // A genuine corner hole wide enough for a coarser solver level, with donors beside and below it.
    composite.fill_rect(Rect::new(132, 0, 192, 52), &[0.0; 4]);

    let cancelled = AtomicBool::new(false);
    let progressed_after_cancel = AtomicBool::new(false);
    let cancel = || cancelled.load(Ordering::Relaxed);
    let progress = |fraction: f32| {
        if cancel() {
            progressed_after_cancel.store(true, Ordering::Relaxed);
        } else if fraction > 0.0 && fraction < 0.9 {
            cancelled.store(true, Ordering::Relaxed);
        }
    };
    let ctl = photocraft_raster::Interrupt::new(&cancel, &progress);
    let result = fill_photomerge_edges(&composite, canvas, &ctl);
    assert!(cancel(), "the fill reported intermediate solver progress");
    assert!(matches!(result, Err(photocraft_raster::Cancelled)), "the solver stopped after the cancellation request");
    assert!(!progressed_after_cancel.load(Ordering::Relaxed), "no later solver level completed");
}
