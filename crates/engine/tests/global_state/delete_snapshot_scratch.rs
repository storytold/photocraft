//! A selected snapshot delete whose return fails on unreadable scratch tiles of the snapshot above commits
//! nothing: a floating selection keeps floating (#30344).
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::Document;
use photocraft_engine::Session;
use photocraft_geom::{Size, TileCoord};
use photocraft_raster::spill;
use serde_json::json;
use std::io::{Read, Seek, SeekFrom, Write};

#[test]
fn a_selected_delete_that_fails_leaves_the_floating_selection() {
    spill::use_test_volume_space();
    let _scratch = crate::lock(&crate::PROCESS);
    let dir = std::env::temp_dir().join(format!("photocraft-delete-snapshot-scratch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut session = Session::new();
    session.edit_prefs(|p| {
        p.scratch_disks.disks = vec![photocraft_engine::prefs::ScratchDisk { path: dir.to_string_lossy().into(), enabled: true }];
        p.performance.memory_usage_mb = 1;
    });
    assert!(spill::enabled());
    session.add_document(Document::new("Scratch snapshot", Size::new(2048, 256), ColorMode::Rgb, SampleType::U8), None);
    // Only the snapshot above holds this channel: its tiles are the ones on the damaged scratch file.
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
    session.execute("history.newSnapshot", json!({})).unwrap();
    session
        .edit("Drop channel", |doc, _| {
            doc.channels.clear();
            Ok(())
        })
        .unwrap();

    // Force every tile to disk (the memory worker may refresh the budget between `configure` and `settle`, so
    // repeat until memory is empty), then give the tiles made from here on room to stay in memory.
    for _ in 0..20 {
        spill::configure(Some(&dir), 1).unwrap();
        spill::settle();
        if spill::stats().resident_bytes == 0 {
            break;
        }
    }
    assert_eq!(spill::stats().resident_bytes, 0);
    session.edit_prefs(|p| p.performance.memory_usage_mb = 1024);
    spill::configure(Some(&dir), 1 << 30).unwrap();

    session.execute("layer.new.layer", json!({})).unwrap();
    session
        .edit("Square", |doc, active| {
            let layer = active.and_then(|id| doc.layer_mut(id)).and_then(|layer| layer.surface_mut());
            layer.unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 12, 12), &[0.5, 0.5, 0.5, 1.0]);
            Ok(())
        })
        .unwrap();
    let selected = session.execute("history.newSnapshot", json!({})).unwrap()["snapshot"].as_u64().unwrap();
    session.execute("history.selectSnapshot", json!({"snapshot": selected})).unwrap();
    session.execute("select.rect", json!({"x": 4, "y": 4, "width": 4, "height": 4})).unwrap();
    session.execute("select.float", json!({"dx": 1})).unwrap();

    let mut file = spill::scratch_handle_for_tests().unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    let mut good = Vec::new();
    file.read_to_end(&mut good).unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&vec![0; good.len()]).unwrap();
    file.sync_all().unwrap();
    // A read of the snapshot above fails from here on; the current document's pixels are in memory.
    let snapshots = session.active().unwrap().snapshots();
    let above = snapshots.iter().position(|snap| snap.id == selected).unwrap() - 1;
    let _ = snapshots[above].doc.channels[0].surface.pixel(0, 0);
    assert!(snapshots[above].doc.scratch_health().is_err(), "the snapshot above can't be read");
    session.active().unwrap().doc.scratch_health().unwrap();

    let state = |s: &Session| {
        let st = s.active().unwrap();
        (st.history.entries(), st.snapshots().len(), photocraft_engine::float_cmds::floating(st).is_some())
    };
    let before = state(&session);
    assert!(before.2, "the piece floats");
    let message = session.execute("history.deleteSnapshot", json!({"snapshot": selected, "selected": true})).unwrap_err().to_string();
    assert!(message.contains("scratch"), "the return failed on the scratch read: {message}");
    assert_eq!(state(&session), before, "nothing was committed");

    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&good).unwrap();
    file.sync_all().unwrap();
    drop((session, file));
    spill::configure(None, 0).unwrap();
    let _ = std::fs::remove_dir_all(dir);
}
