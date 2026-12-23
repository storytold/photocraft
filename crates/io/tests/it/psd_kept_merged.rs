//! #4089: opening a layered PSD/PSB and saving it again without an edit keeps the merged image the
//! file was saved with, instead of replacing it with our render of the layers. Other programs show
//! only that image, so a file that is opened and saved must keep looking the same in them. After an
//! edit the merged image is rendered from the layers again, as before.
//!
//! The files here store a merged image that differs from their layers (blue over a red layer), as a
//! file does whose adjustment layers we composite differently: whichever image a save writes tells
//! which path it took.

use craft_psd::{Compression, PsdFile};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{AlphaChannel, Document, Layer};
use photocraft_geom::{Rect, Size};
use photocraft_io::{ExportOptions, ImportOptions, estimate_psd_memory, export, import, import_with_options};
use photocraft_raster::Surface;

const W: u32 = 6;
const H: u32 = 4;

/// A layered file of one red layer whose stored merged image is blue, with `compression`.
fn file_with_foreign_merged(extension: &str, compression: Compression, alpha_channel: bool) -> (Vec<u8>, Vec<u8>) {
    file_of_size_with_foreign_merged(extension, compression, alpha_channel, W, H)
}

/// [`file_with_foreign_merged`], `w` by `h` pixels.
fn file_of_size_with_foreign_merged(extension: &str, compression: Compression, alpha_channel: bool, w: u32, h: u32) -> (Vec<u8>, Vec<u8>) {
    let mut doc = Document::new("kept", Size::new(w, h), ColorMode::Rgb, SampleType::U8);
    let fmt = doc.pixel_format();
    let mut layer = Layer::raster("red", fmt);
    layer.surface_mut().unwrap().fill_rect(doc.bounds(), &[1.0, 0.0, 0.0, 1.0]);
    doc.layers.push(layer);
    if alpha_channel {
        let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
        s.fill_rect(Rect::new(0, 0, 3, h as i32), &[1.0]);
        doc.channels.push(AlphaChannel::new("Alpha 1", s));
    }
    let mut file = PsdFile::from_bytes(&export(&doc, extension, &ExportOptions::default()).unwrap().bytes).unwrap();
    let mut planes = file.decode_merged().unwrap();
    let plane = (w * h) as usize;
    planes[..plane].fill(0); // red
    planes[2 * plane..3 * plane].fill(255); // blue
    file.image_data = craft_psd::ImageData::encode(compression, &planes, &file.header).unwrap();
    (file.to_bytes().unwrap(), planes)
}

fn merged_of(bytes: &[u8]) -> Vec<u8> {
    merged_decodes(bytes).unwrap()
}

fn merged_decodes(bytes: &[u8]) -> craft_psd::Result<Vec<u8>> {
    PsdFile::from_bytes(bytes).unwrap().decode_merged()
}

#[test]
fn an_unchanged_document_saves_the_merged_image_it_was_opened_with() {
    for extension in ["x.psd", "x.psb"] {
        for compression in Compression::ALL {
            for alpha_channel in [false, true] {
                let (bytes, stored) = file_with_foreign_merged(extension, compression, alpha_channel);
                let opened = import(extension, &bytes).unwrap().document;
                let saved = export(&opened, extension, &ExportOptions::default()).unwrap();
                let case = format!("{extension} {compression:?} alpha channel {alpha_channel}");
                assert_eq!(merged_of(&saved.bytes), stored, "{case}: the file's own merged image");
                // Written back as it was stored, not decoded and encoded again.
                let (source, written) = (PsdFile::from_bytes(&bytes).unwrap().image_data, PsdFile::from_bytes(&saved.bytes).unwrap().image_data);
                assert_eq!(written.compression, source.compression, "{case}: the stored compression");
                assert!(written.encoded().unwrap() == source.encoded().unwrap(), "{case}: the stored encoded bytes");
                // The rest of the file is written as usual: it opens to the same document.
                let reopened = import(extension, &saved.bytes).unwrap().document;
                assert_eq!(reopened.layers.len(), opened.layers.len(), "{case}");
                assert_eq!(reopened.channels, opened.channels, "{case}");
            }
        }
    }
}

#[test]
fn a_file_opened_from_its_source_keeps_its_merged_image_across_read_pieces() {
    // Opened from a source, the merged image is read from it in pieces of a few MiB; this one is
    // larger than one piece (1200 x 1200 x 3 bytes, Raw), so the kept copy joins several reads.
    let (bytes, stored) = file_of_size_with_foreign_merged("x.psd", Compression::Raw, false, 1200, 1200);
    assert!(stored.len() > 4 << 20, "the fixture's merged image must span more than one read");
    let (opened, _) = photocraft_io::import_source_for_open_with("x.psd", craft_psd::Source::new(bytes), &photocraft_raster::Interrupt::NONE).unwrap();
    let saved = export(&opened.document, "x.psd", &ExportOptions::default()).unwrap();
    assert!(merged_of(&saved.bytes) == stored, "the file's own merged image, read from the source");
}

#[test]
fn an_edit_renders_the_merged_image_from_the_layers_again() {
    type Edit = fn(&mut Document);
    let edits: [(&str, Edit); 4] = [
        ("layer pixels", |d| d.layers[0].surface_mut().unwrap().fill_rect(Rect::new(0, 0, 2, 2), &[0.0, 1.0, 0.0, 1.0])),
        ("layer opacity", |d| d.layers[0].opacity = 0.5),
        ("layer hidden", |d| d.layers[0].visible = false),
        ("alpha channel", |d| d.channels[0].surface.fill_rect(Rect::new(4, 0, 6, 4), &[1.0])),
    ];
    for (what, edit) in edits {
        let (bytes, stored) = file_with_foreign_merged("x.psd", Compression::Rle, true);
        let mut doc = import("x.psd", &bytes).unwrap().document;
        edit(&mut doc);
        let saved = merged_of(&export(&doc, "x.psd", &ExportOptions::default()).unwrap().bytes);
        assert_ne!(saved, stored, "{what}: the stored image no longer shows the document");
        let fresh = merged_of(&export(&Document { metadata: Default::default(), ..doc.clone() }, "x.psd", &ExportOptions::default()).unwrap().bytes);
        assert_eq!(saved, fresh, "{what}: rendered as for a document that was never opened from a file");
    }
}

#[test]
fn a_save_as_psb_renders_the_merged_image() {
    let (bytes, stored) = file_with_foreign_merged("x.psd", Compression::Rle, false);
    let doc = import("x.psd", &bytes).unwrap().document;
    let as_psb = merged_of(&export(&doc, "x.psb", &ExportOptions::default()).unwrap().bytes);
    assert_ne!(as_psb, stored, "PSB counts RLE rows in 32 bits: the PSD's encoded data is not reused");
}

#[test]
fn a_file_that_does_not_say_its_merged_image_is_real_renders_it_again() {
    // A layered file without the version info resource may store a blank merged image (a writer
    // that saves only layers): it is not kept, and the save does not claim a real one it cannot show.
    let (bytes, stored) = file_with_foreign_merged("x.psd", Compression::Rle, false);
    let mut file = PsdFile::from_bytes(&bytes).unwrap();
    file.resources.retain(|r| r.id != craft_psd::resources::ids::VERSION_INFO);
    assert_eq!(file.has_real_merged_data(), None, "the fixture must not say");
    let doc = import("x.psd", &file.to_bytes().unwrap()).unwrap().document;
    let saved = merged_of(&export(&doc, "x.psd", &ExportOptions::default()).unwrap().bytes);
    assert_ne!(saved, stored, "the stored image of a file that does not say it is real is not kept");
    let fresh = merged_of(&export(&Document { metadata: Default::default(), ..doc.clone() }, "x.psd", &ExportOptions::default()).unwrap().bytes);
    assert_eq!(saved, fresh, "rendered as for a document that was never opened from a file");
}

#[test]
fn maximize_compatibility_off_still_writes_the_placeholder() {
    let (bytes, _) = file_with_foreign_merged("x.psd", Compression::Rle, false);
    let doc = import("x.psd", &bytes).unwrap().document;
    let off = ExportOptions { psd_maximize_compatibility: false, ..Default::default() };
    let saved = PsdFile::from_bytes(&export(&doc, "x.psd", &off).unwrap().bytes).unwrap();
    assert_eq!(saved.has_real_merged_data(), Some(false));
}

#[test]
fn a_stored_merged_image_that_does_not_decode_is_rendered_again() {
    // The parse checks only the sizes of a merged image it has no extra channels to read from: a
    // valid RLE row-count table whose first row unpacks to one sample instead of a row of W.
    let (bytes, _) = file_with_foreign_merged("x.psd", Compression::Rle, false);
    let mut file = PsdFile::from_bytes(&bytes).unwrap();
    let rows = usize::from(file.header.channels) * H as usize;
    let mut data: Vec<u8> = (0..rows).flat_map(|_| 2u16.to_be_bytes()).collect();
    // PackBits: 0 copies the next byte once; 0xFB (-5) repeats it six times, one row of W = 6.
    data.extend_from_slice(&[0x00, 0x00]);
    for _ in 1..rows {
        data.extend_from_slice(&[0xFB, 0x00]);
    }
    file.image_data = craft_psd::ImageData::new(Compression::Rle, data);
    let damaged = file.to_bytes().unwrap();
    assert!(merged_decodes(&damaged).is_err(), "the fixture's merged image must not decode");

    let doc = import("x.psd", &damaged).unwrap().document;
    let saved = merged_decodes(&export(&doc, "x.psd", &ExportOptions::default()).unwrap().bytes);
    let fresh = merged_of(&export(&Document { metadata: Default::default(), ..doc.clone() }, "x.psd", &ExportOptions::default()).unwrap().bytes);
    assert_eq!(saved.ok(), Some(fresh), "a merged image that does not decode is rendered from the layers, as for a never-opened document");
}

#[test]
fn the_kept_merged_image_comes_out_of_the_import_allowance() {
    let (bytes, stored) = file_with_foreign_merged("x.psd", Compression::Raw, false);
    let file = PsdFile::from_bytes(&bytes).unwrap();
    let estimate = estimate_psd_memory(&file).unwrap().total_bytes;
    let kept = file.image_data.encoded_len();
    let saved_after_opening_with = |limit: u64| {
        let opts = ImportOptions { psd_max_pixel_bytes: limit, ..Default::default() };
        let doc = import_with_options("x.psd", &bytes, &opts).unwrap().document;
        merged_of(&export(&doc, "x.psd", &ExportOptions::default()).unwrap().bytes)
    };
    assert_ne!(saved_after_opening_with(estimate), stored, "an allowance with no room past the import's estimate keeps no copy");
    assert_eq!(saved_after_opening_with(estimate + kept), stored, "an allowance with room for the copy keeps it");
}

/// Unix only: the identity a file open checks after the read includes the inode change time there,
/// which is what tells this rewrite apart; on Windows it is the length, modification time and ID.
#[cfg(unix)]
#[test]
fn a_file_that_changes_while_it_is_opened_keeps_no_merged_image() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    // The merged image and the layers may then come from different versions of the file, so the
    // merged image read may not show the layers the document has: a save renders it again.
    let dir = std::env::temp_dir().join(format!("photocraft-kept-merged-changed-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("x.psd");
    let (bytes, stored) = file_with_foreign_merged("x.psd", Compression::Rle, false);
    std::fs::write(&path, &bytes).unwrap();
    let saved_after_opening = |ctl: &photocraft_raster::Interrupt| {
        let (opened, _) = photocraft_io::import_file_for_open_with("x.psd", &path, &ImportOptions::default(), ctl).unwrap();
        merged_of(&export(&opened.document, "x.psd", &ExportOptions::default()).unwrap().bytes)
    };
    let unchanged = saved_after_opening(&photocraft_raster::Interrupt::NONE);
    // The first check comes before the file is opened; at the second, during the read, the file
    // is changed in place with its length and modification time left as they were, as a rewrite
    // that restores the timestamp would: the reads go on, the identity check after them sees it.
    let checks = AtomicUsize::new(0);
    let cancel = || {
        if checks.fetch_add(1, Ordering::Relaxed) == 1 {
            let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
            let modified = file.metadata().unwrap().modified().unwrap();
            file.set_modified(modified + std::time::Duration::from_secs(1)).unwrap();
            file.set_modified(modified).unwrap();
        }
        false
    };
    let changed = saved_after_opening(&photocraft_raster::Interrupt::cancel_only(&cancel));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(checks.load(Ordering::Relaxed) > 1, "the import must check for a cancel after opening the file");
    assert_eq!(unchanged, stored, "an open of a file that did not change keeps its merged image");
    assert_ne!(changed, stored, "a file that changed while it was read keeps no merged image");
}
