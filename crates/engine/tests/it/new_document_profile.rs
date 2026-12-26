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

/// 32-bit RGB and Gray samples are linear: the working profile, which is gamma-encoded, does not tag them.
fn linear(mode: ColorMode, depth: u32) -> bool {
    depth == 32 && matches!(mode, ColorMode::Rgb | ColorMode::Grayscale)
}

/// Missing and explicit `working` profiles follow each mode's current settings at every depth but linear 32 bits.
#[test]
fn new_documents_capture_the_working_profile_for_every_mode_and_depth() {
    let directory = tempfile::tempdir().unwrap();
    let mut session = configured_session(directory.path());
    for (name, mode) in [("rgb", ColorMode::Rgb), ("cmyk", ColorMode::Cmyk), ("gray", ColorMode::Grayscale), ("lab", ColorMode::Lab)] {
        let working = session.color().working(mode);
        for depth in [8, 16, 32] {
            let expected = (!linear(mode, depth)).then(|| working.to_bytes());
            let expected = expected.as_deref().map(Vec::as_slice);
            for background in ["white", "transparent"] {
                for profile in [None, Some("working")] {
                    let mut params = json!({"width": 3, "height": 2, "mode": name, "depth": depth, "background": background});
                    if let Some(profile) = profile {
                        params["profile"] = json!(profile);
                    }
                    session.execute("file.new", params.clone()).unwrap();
                    assert_eq!(embedded(&session), expected, "{params}");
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
    for (name, mode) in [("rgb", ColorMode::Rgb), ("cmyk", ColorMode::Cmyk), ("gray", ColorMode::Grayscale), ("lab", ColorMode::Lab)] {
        let working = session.color().working(mode);
        for depth in [8, 16, 32] {
            let expected = (!linear(mode, depth)).then(|| working.to_bytes());
            for profile in [None, Some("working"), Some("none")] {
                let mut params = json!({"width": 3, "height": 2, "mode": name, "depth": depth, "artboard": true});
                if let Some(profile) = profile {
                    params["profile"] = json!(profile);
                }
                session.execute("file.new", params).unwrap();
                assert!(session.active().unwrap().doc.has_artboards());
                assert_eq!(embedded(&session), if profile == Some("none") { None } else { expected.as_deref().map(Vec::as_slice) });
            }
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
            if linear(session.active().unwrap().doc.mode, depth) {
                // As Assign Profile tags it (#14239): the chosen primaries with linear samples.
                let tag = craft_cms::Profile::parse(embedded(&session).unwrap()).unwrap();
                assert!(tag.description.starts_with(&chosen.profile().description) && !tag.same_colors(chosen.profile()), "{}", tag.description);
            } else {
                assert_eq!(embedded(&session), Some(chosen.profile().to_bytes().as_slice()));
            }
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

/// #28499 review: Quick Export encodes the linear samples of a default 32-bit document.
#[test]
fn a_default_32_bit_document_exports_its_linear_samples_encoded() {
    let directory = tempfile::tempdir().unwrap();
    let mut session = Session::new();
    session.execute("file.new", json!({"width": 4, "height": 4, "depth": 32})).unwrap();
    session
        .edit("mid grey", |doc, id| {
            doc.layer_mut(id.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 4, 4), &[0.2, 0.2, 0.2, 1.0]);
            Ok(())
        })
        .unwrap();
    let path = directory.path().join("grey.png");
    session.execute("file.export.quickExport", json!({"path": path.to_str().unwrap()})).unwrap();
    let doc = photocraft_io::import("grey.png", &std::fs::read(path).unwrap()).unwrap().document;
    let grey = photocraft_compose::flatten(&doc).px[0][0];
    assert!((grey - photocraft_color::convert::linear_to_srgb(0.2)).abs() < 0.01, "a linear 0.2 is encoded: {grey}");
}

/// #28499 review: layers of an untagged CMYK document keep their inks in a new one, whose tag names the same space.
#[test]
fn copying_from_an_untagged_cmyk_document_into_a_new_one_keeps_black_as_k_only() {
    let mut session = Session::new();
    session.execute("file.new", json!({"width": 8, "height": 8, "mode": "cmyk"})).unwrap();
    session.execute("file.new", json!({"width": 8, "height": 8, "mode": "cmyk", "profile": "none", "background": "transparent"})).unwrap();
    session
        .edit("black", |doc, id| {
            doc.layer_mut(id.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 8, 8), &[0.0, 0.0, 0.0, 1.0, 1.0]);
            Ok(())
        })
        .unwrap();
    session.execute("layer.copyToDocument", json!({"document": 0})).unwrap();
    let doc = &session.documents()[0].doc;
    let copy = doc.layers.last().unwrap().surface().unwrap().pixel(4, 4).to_vec();
    assert_eq!(copy, [0.0, 0.0, 0.0, 1.0, 1.0]);
}
