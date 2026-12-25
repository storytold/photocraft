use super::*;

#[test]
fn replace_contents_updates_only_leading_file_stems_in_one_edit() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let png = photocraft_io::export(&s.active().unwrap().doc, "png", &Default::default()).unwrap().bytes;
    crate::file_cmds::place_bytes(&mut s, "café.v1.png", png.clone(), None, &json!({"smartObject": true})).unwrap();
    let first = s.active().unwrap().active_layer.unwrap();
    let mut ids = vec![first];
    for name in ["café.v1 copy", "Foo", "SO-plain", "my café.v1"] {
        let copy = s.execute("layer.duplicate", json!({"layer": first.0})).unwrap();
        let id = LayerId(copy["layer"].as_u64().unwrap());
        s.execute("layer.setProps", json!({"layer": id.0, "name": name})).unwrap();
        ids.push(id);
    }
    let names = |s: &Session| ids.iter().map(|&id| s.active().unwrap().doc.layer(id).unwrap().name.clone()).collect::<Vec<_>>();
    let before = names(&s);
    let steps = s.active().unwrap().history.past_len();
    for fit in [Fit::Contents, Fit::None] {
        replace_contents_fit(&mut s, first, "green.v2.png", png.clone(), fit).unwrap();
        assert_eq!(names(&s), ["green.v2", "green.v2 copy", "Foo", "SO-plain", "my café.v1"]);
        let history = &s.active().unwrap().history;
        assert_eq!(history.past_len(), steps + 1);
        assert_eq!(history.undo_label(), Some("Replace Contents"));
        s.undo();
        assert_eq!(names(&s), before);
    }
}
