//! RAW Develop's Save Images (`file.rawSaveImages`) writes the develop settings used to render a JPEG into the
//! JPEG's XMP (#27691), preserving the raw's other XMP fields, marking them already applied so opening the JPEG
//! shows its saved pixels without re-applying them, and leaving non-JPEG formats untouched. It keeps the original
//! packet if the merge fails or the merged packet exceeds JPEG's APP1 limit.

use std::path::Path;

use photocraft_algo::camera_raw::CameraRaw;
use photocraft_codecs::web::jpeg_xmp_fits;
use photocraft_io::camera_raw_xmp::{CRS_NS, load, merge_applied};
use photocraft_raw::testgen::{DngSpec, Val, mosaic, scene};
use serde_json::{Value, json};

use super::RAW_SAVE_IMAGES;

const SIZE: (usize, usize) = (48, 32);
const TIFF_TAG_XMP: u16 = 700;
const DC_NS: &str = "http://purl.org/dc/elements/1.1/";
const TIFF_NS: &str = "http://ns.adobe.com/tiff/1.0/";
const EXIF_NS: &str = "http://ns.adobe.com/exif/1.0/";

const RAW_XMP: &str = concat!(
    "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n",
    "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n",
    " <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n",
    "  <rdf:Description rdf:about=\"\"\n",
    "    xmlns:dc=\"http://purl.org/dc/elements/1.1/\"\n",
    "    xmlns:tiff=\"http://ns.adobe.com/tiff/1.0/\"\n",
    "    xmlns:exif=\"http://ns.adobe.com/exif/1.0/\"\n",
    "    tiff:Make=\"TestCam\"\n",
    "    exif:GPSLatitude=\"37,46.494000N\">\n",
    "   <dc:creator><rdf:Seq><rdf:li>Jane Photographer</rdf:li></rdf:Seq></dc:creator>\n",
    "   <dc:rights><rdf:Alt><rdf:li xml:lang=\"x-default\">Copyright 2026</rdf:li></rdf:Alt></dc:rights>\n",
    "  </rdf:Description>\n",
    " </rdf:RDF>\n",
    "</x:xmpmeta>\n",
    "<?xpacket end=\"w\"?>",
);

/// A small synthetic DNG, optionally carrying an XMP packet in IFD0 tag 700.
fn dng_with_xmp(xmp: Option<&[u8]>) -> Vec<u8> {
    let (w, h) = SIZE;
    let mut spec = DngSpec::cfa(w, h, mosaic(&scene(w, h), w, [0, 1, 1, 2], 0, 30000));
    spec.as_shot_neutral = Some([0.5, 1.0, 0.7]);
    if let Some(packet) = xmp {
        spec.ifd0_extra.push((TIFF_TAG_XMP, Val::Byte(packet.to_vec())));
    }
    spec.build()
}

fn save(files: Value, options: Value) -> crate::Result<Value> {
    crate::session().execute(RAW_SAVE_IMAGES, json!({"files": files, "options": options}))
}

fn import_doc(path: &Path) -> photocraft_doc::Document {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    photocraft_io::import(&path.file_name().unwrap().to_string_lossy(), &bytes).unwrap().document
}

/// Finds a property's text value (whether written as an attribute or as an element) in an XMP packet.
fn xmp_prop(xmp: &str, ns: &str, local: &str) -> Option<String> {
    let xml = xmp.trim_start_matches('\u{feff}');
    let doc = roxmltree::Document::parse(xml).unwrap_or_else(|e| panic!("invalid XMP: {e}\n{xmp}"));
    for node in doc.descendants().filter(|n| n.is_element()) {
        if let Some(val) = node.attribute((ns, local)) {
            return Some(val.to_string());
        }
        if node.tag_name().namespace() == Some(ns) && node.tag_name().name() == local {
            let text: String = node.descendants().filter(|n| n.is_text()).filter_map(|n| n.text()).map(str::trim).filter(|t| !t.is_empty()).collect();
            return Some(text);
        }
    }
    None
}

fn mean_brightness(doc: &photocraft_doc::Document) -> f32 {
    let flat = photocraft_compose::flatten(doc);
    flat.px.iter().map(|p| p[0] + p[1] + p[2]).sum::<f32>() / flat.px.len().max(1) as f32
}

#[test]
fn jpeg_saved_with_exposure_and_contrast_writes_crs_fields_and_keeps_raw_xmp() {
    let dir = tempfile::tempdir().unwrap();
    let raw = dir.path().join("photo.dng");
    std::fs::write(&raw, dng_with_xmp(Some(RAW_XMP.as_bytes()))).unwrap();

    let report = save(json!([{"path": raw, "settings": {"exposure": 1.0, "contrast": 20.0}}]), json!({"format": "jpeg"})).unwrap();
    assert_eq!(report["errors"], json!([]), "{report}");

    let jpg = dir.path().join("photo.jpg");
    let doc = import_doc(&jpg);
    let xmp = doc.metadata.xmp.as_deref().expect("saved JPEG carries XMP");

    assert_eq!(xmp_prop(xmp, CRS_NS, "Exposure2012").as_deref(), Some("+1.00"), "{xmp}");
    assert_eq!(xmp_prop(xmp, CRS_NS, "Contrast2012").as_deref(), Some("+20"), "{xmp}");
    assert_eq!(xmp_prop(xmp, CRS_NS, "AlreadyApplied").as_deref(), Some("True"), "{xmp}");

    let mut loaded = CameraRaw::default();
    let load_report = load(&mut loaded, xmp.as_bytes()).unwrap();
    assert!(load_report.ignored.is_empty(), "no unknown crs fields: {:?}", load_report.ignored);
    assert_eq!(loaded.exposure, 1.0);
    assert_eq!(loaded.contrast, 20.0);

    // Other XMP fields from the raw are preserved.
    assert_eq!(xmp_prop(xmp, TIFF_NS, "Make").as_deref(), Some("TestCam"), "{xmp}");
    assert_eq!(xmp_prop(xmp, EXIF_NS, "GPSLatitude").as_deref(), Some("37,46.494000N"), "{xmp}");
    assert_eq!(xmp_prop(xmp, DC_NS, "creator").as_deref(), Some("Jane Photographer"), "{xmp}");
    assert_eq!(xmp_prop(xmp, DC_NS, "rights").as_deref(), Some("Copyright 2026"), "{xmp}");
}

#[test]
fn jpeg_keeps_raw_xmp_when_adding_settings_would_exceed_app1_limit() {
    let resolution = 300;
    let dpi = Some(resolution as f32);
    // Pad the synthetic packet before its closing xpacket instruction, as raw XMP can be padded.
    let xmp = RAW_XMP.replace("<?xpacket end", &format!("{}<?xpacket end", " ".repeat(65_000 - RAW_XMP.len())));
    assert!(jpeg_xmp_fits(&xmp, dpi), "the original packet fits");
    let merged = merge_applied(Some(&xmp), &CameraRaw::default(), None);
    assert!(!jpeg_xmp_fits(&merged, dpi), "adding develop settings exceeds the limit");

    let dir = tempfile::tempdir().unwrap();
    let raw = dir.path().join("near-limit.dng");
    std::fs::write(&raw, dng_with_xmp(Some(xmp.as_bytes()))).unwrap();
    let report = save(json!([{"path": raw}]), json!({"format": "jpeg", "resolution": resolution})).unwrap();
    assert_eq!(report["errors"], json!([]), "{report}");

    let doc = import_doc(&dir.path().join("near-limit.jpg"));
    let saved = doc.metadata.xmp.as_deref().expect("saved JPEG keeps the original XMP");
    assert!(saved == xmp, "saved XMP differs from the original");
}

#[test]
fn jpeg_saved_with_default_settings_writes_default_crs_values() {
    let dir = tempfile::tempdir().unwrap();
    let raw = dir.path().join("default.dng");
    std::fs::write(&raw, dng_with_xmp(None)).unwrap();

    let report = save(json!([{"path": raw}]), json!({"format": "jpeg"})).unwrap();
    assert_eq!(report["errors"], json!([]), "{report}");

    let jpg = dir.path().join("default.jpg");
    let doc = import_doc(&jpg);
    let xmp = doc.metadata.xmp.as_deref().expect("saved JPEG carries XMP even when the raw had none");

    assert_eq!(xmp_prop(xmp, CRS_NS, "Exposure2012").as_deref(), Some("0.00"), "{xmp}");
    assert_eq!(xmp_prop(xmp, CRS_NS, "Contrast2012").as_deref(), Some("0"), "{xmp}");
    assert_eq!(xmp_prop(xmp, CRS_NS, "AlreadyApplied").as_deref(), Some("True"), "{xmp}");

    let mut loaded = CameraRaw::default();
    let load_report = load(&mut loaded, xmp.as_bytes()).unwrap();
    assert!(load_report.ignored.is_empty(), "{:?}", load_report.ignored);
    assert_eq!(loaded, CameraRaw::default());
}

#[test]
fn reopening_saved_jpeg_shows_saved_pixels_without_reapplying_settings() {
    let dir = tempfile::tempdir().unwrap();
    let raw = dir.path().join("bright.dng");
    std::fs::write(&raw, dng_with_xmp(Some(RAW_XMP.as_bytes()))).unwrap();
    let files = json!([{"path": raw, "settings": {"exposure": 1.0, "contrast": 20.0}}]);

    let jpg_report = save(files.clone(), json!({"format": "jpeg", "quality": 12})).unwrap();
    assert_eq!(jpg_report["errors"], json!([]), "{jpg_report}");
    let png_report = save(files, json!({"format": "png"})).unwrap();
    assert_eq!(png_report["errors"], json!([]), "{png_report}");

    let jpg = dir.path().join("bright.jpg");
    let png = dir.path().join("bright.png");

    let mut session = crate::session();
    session.execute("file.openAs", json!({"path": jpg})).unwrap();
    let opened_doc = &session.active().unwrap().doc;
    let opened_mean = mean_brightness(opened_doc);
    let png_mean = mean_brightness(&import_doc(&png));

    assert!(
        (opened_mean - png_mean).abs() < 0.05,
        "opened JPEG pixels match the developed PNG without re-applying Exposure +1: jpg={opened_mean}, png={png_mean}"
    );

    // Applying Exposure +1 and Contrast +20 a second time would brighten the picture noticeably.
    session.execute("filter.cameraRaw", json!({"exposure": 1.0, "contrast": 20.0})).unwrap();
    let doubled_mean = mean_brightness(&session.active().unwrap().doc);
    assert!(doubled_mean > opened_mean + 0.1, "re-applying settings would change pixels: opened={opened_mean}, doubled={doubled_mean}");
}

#[test]
fn non_jpeg_formats_do_not_add_crs_settings() {
    let dir = tempfile::tempdir().unwrap();
    let raw = dir.path().join("other.dng");
    std::fs::write(&raw, dng_with_xmp(Some(RAW_XMP.as_bytes()))).unwrap();
    let files = json!([{"path": raw, "settings": {"exposure": 1.0, "contrast": 20.0}}]);

    for (format, ext) in [("png", "png"), ("tiff", "tif")] {
        let report = save(files.clone(), json!({"format": format})).unwrap();
        assert_eq!(report["errors"], json!([]), "{format}: {report}");
        let doc = import_doc(&dir.path().join(format!("other.{ext}")));
        let xmp = doc.metadata.xmp.as_deref().expect("raw's existing XMP is still preserved");
        assert_eq!(xmp_prop(xmp, DC_NS, "rights").as_deref(), Some("Copyright 2026"), "{format}: {xmp}");
        assert_eq!(xmp_prop(xmp, CRS_NS, "Exposure2012"), None, "{format} should not add crs: settings: {xmp}");
    }
}

#[test]
fn stale_crs_in_raw_xmp_is_replaced_and_malformed_raw_xmp_does_not_fail() {
    let dir = tempfile::tempdir().unwrap();

    // Existing raw XMP carrying stale crs: values gets replaced by the actual develop settings.
    let stale_xmp = concat!(
        "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n",
        " <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n",
        "  <rdf:Description rdf:about=\"\"\n",
        "    xmlns:dc=\"http://purl.org/dc/elements/1.1/\"\n",
        "    xmlns:crs=\"http://ns.adobe.com/camera-raw-settings/1.0/\"\n",
        "    crs:Exposure2012=\"-3.00\"\n",
        "    crs:Contrast2012=\"-40\">\n",
        "   <dc:rights><rdf:Alt><rdf:li xml:lang=\"x-default\">Keep Me</rdf:li></rdf:Alt></dc:rights>\n",
        "  </rdf:Description>\n",
        " </rdf:RDF>\n",
        "</x:xmpmeta>",
    );
    let stale_raw = dir.path().join("stale.dng");
    std::fs::write(&stale_raw, dng_with_xmp(Some(stale_xmp.as_bytes()))).unwrap();
    let report = save(json!([{"path": stale_raw, "settings": {"exposure": 1.0, "contrast": 20.0}}]), json!({"format": "jpeg"})).unwrap();
    assert_eq!(report["errors"], json!([]), "{report}");
    let doc = import_doc(&dir.path().join("stale.jpg"));
    let xmp = doc.metadata.xmp.as_deref().unwrap();
    assert_eq!(xmp_prop(xmp, CRS_NS, "Exposure2012").as_deref(), Some("+1.00"), "{xmp}");
    assert_eq!(xmp_prop(xmp, CRS_NS, "Contrast2012").as_deref(), Some("+20"), "{xmp}");
    assert_eq!(xmp_prop(xmp, CRS_NS, "AlreadyApplied").as_deref(), Some("True"), "{xmp}");
    assert_eq!(xmp_prop(xmp, DC_NS, "rights").as_deref(), Some("Keep Me"), "{xmp}");

    // Malformed XMP in the raw never panics or fails the save.
    let bad_raw = dir.path().join("malformed.dng");
    std::fs::write(&bad_raw, dng_with_xmp(Some(b"<x:xmpmeta><unclosed"))).unwrap();
    let report = save(json!([{"path": bad_raw, "settings": {"exposure": 1.0}}]), json!({"format": "jpeg"})).unwrap();
    assert_eq!(report["errors"], json!([]), "{report}");
    assert!(dir.path().join("malformed.jpg").is_file());
}
