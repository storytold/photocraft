//! #30909: `app.open` applies the Color Settings policy of the file's color mode without a question, and never reads a
//! working space stored outside the automation read folder.

use serde_json::{Value, json};

use crate::PhotocraftApp;
use craft::cms::Builtin;
use photocraft_engine::color_cmds::ColorExt;

fn imported(document: photocraft_doc::Document) -> photocraft_io::ImportResult {
    photocraft_io::ImportResult { document, warnings: Vec::new(), source_read_only: false, preview_only: false }
}

/// The importer: a red document in the profile the file name starts with, in 32 bits when that is a linear one.
fn import(name: &str, _bytes: &[u8], _options: &photocraft_io::ImportOptions) -> photocraft_engine::Result<photocraft_io::ImportResult> {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 4, "height": 4, "background": "#ab2323", "depth": if name.starts_with("linear") { 32 } else { 8 }}))?;
    match name {
        "indexed.psd" => {
            s.execute("edit.assignProfile", json!({"profile": "adobe-rgb-compat"}))?;
            s.execute("image.mode.indexedColor", json!({"palette": "exact"}))?;
        }
        "duotone.psd" => {
            s.execute("image.mode.grayscale", json!({}))?;
            s.execute("edit.assignProfile", json!({"profile": "gray-gamma-2.2"}))?;
            s.execute("image.mode.duotone", json!({"type": "monotone"}))?;
        }
        "bitmap.psd" => {
            s.execute("image.mode.grayscale", json!({}))?;
            s.execute("image.mode.bitmap", json!({"method": "threshold"}))?;
        }
        "multichannel.psd" => {
            s.execute("image.mode.multichannel", json!({}))?;
        }
        _ => {
            s.execute("edit.assignProfile", json!({"profile": name.trim_end_matches(".psd")}))?;
        }
    }
    Ok(imported(photocraft_doc::Document::clone(&s.active().unwrap().doc)))
}

/// An app whose automation reads the root-relative images and the files below `root`.
fn app(policy: &str, root: &std::path::Path) -> Box<PhotocraftApp> {
    let root = root.to_owned();
    let services = crate::Services {
        import_typed: Some(import),
        automation_read: Some(Box::new(move |path: &str| {
            let asked = std::path::Path::new(path);
            if asked.is_absolute() && !asked.starts_with(&root) {
                use photocraft_engine::error::AutomationErrorCode::PathNotAuthorized;
                return Err(photocraft_engine::EngineError::Automation { code: PathNotAuthorized, message: "outside the read root".into() });
            }
            let bytes = match std::fs::read(asked) {
                Err(error) if asked.is_absolute() => return Err(photocraft_engine::EngineError::Other(error.to_string())),
                read => read.unwrap_or_else(|_| b"x".to_vec()),
            };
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

/// The only warning of `reply`.
fn warning(reply: &Value) -> &str {
    let [warning] = reply["warnings"].as_array().unwrap().as_slice() else { panic!("one warning: {reply}") };
    warning.as_str().unwrap()
}

/// Converting a specialized document could change its mode and drop its color table or its inks.
#[test]
fn a_document_with_a_color_table_or_inks_is_not_converted() {
    use photocraft_doc::ColorMode;

    let root = tempfile::tempdir().unwrap();
    let mut app = app("convert", root.path());
    app.run("edit.colorSettings", json!({"policyGray": "convert", "workingGray": "dot-gain-20-compat"})).unwrap();
    app.services.automation_open_pcraft = Some(Box::new(|path| {
        let path = std::path::Path::new(path);
        if path.is_file() {
            return Ok(None);
        }
        let doc = photocraft_format::load_path(path).map_err(|error| photocraft_engine::EngineError::Other(error.to_string()))?;
        Ok(Some((doc.name.clone(), doc)))
    }));
    app.services.import_typed =
        Some(|_, bytes, _| photocraft_format::load_from_bytes(bytes).map(imported).map_err(|error| photocraft_engine::EngineError::Other(error.to_string())));
    for (file, mode) in [
        ("indexed.psd", ColorMode::Indexed),
        ("duotone.psd", ColorMode::Duotone),
        ("bitmap.psd", ColorMode::Bitmap),
        ("multichannel.psd", ColorMode::Multichannel),
    ] {
        let mut original = import(file, &[], &Default::default()).unwrap().document;
        // Assign Profile is disabled for these modes, but a native file can already carry a tag.
        match mode {
            ColorMode::Bitmap => original.icc_profile = Some(Builtin::GrayGamma22.profile().to_bytes()),
            ColorMode::Multichannel => original.icc_profile = Some(Builtin::AdobeRgbCompat.profile().to_bytes()),
            _ => {}
        }
        if let Some(duotone) = &mut original.duotone {
            duotone.inks[0].color = [0.2, 0.4, 0.7];
        }
        let directory = root.path().join(format!("{file}-dir.pcraft"));
        let zip = root.path().join(format!("{file}-zip.pcraft"));
        photocraft_format::PcraftWriter::new().save_dir(&original, &directory, &Default::default()).unwrap();
        std::fs::write(&zip, photocraft_format::save_to_bytes(&original, &Default::default()).unwrap()).unwrap();
        for path in [directory, zip] {
            let reply = open(&mut app, path.to_str().unwrap());
            assert_eq!(reply["profile"]["action"], json!("kept"), "{reply}");
            assert_eq!(reply["profile"]["mismatch"], json!(true), "{reply}");
            assert!(warning(&reply).contains("change the document's color mode"), "{reply}");
            let doc = &app.session.active().unwrap().doc;
            assert_eq!(doc.mode, mode, "{reply}");
            assert_eq!(doc.icc_profile, original.icc_profile);
            assert_eq!(doc.color_table, original.color_table);
            assert_eq!(doc.duotone, original.duotone);
            assert_eq!(
                doc.layers.first().and_then(|layer| layer.surface()).map(|surface| surface.pixel(1, 1)),
                original.layers.first().and_then(|layer| layer.surface()).map(|surface| surface.pixel(1, 1))
            );
            assert_eq!(doc.channels.len(), original.channels.len());
        }
    }
}

/// A missing file is not reported as one outside the folder, and a path counts from the app's working folder.
#[test]
fn a_missing_file_and_a_relative_path_are_told_apart_from_a_refused_one() {
    let root = std::env::current_dir().unwrap();
    let folder = tempfile::tempdir_in(&root).unwrap();
    let relative = folder.path().strip_prefix(&root).unwrap().join("working.icc");
    let opened = |spec: &std::path::Path, read_root: &std::path::Path| {
        let mut app = app("convert", read_root);
        app.session.color_mut().settings.working_rgb = spec.to_string_lossy().into_owned();
        open(&mut app, "adobe-rgb-compat.psd")
    };
    let missing = opened(&folder.path().join("none.icc"), folder.path());
    assert!(warning(&missing).contains("can't be read"), "{missing}");
    std::fs::write(folder.path().join("working.icc"), Builtin::DisplayP3.profile().to_bytes().as_slice()).unwrap();
    let refused = opened(&relative, std::path::Path::new("/automation-root"));
    assert!(warning(&refused).contains("denied"), "{refused}");
    assert!(!warning(&refused).contains("working.icc"), "{refused}");
    let read = opened(&relative, folder.path());
    assert_eq!((&read["profile"]["action"], &read["warnings"]), (&json!("converted"), &json!([])), "{read}");
}

/// Preserve needs no working space, so its file is not read: here that would be reported.
#[test]
fn preserve_does_not_read_the_working_space_file() {
    let root = tempfile::tempdir().unwrap();
    let mut app = app("preserve", root.path());
    app.session.color_mut().settings.working_rgb = root.path().join("none.icc").to_string_lossy().into_owned();
    let reply = open(&mut app, "adobe-rgb-compat.psd");
    assert_eq!((&reply["profile"]["action"], &reply["warnings"]), (&json!("kept"), &json!([])), "{reply}");
}

#[test]
fn a_failed_transform_warns_and_keeps_the_embedded_profile() {
    let mut profile = Builtin::GrayGamma22.profile().to_bytes().to_vec();
    let curve_tag = profile.windows(4).position(|bytes| bytes == b"kTRC").unwrap();
    profile[curve_tag..curve_tag + 4].copy_from_slice(b"xTRC");
    assert!(craft::cms::Profile::parse(&profile).is_ok(), "the embedded profile is still recognized");

    let mut app = app("convert", std::path::Path::new("/automation-root"));
    app.run("edit.colorSettings", json!({"policyGray": "convert"})).unwrap();
    let mut doc = import("duotone.psd", &[], &Default::default()).unwrap().document;
    doc.mode = photocraft_doc::ColorMode::Grayscale;
    doc.duotone = None;
    doc.icc_profile = Some(std::sync::Arc::new(profile));
    let tag = doc.icc_profile.clone();
    let original = doc.layers[0].surface().unwrap().pixel(1, 1);
    let report = app.session.color().open_policy(&mut doc.clone(), true);
    assert_eq!(report["action"], "kept", "{report}");
    assert_eq!(report["failed"], true, "{report}");

    let mut warnings = Vec::new();
    let report = app.automation_open_policy(&mut doc, &mut warnings);
    assert_eq!(report["action"], "kept", "{report}");
    assert!(report.get("failed").is_none(), "{report}");
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("could not be converted"), "{warnings:?}");
    assert_eq!(doc.icc_profile, tag);
    assert_eq!(doc.layers[0].surface().unwrap().pixel(1, 1), original);
}
