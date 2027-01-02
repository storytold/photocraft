//! Layer Comps to Files never publishes a file when a positional comp move hits an unreadable
//! scratch tile during `apply_comp`: `translate_layer` returns nothing and turns failed reads
//! into placeholder pixels, so the export must capture scratch health and `read_error_generation`
//! before the comp loop and check both before writing.
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Layer};
use photocraft_engine::Session;
use photocraft_geom::{Size, TileCoord};
use photocraft_raster::spill;
use serde_json::json;
use std::io::{Read, Seek, SeekFrom, Write};

struct RestoreScratch {
    root: std::path::PathBuf,
}
impl Drop for RestoreScratch {
    fn drop(&mut self) {
        let _ = spill::configure(None, 0);
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Builds a fresh document whose tiles are all on a corrupted scratch file (so no tile carries a
/// read error yet), then runs the export built by `params` and asserts it is refused. Each format
/// gets its own fixture: a tile keeps its read error, so a reused one would make later exports
/// fail at the guard's start instead of at its check after `apply_comp`.
fn export_refused_with_unreadable_tiles(root: &std::path::Path, out: &std::path::Path, params: impl FnOnce(String, u64) -> serde_json::Value) {
    let scratch = root.join("scratch");
    let mut session = Session::new();
    session.edit_prefs(|p| {
        p.scratch_disks.disks = vec![photocraft_engine::prefs::ScratchDisk { path: scratch.to_string_lossy().into(), enabled: true }];
        p.performance.memory_usage_mb = 1;
    });
    let mut doc = Document::new("Positional scratch", Size::new(2048, 256), ColorMode::Rgb, SampleType::U8);
    let mut pixels = Layer::raster("Pixels", PixelFormat::RGBA8);
    for i in 0..8 {
        let mut bytes = pixels.surface_mut().unwrap().tile_mut(TileCoord::new(i, 0)).bytes_mut();
        for (j, b) in bytes.iter_mut().enumerate() {
            *b = (j as u32).wrapping_mul(17).wrapping_add(i as u32 * 43) as u8;
        }
    }
    let layer_id = pixels.id;
    doc.layers.push(pixels);
    session.add_document(doc, None);

    // Record Comp 1 at (0, 0), then shift the layer so applying Comp 1 must run `translate_layer`.
    let comp1 = session.execute("layerComp.new", json!({"name": "Origin", "position": true})).unwrap()["comp"].as_u64().unwrap();
    session.execute("layer.translate", json!({"layer": layer_id.0, "dx": 32, "dy": 0})).unwrap();
    let history_before = session.active().unwrap().history.past_len();

    // Force every tile to disk, then corrupt the scratch file while `scratch_health()` is still Ok.
    for _ in 0..20 {
        spill::configure(Some(&scratch), 1).unwrap();
        spill::settle();
        if spill::stats().resident_bytes == 0 {
            break;
        }
    }
    assert!(spill::enabled());
    assert_eq!(spill::stats().resident_bytes, 0);

    let mut file = spill::scratch_handle_for_tests().unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    let mut good = Vec::new();
    file.read_to_end(&mut good).unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&vec![0; good.len()]).unwrap();
    file.sync_all().unwrap();

    // The refusal must come from the check after `apply_comp`, not from a read error left by an earlier export.
    assert!(session.active().unwrap().doc.scratch_health().is_ok());
    let params = params(out.to_string_lossy().into_owned(), comp1);
    let r = session.execute("file.export.layerCompsToFiles", params.clone());
    assert!(r.is_err(), "positional comp export published with unreadable scratch tiles ({params}): {r:?}");
    let written: Vec<_> = std::fs::read_dir(out).unwrap().map(|e| e.unwrap().path()).collect();
    assert!(written.is_empty(), "no corrupt file may be published on scratch failure ({params}): {written:?}");
    assert_eq!(session.active().unwrap().history.past_len(), history_before);

    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&good).unwrap();
    file.sync_all().unwrap();
    drop((session, file));
    spill::configure(None, 0).unwrap();
}

#[test]
fn positional_comp_export_refuses_unreadable_scratch_tiles() {
    photocraft_raster::spill::use_test_volume_space();
    let _scratch = crate::lock(&crate::PROCESS);
    let root = std::env::temp_dir().join(format!("photocraft-comps-pos-scratch-{}", std::process::id()));
    let out = root.join("out");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&out).unwrap();
    let _restore = RestoreScratch { root: root.clone() };

    export_refused_with_unreadable_tiles(&root, &out, |dir, comp| json!({"dir": dir, "format": "png", "comps": [comp]}));
    export_refused_with_unreadable_tiles(&root, &out, |dir, comp| json!({"dir": dir, "format": "png8", "comps": [comp]}));
    export_refused_with_unreadable_tiles(&root, &out, |dir, comp| json!({"dir": dir, "format": "png24", "comps": [comp]}));
    export_refused_with_unreadable_tiles(&root, &out, |dir, comp| json!({"dir": dir, "format": "pdf", "encoding": "jpeg", "comps": [comp]}));
}
