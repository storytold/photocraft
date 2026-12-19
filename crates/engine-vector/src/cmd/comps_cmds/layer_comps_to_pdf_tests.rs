//! File > Export > Layer Comps to PDF: one page per comp, slideshow settings, and what the run leaves behind (#17352).

use super::*;

/// A 200 x 150 document at 72 ppi with three comps A, B and C, left on a state no comp shows.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 150})).unwrap();
    for name in ["A", "B", "C"] {
        s.execute("layerComp.new", json!({"name": name})).unwrap();
    }
    s
}

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("photocraft-comps-pdf-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn export(s: &mut Session, dir: &std::path::Path, name: &str, params: Value) -> Result<(String, String)> {
    let mut p = params;
    p["path"] = json!(dir.join(name).to_string_lossy());
    let r = s.execute("file.export.layerCompsToPdf", p)?;
    let file = r["file"].as_str().unwrap().to_string();
    let text = String::from_utf8_lossy(&std::fs::read(&file).unwrap()).into_owned();
    Ok((file, text))
}

fn count(text: &str, needle: &str) -> usize {
    text.matches(needle).count()
}

fn history(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

#[test]
fn every_comp_is_a_page_the_size_of_the_canvas() {
    let dir = temp_dir("pages");
    let mut s = session();
    let (_, text) = export(&mut s, &dir, "all", json!({})).unwrap();
    assert_eq!(count(&text, "/Type /Page /Parent"), 3);
    assert!(text.contains("/MediaBox [0 0 200.000 150.000]") && text.contains("/CropBox [0 0 200.000 150.000]"));
    assert_eq!(count(&text, "/Rotate 0"), 3);
    // A higher resolution makes a smaller page.
    s.edit("dpi", |doc, _| {
        doc.resolution_dpi = 144.0;
        Ok(())
    })
    .unwrap();
    let (_, text) = export(&mut s, &dir, "dense", json!({})).unwrap();
    assert!(text.contains("/MediaBox [0 0 100.000 75.000]"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn only_the_chosen_comps_are_pages() {
    let dir = temp_dir("chosen");
    let mut s = session();
    let ids: Vec<u64> = s.execute("layerComp.list", json!({})).unwrap()["comps"].as_array().unwrap().iter().map(|c| c["id"].as_u64().unwrap()).collect();
    let (_, text) = export(&mut s, &dir, "two", json!({"comps": [ids[2], ids[0]]})).unwrap();
    assert_eq!(count(&text, "/Type /Page /Parent"), 2);
    // Without a selection to send, Selected Layer Comps Only is the last applied comp: one page.
    let (_, text) = export(&mut s, &dir, "one", json!({"selectedOnly": true})).unwrap();
    assert_eq!(count(&text, "/Type /Page /Parent"), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_timer_is_a_whole_number_of_seconds_on_every_page_and_the_document_opens_full_screen() {
    let dir = temp_dir("timer");
    let mut s = session();
    for (seconds, written) in [(json!(3), "3"), (json!(2.5), "2"), (json!(0), "0"), (json!(-3), "-3"), (json!(99999), "32768")] {
        let (_, text) = export(&mut s, &dir, "t", json!({"advance": true, "seconds": seconds})).unwrap();
        assert_eq!(count(&text, &format!("/Dur {written} ")), 3, "{seconds}");
        assert!(text.contains("/PageMode /FullScreen"), "{seconds}");
        assert_eq!(count(&text, "/Trans << /S /R >>"), 3, "{seconds}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn without_a_timer_there_is_no_duration_and_no_full_screen() {
    let dir = temp_dir("loop");
    let mut s = session();
    let (_, plain) = export(&mut s, &dir, "p", json!({"advance": false})).unwrap();
    assert!(!plain.contains("/Dur") && !plain.contains("/PageMode"));
    assert_eq!(count(&plain, "/Trans << /S /R >>"), 3, "the transition is written in every run");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_loop_request_is_reported_as_unsupported_and_nothing_pretends_to_loop() {
    let dir = temp_dir("loopwarn");
    let mut s = session();
    let path = dir.join("l").to_string_lossy().into_owned();
    let r = s.execute("file.export.layerCompsToPdf", json!({"path": path, "advance": false, "loop": true})).unwrap();
    let warnings = r["warnings"].as_array().unwrap();
    assert!(warnings.iter().any(|w| w.as_str().is_some_and(|w| w.contains("loop") && w.contains("not supported"))), "{r}");
    let text = String::from_utf8_lossy(&std::fs::read(r["file"].as_str().unwrap()).unwrap()).into_owned();
    assert!(!text.contains("Loop") && !text.contains("PCSlideshow") && !text.contains("/PageMode"));
    let r = s.execute("file.export.layerCompsToPdf", json!({"path": path})).unwrap();
    assert!(r["warnings"].as_array().unwrap().is_empty(), "no warning without a loop request");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_document_ends_on_the_last_exported_comp_with_one_step_per_comp_and_is_not_saved() {
    let dir = temp_dir("after");
    let mut s = session();
    let before = history(&s);
    export(&mut s, &dir, "after", json!({})).unwrap();
    assert_eq!(history(&s), before + 3);
    let doc = &s.active().unwrap().doc;
    assert_eq!(doc.last_applied_comp, doc.layer_comps.last().map(|c| c.id));
    assert!(!dir.join("after").exists(), "only the .pdf is written");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_extension_is_added_once_and_an_existing_file_is_replaced() {
    let dir = temp_dir("names");
    let mut s = session();
    for (given, written) in [("sel", "sel.pdf"), ("ext.txt", "ext.txt.pdf"), ("kept.pdf", "kept.pdf")] {
        let (file, _) = export(&mut s, &dir, given, json!({})).unwrap();
        assert!(file.ends_with(written), "{file}");
    }
    std::fs::write(dir.join("old.pdf"), b"old").unwrap();
    let (_, text) = export(&mut s, &dir, "old", json!({})).unwrap();
    assert!(text.starts_with("%PDF"));
    // A folder's name gives `<folder>.pdf` beside it.
    let folder = dir.join("shot");
    std::fs::create_dir_all(&folder).unwrap();
    let r = s.execute("file.export.layerCompsToPdf", json!({"path": folder.to_string_lossy()})).unwrap();
    assert!(r["file"].as_str().unwrap().ends_with("shot.pdf") && dir.join("shot.pdf").is_file());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bad_input_is_an_error_that_writes_nothing_and_leaves_the_history_alone() {
    let dir = temp_dir("errors");
    let mut s = session();
    let before = history(&s);
    let good = dir.join("x").to_string_lossy().into_owned();
    let missing = dir.join("nosuchdir").join("x").to_string_lossy().into_owned();
    for params in [
        json!({}),
        json!({"path": ""}),
        json!({"path": missing}),
        json!({"path": good, "seconds": "abc"}),
        json!({"path": good, "seconds": null, "comps": [999_999]}),
        json!({"path": good, "comps": []}),
        json!({"path": good, "comps": "all"}),
    ] {
        assert!(s.execute("file.export.layerCompsToPdf", params.clone()).is_err(), "{params}");
    }
    assert_eq!(history(&s), before);
    assert!(!dir.join("nosuchdir").exists() && !dir.join("x.pdf").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn selected_only_without_any_comp_applied_is_an_error() {
    let dir = temp_dir("none");
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 20, "height": 20})).unwrap();
    assert!(s.execute("file.export.layerCompsToPdf", json!({"path": dir.join("a").to_string_lossy()})).is_err(), "disabled without comps");
    s.execute("layerComp.new", json!({"name": "A"})).unwrap();
    s.edit("forget", |doc, _| {
        doc.last_applied_comp = None;
        Ok(())
    })
    .unwrap();
    assert!(s.execute("file.export.layerCompsToPdf", json!({"path": dir.join("a").to_string_lossy(), "selectedOnly": true})).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}
