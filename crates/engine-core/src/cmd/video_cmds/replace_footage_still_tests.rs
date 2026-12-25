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

#[test]
fn a_refused_replace_footage_leaves_a_moved_floating_selection_floating() {
    let dir = tempfile::tempdir().unwrap();
    let still = dir.path().join("still.png");
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    let png = photocraft_io::export(&s.active().unwrap().doc, "png", &photocraft_io::ExportOptions::default()).unwrap();
    std::fs::write(&still, png.bytes).unwrap();
    s.execute("layer.videoLayers.newVideoLayerFromFile", json!({"path": still})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 4, "height": 4})).unwrap();
    s.execute("select.float", json!({"dx": 1})).unwrap();
    let before = s.active().unwrap();
    let (doc, history) = (before.doc.clone(), before.history.past_len());
    let float = crate::float_cmds::floating(before).expect("the moved piece floats").clone();

    // The name refusal, a file that cannot be read and missing params all replace nothing.
    let cmd = "layer.videoLayers.replaceFootage";
    for params in [json!({"path": still}), json!({"path": dir.path().join("missing01.png")}), json!({})] {
        assert!(s.execute(cmd, params.clone()).is_err(), "{params}");
        let after = s.active().unwrap();
        assert!(std::sync::Arc::ptr_eq(&doc, &after.doc), "{params}");
        assert_eq!(after.history.past_len(), history, "{params}");
        let pending = crate::float_cmds::floating(after).unwrap_or_else(|| panic!("{params}: the piece still floats"));
        assert_eq!((pending.layer, pending.offset), (float.layer, float.offset), "{params}");
    }

    // A replacement that succeeds still drops the piece first.
    let numbered = dir.path().join("still01.png");
    std::fs::rename(still, &numbered).unwrap();
    s.execute(cmd, json!({"path": numbered})).unwrap();
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_none());
}
