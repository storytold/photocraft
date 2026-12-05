//! A timelapse recorder queues an `Arc<Document>` for every committed pixel step. Those
//! snapshots share copy-on-write tiles with the live document and its history, so the scratch
//! disk must be able to evict their pixels instead of letting the queue grow memory without a
//! bound.
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Layer};
use photocraft_engine::Session;
use photocraft_geom::{Rect, Size};
use photocraft_raster::spill;
use serde_json::json;
use std::sync::Arc;

#[test]
fn queued_timelapse_snapshots_spill_instead_of_staying_resident() {
    spill::use_test_volume_space();
    let _scratch = crate::lock(&crate::PROCESS);
    let dir = tempfile::tempdir().unwrap();
    let mut session = Session::new();
    session.edit_prefs(|p| {
        p.scratch_disks.disks = vec![photocraft_engine::prefs::ScratchDisk { path: dir.path().to_string_lossy().into(), enabled: true }];
        p.performance.memory_usage_percent = None;
        p.performance.memory_usage_mb = 8;
    });
    assert!(spill::enabled(), "the test needs a scratch disk");
    let budget = spill::stats().budget_bytes;

    let mut doc = Document::new("Timelapse queue", Size::new(512, 512), ColorMode::Rgb, SampleType::U8);
    let mut layer = Layer::raster("Pixels", PixelFormat::RGBA8);
    layer.surface_mut().unwrap().fill_rect(Rect::from_xywh(0, 0, 512, 512), &[0.2, 0.4, 0.6, 1.0]);
    let id = layer.id;
    doc.layers.push(layer);
    session.add_document(doc, None);
    session.select_layer(id).unwrap();
    session.set_pixel_commits_enabled(true);

    let mut queued: Vec<Arc<Document>> = Vec::new();
    for _ in 0..24 {
        session.execute("image.adjustments.invert", json!({})).unwrap();
        queued.extend(session.take_pixel_commits().into_iter().map(|commit| commit.document));
    }
    spill::settle();

    let stats = spill::stats();
    assert!(!queued.is_empty(), "the test must hold the queued snapshots");
    assert!(stats.scratch_bytes > 0, "queued snapshots never reached the scratch disk");
    assert!(stats.resident_bytes <= budget * 2, "{} queued snapshots kept {} bytes resident (budget {budget})", queued.len(), stats.resident_bytes);
}
