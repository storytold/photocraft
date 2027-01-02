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

#[test]
fn replace_contents_reads_the_old_name_a_psd_records_for_its_uuid() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let png = photocraft_io::export(&s.active().unwrap().doc, "png", &Default::default()).unwrap().bytes;
    crate::file_cmds::place_bytes(&mut s, "red.v1.png", png.clone(), None, &json!({"smartObject": true})).unwrap();
    let psd = photocraft_io::export(&s.active().unwrap().doc, "psd", &Default::default()).unwrap().bytes;
    let embedded = photocraft_io::import("reopened.psd", &psd).unwrap().document;
    // The same document with the file kept outside it, as an external item.
    let mut external = embedded.clone();
    let id = external.walk().into_iter().find(|(_, _, l)| matches!(l.content, LayerContent::Smart(_))).unwrap().2.id;
    let SmartSource::Linked { path } = &smart(&external, id).unwrap().source else { panic!("PSD import keeps the uuid as the path") };
    let link =
        photocraft_io::linked::LibraryLink { element_reference: "asset".into(), name: "red".into(), library_name: "library".into(), date_modified: None };
    let item = photocraft_io::linked::encode_library_linked_file(path, "red.v1.png", &link);
    external.metadata.psd_global_blocks = vec![(*b"8BIM", *b"lnkE", Arc::new(item))];
    for doc in [embedded, external] {
        s.add_document(doc, None);
        replace_contents_bytes(&mut s, id, "green.png", png.clone()).unwrap();
        assert_eq!(s.active().unwrap().doc.layer(id).unwrap().name, "green");
    }
}

#[test]
fn a_backslash_in_an_embedded_file_name_is_part_of_the_name() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let png = photocraft_io::export(&s.active().unwrap().doc, "png", &Default::default()).unwrap().bytes;
    crate::file_cmds::place_bytes(&mut s, "red.png", png.clone(), None, &json!({"smartObject": true})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    for (file, layer) in [("weird\\name.png", "weird\\name"), ("green.png", "green")] {
        replace_contents_bytes(&mut s, id, file, png.clone()).unwrap();
        assert_eq!(s.active().unwrap().doc.layer(id).unwrap().name, layer);
    }
}
