//! Image Processor's Copyright Info (#13901): every result carries the text as a copyrighted work.
use std::sync::Arc;

use photocraft_algo::exif::{CameraInfo, build, file_tag_rows, read};
use photocraft_doc::Document;
use serde_json::{Value, json};

use super::super::read_file_info;
use crate::Session;

const TEXT: &str = "© 2026 Example Studio";

type TestResult<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn reimported(path: &str) -> TestResult<Document> {
    Ok(photocraft_io::import(path, &std::fs::read(path)?)?.document)
}

/// The EXIF Copyright tag (IFD0 0x8298) of `doc`, if it has one.
fn exif_copyright(doc: &Document) -> Option<String> {
    let exif = doc.metadata.exif.as_deref()?;
    let body = exif.strip_prefix(b"Exif\0\0").unwrap_or(exif);
    file_tag_rows(body).into_iter().find(|row| row.group == "TIFF" && row.tag == 0x8298).map(|row| row.value)
}

/// A document whose EXIF holds camera fields, as a photo straight from a camera does.
fn camera_document(s: &mut Session, camera: &CameraInfo) -> crate::Result<()> {
    s.execute("file.new", json!({"name": "Photo", "width": 24, "height": 16, "background": "#808080"}))?;
    let exif = Arc::new(build(camera));
    s.edit("Camera", |doc, _| {
        doc.metadata.exif = Some(exif);
        Ok(())
    })?;
    Ok(())
}

/// The files a run wrote; a run that reports errors has none.
fn files(result: &Value) -> Vec<String> {
    assert!(result["errors"].as_array().is_some_and(Vec::is_empty), "{result}");
    result["files"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect()
}

#[test]
fn copyright_info_marks_every_result_and_keeps_the_camera_tags_and_the_source() {
    let camera = CameraInfo { make: Some("Generic".into()), model: Some("Camera 1".into()), f_number: Some(8.0), ..Default::default() };
    // The one-format form and the per-format form (JPEG, PSD and TIFF together) both take it.
    for formats in [json!({"format": "jpg"}), json!({"jpeg": {}, "psd": {}, "tiff": {}})] {
        let dir = tempfile::tempdir().unwrap();
        let mut s = crate::session();
        camera_document(&mut s, &camera).unwrap();
        let before = s.active().unwrap().doc.clone();
        let mut params = json!({"source": "current", "output": dir.path(), "copyright": TEXT});
        params.as_object_mut().unwrap().extend(formats.as_object().unwrap().clone());
        let written = files(&s.execute("file.scripts.imageProcessor", params).unwrap());
        assert!(!written.is_empty());
        for path in &written {
            let doc = reimported(path).unwrap();
            let info = read_file_info(doc.metadata.xmp.as_deref());
            assert_eq!(info["copyright"], TEXT, "{path}: Copyright Notice");
            assert_eq!(info["copyrightStatus"], "copyrighted", "{path}: Copyright Status");
            if !path.ends_with(".psd") {
                assert_eq!(exif_copyright(&doc).as_deref(), Some(TEXT), "{path}: EXIF Copyright");
                let kept = read(doc.metadata.exif.as_deref().unwrap());
                assert_eq!((kept.make, kept.model, kept.f_number), (camera.make.clone(), camera.model.clone(), camera.f_number), "{path}: camera tags");
            }
        }
        assert!(Arc::ptr_eq(&s.active().unwrap().doc, &before), "the source document is not changed");
    }
}

#[test]
fn blank_copyright_info_keeps_the_sources_own_copyright() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    s.execute("file.new", json!({"name": "Owned", "width": 8, "height": 8})).unwrap();
    s.execute("file.fileInfo", json!({"copyright": "Earlier owner", "copyrightStatus": "publicDomain"})).unwrap();
    let written =
        files(&s.execute("file.scripts.imageProcessor", json!({"source": "current", "output": dir.path(), "format": "jpg", "copyright": "  "})).unwrap());
    let doc = reimported(&written[0]).unwrap();
    let info = read_file_info(doc.metadata.xmp.as_deref());
    assert_eq!(info["copyright"], "Earlier owner");
    assert_eq!(info["copyrightStatus"], "publicDomain");
    assert_eq!(exif_copyright(&doc), None);
}

#[test]
fn copyright_replaces_an_earlier_exif_copyright_in_either_byte_order() {
    // An Exif-prefixed big-endian block whose IFD0 already holds a Copyright entry and a next-IFD link.
    let mut exif = b"Exif\0\0MM\0\x2a\0\0\0\x08".to_vec();
    exif.extend([0, 1, 0x82, 0x98, 0, 2, 0, 0, 0, 3, b'o', b'l', 0, 0, 0, 0, 0, 0]);
    let replaced = super::exif_with_copyright(Some(&exif), TEXT);
    assert!(replaced.starts_with(b"Exif\0\0MM"), "the prefix and byte order are kept");
    let rows = file_tag_rows(&replaced[6..]);
    let copyright: Vec<_> = rows.iter().filter(|row| row.tag == 0x8298).collect();
    assert_eq!(copyright.len(), 1, "{rows:?}");
    assert_eq!(copyright[0].value, TEXT);
    // A block no reader understands is replaced by one with the Copyright tag alone.
    let fresh = super::exif_with_copyright(Some(b"nonsense"), "ab");
    assert_eq!(file_tag_rows(&fresh).iter().find(|row| row.tag == 0x8298).map(|row| row.value.as_str()), Some("ab"));
}
