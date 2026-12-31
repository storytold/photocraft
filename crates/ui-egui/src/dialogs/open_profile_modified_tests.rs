//! Which answers to a colour profile question leave the opened document modified, so that closing
//! asks to save (#30907): a conversion under Preserve Embedded Profiles, and the working space
//! assigned to a file without a profile. The other answers, and a silent open, do not.

use std::sync::{Arc, Mutex};

use egui_kittest::Harness;
use photocraft_doc::{Color, ColorMode, Document, SampleType, Size};
use photocraft_engine::color_cmds::ColorExt;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::profile_open_tests::{adobe_png, answer_with, harness, profile, settle};

type App = Harness<'static, Box<PhotocraftApp>>;

/// A BMP, which holds no profile (a PNG of an untagged document says it is sRGB).
fn untagged_bmp() -> Vec<u8> {
    let d = Document::with_background("t", Size::new(8, 8), ColorMode::Rgb, SampleType::U8, Color::rgba(0.2, 0.6, 0.9, 1.0));
    photocraft_io::export(&d, "t.bmp", &Default::default()).unwrap().bytes
}

fn settings(h: &mut App, v: Value) {
    h.state_mut().run("edit.colorSettings", v).unwrap();
}

/// Opens a file with or without a profile and gives `answer` in the profile dialog, or expects no question with `None`.
fn opened(h: &mut App, tagged: bool, answer: Option<&str>) {
    let (path, bytes) = if tagged { ("/pics/a.png", adobe_png()) } else { ("/pics/a.bmp", untagged_bmp()) };
    h.state_mut().open_file(path, &bytes).unwrap();
    settle(h);
    if let Some(answer) = answer {
        assert!(h.state().session.documents().is_empty(), "held for the question");
        answer_with(h, answer, false);
    }
    assert_eq!(h.state().session.documents().len(), 1, "opened, with no question left");
}

/// Closes the document as File › Close does: whether it asks first.
fn close_asks(h: &mut App) -> bool {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "file.close", json!({})).unwrap();
    settle(h);
    let asks = h.state().discard.is_some();
    assert_eq!(h.state().session.documents().len(), usize::from(asks), "a document that asks stays open");
    asks
}

#[test]
fn an_answer_that_changes_the_file_makes_closing_ask() {
    for background in [false, true] {
        for (policy, tagged, answer) in [("preserve", true, "convertToWorking"), ("preserve", false, "assignWorking"), ("off", false, "assignWorking")] {
            let mut h = harness(background);
            settings(&mut h, json!({"policyRgb": policy, "askOnMismatch": true, "askOnMissing": true}));
            opened(&mut h, tagged, Some(answer));
            let case = format!("background {background}, policy {policy}: {answer}");
            let st = h.state().session.active().unwrap();
            assert!(st.is_dirty(), "{case}");
            assert_eq!(st.history.entries().len(), 1, "{case}: the answer is no step of its own");
            assert!(close_asks(&mut h), "{case}: closing asks to save");
        }
    }
}

#[test]
fn other_answers_and_silent_opens_leave_the_file_unmodified() {
    for background in [false, true] {
        for (policy, tagged, answer) in [
            ("preserve", true, "useEmbedded"),
            ("off", true, "useEmbedded"),
            ("convert", true, "useEmbedded"),
            ("convert", true, "convertToWorking"),
            ("off", true, "discard"),
            ("preserve", false, "leaveAsIs"),
            // Not measured in the reference application: unmodified, as before #30907.
            ("off", true, "convertToWorking"),
            ("preserve", true, "discard"),
            ("convert", true, "discard"),
        ] {
            let mut h = harness(background);
            settings(&mut h, json!({"policyRgb": policy, "askOnMismatch": true, "askOnMissing": true}));
            opened(&mut h, tagged, Some(answer));
            let case = format!("background {background}, policy {policy}: {answer}");
            assert!(!h.state().session.active().unwrap().is_dirty(), "{case}");
            assert!(!close_asks(&mut h), "{case}: closes without a question");
        }
        // No question at all: the policy alone converts, discards or assigns.
        for policy in ["preserve", "off", "convert"] {
            for tagged in [true, false] {
                let mut h = harness(background);
                settings(&mut h, json!({"policyRgb": policy, "askOnMismatch": false, "askOnMissing": false, "workingRgb": "display-p3"}));
                opened(&mut h, tagged, None);
                assert!(!close_asks(&mut h), "background {background}, policy {policy}, tagged {tagged}: a silent open");
            }
        }
    }
}

/// With "Remember this choice" the files asked about before the choice are answered by it; a file
/// opened later only follows the new policy.
#[test]
fn a_remembered_answer_changes_the_waiting_files_and_not_the_later_ones() {
    let mut h = harness(false);
    for name in ["a.png", "b.png"] {
        h.state_mut().open_file(&format!("/pics/{name}"), &adobe_png()).unwrap();
    }
    settle(&mut h);
    answer_with(&mut h, "convertToWorking", true);
    h.state_mut().open_file("/pics/c.png", &adobe_png()).unwrap();
    settle(&mut h);
    let docs: Vec<_> = h.state().session.documents().iter().map(|st| (st.doc.name.clone(), st.is_dirty())).collect();
    assert_eq!(docs, [("a.png".to_owned(), true), ("b.png".to_owned(), true), ("c.png".to_owned(), false)]);
    assert!(h.state().session.color().open_question(&h.state().session.documents()[2].doc).is_none());
}

#[test]
fn saving_a_converted_file_makes_it_unmodified() {
    for background in [false, true] {
        let mut h = harness(background);
        // Not sRGB, which a PNG without a profile stands for.
        settings(&mut h, json!({"workingRgb": "display-p3"}));
        let written = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&written);
        let services = &mut h.state_mut().services;
        services.export =
            Some(Box::new(|doc, path, _| photocraft_io::export(doc, path, &Default::default()).map(|r| (r.bytes, r.warnings)).map_err(|e| e.to_string())));
        services.write = Some(Box::new(move |_, bytes| {
            *sink.lock().unwrap() = bytes.to_vec();
            Ok(())
        }));
        opened(&mut h, true, Some("convertToWorking"));
        assert!(h.state().session.active().unwrap().is_dirty());
        // An edit that is undone leaves the conversion unsaved.
        h.state_mut().run("layer.new.layer", json!({})).unwrap();
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert!(h.state().session.active().unwrap().is_dirty(), "background {background}: undo keeps the conversion");
        h.state_mut().save_to("/pics/a.png".into(), Default::default(), false).unwrap();
        settle(&mut h);
        assert!(!h.state().session.active().unwrap().is_dirty(), "background {background}: saved");
        let bytes = written.lock().unwrap().clone();
        let saved = photocraft_io::import("a.png", &bytes).unwrap().document;
        assert!(h.state().session.color().open_question(&saved).is_none(), "background {background}: the file holds the working space");
        // An untagged file raises no question either (Ask When Opening is off for those): the profile must be in the file.
        assert_eq!(profile(&h, "a.png").as_deref(), Some("Display P3"));
        assert!(saved.icc_profile.is_some(), "background {background}: the file has a profile");
        assert_eq!(saved.icc_profile, h.state().session.active().unwrap().doc.icc_profile, "background {background}: the working space's profile");
        assert!(!close_asks(&mut h), "background {background}");
    }
}

/// Revert goes back to the file, with its own profile; undoing that brings the conversion back.
#[test]
fn reverting_a_converted_file_makes_it_unmodified_until_undone() {
    let dir = std::env::temp_dir().join(format!("photocraft-revert-profile-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.png");
    std::fs::write(&path, adobe_png()).unwrap();
    let mut h = harness(false);
    h.state_mut().open_file(&path.to_string_lossy(), &adobe_png()).unwrap();
    settle(&mut h);
    answer_with(&mut h, "convertToWorking", false);
    let state = |h: &App| (h.state().session.active().unwrap().is_dirty(), profile(h, "a.png").unwrap().starts_with("Adobe RGB"));
    assert_eq!(state(&h), (true, false));
    h.state_mut().run("file.revert", json!({})).unwrap();
    assert_eq!(state(&h), (false, true), "reverted");
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(state(&h), (true, false), "the Revert undone");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A crash right after opening does not lose the conversion: the document is autosaved like any
/// other with unsaved changes. One that keeps its profile is not.
#[test]
fn a_converted_file_is_autosaved() {
    for (answer, expected) in [("convertToWorking", 1), ("useEmbedded", 0)] {
        let mut h = harness(false);
        let saved = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&saved);
        h.state_mut().services.autosave = Some(Box::new(move |doc, _, _| {
            sink.lock().unwrap().push(doc.icc_profile.clone());
            Ok(())
        }));
        opened(&mut h, true, Some(answer));
        h.state_mut().autosave.autosave_now();
        settle(&mut h);
        let saved = saved.lock().unwrap();
        assert_eq!(saved.len(), expected, "{answer}");
        assert!(saved.iter().all(|icc| *icc == h.state().session.active().unwrap().doc.icc_profile), "{answer}");
    }
}
