//! #28613: a freshly opened raw photo starts with one history state ("Open", or
//! "Open As Smart Object" with Open as Smart Object on), with Undo unavailable and the
//! document unmodified.

use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::LayerContent;
use serde_json::json;

use super::super::menu;
use super::super::tests::hold_raw_open_turn;
use super::{RawOpen, on_redevelop_event, open_raw};
use crate::{PhotocraftApp, Services};

/// An app with real RAW import and default preferences (Display P3, 16-bit, dialog on).
fn default_raw_app() -> (Box<PhotocraftApp>, Vec<u8>) {
    use photocraft_raw::testgen::{DngSpec, mosaic, scene};
    hold_raw_open_turn();
    let services = Services {
        import: Some(Box::new(|name: &str, b: &[u8], opts: &photocraft_io::ImportOptions| {
            photocraft_io::import_with_options(name, b, opts).map(|r| (r.document, r.warnings)).map_err(|e| e.to_string())
        })),
        ..Default::default()
    };
    let (w, h) = (48, 32);
    let mut spec = DngSpec::cfa(w, h, mosaic(&scene(w, h), w, [0, 1, 1, 2], 0, 30000));
    spec.as_shot_neutral = Some([0.5, 1.0, 0.7]);
    (PhotocraftApp::new(photocraft_engine::Session::new(), services), spec.build())
}

fn take_queued(app: &mut PhotocraftApp) -> Option<RawOpen> {
    if app.raw_shelf.is_empty() { None } else { Some(app.raw_shelf.remove(0).raw) }
}

fn sample_pixels(app: &PhotocraftApp) -> Vec<[f32; 4]> {
    let st = app.session.active().expect("active document");
    let layer = st.doc.layer(st.active_layer.expect("active layer")).expect("layer exists");
    let surf = layer.surface().expect("layer surface");
    (0..8).map(|i| surf.rgba(4 + i * 4, 16)).collect()
}

fn profile_name(app: &PhotocraftApp) -> String {
    let st = app.session.active().expect("active document");
    st.doc.icc_profile.as_deref().and_then(|p| craft::cms::Profile::parse(p).ok()).map(|p| p.description).unwrap_or_default()
}

fn assert_single_open_state(app: &PhotocraftApp, expected_label: &str) {
    let st = app.session.active().expect("active document");
    assert_eq!(st.history.entries(), [expected_label], "fresh raw open must have exactly one history state");
    assert_eq!(st.history.past_len(), 0);
    assert!(!st.history.can_undo(), "Undo must be unavailable on a fresh raw document");
    assert!(!app.session.is_enabled("history.undo"), "history.undo command must be disabled");
    assert!(!st.is_dirty(), "fresh raw document must remain unmodified");
    assert_eq!(st.saved_revision, st.revision);
}

#[test]
fn default_settings_open_has_one_history_state() {
    let (mut app, dng) = default_raw_app();
    let ctx = app.ctx().clone();
    app.open_bytes("IMG_0001.dng", &dng).unwrap();
    let raw = take_queued(&mut app).expect("raw open queues dialog");
    open_raw(&mut app, &ctx, raw).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();

    assert_single_open_state(&app, "Open");
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.depth, SampleType::U16);
    assert_eq!(st.doc.resolution_dpi, photocraft_engine::prefs::RawDefaults::default().resolution as f32);
    assert!(profile_name(&app).to_lowercase().contains("p3"), "default profile preserved: {}", profile_name(&app));
    assert!(st.doc.is_background(st.active_layer.unwrap()));
    let first = st.snapshots().iter().find(|s| s.id == 0).expect("opening snapshot");
    assert_eq!(first.doc.icc_profile, st.doc.icc_profile, "opening snapshot holds the converted profile");
}

#[test]
fn edited_photo_and_workflow_choices_have_one_history_state() {
    let (mut baseline_app, dng) = default_raw_app();
    let ctx = baseline_app.ctx().clone();
    baseline_app.run("prefs.set", json!({"values": {"rawDefaults.colorSpace": "srgb", "rawDefaults.bitDepth": "8"}})).unwrap();
    baseline_app.open_bytes("IMG_0002.dng", &dng).unwrap();
    let raw = take_queued(&mut baseline_app).unwrap();
    open_raw(&mut baseline_app, &ctx, raw).unwrap();
    menu(&mut baseline_app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    let unedited_srgb8 = sample_pixels(&baseline_app);

    let cases = [
        ("srgb", "8", 300.0, "screen", false, ColorMode::Rgb, SampleType::U8, "srgb"),
        ("srgb", "8", 300.0, "screen", true, ColorMode::Rgb, SampleType::U8, "srgb"),
        ("adobeRgb", "16", 180.0, "none", false, ColorMode::Rgb, SampleType::U16, "adobe"),
        ("proPhoto", "16", 240.0, "none", true, ColorMode::Rgb, SampleType::U16, "prophoto"),
        ("displayP3", "8", 144.0, "matte", true, ColorMode::Rgb, SampleType::U8, "p3"),
        ("lab", "16", 240.0, "none", false, ColorMode::Lab, SampleType::U16, ""),
        ("coatedCmyk", "8", 300.0, "none", false, ColorMode::Cmyk, SampleType::U8, ""),
    ];

    for (space, depth, res, sharpen, smart, expected_mode, expected_depth, expected_profile) in cases {
        let (mut app, dng) = default_raw_app();
        let ctx = app.ctx().clone();
        app.run(
            "prefs.set",
            json!({"values": {
                "rawDefaults.colorSpace": space,
                "rawDefaults.bitDepth": depth,
                "rawDefaults.resolution": res,
                "rawDefaults.sharpenFor": sharpen,
                "rawDefaults.openAsSmartObject": smart,
            }}),
        )
        .unwrap();
        app.open_bytes("Harbour.dng", &dng).unwrap();
        let raw = take_queued(&mut app).unwrap();
        open_raw(&mut app, &ctx, raw).unwrap();
        menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"exposure": 0.8, "temperature": 25, "contrast": 25}, "commit": true}}))
            .unwrap()
            .unwrap();

        let expected_label = if smart { "Open As Smart Object" } else { "Open" };
        assert_single_open_state(&app, expected_label);

        let st = app.session.active().unwrap();
        assert_eq!(st.doc.mode, expected_mode, "space={space}");
        assert_eq!(st.doc.depth, expected_depth, "space={space} depth={depth}");
        assert_eq!(st.doc.resolution_dpi, res, "space={space} res={res}");
        if !expected_profile.is_empty() {
            assert!(profile_name(&app).to_lowercase().contains(expected_profile), "space={space}: {}", profile_name(&app));
        }
        let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
        assert_eq!(matches!(layer.content, LayerContent::Smart(_)), smart, "space={space} smart={smart}");
        if smart {
            assert_eq!(layer.name, "Harbour");
        }
        if space == "srgb" && depth == "8" {
            assert_ne!(sample_pixels(&app), unedited_srgb8, "edits must still be applied to pixels");
        }
    }
}

#[test]
fn background_filter_step_finishes_with_one_history_state() {
    for smart in [false, true] {
        let (mut app, dng) = default_raw_app();
        let ctx = app.ctx().clone();
        app.run(
            "prefs.set",
            json!({"values": {
                "rawDefaults.colorSpace": "srgb",
                "rawDefaults.bitDepth": "8",
                "rawDefaults.resolution": 300.0,
                "rawDefaults.openAsSmartObject": smart,
            }}),
        )
        .unwrap();
        app.open_bytes("IMG_0003.dng", &dng).unwrap();
        let raw = take_queued(&mut app).unwrap();
        open_raw(&mut app, &ctx, raw).unwrap();
        app.background_jobs = true;
        let reply = menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"contrast": 30}, "commit": true}})).unwrap().unwrap();
        let filter_job = photocraft_engine::jobs::JobId(reply["filter"]["job"].as_u64().expect("background filter job"));
        let doc_id = app.session.active().unwrap().doc.id;
        let result = app.session.wait_job(filter_job).unwrap();
        let event = photocraft_engine::jobs::JobEvent {
            id: filter_job,
            command: "filter.cameraRaw".into(),
            label: "RAW Develop Filter".into(),
            document: Some(doc_id),
            outcome: photocraft_engine::jobs::JobOutcome::Done(result),
            error: None,
        };
        on_redevelop_event(&mut app, &event);

        let expected_label = if smart { "Open As Smart Object" } else { "Open" };
        assert_single_open_state(&app, expected_label);
        let st = app.session.active().unwrap();
        assert_eq!(st.doc.depth, SampleType::U8);
        assert_eq!(st.doc.resolution_dpi, 300.0);
        assert!(profile_name(&app).to_lowercase().contains("srgb"));
        assert_eq!(matches!(st.doc.layer(st.active_layer.unwrap()).unwrap().content, LayerContent::Smart(_)), smart);
    }
}

#[test]
fn opened_without_dialog_has_one_history_state() {
    for smart in [false, true] {
        let (mut app, dng) = default_raw_app();
        app.run(
            "prefs.set",
            json!({"values": {
                "rawDefaults.openInCameraRaw": false,
                "rawDefaults.colorSpace": "srgb",
                "rawDefaults.bitDepth": "8",
                "rawDefaults.resolution": 240.0,
                "rawDefaults.sharpenFor": "screen",
                "rawDefaults.openAsSmartObject": smart,
            }}),
        )
        .unwrap();
        app.open_bytes("IMG_0010.dng", &dng).unwrap();

        let expected_label = if smart { "Open As Smart Object" } else { "Open" };
        assert_single_open_state(&app, expected_label);
        let st = app.session.active().unwrap();
        assert_eq!(st.doc.depth, SampleType::U8);
        assert_eq!(st.doc.resolution_dpi, 240.0);
        assert!(profile_name(&app).to_lowercase().contains("srgb"));
        assert_eq!(matches!(st.doc.layer(st.active_layer.unwrap()).unwrap().content, LayerContent::Smart(_)), smart);
    }
}

#[test]
fn undo_after_subsequent_edit_returns_to_developed_state() {
    let (mut app, dng) = default_raw_app();
    let ctx = app.ctx().clone();
    app.run(
        "prefs.set",
        json!({"values": {
            "rawDefaults.colorSpace": "srgb",
            "rawDefaults.bitDepth": "8",
            "rawDefaults.resolution": 300.0,
        }}),
    )
    .unwrap();
    app.open_bytes("IMG_0020.dng", &dng).unwrap();
    let raw = take_queued(&mut app).unwrap();
    open_raw(&mut app, &ctx, raw).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"contrast": 25}, "commit": true}})).unwrap().unwrap();

    let opened_pixels = sample_pixels(&app);
    let opened_profile = app.session.active().unwrap().doc.icc_profile.clone();
    assert_single_open_state(&app, "Open");

    app.session.execute("image.adjustments.invert", json!({})).unwrap();
    assert_eq!(app.session.active().unwrap().history.entries(), ["Open", "Invert"]);
    assert_ne!(sample_pixels(&app), opened_pixels);

    assert_eq!(app.session.execute("history.undo", json!({})).unwrap(), json!(true));
    let st = app.session.active().unwrap();
    assert_eq!(st.history.entries(), ["Open"]);
    assert!(!st.history.can_undo());
    assert_eq!(sample_pixels(&app), opened_pixels);
    assert_eq!(st.doc.icc_profile, opened_profile);
    assert_eq!(st.doc.depth, SampleType::U8);
    assert_eq!(st.doc.resolution_dpi, 300.0);
}

#[test]
fn open_document_script_after_unchanged_dialog_stays_undoable() {
    let (mut baseline_app, dng) = default_raw_app();
    let baseline_ctx = baseline_app.ctx().clone();
    baseline_app.open_bytes("IMG_0030.dng", &dng).unwrap();
    let baseline_raw = take_queued(&mut baseline_app).unwrap();
    open_raw(&mut baseline_app, &baseline_ctx, baseline_raw).unwrap();
    menu(&mut baseline_app, &baseline_ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    let developed_pixels = sample_pixels(&baseline_app);
    let developed_profile = baseline_app.session.active().unwrap().doc.icc_profile.clone();

    let (mut app, dng) = default_raw_app();
    let ctx = app.ctx().clone();
    app.session
        .execute("file.scripts.scriptEventsManager", json!({"enabled": true, "add": {"event": "openDocument", "steps": [["image.imageRotation.90cw", {}]]}}))
        .unwrap();
    app.open_bytes("IMG_0030.dng", &dng).unwrap();
    {
        let st = app.session.active().unwrap();
        let bounds = st.doc.bounds();
        assert_eq!((bounds.width(), bounds.height()), (48, 32), "Open Document script must wait until RAW dialog commits");
        assert!(!st.is_dirty());
    }
    let raw = take_queued(&mut app).expect("raw open queues dialog");
    open_raw(&mut app, &ctx, raw).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();

    {
        let st = app.session.active().unwrap();
        let bounds = st.doc.bounds();
        assert_eq!((bounds.width(), bounds.height()), (32, 48), "Open Document rotation runs once after RAW dialog commits");
        assert_eq!(st.history.entries().len(), 2, "history has Open plus the script rotation: {:?}", st.history.entries());
        assert_eq!(st.history.entries()[0], "Open");
        assert!(st.history.can_undo(), "script edit must remain undoable");
        assert!(st.is_dirty(), "script edit must leave document modified");
    }

    assert_eq!(app.session.execute("history.undo", json!({})).unwrap(), json!(true));
    let st = app.session.active().unwrap();
    let bounds = st.doc.bounds();
    assert_eq!((bounds.width(), bounds.height()), (48, 32), "Undo restores the unrotated developed image");
    assert_eq!(sample_pixels(&app), developed_pixels, "Undo restores the developed pixels");
    assert_eq!(st.doc.icc_profile, developed_profile, "Undo preserves the developed profile");
    assert_eq!(st.doc.depth, SampleType::U16);
    assert_eq!(st.history.entries(), ["Open"]);
    assert!(!st.history.can_undo());
    assert!(!app.session.is_enabled("history.undo"));
}

#[test]
fn open_document_script_after_background_redevelop_fires_once_on_replacement() {
    let (mut app, dng) = default_raw_app();
    let ctx = app.ctx().clone();
    app.session
        .execute("file.scripts.scriptEventsManager", json!({"enabled": true, "add": {"event": "openDocument", "steps": [["image.imageRotation.90cw", {}]]}}))
        .unwrap();
    app.open_bytes("IMG_0031.dng", &dng).unwrap();
    let original_id = app.session.active().unwrap().doc.id;
    let raw = take_queued(&mut app).expect("raw open queues dialog");
    open_raw(&mut app, &ctx, raw).unwrap();
    app.background_jobs = true;
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"exposure": 0.5, "contrast": 20}, "commit": true}})).unwrap().unwrap();

    let start = std::time::Instant::now();
    while !app.raw_redevelop.is_empty() && start.elapsed() < std::time::Duration::from_secs(30) {
        crate::jobs_ui::tick(&mut app, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(app.raw_redevelop.is_empty(), "background redevelop and filter jobs finished");

    {
        let st = app.session.active().unwrap();
        assert_ne!(st.doc.id, original_id, "sensor edit replaced the document");
        let bounds = st.doc.bounds();
        assert_eq!((bounds.width(), bounds.height()), (32, 48), "Open Document rotation runs once on the replacement document");
        assert_eq!(st.history.entries().len(), 2, "history has Open plus the script rotation: {:?}", st.history.entries());
        assert_eq!(st.history.entries()[0], "Open");
        assert!(st.history.can_undo());
        assert!(st.is_dirty());
    }

    assert_eq!(app.session.execute("history.undo", json!({})).unwrap(), json!(true));
    let st = app.session.active().unwrap();
    let bounds = st.doc.bounds();
    assert_eq!((bounds.width(), bounds.height()), (48, 32));
    assert_eq!(st.history.entries(), ["Open"]);
    assert!(!st.history.can_undo());
    assert!(!app.session.is_enabled("history.undo"));
}

#[test]
fn multi_photo_filmstrip_open_preserves_existing_history() {
    // Synchronous multi-photo open retains conversion history and Undo availability.
    let (mut app, dng) = default_raw_app();
    let ctx = app.ctx().clone();
    app.run("prefs.set", json!({"values": {"rawDefaults.colorSpace": "srgb", "rawDefaults.bitDepth": "8"}})).unwrap();
    app.open_bytes("IMG_0040.dng", &dng).unwrap();
    app.open_bytes("IMG_0041.dng", &dng).unwrap();
    assert_eq!(app.raw_shelf.len(), 2);
    super::super::filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    let reply = menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"selectAll": true}, "commit": true}})).unwrap().unwrap();
    assert_eq!(reply["opened"].as_array().map(Vec::len), Some(2), "{reply}");
    assert_eq!(app.session.documents().len(), 2);
    for st in app.session.documents() {
        assert!(st.history.entries().len() > 1, "multi-photo open preserves conversion history: {:?}", st.history.entries());
        assert!(st.history.can_undo(), "multi-photo open preserves Undo availability");
        assert!(!st.is_dirty(), "multi-photo open leaves documents unmodified");
    }

    // Background multi-photo open also preserves conversion/filter history through completion.
    let (mut app, dng) = default_raw_app();
    let ctx = app.ctx().clone();
    app.run("prefs.set", json!({"values": {"rawDefaults.colorSpace": "srgb", "rawDefaults.bitDepth": "8"}})).unwrap();
    app.open_bytes("IMG_0042.dng", &dng).unwrap();
    app.open_bytes("IMG_0043.dng", &dng).unwrap();
    super::super::filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    app.background_jobs = true;
    let reply = menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"selectAll": true, "exposure": 0.4, "contrast": 20}, "commit": true}}))
        .unwrap()
        .unwrap();
    assert_eq!(reply["opened"].as_array().map(Vec::len), Some(2), "{reply}");
    let start = std::time::Instant::now();
    while !app.raw_redevelop.is_empty() && start.elapsed() < std::time::Duration::from_secs(30) {
        crate::jobs_ui::tick(&mut app, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(app.raw_redevelop.is_empty(), "background multi-photo jobs finished");
    assert_eq!(app.session.documents().len(), 2);
    for st in app.session.documents() {
        assert!(st.history.entries().len() > 1, "background multi-photo open preserves history: {:?}", st.history.entries());
        assert!(st.history.can_undo(), "background multi-photo open preserves Undo availability");
        assert!(!st.is_dirty(), "background multi-photo open leaves documents unmodified");
    }
}

#[test]
fn open_document_script_moving_raw_tab_updates_reply_index() {
    let (mut app, dng) = default_raw_app();
    let ctx = app.ctx().clone();
    app.session.execute("file.new", json!({"width": 16, "height": 16, "name": "Control"})).unwrap();
    let control_id = app.session.documents()[0].doc.id;
    app.session
        .execute("file.scripts.scriptEventsManager", json!({"enabled": true, "add": {"event": "openDocument", "steps": [["document.move", {"to": 0}]]}}))
        .unwrap();
    app.open_bytes("IMG_0050.dng", &dng).unwrap();
    assert_eq!(app.session.documents().len(), 2);
    let raw_id = app.session.documents()[1].doc.id;
    let raw = take_queued(&mut app).expect("raw open queues dialog");
    open_raw(&mut app, &ctx, raw).unwrap();
    let reply = menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();

    assert_eq!(app.session.documents()[0].doc.id, raw_id, "script moved RAW tab to index 0");
    assert_eq!(app.session.documents()[1].doc.id, control_id, "control tab shifted to index 1");
    assert_eq!(reply["document"].as_u64(), Some(0), "reply reports RAW document's post-callback index: {reply}");
}

#[test]
fn open_document_script_closing_raw_tab_removes_reply_document() {
    let (mut app, dng) = default_raw_app();
    let ctx = app.ctx().clone();
    app.session.execute("file.new", json!({"width": 16, "height": 16, "name": "Control"})).unwrap();
    let control_id = app.session.documents()[0].doc.id;
    app.session.execute("file.scripts.scriptEventsManager", json!({"enabled": true, "add": {"event": "openDocument", "steps": [["file.close", {}]]}})).unwrap();
    app.open_bytes("IMG_0051.dng", &dng).unwrap();
    assert_eq!(app.session.documents().len(), 2);
    let raw = take_queued(&mut app).expect("raw open queues dialog");
    open_raw(&mut app, &ctx, raw).unwrap();
    let reply = menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();

    assert_eq!(app.session.documents().len(), 1, "script closed the RAW document");
    assert_eq!(app.session.documents()[0].doc.id, control_id, "only the control document remains");
    assert!(reply.get("document").is_none(), "reply omits document index when RAW was closed by callback: {reply}");
}

fn small_png_bytes() -> Vec<u8> {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 8, "height": 8, "name": "Other"})).unwrap();
    let doc = session.active().unwrap().doc.clone();
    photocraft_io::export(&doc, "other.png", &Default::default()).unwrap().bytes
}

#[test]
fn same_poll_non_raw_open_script_edit_on_raw_filter_stays_undoable() {
    let (mut app, dng) = default_raw_app();
    let ctx = app.ctx().clone();
    app.run(
        "prefs.set",
        json!({"values": {
            "rawDefaults.colorSpace": "srgb",
            "rawDefaults.bitDepth": "8",
            "rawDefaults.resolution": 300.0,
        }}),
    )
    .unwrap();
    app.open_bytes("IMG_0060.dng", &dng).unwrap();
    let raw_id = app.session.documents()[0].doc.id;
    let raw = take_queued(&mut app).expect("raw open queues dialog");
    open_raw(&mut app, &ctx, raw).unwrap();

    // Register an openDocument script that selects the RAW tab (index 0) and rotates it 90° CW.
    app.session
        .execute(
            "file.scripts.scriptEventsManager",
            json!({"enabled": true, "add": {"event": "openDocument", "steps": [["document.activate", {"document": 0}], ["image.imageRotation.90cw", {}]]}}),
        )
        .unwrap();

    app.background_jobs = true;
    // Start a non-RAW background open BEFORE the RAW filter job so its JobEvent arrives first in the same poll.
    let png = std::sync::Arc::new(small_png_bytes());
    crate::jobs_ui::start_open(&mut app, "other.png", None, photocraft_engine::jobs::OpenSource::Bytes(png), None, None).unwrap();
    let non_raw_job = app.jobs.opens.last().expect("tracked non-RAW open tab").job;

    // Commit the RAW dialog with a filter-only edit (no sensor redevelop).
    let reply = menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"contrast": 30}, "commit": true}})).unwrap().unwrap();
    let filter_job = photocraft_engine::jobs::JobId(reply["filter"]["job"].as_u64().expect("background filter job"));

    // Finish both jobs in the engine so both JobEvents land in one poll_jobs -> on_events batch,
    // with the non-RAW open event before the RAW filter event.
    app.session.wait_job(non_raw_job).unwrap();
    app.session.wait_job(filter_job).unwrap();
    crate::jobs_ui::tick(&mut app, &ctx);

    assert!(app.raw_redevelop.is_empty(), "RAW filter job finished");
    let raw_idx = app.session.documents().iter().position(|st| st.doc.id == raw_id).expect("RAW remains open");
    app.session.set_active(raw_idx);
    {
        let st = app.session.active().unwrap();
        assert_eq!(st.doc.depth, SampleType::U8);
        assert_eq!(st.doc.resolution_dpi, 300.0);
        assert!(profile_name(&app).to_lowercase().contains("srgb"));
        // Both openDocument invocations (non-RAW open and RAW open) rotated the RAW; neither Undo entry was wiped.
        assert_eq!(st.history.entries().len(), 3, "Open plus both script rotations must remain in history: {:?}", st.history.entries());
        assert_eq!(st.history.entries()[0], "Open");
        assert!(st.history.can_undo());
        assert!(st.is_dirty());
    }

    // Undoing twice returns cleanly to the unrotated 48x32 developed sRGB 8-bit opening state.
    assert_eq!(app.session.execute("history.undo", json!({})).unwrap(), json!(true));
    assert_eq!(app.session.active().unwrap().doc.bounds().width(), 32);
    assert_eq!(app.session.execute("history.undo", json!({})).unwrap(), json!(true));
    let st = app.session.active().unwrap();
    let bounds = st.doc.bounds();
    assert_eq!((bounds.width(), bounds.height()), (48, 32));
    assert_eq!(st.history.entries(), ["Open"]);
    assert!(!st.history.can_undo());
    assert!(!app.session.is_enabled("history.undo"));
}

#[test]
fn same_poll_non_raw_open_script_edit_on_raw_redevelop_stays_undoable() {
    let (mut app, dng) = default_raw_app();
    let ctx = app.ctx().clone();
    app.run(
        "prefs.set",
        json!({"values": {
            "rawDefaults.colorSpace": "srgb",
            "rawDefaults.bitDepth": "8",
            "rawDefaults.resolution": 300.0,
        }}),
    )
    .unwrap();
    app.open_bytes("IMG_0061.dng", &dng).unwrap();
    let original_id = app.session.documents()[0].doc.id;
    let raw = take_queued(&mut app).expect("raw open queues dialog");
    open_raw(&mut app, &ctx, raw).unwrap();

    app.session
        .execute(
            "file.scripts.scriptEventsManager",
            json!({"enabled": true, "add": {"event": "openDocument", "steps": [["document.activate", {"document": 0}], ["image.imageRotation.90cw", {}]]}}),
        )
        .unwrap();

    app.background_jobs = true;
    let png = std::sync::Arc::new(small_png_bytes());
    crate::jobs_ui::start_open(&mut app, "other.png", None, photocraft_engine::jobs::OpenSource::Bytes(png), None, None).unwrap();
    let non_raw_job = app.jobs.opens.last().expect("tracked non-RAW open tab").job;

    // Exposure-only edit: runs REDEVELOP_JOB with no follow-up filter.cameraRaw step.
    let reply = menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"exposure": 0.6}, "commit": true}})).unwrap().unwrap();
    let redevelop_job = photocraft_engine::jobs::JobId(reply["job"].as_u64().expect("background redevelop job"));

    app.session.wait_job(non_raw_job).unwrap();
    app.session.wait_job(redevelop_job).unwrap();
    crate::jobs_ui::tick(&mut app, &ctx);

    assert!(app.raw_redevelop.is_empty(), "RAW redevelop finished");
    app.session.set_active(0);
    {
        let st = app.session.active().unwrap();
        assert_ne!(st.doc.id, original_id, "sensor edit replaced the document");
        assert_eq!(st.doc.depth, SampleType::U8);
        assert_eq!(st.doc.resolution_dpi, 300.0);
        assert!(profile_name(&app).to_lowercase().contains("srgb"));
        assert_eq!(st.history.entries().len(), 3, "Open plus both script rotations must remain in history: {:?}", st.history.entries());
        assert_eq!(st.history.entries()[0], "Open");
        assert!(st.history.can_undo());
        assert!(st.is_dirty());
    }

    assert_eq!(app.session.execute("history.undo", json!({})).unwrap(), json!(true));
    assert_eq!(app.session.active().unwrap().doc.bounds().width(), 32);
    assert_eq!(app.session.execute("history.undo", json!({})).unwrap(), json!(true));
    let st = app.session.active().unwrap();
    let bounds = st.doc.bounds();
    assert_eq!((bounds.width(), bounds.height()), (48, 32));
    assert_eq!(st.history.entries(), ["Open"]);
    assert!(!st.history.can_undo());
    assert!(!app.session.is_enabled("history.undo"));
}

#[test]
fn isolate_layers_during_background_filter_keeps_single_open_state() {
    let (mut app, dng) = default_raw_app();
    let ctx = app.ctx().clone();
    app.run(
        "prefs.set",
        json!({"values": {
            "rawDefaults.colorSpace": "srgb",
            "rawDefaults.bitDepth": "8",
            "rawDefaults.resolution": 300.0,
        }}),
    )
    .unwrap();
    app.open_bytes("IMG_0070.dng", &dng).unwrap();
    let raw = take_queued(&mut app).expect("raw open queues dialog");
    open_raw(&mut app, &ctx, raw).unwrap();
    app.background_jobs = true;

    let rev_before = app.session.active().unwrap().revision;
    let reply = menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"contrast": 30}, "commit": true}})).unwrap().unwrap();
    let filter_job = photocraft_engine::jobs::JobId(reply["filter"]["job"].as_u64().expect("background filter job"));
    let doc_id = app.session.active().unwrap().doc.id;

    // Select > Isolate Layers is non-journaled, so it can run while the background RAW filter
    // job holds the document lock and bumps `revision` without adding history.
    app.session.execute("select.isolateLayers", json!({"on": true})).unwrap();
    assert!(app.session.active().unwrap().revision > rev_before);

    let result = app.session.wait_job(filter_job).unwrap();
    assert!(app.session.active().unwrap().revision >= rev_before + 2, "Isolate Layers plus filter step advances revision by at least two");
    let event = photocraft_engine::jobs::JobEvent {
        id: filter_job,
        command: "filter.cameraRaw".into(),
        label: "RAW Develop Filter".into(),
        document: Some(doc_id),
        outcome: photocraft_engine::jobs::JobOutcome::Done(result),
        error: None,
    };
    on_redevelop_event(&mut app, &event);

    assert_single_open_state(&app, "Open");
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.depth, SampleType::U8);
    assert_eq!(st.doc.resolution_dpi, 300.0);
    assert!(profile_name(&app).to_lowercase().contains("srgb"));
}

#[test]
fn layer_selection_after_background_filter_keeps_single_open_state() {
    let (mut app, dng) = default_raw_app();
    let ctx = app.ctx().clone();
    app.run(
        "prefs.set",
        json!({"values": {
            "rawDefaults.colorSpace": "srgb",
            "rawDefaults.bitDepth": "8",
            "rawDefaults.resolution": 300.0,
        }}),
    )
    .unwrap();
    app.open_bytes("IMG_0071.dng", &dng).unwrap();
    let raw = take_queued(&mut app).expect("raw open queues dialog");
    open_raw(&mut app, &ctx, raw).unwrap();
    app.background_jobs = true;

    let rev_before = app.session.active().unwrap().revision;
    let reply = menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"contrast": 30}, "commit": true}})).unwrap().unwrap();
    let filter_job = photocraft_engine::jobs::JobId(reply["filter"]["job"].as_u64().expect("background filter job"));
    let doc_id = app.session.active().unwrap().doc.id;
    let layer_id = app.session.active().unwrap().active_layer.expect("active layer");

    let result = app.session.wait_job(filter_job).unwrap();
    // Simulate a same-poll callback (e.g. a Print script) selecting the RAW's existing layer
    // after the filter job unlocks the document but before `finalize_filter_step` runs.
    app.session.execute("layer.select", json!({"layer": layer_id.0})).unwrap();
    assert!(app.session.active().unwrap().revision >= rev_before + 2, "layer.select after filter step advances revision without adding history");

    let event = photocraft_engine::jobs::JobEvent {
        id: filter_job,
        command: "filter.cameraRaw".into(),
        label: "RAW Develop Filter".into(),
        document: Some(doc_id),
        outcome: photocraft_engine::jobs::JobOutcome::Done(result),
        error: None,
    };
    on_redevelop_event(&mut app, &event);

    assert_single_open_state(&app, "Open");
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.depth, SampleType::U8);
    assert_eq!(st.doc.resolution_dpi, 300.0);
    assert!(profile_name(&app).to_lowercase().contains("srgb"));
}

#[test]
fn intervening_edit_after_background_filter_preserves_undo_history() {
    let (mut app, dng) = default_raw_app();
    let ctx = app.ctx().clone();
    app.run(
        "prefs.set",
        json!({"values": {
            "rawDefaults.colorSpace": "srgb",
            "rawDefaults.bitDepth": "8",
            "rawDefaults.resolution": 300.0,
        }}),
    )
    .unwrap();
    app.open_bytes("IMG_0072.dng", &dng).unwrap();
    let raw = take_queued(&mut app).expect("raw open queues dialog");
    open_raw(&mut app, &ctx, raw).unwrap();
    app.background_jobs = true;

    let reply = menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"contrast": 30}, "commit": true}})).unwrap().unwrap();
    let filter_job = photocraft_engine::jobs::JobId(reply["filter"]["job"].as_u64().expect("background filter job"));
    let doc_id = app.session.active().unwrap().doc.id;

    let result = app.session.wait_job(filter_job).unwrap();
    // Simulate a same-poll callback making a real edit after the filter unlocks the document
    // and before `finalize_filter_step` runs.
    app.session.execute("image.imageRotation.90cw", json!({})).unwrap();

    let event = photocraft_engine::jobs::JobEvent {
        id: filter_job,
        command: "filter.cameraRaw".into(),
        label: "RAW Develop Filter".into(),
        document: Some(doc_id),
        outcome: photocraft_engine::jobs::JobOutcome::Done(result),
        error: None,
    };
    on_redevelop_event(&mut app, &event);

    let st = app.session.active().unwrap();
    assert!(st.history.can_undo(), "intervening script edit must keep its Undo history");
    assert!(st.is_dirty(), "intervening script edit must leave the document modified");
    assert_eq!(st.doc.depth, SampleType::U8);
    assert_eq!(st.doc.resolution_dpi, 300.0);
    assert!(profile_name(&app).to_lowercase().contains("srgb"));
}

#[test]
fn non_undoable_visibility_edit_after_background_filter_leaves_document_modified() {
    let (mut app, dng) = default_raw_app();
    let ctx = app.ctx().clone();
    app.run("history.options", json!({"makeLayerVisibilityChangesUndoable": false})).unwrap();
    app.open_bytes("IMG_0073.dng", &dng).unwrap();
    let raw = take_queued(&mut app).expect("raw open queues dialog");
    open_raw(&mut app, &ctx, raw).unwrap();
    app.background_jobs = true;

    let reply = menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"contrast": 30}, "commit": true}})).unwrap().unwrap();
    let filter_job = photocraft_engine::jobs::JobId(reply["filter"]["job"].as_u64().expect("background filter job"));
    let doc_id = app.session.active().unwrap().doc.id;
    let layer_id = app.session.active().unwrap().active_layer.expect("active layer");

    let result = app.session.wait_job(filter_job).unwrap();
    // A same-poll callback hides a layer after the filter unlocks the document: with visibility
    // changes not undoable the document changes but its history does not advance.
    let past = app.session.active().unwrap().history.entries().len();
    app.session.execute("layer.hideLayers", json!({"layer": layer_id.0})).unwrap();
    assert_eq!(app.session.active().unwrap().history.entries().len(), past, "the visibility edit adds no history state");

    let event = photocraft_engine::jobs::JobEvent {
        id: filter_job,
        command: "filter.cameraRaw".into(),
        label: "RAW Develop Filter".into(),
        document: Some(doc_id),
        outcome: photocraft_engine::jobs::JobOutcome::Done(result),
        error: None,
    };
    on_redevelop_event(&mut app, &event);

    let st = app.session.active().unwrap();
    assert!(st.is_dirty(), "the script's content change must leave the document modified");
}

#[test]
fn timeline_created_after_background_filter_leaves_document_modified() {
    let (mut app, dng) = default_raw_app();
    let ctx = app.ctx().clone();
    app.open_bytes("IMG_0074.dng", &dng).unwrap();
    let raw = take_queued(&mut app).expect("raw open queues dialog");
    open_raw(&mut app, &ctx, raw).unwrap();
    app.background_jobs = true;

    let reply = menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"contrast": 30}, "commit": true}})).unwrap().unwrap();
    let filter_job = photocraft_engine::jobs::JobId(reply["filter"]["job"].as_u64().expect("background filter job"));
    let doc_id = app.session.active().unwrap().doc.id;

    let result = app.session.wait_job(filter_job).unwrap();
    // A same-poll callback creates a timeline: persisted document data, but no history state.
    let past = app.session.active().unwrap().history.entries().len();
    app.session.execute("timeline.create", json!({})).unwrap();
    assert_eq!(app.session.active().unwrap().history.entries().len(), past, "timeline creation adds no history state");

    let event = photocraft_engine::jobs::JobEvent {
        id: filter_job,
        command: "filter.cameraRaw".into(),
        label: "RAW Develop Filter".into(),
        document: Some(doc_id),
        outcome: photocraft_engine::jobs::JobOutcome::Done(result),
        error: None,
    };
    on_redevelop_event(&mut app, &event);

    let st = app.session.active().unwrap();
    assert!(st.doc.timeline.is_some());
    assert!(st.is_dirty(), "the timeline must leave the document modified");
}

#[test]
fn edit_while_raw_awaits_dialog_keeps_undo_when_dialog_commits_unchanged() {
    let (mut app, dng) = default_raw_app();
    let ctx = app.ctx().clone();
    app.open_bytes("IMG_0075.dng", &dng).unwrap();
    let raw = take_queued(&mut app).expect("raw open queues dialog");
    open_raw(&mut app, &ctx, raw).unwrap();
    // Another open's Open Document script rotates the RAW while its dialog is still up.
    app.session.execute("image.imageRotation.90cw", json!({})).unwrap();

    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();

    let st = app.session.active().unwrap();
    assert!(st.history.entries().iter().any(|label| label.contains("Rotate")), "the rotation stays in history: {:?}", st.history.entries());
    assert!(st.history.can_undo(), "the edit must stay undoable");
    assert!(st.is_dirty(), "the edit must leave the document modified");
}
