//! #30909: `app.open` applies the Color Settings policy of the file's color mode without a question, and never reads a
//! working space stored outside the automation read folder.

use serde_json::{Value, json};

use crate::PhotocraftApp;
use craft::cms::Builtin;
use photocraft_engine::color_cmds::ColorExt;

/// The importer: a red document in the profile the file name starts with, in 32 bits when that is a linear one.
fn import(name: &str, _bytes: &[u8], _options: &photocraft_io::ImportOptions) -> photocraft_engine::Result<(photocraft_doc::Document, Vec<String>)> {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 4, "height": 4, "background": "#ab2323", "depth": if name.starts_with("linear") { 32 } else { 8 }}))?;
    s.execute("edit.assignProfile", json!({"profile": name.trim_end_matches(".psd")}))?;
    Ok((photocraft_doc::Document::clone(&s.active().unwrap().doc), Vec::new()))
}

/// An app whose automation reads the root-relative images and the files below `root`.
fn app(policy: &str, root: &std::path::Path) -> Box<PhotocraftApp> {
    let root = root.to_owned();
    let services = crate::Services {
        automation_import: Some(import),
        automation_read: Some(Box::new(move |path: &str| {
            let asked = std::path::Path::new(path);
            if asked.is_absolute() && !asked.starts_with(&root) {
                return Err(photocraft_engine::EngineError::Other("outside the read root".into()));
            }
            let bytes = std::fs::read(asked).unwrap_or_else(|_| b"x".to_vec());
            // The path leads elsewhere right after the read: only what was read may count.
            if asked.extension().is_some_and(|ext| ext == "icc") {
                std::fs::write(asked, Builtin::AdobeRgbCompat.profile().to_bytes().as_slice()).unwrap();
            }
            Ok(crate::AutomationReadResult { name: path.into(), bytes, save_path: None })
        })),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    // The Ask boxes are on: automation is not asked.
    app.run("edit.colorSettings", json!({"policyRgb": policy, "askOnMismatch": true, "askOnMissing": true})).unwrap();
    app
}

fn open(app: &mut PhotocraftApp, path: &str) -> Value {
    let ctx = app.ctx().clone();
    let (request, _) = crate::control::ControlRequest::new("app.open", json!({"path": path}));
    let crate::control::Reply::Done(reply) = crate::control::handle(app, &ctx, &request) else { panic!("app.open replies at once") };
    assert_eq!(reply["ok"], json!(true), "{reply}");
    assert!(app.held_opens.is_empty(), "no alert waits for an answer");
    reply["result"].clone()
}

/// The active document's color in 8 bits, and whether it has a profile.
fn color(app: &PhotocraftApp) -> ([i32; 3], bool) {
    let doc = &app.session.active().unwrap().doc;
    let px = doc.layers[0].surface().unwrap().pixel(1, 1);
    ([px[0], px[1], px[2]].map(|v| (v * 255.0).round() as i32), doc.icc_profile.is_some())
}

fn near(a: [i32; 3], b: [i32; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= 2)
}

const NUMBERS: [i32; 3] = [171, 35, 35];
/// [`NUMBERS`] in the wider test profile, converted to the default working space.
const IN_SRGB: [i32; 3] = [199, 29, 29];

#[test]
fn a_differing_profile_follows_the_policy() {
    let root = std::path::Path::new("/automation-root");
    for (policy, action, numbers, tagged) in
        [("off", "discarded", NUMBERS, false), ("preserve", "kept", NUMBERS, true), ("convert", "converted", IN_SRGB, true)]
    {
        let mut app = app(policy, root);
        let reply = open(&mut app, "adobe-rgb-compat.psd");
        assert_eq!(reply["profile"]["action"], json!(action), "{policy}: {reply}");
        assert_eq!(reply["warnings"], json!([]), "{policy}");
        let (found, has_profile) = color(&app);
        assert!(near(found, numbers) && has_profile == tagged, "{policy}: {found:?} {has_profile}");
    }
}

#[test]
fn a_matching_profile_is_kept_and_a_missing_one_stays_missing() {
    let root = std::path::Path::new("/automation-root");
    for policy in ["off", "preserve", "convert"] {
        for (file, action, tagged) in [("srgb.psd", "kept", true), ("none.psd", "untagged", false)] {
            let mut app = app(policy, root);
            // Not the built-in default, which an untagged file opened by hand would be tagged with.
            if !tagged {
                app.run("edit.colorSettings", json!({"workingRgb": "display-p3"})).unwrap();
            }
            let reply = open(&mut app, file);
            assert_eq!(reply["profile"]["action"], json!(action), "{policy} {file}: {reply}");
            assert_eq!(color(&app), (NUMBERS, tagged), "{policy} {file}");
        }
    }
}

#[test]
fn a_working_space_file_is_used_only_from_the_read_folder() {
    let (inside, outside) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for (dir, readable) in [(&inside, true), (&outside, false)] {
        let file = dir.path().join("working.icc");
        for policy in ["off", "preserve", "convert"] {
            std::fs::write(&file, Builtin::DisplayP3.profile().to_bytes().as_slice()).unwrap();
            let mut app = app(policy, inside.path());
            app.session.color_mut().settings.working_rgb = file.to_string_lossy().into_owned();
            let reply = open(&mut app, "adobe-rgb-compat.psd");
            let applied = reply["profile"]["action"] != json!("kept");
            assert_eq!(applied, readable && policy != "preserve", "{policy}: {reply}");
            let warned = reply["warnings"].as_array().unwrap().len() == 1;
            assert_eq!(warned, !readable && policy != "preserve", "{policy}: {reply}");
            let (found, tagged) = color(&app);
            if applied && policy == "convert" {
                // Neither the numbers of the file nor those of the default working space.
                assert!(tagged && !near(found, NUMBERS) && !near(found, IN_SRGB), "{found:?}");
            } else {
                assert_eq!((found, tagged), (NUMBERS, !applied), "{policy}: the numbers are unchanged");
            }
        }
    }
}

#[test]
fn a_file_that_is_no_working_space_is_reported() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("working.txt");
    for (policy, warned) in [("off", true), ("preserve", false), ("convert", true)] {
        std::fs::write(&file, b"no profile").unwrap();
        let mut app = app(policy, root.path());
        app.session.color_mut().settings.working_rgb = file.to_string_lossy().into_owned();
        let reply = open(&mut app, "adobe-rgb-compat.psd");
        assert_eq!(reply["warnings"].as_array().unwrap().len() == 1, warned, "{policy}: {reply}");
        if policy == "convert" {
            assert!(near(color(&app).0, IN_SRGB), "converted to the default working space");
        }
    }
}

/// No policy changes a 32-bit document in linear sRGB, so there is nothing to warn about.
#[test]
fn a_linear_32_bit_document_opens_without_a_warning() {
    let outside = tempfile::tempdir().unwrap();
    let file = outside.path().join("working.icc");
    std::fs::write(&file, Builtin::DisplayP3.profile().to_bytes().as_slice()).unwrap();
    for policy in ["off", "convert"] {
        let mut app = app(policy, std::path::Path::new("/automation-root"));
        app.session.color_mut().settings.working_rgb = file.to_string_lossy().into_owned();
        let reply = open(&mut app, "linear-srgb.psd");
        assert_eq!((&reply["profile"]["action"], &reply["warnings"]), (&json!("kept"), &json!([])), "{policy}");
    }
}
