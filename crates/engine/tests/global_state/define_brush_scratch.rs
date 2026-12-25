//! Define Brush Preset from a channel whose scratch tiles can't be read back refuses, and says that
//! the scratch read failed: not that the machine ran out of memory (#18233).
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::Document;
use photocraft_engine::Session;
use photocraft_geom::{Size, TileCoord};
use photocraft_raster::spill;
use serde_json::json;
use std::io::{Read, Seek, SeekFrom, Write};

#[test]
fn an_unreadable_channel_tile_is_reported_as_a_scratch_failure_not_a_memory_one() {
    photocraft_raster::spill::use_test_volume_space();
    let _scratch = crate::lock(&crate::PROCESS);
    let dir = std::env::temp_dir().join(format!("photocraft-define-brush-scratch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut session = Session::new();
    session.edit_prefs(|p| {
        p.scratch_disks.disks = vec![photocraft_engine::prefs::ScratchDisk { path: dir.to_string_lossy().into(), enabled: true }];
        p.performance.memory_usage_mb = 1;
    });
    assert!(spill::enabled());
    session.add_document(Document::new("Scratch channel", Size::new(2048, 256), ColorMode::Rgb, SampleType::U8), None);
    session.execute("channel.new", json!({})).unwrap();
    session
        .edit("Pattern", |doc, _| {
            for i in 0..8 {
                let mut bytes = doc.channels[0].surface.tile_mut(TileCoord::new(i, 0)).bytes_mut();
                for (j, b) in bytes.iter_mut().enumerate() {
                    *b = (j as u32).wrapping_mul(17).wrapping_add(i as u32 * 43) as u8;
                }
            }
            Ok(())
        })
        .unwrap();
    session.execute("channel.target", json!({"channel": {"alpha": 0}})).unwrap();
    // Readable: the tip is made from the channel.
    session.execute("brush.defineFromSelection", json!({"name": "Readable"})).unwrap();

    // Force every tile to disk, then damage only this test's scratch file (the memory worker may
    // refresh the budget between `configure` and `settle`, so repeat until memory is empty).
    for _ in 0..20 {
        spill::configure(Some(&dir), 1).unwrap();
        spill::settle();
        if spill::stats().resident_bytes == 0 {
            break;
        }
    }
    assert_eq!(spill::stats().resident_bytes, 0);
    let mut file = spill::scratch_handle_for_tests().unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    let mut good = Vec::new();
    file.read_to_end(&mut good).unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&vec![0; good.len()]).unwrap();
    file.sync_all().unwrap();

    let before = (*session.tools.brush).clone();
    let message = session.execute("brush.defineFromSelection", json!({"name": "Unreadable"})).unwrap_err().to_string();
    assert!(!message.contains("not enough memory"), "a failed scratch read is not a memory shortage: {message}");
    assert!(message.contains("scratch"), "the message names the scratch read: {message}");
    assert_eq!(*session.tools.brush, before, "the brush preset is unchanged");

    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&good).unwrap();
    file.sync_all().unwrap();
    drop((session, file));
    spill::configure(None, 0).unwrap();
    let _ = std::fs::remove_dir_all(dir);
}
