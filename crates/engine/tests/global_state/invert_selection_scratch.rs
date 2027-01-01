//! Invert, Desaturate and Equalize over a selection whose scratch tile can't be read say so. The unreadable tile reads
//! as unselected, which must not be reported as an empty selection (#30385).
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Color, Document};
use photocraft_engine::Session;
use photocraft_geom::{Size, TileCoord};
use photocraft_raster::{Surface, spill};
use serde_json::json;
use std::io::{Read, Seek, SeekFrom, Write};

/// A selection of varied coverage in one tile, so that the tile goes to the scratch file.
fn selection() -> Surface {
    let mut mask = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    let mut bytes = mask.tile_mut(TileCoord::new(0, 0)).bytes_mut();
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = (i as u32).wrapping_mul(17).wrapping_add(i as u32 / 251) as u8;
    }
    drop(bytes);
    mask
}

#[test]
fn an_unreadable_selection_is_not_reported_as_an_empty_one() {
    spill::use_test_volume_space();
    let _scratch = crate::lock(&crate::PROCESS);
    let dir = std::env::temp_dir().join(format!("photocraft-invert-selection-scratch-{}", std::process::id()));
    let mut session = Session::new();
    for id in ["image.adjustments.invert", "image.adjustments.desaturate", "image.adjustments.equalize"] {
        // A layer without alpha that stores no tile: only the selection goes to the scratch file.
        let mut doc = Document::with_background("Selection", Size::new(256, 256), ColorMode::Rgb, SampleType::U8, Color::WHITE);
        *doc.layers[0].surface_mut().unwrap() = Surface::with_default(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false), &[1.0; 3]);
        doc.selection = Some(selection());
        session.add_document(doc, None);
        spill::configure_for_tests(&dir, 1).unwrap();
        spill::settle();
        assert_eq!(spill::stats().resident_bytes, 0);
        let mut file = spill::scratch_handle_for_tests().unwrap();
        file.seek(SeekFrom::Start(0)).unwrap();
        let mut good = Vec::new();
        file.read_to_end(&mut good).unwrap();
        file.seek(SeekFrom::Start(0)).unwrap();
        file.write_all(&vec![0; good.len()]).unwrap();
        file.sync_all().unwrap();

        let steps = session.active().unwrap().history.past_len();
        let error = session.execute(id, json!({})).expect_err(id).to_string();
        assert!(error.contains("scratch"), "{id}: {error}");
        assert_eq!(session.active().unwrap().history.past_len(), steps, "{id}: no history state");

        file.seek(SeekFrom::Start(0)).unwrap();
        file.write_all(&good).unwrap();
        file.sync_all().unwrap();
    }
    drop(session);
    spill::configure(None, 0).unwrap();
    let _ = std::fs::remove_dir_all(dir);
}
