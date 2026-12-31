//! #27731: `Headless::save_all` takes every target up to its write before it writes the first, so a target that
//! is refused leaves all of them unwritten.

use photocraft_automation::Headless;
use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::{Document, Size};
use photocraft_engine::color_cmds::ColorExt;
use photocraft_io::ExportOptions;
use serde_json::json;

use crate::renderer_save::DiagnosingRenderer;

/// A session with one unsaved, edited document of two layers, which a flat file flattens with a warning, and a
/// renderer whose diagnostic every export drains into its warnings. `resolution_dpi` is the document's.
fn session_at(resolution_dpi: f32) -> Headless {
    let mut headless = Headless::trusted_local();
    let mut doc = Document::with_background("test", Size::new(32, 24), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let mut top = doc.layers[0].clone();
    top.name = "top".into();
    doc.layers.push(top);
    doc.resolution_dpi = resolution_dpi;
    headless.session.open_document(doc, None);
    headless.command_run("image.adjustments.invert", json!({})).unwrap();
    headless.set_renderer(Some(Box::new(DiagnosingRenderer { diagnostics: Vec::new() })));
    headless
}

fn session() -> Headless {
    session_at(72.0)
}

#[test]
fn a_target_that_is_refused_leaves_every_target_unwritten() {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    let (flat, native, unwritable) = (at("a.png"), at("a.pcraft"), at("a.xcf"));
    // The resolution of the document, the targets, and the position of the one that is refused.
    let cases = [
        // A format that is only read.
        (72.0, vec![&flat, &native, &unwritable], 2),
        // A `.pcraft` that does not encode: its manifest holds finite numbers only.
        (f32::INFINITY, vec![&flat, &native], 1),
    ];
    for (resolution_dpi, paths, refused) in cases {
        let mut headless = session_at(resolution_dpi);
        let targets: Vec<_> = paths.iter().map(|path| (path.as_path(), None)).collect();
        let stopped = headless.save_all(None, &targets, &ExportOptions::default()).unwrap_err();
        assert_eq!(stopped.at, refused, "{}", stopped.error);
        assert!(stopped.written.is_empty());
        assert!(!flat.exists() && !native.exists(), "a target was written before {} was refused", paths[refused].display());
        assert_eq!(headless.session.active().unwrap().path, None, "the document did not become the .pcraft file");
        // The PNG was encoded and is not written: what the renderer reported meanwhile stays for the caller.
        let kept = headless.drain_diagnostics();
        assert!(kept.iter().any(|d| d.contains("renderer diagnostic")), "{kept:?}");
    }
}

#[test]
fn every_target_is_written_and_the_session_ends_as_after_a_save_to_each() {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    let (flat, named, native) = (at("a.png"), at("b.bin"), at("a.pcraft"));
    let mut headless = session();
    assert!(headless.session.active().unwrap().is_dirty());
    let targets = [(flat.as_path(), None), (named.as_path(), Some("png")), (native.as_path(), None)];
    let saved = headless.save_all(None, &targets, &ExportOptions::default()).unwrap();
    let paths: Vec<&str> = saved.iter().filter_map(|result| result["path"].as_str()).collect();
    assert_eq!(paths, targets.map(|(path, _)| path.to_str().unwrap()), "one result for each target, in their order");
    assert!(saved[0]["warnings"].to_string().contains("flattened"), "{}", saved[0]);
    assert_eq!(std::fs::read(&flat).unwrap(), std::fs::read(&named).unwrap(), "a target's format overrides its extension");
    let state = headless.session.active().unwrap();
    assert_eq!(state.path.as_deref(), native.to_str(), "the layered file is the document's own");
    assert!(!state.is_dirty(), "and holds it as saved");
}

#[test]
fn a_write_that_fails_comes_with_the_targets_written_before_it() {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    let (first, under_a_file, last) = (at("a.png"), at("held").join("b.png"), at("c.png"));
    // The second target's folder is a file, which fails its write after every target was encoded.
    std::fs::write(at("held"), b"").unwrap();
    let mut headless = session();
    let targets = [(first.as_path(), None), (under_a_file.as_path(), None), (last.as_path(), None)];
    let stopped = headless.save_all(None, &targets, &ExportOptions::default()).unwrap_err();
    assert_eq!(stopped.at, 1, "{}", stopped.error);
    assert!(first.is_file() && !last.exists());
    assert_eq!(stopped.written.len(), 1);
    assert_eq!(stopped.written[0]["path"].as_str(), first.to_str());
    assert!(stopped.written[0]["warnings"].to_string().contains("flattened"), "{}", stopped.written[0]);
    // What the exports of the two targets that are not written reported is kept, each line once.
    let kept = headless.drain_diagnostics();
    assert_eq!(kept.iter().filter(|d| d.contains("flattened")).count(), 1, "{kept:?}");
}
