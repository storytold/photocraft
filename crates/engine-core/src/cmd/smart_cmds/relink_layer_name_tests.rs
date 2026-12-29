//! Relink only renames linked instances still named for the old file (#31757).

use super::*;

#[cfg(unix)]
#[test]
fn relink_uses_the_name_of_the_file_actually_rendered_for_a_cross_platform_path() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let png = photocraft_io::export(&s.active().unwrap().doc, "png", &Default::default()).unwrap().bytes;
    let first = dir.path().join("original.png");
    std::fs::write(&first, &png).unwrap();
    s.execute("file.placeLinked", json!({"path": first})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    let path = dir.path().join(r"weird\name.png");
    std::fs::write(&path, &png).unwrap();
    let relink = "layer.smartObjects.relinkToFile";
    // Document links use both separators even on Unix. The literal file does not satisfy this link.
    let before = s.active().unwrap().doc.layer(id).unwrap().name.clone();
    let err = s.execute(relink, json!({"path": path})).unwrap_err();
    assert!(err.to_string().contains("unavailable"), "{err}");
    assert_eq!(s.active().unwrap().doc.layer(id).unwrap().name, before);
    let nested = dir.path().join("weird");
    std::fs::create_dir(&nested).unwrap();
    std::fs::write(nested.join("name.png"), &png).unwrap();
    s.execute(relink, json!({"path": path})).unwrap();
    assert_eq!(s.active().unwrap().doc.layer(id).unwrap().name, "name");
    let next = dir.path().join("next.png");
    std::fs::write(&next, png).unwrap();
    s.execute(relink, json!({"path": next})).unwrap();
    assert_eq!(s.active().unwrap().doc.layer(id).unwrap().name, "next");
}

#[test]
fn relink_matches_the_decoded_file_name_in_both_directions() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let png = photocraft_io::export(&s.active().unwrap().doc, "png", &Default::default()).unwrap().bytes;
    let original = dir.path().join("original.png");
    let new = dir.path().join("New Art.png");
    std::fs::write(&original, &png).unwrap();
    std::fs::write(&new, &png).unwrap();
    s.execute("file.placeLinked", json!({"path": original})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    let path = new.to_string_lossy().replace('\\', "/").replace('%', "%25").replace(' ', "%20").replace('#', "%23");
    let url = format!("file:///{}", path.trim_start_matches('/'));
    let relink = "layer.smartObjects.relinkToFile";
    s.execute(relink, json!({"path":url})).unwrap();
    assert_eq!(s.active().unwrap().doc.layer(id).unwrap().name, "New Art");
    // Package relinks to temporary copies internally. That must not rename the layer.
    let saved = dir.path().join("art.pcraft").to_string_lossy().into_owned();
    crate::file_cmds::save_doc(&s.active().unwrap().doc, &saved, None).unwrap();
    s.active_mut().unwrap().path = Some(saved);
    let dest = dir.path().join("package");
    std::fs::create_dir(&dest).unwrap();
    let packaged = s.execute("file.package", json!({"dir":dest})).unwrap();
    let copy = photocraft_format::load_path(std::path::Path::new(packaged["document"].as_str().unwrap())).unwrap();
    assert_eq!(copy.layer(id).unwrap().name, "New Art");
    s.execute(relink, json!({"path":original})).unwrap();
    assert_eq!(s.active().unwrap().doc.layer(id).unwrap().name, "original");
}

#[test]
fn relink_renames_exact_file_stems_with_the_link_in_one_step() {
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("art.v1.png");
    let new = dir.path().join("print.v2.png");
    for linked in [true, false] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        // Generate the linked file from the new blank document.
        let png = photocraft_io::export(&s.active().unwrap().doc, "png", &Default::default()).unwrap().bytes;
        if linked {
            std::fs::write(&old, png).unwrap();
            s.execute("file.placeLinked", json!({"path": old})).unwrap();
            std::fs::rename(&old, &new).unwrap();
        } else {
            std::fs::write(&new, &png).unwrap();
            crate::file_cmds::place_bytes(&mut s, "art.v1.png", png, None, &json!({"smartObject": true})).unwrap();
        }
        let first = s.active().unwrap().active_layer.unwrap();
        let mut ids = vec![first];
        for name in ["art.v1", "art.v1 copy", "Art.v1", "Cover"] {
            let copy = s.execute("layer.duplicate", json!({"layer": first.0})).unwrap();
            let id = LayerId(copy["layer"].as_u64().unwrap());
            s.execute("layer.setProps", json!({"layer": id.0, "name": name})).unwrap();
            ids.push(id);
        }
        let names = |s: &Session| ids.iter().map(|&id| s.active().unwrap().doc.layer(id).unwrap().name.clone()).collect::<Vec<_>>();
        let before = names(&s);
        let steps = s.active().unwrap().history.past_len();
        s.execute("layer.smartObjects.relinkToFile", json!({"layer": first.0, "path": new})).unwrap();
        let expected = if linked { "print.v2" } else { "art.v1" };
        assert_eq!(names(&s), [expected, expected, "art.v1 copy", "Art.v1", "Cover"]);
        let history = &s.active().unwrap().history;
        assert_eq!(history.past_len(), steps + 1);
        assert_eq!(history.undo_label(), Some("Relink to File"));
        s.undo();
        assert_eq!(names(&s), before);
    }
}
