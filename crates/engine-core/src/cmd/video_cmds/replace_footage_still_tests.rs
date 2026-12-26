use super::*;

#[test]
fn replace_footage_requires_a_number_for_a_lone_still() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("take2");
    std::fs::create_dir(&folder).unwrap();
    let still = folder.join("still.png");
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    let png = photocraft_io::export(&s.active().unwrap().doc, "png", &photocraft_io::ExportOptions::default()).unwrap();
    std::fs::write(&still, png.bytes).unwrap();

    s.execute("layer.videoLayers.newVideoLayerFromFile", json!({"path": still})).unwrap();
    s.execute("layer.videoLayers.duplicateFrame", json!({})).unwrap();
    let before = s.active().unwrap();
    let (doc, history) = (before.doc.clone(), before.history.past_len());
    let cmd = "layer.videoLayers.replaceFootage";
    let err = s.execute(cmd, json!({"path": still})).unwrap_err().to_string();
    assert!(err.contains("numbered series"), "{err}");
    let after = s.active().unwrap();
    assert!(std::sync::Arc::ptr_eq(&doc, &after.doc));
    assert_eq!(after.history.past_len(), history);

    // The name is refused before decoding: a still that cannot decode gets the same answer.
    let broken = dir.path().join("broken.png");
    std::fs::write(&broken, b"\x89PNG\r\n\x1a\n").unwrap();
    let err = s.execute(cmd, json!({"path": broken})).unwrap_err().to_string();
    assert!(err.contains("numbered series"), "{err}");

    // A folder is a sequence even when only one frame is present.
    assert_eq!(s.execute(cmd, json!({"path": folder})).unwrap()["frames"], 1);
    let numbered = folder.join("still01.png");
    std::fs::rename(still, &numbered).unwrap();
    assert_eq!(s.execute(cmd, json!({"path": numbered})).unwrap()["frames"], 1);
}
