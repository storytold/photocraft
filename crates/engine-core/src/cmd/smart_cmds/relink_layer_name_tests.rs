//! Relink only renames linked instances still named for the old file (#31757).

use super::*;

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
