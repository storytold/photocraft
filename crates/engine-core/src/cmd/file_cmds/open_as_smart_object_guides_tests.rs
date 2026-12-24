//! File › Open as Smart Object brings the file's guides into the new document (#28388).

use super::*;

/// A PSD with guides in both directions and two layer comps, made with the engine's own save.
fn write_psd(name: &str) -> String {
    let dir = std::env::temp_dir().join(format!("photocraft-open-as-so-guides-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 120, "height": 90})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    for (orientation, position) in [("vertical", 30), ("vertical", 75), ("horizontal", 20)] {
        s.execute("view.newGuide", json!({"orientation": orientation, "position": position})).unwrap();
    }
    let mut doc = Document::clone(&s.active().unwrap().doc);
    let states = photocraft_doc::comps::capture_states(&doc);
    doc.layer_comps = [(1, "One"), (2, "Two")]
        .map(|(id, name)| photocraft_doc::LayerComp {
            id,
            name: name.into(),
            comment: String::new(),
            apply_visibility: true,
            apply_position: true,
            apply_appearance: true,
            states: states.clone(),
        })
        .into();
    let path = dir.join(name).to_string_lossy().into_owned();
    save_doc(&doc, &path, None).unwrap();
    path
}

#[test]
fn the_guides_of_the_file_come_along_and_its_layer_comps_do_not() {
    let path = write_psd("guides.psd");
    let file = photocraft_io::import("guides.psd", &std::fs::read(&path).unwrap()).unwrap().document;
    assert_eq!((file.guides.vertical.len(), file.guides.horizontal.len()), (2, 1), "the file has guides to copy");
    assert_eq!(file.layer_comps.len(), 2, "and layer comps to leave");

    let mut s = crate::session();
    s.execute("edit.colorSettings", json!({"askOnMismatch": false})).unwrap();
    s.execute("file.openAsSmartObject", json!({"path": path})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.doc.guides, file.guides);
    assert!(st.doc.layer_comps.is_empty());
    assert_eq!(st.history.entries(), ["Open As Smart Object"], "the guides are no step of their own");
    assert_eq!(st.snapshots().first().unwrap().doc.guides, file.guides, "the opening snapshot has them too");
}
