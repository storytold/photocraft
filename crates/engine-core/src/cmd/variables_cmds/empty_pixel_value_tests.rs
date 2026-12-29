use super::*;

fn deny_replacement_reads(command: &str, params: &Value) -> Result<()> {
    if command == APPLY && params.get("path").is_some() {
        return Err(EngineError::Other("replacement read denied".into()));
    }
    Ok(())
}

#[test]
fn do_not_replace_keeps_the_photo_in_preview_apply_and_export() {
    let (mut s, photo, badge, title) = session();
    set_two(&mut s, "");
    let before = doc(&s).clone();
    let (steps, _) = history(&s);
    let check = |applied: &Document| {
        assert_eq!(applied.layer(photo), before.layer(photo), "the photo keeps its pixels and bounds");
        assert!(!applied.layer(badge).unwrap().visible, "the visibility value still applies");
        let LayerContent::Text(t) = &applied.layer(title).unwrap().content else { panic!("expected text") };
        assert_eq!(t.text, "New");
    };

    check(&data_set_preview(&s, 0).unwrap());
    assert_eq!(doc(&s), &before);

    // An empty value needs no file access, so the same set must work under a read restriction.
    s.authorize = Some(deny_replacement_reads);
    check(&data_set_preview(&s, 0).unwrap());
    let output = tempfile::tempdir().unwrap();
    let report = s.execute("file.export.dataSetsAsFiles", json!({"dir": output.path()})).unwrap();
    assert_eq!(report["count"], 1);
    let path = report["files"][0].as_str().unwrap();
    let written = photocraft_io::import(path, &std::fs::read(path).unwrap()).unwrap().document;
    let original_photo = before.layer(photo).unwrap().surface().unwrap();
    let exported_photo = written.layers.iter().find(|l| l.name == "photo").unwrap().surface().unwrap();
    let bounds = original_photo.content_bounds();
    assert_eq!(exported_photo.content_bounds(), bounds);
    assert_eq!(exported_photo.read_region(bounds), original_photo.read_region(bounds));
    assert!(!written.layers.iter().find(|l| l.name == "badge").unwrap().visible);
    let LayerContent::Text(t) = &written.layers.iter().find(|l| l.name == "title").unwrap().content else { panic!("expected exported text") };
    assert_eq!(t.text, "New");
    assert_eq!(doc(&s), &before, "preview and export do not apply the set to the source document");
    assert_eq!(history(&s).0, steps);

    s.execute(APPLY, json!({"name": "Two"})).unwrap();
    check(doc(&s));
    assert_eq!(doc(&s).variables.active, Some(0));
    assert_eq!(history(&s).0, steps + 1);
    assert!(s.undo());
    assert_eq!(doc(&s).layers, before.layers);
}

#[test]
fn whitespace_and_long_pixel_paths_still_fail_and_require_authorization() {
    let (mut s, ..) = session();
    for path in [" ".to_string(), "a".repeat(4096)] {
        set_two(&mut s, &path);
        let before = doc(&s).clone();
        let (steps, _) = history(&s);
        s.authorize = None;
        assert!(data_set_preview(&s, 0).unwrap_err().to_string().contains(&path));

        s.authorize = Some(deny_replacement_reads);
        assert!(data_set_preview(&s, 0).unwrap_err().to_string().contains("replacement read denied"));
        assert!(s.execute(APPLY, json!({"name": "Two"})).unwrap_err().to_string().contains("replacement read denied"));
        assert_eq!(doc(&s), &before);
        assert_eq!(history(&s).0, steps);
    }
}
