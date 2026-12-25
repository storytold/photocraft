//! #8832: File > New captures the working profile shown by the New Document dialog.

use craft_cms::Builtin;
use photocraft_color::ColorMode;
use photocraft_engine::{Session, color_cmds::ColorExt};
use serde_json::{Value, json};

/// Use non-default working spaces, including a synthetic CMYK profile with no external asset.
fn configured_session(directory: &std::path::Path) -> Session {
    let mut cmyk = Builtin::CoatedCmyk.profile().clone();
    cmyk.description = "Synthetic working CMYK (#8832)".into();
    let profile = directory.join("Working CMYK 印刷.icc");
    std::fs::write(&profile, &*cmyk.with_encoded_bytes().to_bytes()).unwrap();
    let mut session = Session::new();
    session.execute("edit.colorSettings", json!({"workingRgb": "display-p3", "workingCmyk": profile, "workingGray": "gray-gamma-2.2"})).unwrap();
    session
}

/// Read the actual ICC bytes stored in the newly created document, rather than a display fallback.
fn embedded(session: &Session) -> Option<&[u8]> {
    session.active().unwrap().doc.icc_profile.as_deref().map(Vec::as_slice)
}

/// Missing and explicit `working` profiles follow each mode's current settings at every depth.
#[test]
fn new_documents_capture_the_working_profile_for_every_mode_and_depth() {
    let directory = tempfile::tempdir().unwrap();
    let mut session = configured_session(directory.path());
    for (name, mode) in [("rgb", ColorMode::Rgb), ("cmyk", ColorMode::Cmyk), ("gray", ColorMode::Grayscale)] {
        let expected = session.color().working(mode).to_bytes();
        for depth in [8, 16, 32] {
            for background in ["white", "transparent"] {
                for profile in [None, Some("working")] {
                    let mut params = json!({"width": 3, "height": 2, "mode": name, "depth": depth, "background": background});
                    if let Some(profile) = profile {
                        params["profile"] = json!(profile);
                    }
                    session.execute("file.new", params.clone()).unwrap();
                    assert_eq!(embedded(&session), Some(expected.as_slice()), "{params}");
                    assert_eq!(photocraft_engine::color_cmds::document_profile(&session.active().unwrap().doc).to_bytes(), expected);
                }
            }
        }
    }
}

/// The artboard creation path from main retains the same profile defaults and explicit opt-out.
#[test]
fn new_artboards_capture_the_working_profile_and_allow_untagged_creation() {
    let directory = tempfile::tempdir().unwrap();
    let mut session = configured_session(directory.path());
    for (name, mode) in [("rgb", ColorMode::Rgb), ("cmyk", ColorMode::Cmyk), ("gray", ColorMode::Grayscale)] {
        let expected = session.color().working(mode).to_bytes();
        for depth in [8, 16, 32] {
            for profile in [None, Some("working"), Some("none")] {
                let mut params = json!({"width": 3, "height": 2, "mode": name, "depth": depth, "artboard": true});
                if let Some(profile) = profile {
                    params["profile"] = json!(profile);
                }
                session.execute("file.new", params).unwrap();
                assert!(session.active().unwrap().doc.has_artboards());
                assert_eq!(embedded(&session), if profile == Some("none") { None } else { Some(expected.as_slice()) });
            }
        }
    }
}

/// Lab and Bitmap documents have no working space, so the default leaves them untagged.
#[test]
fn new_lab_and_bitmap_documents_stay_untagged() {
    let mut session = Session::new();
    for mode in ["lab", "bitmap"] {
        for params in [json!({"width": 3, "height": 2, "mode": mode}), json!({"width": 3, "height": 2, "mode": mode, "profile": "working"})] {
            session.execute("file.new", params).unwrap();
            assert_eq!(embedded(&session), None, "{mode}");
        }
    }
}

/// An explicit profile still overrides the working space, and `none` still requests no ICC tag.
#[test]
fn explicit_profiles_and_untagged_creation_keep_their_meaning() {
    let directory = tempfile::tempdir().unwrap();
    let mut session = configured_session(directory.path());
    for (mode, chosen) in [("rgb", Builtin::AdobeRgbCompat), ("cmyk", Builtin::CoatedCmyk), ("gray", Builtin::SGray), ("lab", Builtin::LabD50)] {
        for depth in [8, 16, 32] {
            session.execute("file.new", json!({"width": 3, "height": 2, "mode": mode, "depth": depth, "profile": chosen.id()})).unwrap();
            assert_eq!(embedded(&session), Some(chosen.profile().to_bytes().as_slice()));
            session.execute("file.new", json!({"width": 3, "height": 2, "mode": mode, "depth": depth, "profile": "none"})).unwrap();
            assert_eq!(embedded(&session), None);
        }
    }
}

/// Changing Color Settings affects future documents without reinterpreting existing pixels.
#[test]
fn a_created_document_keeps_its_profile_after_the_working_space_changes() {
    let directory = tempfile::tempdir().unwrap();
    for (name, mode) in [("rgb", ColorMode::Rgb), ("cmyk", ColorMode::Cmyk), ("gray", ColorMode::Grayscale)] {
        let mut session = configured_session(directory.path());
        let expected = session.color().working(mode).to_bytes();
        session.execute("file.new", json!({"width": 3, "height": 2, "mode": name, "depth": 16})).unwrap();
        let original = session.active().unwrap().doc.clone();
        session.execute("edit.colorSettings", json!({"reset": true})).unwrap();
        assert_ne!(session.color().working(mode).to_bytes(), expected);
        assert_eq!(embedded(&session), Some(expected.as_slice()), "{name}");
        assert_eq!(photocraft_engine::color_cmds::document_profile(&original).to_bytes(), expected);
        session.execute("file.new", json!({"width": 3, "height": 2, "mode": name})).unwrap();
        assert_eq!(embedded(&session), Some(session.color().working(mode).to_bytes().as_slice()));
        assert_eq!(original.icc_profile.as_deref().map(Vec::as_slice), Some(expected.as_slice()));
    }
}

/// Malformed or wrong-space profile requests leave the existing document and settings intact.
#[test]
fn invalid_profile_requests_do_not_open_a_document() {
    let directory = tempfile::tempdir().unwrap();
    let mut session = configured_session(directory.path());
    session.execute("file.new", json!({"width": 3, "height": 2})).unwrap();
    let original = session.active().unwrap().doc.clone();
    let settings = session.color().settings.clone();
    for (mode, profiles) in [
        ("rgb", vec![json!("coated-cmyk"), json!("no-such-profile"), json!(""), json!(null), json!(12)]),
        ("cmyk", vec![json!("working-rgb"), json!("srgb")]),
        ("gray", vec![json!("working-cmyk"), Value::Bool(false)]),
    ] {
        for profile in profiles {
            assert!(session.execute("file.new", json!({"width": 3, "height": 2, "mode": mode, "profile": profile})).is_err());
            assert_eq!(session.documents().len(), 1);
            assert!(std::sync::Arc::ptr_eq(&session.active().unwrap().doc, &original));
            assert_eq!(session.color().settings, settings);
        }
    }
}

/// The background of a new CMYK document is separated through the profile the document carries, so it shows
/// the colour that was asked for (#27810), whatever the working CMYK is.
#[test]
fn a_cmyk_background_shows_the_requested_colour_in_a_non_default_working_cmyk() {
    let wanted = [0x33 as f32 / 255.0, 0x66 as f32 / 255.0, 0xcc as f32 / 255.0];
    for working in ["coated-cmyk", "coated-fogra39"] {
        let mut session = Session::new();
        session.execute("edit.colorSettings", json!({"workingCmyk": working})).unwrap();
        session.execute("file.new", json!({"width": 4, "height": 4, "mode": "cmyk", "background": "#3366cc"})).unwrap();
        assert_eq!(embedded(&session), Some(session.color().working(ColorMode::Cmyk).to_bytes().as_slice()));
        let doc = &session.active().unwrap().doc;
        let mut px = [0.0; 5];
        doc.background().unwrap().surface().unwrap().read_pixel(1, 1, &mut px);
        let space = photocraft_compose::cmyk_space(doc);
        // What the colour becomes in this profile: the profile's gamut may not hold it, but the two sides must agree.
        let (shown, expected) = photocraft_color::convert::with_cmyk_space(space.as_ref(), || {
            (
                photocraft_color::convert::cmyk_to_rgb([px[0], px[1], px[2], px[3]]),
                photocraft_color::convert::cmyk_to_rgb(photocraft_color::convert::rgb_to_cmyk(wanted)),
            )
        });
        let off = shown.iter().zip(expected).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(off < 0.02, "{working}: shows {shown:?}, expected {expected:?}");
    }
}
