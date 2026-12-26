//! A save refuses what a load would refuse, before it writes anything (#8266). The limits are
//! lowered to a small document's own sizes, so the tests need little memory.

use std::path::PathBuf;
use std::time::SystemTime;

use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::pattern::{MAX_EDGE, Pattern};
use photocraft_doc::{Document, Layer, LayerContent, SmartFilter, SmartObject, SmartSource};
use photocraft_geom::Size;
use photocraft_raster::{Rgba8Image, Surface};

use super::*;

fn document(name: &str) -> Document {
    let mut doc = Document::new(name, Size::new(300, 200), ColorMode::Rgb, SampleType::U8);
    let mut layer = Layer::raster("Pixels", doc.pixel_format());
    layer.surface_mut().unwrap().write_pixel(7, 9, &[0.2, 0.4, 0.6, 1.0]);
    doc.layers.push(layer);
    doc.icc_profile = Some(Arc::new(vec![7; 5000]));
    doc
}

/// A new, empty folder; the test removes it.
fn temp(name: &str) -> PathBuf {
    let nanos = SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("pcraft-save-limits-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn writer(limits: SaveLimits) -> PcraftWriter {
    PcraftWriter { limits, ..Default::default() }
}

/// Every file under `dir` with its bytes.
fn files(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() { out.extend(files(&path)) } else { drop(out.insert(path.clone(), std::fs::read(&path).unwrap())) }
    }
    out
}

fn refused<T: std::fmt::Debug>(result: Result<T>, why: &str) {
    let error = result.unwrap_err();
    assert!(matches!(error, FormatError::CannotReopen(_)), "{error}");
    let text = error.to_string();
    assert!(text.starts_with("the document was not saved, because the .pcraft file could not be opened again: ") && text.contains(why), "{text}");
}

/// For each limit: at it the save is what a load with the same limit opens; one byte under, that
/// load refuses the file and so the save refuses to write it.
#[test]
fn a_save_refuses_exactly_what_a_load_refuses() {
    let doc = document("limits");
    let (bytes, stats) = PcraftWriter::new().save_zip(&doc, &SaveOptions::default()).unwrap();
    let (_, total) = crate::load_from_bytes_measured(&bytes, &LoadOptions::default()).unwrap();
    let blob = 5000;
    let at = SaveLimits { manifest_bytes: stats.manifest_bytes, blob_bytes: blob, total_bytes: total };
    let loads = |l: SaveLimits| {
        let opts = LoadOptions { max_manifest_bytes: l.manifest_bytes, max_blob_bytes: l.blob_bytes, max_total_bytes: l.total_bytes, ..Default::default() };
        crate::load_from_bytes_with(&bytes, &opts)
    };
    assert_eq!(loads(at).unwrap(), doc);
    assert_eq!(writer(at).save_zip(&doc, &SaveOptions::default()).unwrap().0, bytes, "the limit itself still saves, with the same bytes");
    for (under, why) in [
        (SaveLimits { manifest_bytes: at.manifest_bytes - 1, ..at }, "layer structure and settings"),
        (SaveLimits { blob_bytes: blob - 1, ..at }, "embedded file or data block"),
        (SaveLimits { total_bytes: total - 1, ..at }, "uncompressed"),
    ] {
        assert!(matches!(loads(under), Err(FormatError::LimitExceeded(_))), "{why}: a load refuses the file");
        refused(writer(under).save_zip(&doc, &SaveOptions::default()), why);
    }
    // The writer's own limits are the format's.
    let (format, own) = (craft_pcraft_format::Limits::default(), SaveLimits::default());
    assert_eq!((own.manifest_bytes, own.blob_bytes, own.total_bytes), (format.max_manifest_bytes, format.max_blob_bytes, format.max_total_bytes));
}

#[test]
fn a_refused_save_leaves_the_last_good_file_as_it_was() {
    let dir = temp("last-good");
    let (good, mut grown) = (document("good"), document("good"));
    grown.layers[0].name = "x".repeat(100_000);
    let room = SaveLimits { manifest_bytes: 50_000, ..Default::default() };
    let (zip, folder) = (dir.join("zip.pcraft"), dir.join("folder.pcraft"));
    std::fs::create_dir(&folder).unwrap();
    for path in [&zip, &folder] {
        let mut w = writer(room);
        w.save_path(&good, path, &SaveOptions::default()).unwrap();
        let before = files(&dir);
        refused(w.save_path(&grown, path, &SaveOptions::default()), "layer structure and settings");
        assert_eq!(files(&dir), before, "nothing is written, replaced or removed");
        assert_eq!(crate::load_path(path).unwrap(), good);
        // The same writer saves again once the document fits.
        w.save_path(&good, path, &SaveOptions::default()).unwrap();
        assert_eq!(crate::load_path(path).unwrap(), good);
    }
    // A new file isn't started either.
    refused(writer(room).save_path(&grown, &dir.join("new.pcraft"), &SaveOptions::default()), "layer structure and settings");
    assert!(!dir.join("new.pcraft").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

/// The advice names the maps in Displace smart filters only when they take much of the room.
#[test]
fn a_manifest_refusal_names_displacement_maps_only_when_they_take_the_room() {
    let limits = SaveLimits { manifest_bytes: 50_000, ..Default::default() };
    for (map, name, named) in [(60_000, 10, true), (0, 60_000, false), (100, 60_000, false)] {
        let mut doc = document("maps");
        doc.layers[0].name = "x".repeat(name);
        let mut smart =
            SmartObject::new(SmartSource::Embedded { file_name: "a.png".into(), bytes: Arc::new(vec![1, 2, 3]) }, photocraft_geom::Affine::IDENTITY, None);
        smart.smart_filters.push(SmartFilter {
            command: "filter.distort.displace".into(),
            params: serde_json::json!({"__displacePsd": "0".repeat(map)}),
            blend: photocraft_color::BlendMode::Normal,
            opacity: 1.0,
            visible: true,
        });
        // In a group, as the layers of a large document are.
        doc.layers.push(Layer::group("Group", vec![Layer::new("Smart", LayerContent::Smart(smart))]));
        let text = writer(limits).save_zip(&doc, &SaveOptions::default()).unwrap_err().to_string();
        assert!(text.contains("layer structure and settings") && text.ends_with(", or save as PSD"), "{text}");
        assert_eq!(text.contains("Displace"), named, "{map}: {text}");
        assert_eq!(text.contains("Merge, rasterize or delete some layers"), !named, "{map}: {text}");
    }
}

/// The recovery metadata a save adds to the manifest counts too.
#[test]
fn recovery_metadata_counts_towards_the_limit() {
    let dir = temp("recovery");
    let doc = document("recovery");
    let info = crate::autosave::RecoveryInfo {
        key: "k".into(),
        document_name: "recovery".into(),
        original_path: Some("/work/a.pcraft".into()),
        update_file: None,
        saved_at: 1,
        revision: 1,
    };
    let plain = PcraftWriter::new().save_zip(&doc, &SaveOptions::default()).unwrap().1.manifest_bytes;
    let mut w = writer(SaveLimits { manifest_bytes: plain, ..Default::default() });
    w.save_recovery_dir(&doc, &dir, &SaveOptions::default(), None).unwrap();
    let before = files(&dir);
    refused(w.save_recovery_dir(&doc, &dir, &SaveOptions::default(), Some(&info)), "layer structure and settings");
    assert_eq!(files(&dir), before);
    std::fs::remove_dir_all(dir).unwrap();
}

/// The full-size composite is optional, so a manifest with no room to name it is saved without it.
#[test]
fn a_manifest_without_room_for_the_full_composite_leaves_it_out() {
    let dir = temp("composite");
    let doc = document("composite");
    let opts = SaveOptions { full_composite: Some(Rgba8Image::new(300, 200)), ..Default::default() };
    let plain = PcraftWriter::new().save_zip(&doc, &SaveOptions::default()).unwrap().0;
    let manifest_bytes = PcraftWriter::new().save_zip(&doc, &SaveOptions::default()).unwrap().1.manifest_bytes;
    let mut w = writer(SaveLimits { manifest_bytes, ..Default::default() });
    assert_eq!(w.save_zip(&doc, &opts).unwrap().0, plain);
    w.save_dir(&doc, &dir, &opts).unwrap();
    assert!(!dir.join(FULL_COMPOSITE).exists());
    assert_eq!(crate::load_path(&dir).unwrap(), doc);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_canvas_or_pattern_size_no_load_accepts_is_refused() {
    for size in [Size::new(0, 5), Size::new(5, crate::MAX_CANVAS_SIDE + 1)] {
        let mut doc = document("canvas");
        doc.size = size;
        refused(crate::save_to_bytes(&doc, &SaveOptions::default()), "its canvas is");
    }
    let mut doc = document("pattern");
    let mut pattern = Pattern::new("wide", Surface::new(doc.pixel_format()), 4, 4);
    pattern.width = MAX_EDGE;
    doc.patterns.push(pattern);
    assert_eq!(crate::load_from_bytes(&crate::save_to_bytes(&doc, &SaveOptions::default()).unwrap()).unwrap(), doc);
    doc.patterns[0].width += 1;
    refused(crate::save_to_bytes(&doc, &SaveOptions::default()), "its pattern “wide” is 30001 × 4 pixels");
}
