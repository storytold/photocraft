//! Package format selection follows the active document's saved format unless the caller supplies
//! an explicit package format. PSD/PSB inference is intentionally a documented `.pcraft` fallback
//! until the PSD writer can preserve external linked resources.

use super::*;

fn temp_dir(tag: &str) -> (tempfile::TempDir, String) {
    let root = tempfile::Builder::new().prefix(&format!("photocraft-package-format-{tag}-")).tempdir().unwrap();
    let path = root.path().to_string_lossy().replace('\\', "/");
    (root, path)
}

fn session_saved_as(path: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "#336699"})).unwrap();
    s.saved_to(path.to_owned());
    s
}

fn package(s: &mut Session, dir: &str, extra: Value) -> Value {
    let mut params = json!({"dir": dir});
    params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    s.execute("file.package", params).unwrap()
}

#[test]
fn package_uses_the_saved_pcraft_format_by_default() {
    let (_root, dir) = temp_dir("pcraft");
    let mut s = session_saved_as(&format!("{dir}/Artwork.pcraft"));
    let result = package(&mut s, &format!("{dir}/out"), json!({}));
    assert!(result["document"].as_str().unwrap().ends_with("Artwork Folder/Artwork.pcraft"));
    assert!(result["warnings"].as_array().unwrap().is_empty());
    assert!(std::path::Path::new(result["document"].as_str().unwrap()).is_file());
}

#[test]
fn package_preserves_a_saved_tiff_extension_by_default() {
    let (_root, dir) = temp_dir("tiff");
    let mut s = session_saved_as(&format!("{dir}/Artwork.tif"));
    let result = package(&mut s, &format!("{dir}/out"), json!({}));
    let document = result["document"].as_str().unwrap();
    assert!(document.ends_with("Artwork Folder/Artwork.tif"));
    assert!(std::path::Path::new(document).is_file());
    let replaced = package(&mut s, &format!("{dir}/out"), json!({"overwrite": true}));
    assert_eq!(replaced["document"], document);
}

#[test]
fn inferred_psd_package_falls_back_to_pcraft_with_a_warning() {
    let (_root, dir) = temp_dir("psd");
    let mut s = session_saved_as(&format!("{dir}/Artwork.psd"));
    let result = package(&mut s, &format!("{dir}/out"), json!({}));
    assert!(result["document"].as_str().unwrap().ends_with("Artwork Folder/Artwork.pcraft"));
    let warnings = result["warnings"].as_array().unwrap();
    assert!(warnings.iter().any(|warning| warning.as_str().unwrap().contains("cannot preserve external links")), "{warnings:?}");
}

#[test]
fn explicit_package_format_overrides_the_saved_format() {
    let (_root, dir) = temp_dir("override");
    let mut s = session_saved_as(&format!("{dir}/Artwork.pcraft"));
    let result = package(&mut s, &format!("{dir}/out"), json!({"format": "psd"}));
    assert!(result["document"].as_str().unwrap().ends_with("Artwork Folder/Artwork.psd"));
    assert!(std::path::Path::new(result["document"].as_str().unwrap()).is_file());
    assert!(result["warnings"].as_array().unwrap().iter().all(|warning| !warning.as_str().unwrap().contains("cannot preserve external links")));
}

#[test]
fn invalid_tiff_package_options_leave_no_output() {
    use photocraft_doc::{Affine, Layer, SmartObject, SmartSource};

    let (_root, dir) = temp_dir("invalid-tiff-options");
    let external = format!("{dir}/linked.png");
    let mut s = session_saved_as(&format!("{dir}/Artwork.tif"));
    crate::file_cmds::save_doc(&s.active().unwrap().doc, &external, None).unwrap();
    s.edit("Add external link", |doc, active| {
        let layer = Layer::new("Linked", LayerContent::Smart(SmartObject::new(SmartSource::Linked { path: external.clone() }, Affine::IDENTITY, None)));
        doc.insert_above(*active, layer);
        Ok(())
    })
    .unwrap();

    let dest = format!("{dir}/out");
    let error = s.execute("file.package", json!({"dir": dest, "tiffCompression": "jpeg"})).unwrap_err();
    assert!(error.to_string().contains("tiffCompression"), "{error}");
    assert!(!std::path::Path::new(&dest).exists(), "an invalid package must not copy the linked file");
}
