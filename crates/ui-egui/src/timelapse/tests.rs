use super::*;
use crate::timelapse::encode::{encode_frame, frame_document, hide_references, shrunk};
use crate::timelapse::session::{SessionLock, clean_frames, cleanup_marker, clear_spool, quarantine_staged_frames, recover_staged_frames};

#[cfg(test)]
mod ui_tests {
    use egui::accesskit::{Role, Toggled};
    use egui::vec2;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use serde_json::json;

    use super::*;

    fn app() -> Box<PhotocraftApp> {
        let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        crate::theme::install_fonts(app.ctx());
        crate::icons::register();
        egui_extras::install_image_loaders(app.ctx());
        app
    }

    fn harness() -> Harness<'static, Box<PhotocraftApp>> {
        let mut h = Harness::builder().with_context(app().ctx().clone()).with_size(vec2(900.0, 700.0)).build_ui_state(
            |ui, app: &mut Box<PhotocraftApp>| {
                let ctx = ui.ctx().clone();
                crate::timelapse::tick(app, &ctx);
                crate::timelapse::panel(app, ui);
                crate::timelapse::overlay_windows(app, &ctx);
            },
            app(),
        );
        h.run_steps(2);
        h
    }

    #[test]
    fn mini_bar_action_buttons_do_not_overlap() {
        let h = harness();
        let rect = |label: &str| {
            h.query_all_by_role(Role::Button)
                .find(|n| n.accesskit_node().label().as_deref() == Some(label))
                .unwrap_or_else(|| panic!("no button {label:?}"))
                .rect()
        };
        let start = rect("Start Recording");
        let export = rect("Export");
        let folder = rect("Open frames folder");
        let settings = rect("Settings");
        assert!(start.right() <= export.left(), "Start and Export overlap");
        assert!(export.right() <= folder.left() && folder.right() <= settings.left(), "action buttons overlap");
    }

    #[test]
    fn reopening_a_document_loads_its_session_without_starting() {
        let dir = tempfile::tempdir().unwrap();
        let doc_path = dir.path().join("reopen.png");
        let folder = dir.path().join("reopen_timelapse");
        std::fs::create_dir_all(&folder).unwrap();
        let text = json!({"sessionId": "x", "frameCount": 3, "referenceTag": "REF_", "docPath": doc_path.to_string_lossy()}).to_string();
        std::fs::write(folder.join("session.json"), text).unwrap();
        for n in 1..=3 {
            std::fs::write(folder.join(frame_name(n)), b"x").unwrap();
        }
        let mut h = harness();
        h.state_mut().run("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
        h.state_mut().session.active_mut().unwrap().path = Some(doc_path.to_string_lossy().into_owned());
        h.run_steps(3);
        let handle = Timelapse::handle(h.state());
        let r = lock(&handle);
        assert_eq!(r.session.as_ref().unwrap().state.frame_count, 3, "saved frames must load on reopen");
        assert!(!r.recording, "loading must not start recording when auto-start is off");
    }

    #[test]
    fn new_session_inherits_draft_settings() {
        let dir = tempfile::tempdir().unwrap();
        let mut h = harness();
        {
            let handle = Timelapse::handle(h.state());
            let mut r = lock(&handle);
            r.interval_edit = 5;
            r.tag_edit = "SKETCH_".into();
            r.auto_start_setting = false;
        }
        h.state_mut().run("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
        let path = dir.path().join("draft.png");
        h.state_mut().session.active_mut().unwrap().path = Some(path.to_string_lossy().into_owned());
        menu(h.state_mut(), "window.timelapse", &json!({"record": true})).unwrap().unwrap();
        menu(h.state_mut(), "window.timelapse", &json!({"record": false})).unwrap().unwrap();
        h.run_steps(3);
        let handle = Timelapse::handle(h.state());
        let r = lock(&handle);
        let state = &r.session.as_ref().unwrap().state;
        assert_eq!(state.interval_seconds, 5);
        assert_eq!(state.reference_tag, "SKETCH_");
        assert!(!state.auto_start);
    }

    #[test]
    fn start_button_dispatches_the_native_command() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("start.png");
        std::fs::write(&path, b"x").unwrap();
        let mut h = harness();
        h.state_mut().run("file.new", json!({"width": 64, "height": 64})).unwrap();
        h.state_mut().session.active_mut().unwrap().path = Some(path.to_string_lossy().into_owned());
        h.run_steps(2);
        h.get_by_role_and_label(Role::Button, "Start Recording").click();
        h.run_steps(3);
        assert!(lock(&Timelapse::handle(h.state())).recording, "the panel must dispatch the native record command");
    }

    #[test]
    fn settings_icon_opens_the_settings_window() {
        let mut h = harness();
        h.get_by_role_and_label(Role::Button, "Settings").click();
        h.run_steps(2);
        assert!(lock(&Timelapse::handle(h.state())).workbench_open, "the Settings icon must open the window");
    }

    #[test]
    fn auto_start_checkbox_survives_frames_without_a_session() {
        let dir = tempfile::tempdir().unwrap();
        let mut h = harness();
        h.state_mut().run("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
        h.state_mut().session.active_mut().unwrap().path = Some(dir.path().join("auto.png").to_string_lossy().into_owned());
        menu(h.state_mut(), "timelapse.exportWorkbench", &json!({})).unwrap().unwrap();
        h.run_steps(2);
        let label = "Record automatically";
        h.get_by_role_and_label(Role::CheckBox, label).click();
        h.run_steps(3);
        assert!(lock(&Timelapse::handle(h.state())).auto_start_setting, "the toggle must stick without a session");
        assert_eq!(h.get_by_role_and_label(Role::CheckBox, label).accesskit_node().toggled(), Some(Toggled::True));
    }

    #[test]
    fn enabling_auto_start_writes_the_session_before_recording() {
        let dir = tempfile::tempdir().unwrap();
        let mut h = harness();
        h.state_mut().run("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
        let path = dir.path().join("auto.png");
        h.state_mut().session.active_mut().unwrap().path = Some(path.to_string_lossy().into_owned());
        menu(h.state_mut(), "timelapse.exportWorkbench", &json!({})).unwrap().unwrap();
        h.run_steps(2);
        h.get_by_role_and_label(Role::CheckBox, "Record automatically").click();
        h.run_steps(4);
        let session = dir.path().join("auto_timelapse").join("session.json");
        assert!(session.exists(), "enabling the opt-in creates the session");
        let saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(session).unwrap()).unwrap();
        assert_eq!(saved["autoStart"], true);
        assert_eq!(saved["frameCount"], 0);
    }

    #[test]
    fn settings_values_survive_frames_without_a_session() {
        let mut h = harness();
        menu(h.state_mut(), "timelapse.exportWorkbench", &json!({})).unwrap().unwrap();
        h.run_steps(2);
        lock(&Timelapse::handle(h.state())).wb.target = 45.0;
        h.run_steps(4);
        assert_eq!(lock(&Timelapse::handle(h.state())).wb.target, 45.0, "an edit must not snap back");
        let output = h.get_by_role_and_label(Role::ComboBox, "Output");
        assert_eq!(output.accesskit_node().value().as_deref(), Some("Full clip only"), "dropdowns show display labels, not raw keys");
        h.get_by_role_and_label(Role::ComboBox, "Resolution");
        h.get_by_role_and_label(Role::ComboBox, "Quality");
    }
}

#[cfg(test)]
mod unit_tests {
    use super::*;

    fn named(name: &str, visible: bool) -> Layer {
        let mut l = Layer::new(name, LayerContent::Group(photocraft_doc::Group { children: Vec::new(), expanded: true, artboard: None, frame_stroke: None }));
        l.visible = visible;
        l
    }

    #[test]
    fn references_are_hidden_at_any_depth() {
        let mut group = named("Sketches", true);
        if let LayerContent::Group(g) = &mut group.content {
            g.children = vec![named("ref_pose", true), named("Lines", true)];
        }
        let mut layers = vec![named("REF_photo", true), group, named("Paint", true), named("REF_off", false)];
        assert_eq!(hide_references(&mut layers, "REF_"), 2);
        assert!(!layers[0].visible);
        assert!(layers[2].visible);
        assert!(matches!(&layers[1].content, LayerContent::Group(g) if !g.children[0].visible && g.children[1].visible));
    }

    #[test]
    fn a_frame_leaves_out_the_reference_and_the_document_alone() {
        let mut doc = Document::new("t", photocraft_geom::Size::new(8, 8), photocraft_doc::ColorMode::Rgb, photocraft_doc::SampleType::U8);
        let fmt = doc.pixel_format();
        let solid = |name: &str, rgb: [f32; 3]| {
            let mut layer = Layer::raster(name, fmt);
            let mut px = vec![1.0; fmt.channels()];
            px[..3].copy_from_slice(&rgb);
            if let LayerContent::Raster(s) = &mut layer.content {
                s.fill_rect(doc.bounds(), &px);
            }
            layer
        };
        // Bottom first: the reference sits on top of the paint.
        doc.layers = vec![solid("Paint", [1.0, 0.0, 0.0]), solid("ref_photo", [0.0, 0.0, 1.0])].into();
        let shown = photocraft_compose::flatten(&doc).get(4, 4);
        let frame = photocraft_compose::flatten(&frame_document(&doc, "REF_")).get(4, 4);
        assert_ne!(shown, frame, "the reference covers the paint in the document");
        assert!(frame[0] > 0.9 && frame[2] < 0.1, "frame shows the paint: {frame:?}");
        assert!(doc.layers.iter().all(|l| l.visible), "the document itself is untouched");
    }

    #[test]
    fn frames_are_flattened_and_shrunk_without_the_reference() {
        let mut doc = Document::new("t", photocraft_geom::Size::new(400, 100), photocraft_doc::ColorMode::Rgb, photocraft_doc::SampleType::U16);
        let fmt = doc.pixel_format();
        let solid = |name: &str, rgb: [f32; 3]| {
            let mut layer = Layer::raster(name, fmt);
            let mut px = vec![1.0; fmt.channels()];
            px[..3].copy_from_slice(&rgb);
            if let LayerContent::Raster(s) = &mut layer.content {
                s.fill_rect(doc.bounds(), &px);
            }
            layer
        };
        doc.layers = vec![solid("Paint", [1.0, 0.0, 0.0]), solid("Paint 2", [1.0, 0.0, 0.0]), solid("REF_photo", [0.0, 0.0, 1.0])].into();
        let frame = shrunk(frame_document(&doc, "REF_"), 40).unwrap();
        assert_eq!((frame.size.width, frame.size.height), (40, 10));
        assert_eq!(frame.layers.len(), 1, "flattened");
        let px = photocraft_compose::flatten(&frame).get(20, 5);
        assert!(px[0] > 0.9 && px[2] < 0.1, "the reference stays out: {px:?}");
        let small = Document::new("s", photocraft_geom::Size::new(30, 20), photocraft_doc::ColorMode::Rgb, photocraft_doc::SampleType::U8);
        let kept = shrunk(small, 40).unwrap();
        assert_eq!((kept.size.width, kept.size.height), (30, 20), "never enlarged");
    }

    #[test]
    fn only_a_visible_change_changes_the_encoded_frame() {
        let mut doc = Document::new("t", photocraft_geom::Size::new(8, 8), photocraft_doc::ColorMode::Rgb, photocraft_doc::SampleType::U8);
        let fmt = doc.pixel_format();
        doc.layers = vec![Layer::raster("Paint", fmt), named("REF_photo", true)].into();
        let dir = tempfile::tempdir().unwrap();
        let job = |doc: &Document, seq| QueuedFrame { seq, revision: seq, doc: Arc::new(doc.clone()), forced: false, attempts: 0, retry_at: None };
        let first = encode_frame(&job(&doc, 1), "REF_", &dir.path().join("1.jpg")).unwrap();
        let mut edited = doc.clone();
        edited.selection = Some(photocraft_raster::Surface::new(fmt));
        edited.layers[1].visible = false;
        let same = encode_frame(&job(&edited, 2), "REF_", &dir.path().join("2.jpg")).unwrap();
        assert_eq!(first.hash, same.hash, "selection and hiding the reference do not change the picture");
        if let LayerContent::Raster(s) = &mut edited.layers[0].content {
            s.fill_rect(photocraft_geom::Rect::new(0, 0, 2, 2), &[1.0, 0.0, 0.0, 1.0]);
        }
        let changed = encode_frame(&job(&edited, 3), "REF_", &dir.path().join("3.jpg")).unwrap();
        assert_ne!(first.hash, changed.hash, "a stroke changes the encoded frame");
    }

    #[test]
    fn session_folder_sits_next_to_the_file() {
        let (folder, name) = session_folder(Path::new("C:/art/piece.v2.psd")).unwrap();
        assert_eq!(folder, Path::new("C:/art/piece.v2_timelapse"));
        assert_eq!(name, "piece.v2.psd");
    }

    #[test]
    fn colliding_stems_use_separate_folders() {
        let a = session_folder(Path::new("C:/art/piece.psd")).unwrap().0;
        let b = alternate_folder(Path::new("C:/art/piece.png"));
        assert_ne!(a, b);
        assert!(b.to_string_lossy().contains("piece_png_timelapse"));
    }

    #[test]
    fn video_size_fits_and_stays_even() {
        assert_eq!(video_size((4000, 3000), "original"), (2560, 1920));
        assert_eq!(video_size((1001, 777), "original"), (1000, 776));
        assert_eq!(video_size((3000, 9000), "original"), (852, 2560));
        // Resolution caps the short side and keeps the artboard's ratio; it never enlarges.
        assert_eq!(video_size((4000, 4000), "720"), (720, 720));
        assert_eq!(video_size((4000, 3000), "1080"), (1440, 1080));
        assert_eq!(video_size((3840, 2160), "1440"), (2560, 1440), "16:9 artboards reach the 1440p preset");
        assert_eq!(video_size((800, 600), "1080"), (800, 600));
        // The even minimum pads a one-pixel side; encoded frames keep the source size.
        assert_eq!(video_size((1, 100), "original"), (2, 100));
        assert_eq!(video_size((100, 1), "original"), (100, 2));
    }

    #[test]
    fn reads_a_saved_session_and_keeps_unknown_fields() {
        let text = r#"{"sessionId":"1_abc","createdAt":"2026-01-01T00:00:00Z","frameCount":42,"intervalSeconds":15,"referenceTag":"REF_","lastHistorySignature":"3:Brush:9"}"#;
        let s: SessionFile = serde_json::from_str(text).unwrap();
        assert_eq!((s.frame_count, s.interval_seconds), (42, 15));
        assert_eq!(s.reference_tag, "REF_");
        let back = serde_json::to_value(&s).unwrap();
        assert_eq!(back["lastHistorySignature"], "3:Brush:9");
        // Older sessions have no export fields. Assert only the invariants here; the exact
        // defaults are chosen values and should be free to change without editing this test.
        assert!(s.playback_fps > 0);
        assert!(s.target_seconds.is_finite() && s.target_seconds > 0.0);
        assert!(s.hold_seconds >= 0.0 && s.preview_seconds >= 0.0);
    }

    #[test]
    fn sped_up_job_fits_the_target_length() {
        let opts =
            ExportOptions { frames: 900, width: 1920, height: 1080, playback_fps: 24, target_seconds: 30.0, hold_seconds: 0.0, preview_seconds: 0.0, crf: 23 };
        let jobs = ffmpeg_jobs(opts, Path::new("."), "both");
        assert_eq!(jobs[1].1[jobs[1].1.iter().position(|a| a == "-framerate").unwrap() + 1], "30.000");
        assert!(jobs[0].1.contains(&"-xerror".to_string()), "decode errors must fail the export before cleanup");
        assert!(jobs[0].1.contains(&"24".to_string()));
        let pattern = jobs[0].1.iter().position(|a| a == "frame_%06d.jpg").unwrap();
        assert_eq!((jobs[0].1[pattern - 3].as_str(), jobs[0].1[pattern - 2].as_str()), ("-start_number", "1"));
        assert_eq!(jobs[1].0, "sped_up_30s.mp4");
    }

    #[test]
    fn jpeg_dimensions_handles_fill_bytes_and_large_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("large-metadata.jpg");
        let mut bytes = vec![0xff, 0xd8];
        // One APP segment at the maximum u16 length, then another APP segment: > 64 KB total.
        bytes.extend_from_slice(&[0xff, 0xe1, 0xff, 0xff]);
        bytes.extend(std::iter::repeat_n(0u8, 65533));
        bytes.extend_from_slice(&[0xff, 0xe2, 0x00, 0x10]);
        bytes.extend(std::iter::repeat_n(0u8, 14));
        // Legal fill bytes before the SOF marker.
        bytes.extend_from_slice(&[0xff, 0xff, 0xff, 0xc0]);
        bytes.extend_from_slice(&17u16.to_be_bytes());
        bytes.push(8);
        bytes.extend_from_slice(&8u16.to_be_bytes());
        bytes.extend_from_slice(&4u16.to_be_bytes());
        bytes.push(3);
        bytes.extend(std::iter::repeat_n(0u8, 9));
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(jpeg_dimensions(&path), Some((4, 8)));
    }

    #[test]
    fn reopening_reconciles_stale_frame_dimensions() {
        let dir = tempfile::tempdir().unwrap();
        let doc_path = dir.path().join("reopen.png");
        std::fs::write(&doc_path, b"x").unwrap();
        let folder = dir.path().join("reopen_timelapse");
        std::fs::create_dir_all(&folder).unwrap();
        write_jpeg(&folder.join(frame_name(1)), 4, 8);
        let text = serde_json::json!({
            "sessionId": "x",
            "frameCount": 1,
            "docPath": doc_path.to_string_lossy(),
            "frameWidth": 99,
            "frameHeight": 99,
        })
        .to_string();
        std::fs::write(folder.join("session.json"), text).unwrap();
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", serde_json::json!({"width": 64, "height": 64})).unwrap();
        app.session.active_mut().unwrap().path = Some(doc_path.to_string_lossy().into_owned());
        let mut r = Recorder::default();
        r.attach(&app).unwrap();
        let state = &r.session.as_ref().unwrap().state;
        assert_eq!((state.frame_count, state.frame_width, state.frame_height), (1, 4, 8));
    }

    #[test]
    fn reopening_zero_frames_clears_stale_dimensions() {
        let dir = tempfile::tempdir().unwrap();
        let doc_path = dir.path().join("empty.png");
        std::fs::write(&doc_path, b"x").unwrap();
        let folder = dir.path().join("empty_timelapse");
        std::fs::create_dir_all(&folder).unwrap();
        let text = serde_json::json!({
            "sessionId": "x",
            "frameCount": 0,
            "docPath": doc_path.to_string_lossy(),
            "frameWidth": 99,
            "frameHeight": 99,
        })
        .to_string();
        std::fs::write(folder.join("session.json"), text).unwrap();
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", serde_json::json!({"width": 64, "height": 64})).unwrap();
        app.session.active_mut().unwrap().path = Some(doc_path.to_string_lossy().into_owned());
        let mut r = Recorder::default();
        r.attach(&app).unwrap();
        let state = &r.session.as_ref().unwrap().state;
        assert_eq!((state.frame_count, state.frame_width, state.frame_height), (0, 0, 0));
    }

    #[test]
    fn stop_drains_the_attached_document_when_another_tab_is_active() {
        let dir = tempfile::tempdir().unwrap();
        let first_path = dir.path().join("first.png");
        std::fs::write(&first_path, b"x").unwrap();
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", serde_json::json!({"width": 8, "height": 8})).unwrap();
        app.session.active_mut().unwrap().path = Some(first_path.to_string_lossy().into_owned());
        let first_doc = app.session.active().unwrap().doc.id;
        app.run("file.new", serde_json::json!({"width": 8, "height": 8})).unwrap();
        assert!(app.session.set_active(0));
        app.run("layer.select", serde_json::json!({"layer": {"background": true}})).unwrap();
        app.session.set_pixel_commits_enabled(true);
        app.run("image.adjustments.invert", serde_json::json!({})).unwrap();
        let revision = app.session.active().unwrap().revision;
        assert!(app.session.set_active(1));

        let mut attached = attached();
        attached.doc = first_doc;
        attached.path = first_path.to_string_lossy().into_owned();
        attached.folder = dir.path().join("first_timelapse");
        let mut r = Recorder { recording: true, session: Some(attached), last_observed: 0, ..Default::default() };
        r.set_recording(&mut app, false).unwrap();
        assert!(r.next_seq > 1, "the first document's commit is drained while another tab is active");
        assert_eq!((r.last_observed, r.last_seen), (revision, revision));
    }

    #[test]
    fn stop_flushes_the_debounced_revision_when_another_tab_is_active() {
        let dir = tempfile::tempdir().unwrap();
        let first_path = dir.path().join("debounced.png");
        std::fs::write(&first_path, b"x").unwrap();
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", serde_json::json!({"width": 8, "height": 8})).unwrap();
        app.session.active_mut().unwrap().path = Some(first_path.to_string_lossy().into_owned());
        let first_doc = app.session.active().unwrap().doc.id;
        app.run("file.new", serde_json::json!({"width": 8, "height": 8})).unwrap();
        assert!(app.session.set_active(0));
        app.run("layer.select", serde_json::json!({"layer": {"background": true}})).unwrap();
        app.run("image.adjustments.invert", serde_json::json!({})).unwrap();
        let revision = app.session.active().unwrap().revision;
        assert!(app.session.set_active(1));

        let mut attached = attached();
        attached.doc = first_doc;
        attached.path = first_path.to_string_lossy().into_owned();
        attached.folder = dir.path().join("debounced_timelapse");
        attached.state.interval_seconds = 5;
        let mut r = Recorder { recording: true, session: Some(attached), last_observed: 0, ..Default::default() };
        r.set_recording(&mut app, false).unwrap();
        assert!(r.next_seq > 1, "the delayed revision is flushed from the inactive tab");
        assert_eq!((r.last_observed, r.last_seen), (revision, revision));
    }

    #[test]
    fn an_uncommitted_cleanup_is_recovered_before_a_new_pass() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("frame_000001.jpg.deleting"), b"one").unwrap();
        clean_frames(dir.path(), Some(0)).unwrap();
        assert!(dir.path().join("frame_000001.jpg").exists(), "an unfiled cleanup must restore its frame first");
        assert!(!dir.path().join("frame_000001.jpg.deleting").exists());
    }

    #[test]
    fn a_completed_cleanup_quarantines_staged_frames_before_a_new_pass() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(cleanup_marker(dir.path()), b"").unwrap();
        std::fs::write(dir.path().join("frame_000002.jpg.deleting"), b"two").unwrap();
        clean_frames(dir.path(), Some(0)).unwrap();
        assert!(!dir.path().join("frame_000002.jpg").exists(), "a completed cleanup's frame is not restored");
        assert!(!dir.path().join("frame_000002.jpg.deleting").exists());
    }

    #[test]
    fn a_broken_cleanup_detaches_then_recovers_on_attach() {
        let dir = tempfile::tempdir().unwrap();
        let doc_path = dir.path().join("broken.png");
        std::fs::write(&doc_path, b"x").unwrap();
        let folder = dir.path().join("broken_timelapse");
        std::fs::create_dir_all(&folder).unwrap();
        write_jpeg(&folder.join("frame_000001.jpg.deleting"), 4, 8);
        let text = serde_json::json!({
            "sessionId": "x",
            "frameCount": 0,
            "docPath": doc_path.to_string_lossy(),
            "frameWidth": 99,
            "frameHeight": 99,
        })
        .to_string();
        std::fs::write(folder.join("session.json"), text).unwrap();

        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", serde_json::json!({"width": 64, "height": 64})).unwrap();
        app.session.active_mut().unwrap().path = Some(doc_path.to_string_lossy().into_owned());
        let mut attached = attached();
        attached.doc = app.session.active().unwrap().doc.id;
        attached.path = doc_path.to_string_lossy().into_owned();
        attached.folder = folder.clone();
        let mut r =
            Recorder { recording: true, session: Some(attached), last_capture: Some(std::time::Instant::now()), last_hash: Some(1), ..Default::default() };
        r.detach_broken();
        assert!(r.session.is_none());
        assert!(r.session_lock.is_none());
        assert!(!r.recording);
        assert!(r.pending.is_empty());
        assert!(r.last_capture.is_none());
        assert!(r.last_hash.is_none());

        r.attach(&app).unwrap();
        assert!(folder.join(frame_name(1)).exists(), "attach recovers the staged frame");
        assert!(!folder.join("frame_000001.jpg.deleting").exists());
        let state = &r.session.as_ref().unwrap().state;
        assert_eq!((state.frame_count, state.frame_width, state.frame_height), (1, 4, 8));
    }

    #[test]
    fn export_folders_are_reserved_exclusively() {
        let dir = tempfile::tempdir().unwrap();
        let exports = dir.path().join("exports");
        std::fs::create_dir_all(exports.join("123")).unwrap();
        let reserved = reserve_export_folder(&exports, 123).unwrap();
        assert_eq!(reserved.file_name().unwrap(), "123_1");
        assert!(reserved.is_dir());
    }

    #[test]
    fn highest_frame_ignores_noncanonical_names() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("frame_2.jpg"), b"stray").unwrap();
        std::fs::write(dir.path().join("frame_000003.jpg.part"), b"partial").unwrap();
        std::fs::write(dir.path().join("frame_000000.jpg"), b"zero").unwrap();
        assert_eq!(highest_frame(dir.path()).unwrap(), 0, "only finished canonical frames count");
        std::fs::write(dir.path().join("frame_000002.jpg"), b"two").unwrap();
        assert_eq!(highest_frame(dir.path()).unwrap(), 2);
    }

    #[test]
    fn spool_cleanup_leaves_unrelated_files() {
        let dir = tempfile::tempdir().unwrap();
        let spool = dir.path().join("spool");
        std::fs::create_dir_all(&spool).unwrap();
        std::fs::write(spool.join("notes.txt"), b"keep").unwrap();
        std::fs::write(spool.join("12.jpg"), b"frame").unwrap();
        std::fs::write(spool.join("13.jpg.part"), b"part").unwrap();
        clear_spool(dir.path());
        assert!(spool.join("notes.txt").exists(), "the recorder deletes only its own spool files");
        assert!(!spool.join("12.jpg").exists());
        assert!(!spool.join("13.jpg.part").exists());
    }

    #[test]
    fn trash_cleanup_leaves_unrelated_files() {
        let dir = tempfile::tempdir().unwrap();
        let trash = dir.path().join("trash");
        std::fs::create_dir_all(&trash).unwrap();
        std::fs::write(trash.join("notes.txt"), b"keep").unwrap();
        std::fs::write(trash.join("frame_000001.jpg.deleting"), b"old").unwrap();
        std::fs::write(trash.join("frame_000002.jpg.deleting.1"), b"old").unwrap();
        std::fs::write(trash.join("frame_000003.jpg.part.deleting"), b"old").unwrap();
        clean_frames(dir.path(), None).unwrap();
        assert!(trash.join("notes.txt").exists(), "unrelated trash files are not ours");
        assert!(!trash.join("frame_000001.jpg.deleting").exists());
        assert!(!trash.join("frame_000002.jpg.deleting.1").exists());
        assert!(!trash.join("frame_000003.jpg.part.deleting").exists());
    }

    #[test]
    fn recovery_ignores_noncanonical_staged_names() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("frame_notes.jpg.backup.deleting"), b"not ours").unwrap();
        recover_staged_frames(dir.path()).unwrap();
        assert!(dir.path().join("frame_notes.jpg.backup.deleting").exists(), "only numbered frames are recovered");
    }

    #[test]
    fn completed_cleanup_ignores_a_partial_jpeg_as_a_sequence() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(cleanup_marker(dir.path()), b"").unwrap();
        std::fs::write(dir.path().join("frame_000002.jpg.part"), b"partial").unwrap();
        std::fs::write(dir.path().join("frame_000001.jpg.deleting"), b"one").unwrap();
        recover_staged_frames(dir.path()).unwrap();
        assert!(!dir.path().join("frame_000001.jpg").exists(), "a .part file is not a live sequence");
        assert!(!dir.path().join("frame_000001.jpg.deleting").exists());
    }

    #[test]
    fn disk_usage_counts_only_finished_frames() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("frame_000001.jpg"), b"abc").unwrap();
        std::fs::write(dir.path().join("frame_notes.jpg"), b"longer").unwrap();
        std::fs::write(dir.path().join("frame_000002.jpg.part"), b"partial").unwrap();
        assert_eq!(frames_bytes(dir.path()), 3);
    }

    #[test]
    fn cleanup_ignores_directories_named_like_frames() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("frame_000001.jpg")).unwrap();
        clean_frames(dir.path(), None).unwrap();
        assert!(dir.path().join("frame_000001.jpg").is_dir(), "a directory is not a captured frame");
        assert!(!dir.path().join("trash").join("frame_000001.jpg").exists());
    }

    #[test]
    fn clearing_waits_for_a_pending_capture() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", serde_json::json!({"width": 2, "height": 2})).unwrap();
        let doc = app.session.active().unwrap().doc.clone();
        let mut r = Recorder::default();
        r.enqueue_frame(1, doc, false);
        let error = r.clear_frames().unwrap_err();
        assert!(error.contains("Wait"), "a retrying or queued capture blocks cleanup: {error}");
    }

    #[test]
    fn a_session_folder_has_one_writer() {
        let dir = tempfile::tempdir().unwrap();
        let first = SessionLock::acquire(dir.path()).unwrap();
        let error = SessionLock::acquire(dir.path()).unwrap_err();
        assert!(error.contains("already"), "a second writer is refused: {error}");
        drop(first);
        let second = SessionLock::acquire(dir.path()).unwrap();
        drop(second);
    }

    #[test]
    fn an_ownerless_folder_with_staged_frames_is_not_adopted() {
        let dir = tempfile::tempdir().unwrap();
        let doc_path = dir.path().join("staged.png");
        std::fs::write(&doc_path, b"x").unwrap();
        let populated = dir.path().join("staged_timelapse");
        std::fs::create_dir_all(&populated).unwrap();
        std::fs::write(populated.join("frame_000001.jpg.deleting"), b"staged").unwrap();
        assert!(folder_has_frames(&populated), "a staged frame still marks the folder as populated");
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", serde_json::json!({"width": 8, "height": 8})).unwrap();
        app.session.active_mut().unwrap().path = Some(doc_path.to_string_lossy().into_owned());
        let mut r = Recorder::default();
        r.attach(&app).unwrap();
        assert_ne!(r.session.as_ref().unwrap().folder, populated, "staged frames belong to another recording");
    }

    #[test]
    fn a_populated_ownerless_folder_is_not_adopted() {
        let dir = tempfile::tempdir().unwrap();
        let doc_path = dir.path().join("piece.png");
        std::fs::write(&doc_path, b"x").unwrap();
        let populated = dir.path().join("piece_timelapse");
        std::fs::create_dir_all(&populated).unwrap();
        std::fs::write(populated.join("frame_000001.jpg"), b"other document").unwrap();
        assert!(owned_session_folder(&doc_path).unwrap().is_none(), "ownerless folders are not auto-resumed");
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", serde_json::json!({"width": 8, "height": 8})).unwrap();
        app.session.active_mut().unwrap().path = Some(doc_path.to_string_lossy().into_owned());
        let mut r = Recorder::default();
        r.attach(&app).unwrap();
        assert_ne!(r.session.as_ref().unwrap().folder, populated, "frames without an owner belong to someone else");
    }

    #[test]
    fn cleanup_leftovers_are_kept_out_of_the_next_sequence() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("frame_000003.jpg.deleting"), b"old").unwrap();
        quarantine_staged_frames(dir.path()).unwrap();
        assert!(!dir.path().join("frame_000003.jpg.deleting").exists(), "the active folder is clear");
        assert!(dir.path().join("trash").join("frame_000003.jpg.deleting").exists());
        std::fs::write(dir.path().join("frame_000001.jpg"), b"new").unwrap();
        recover_staged_frames(dir.path()).unwrap();
        assert!(!dir.path().join("frame_000003.jpg").exists(), "an earlier cleanup is not restored into a new sequence");
    }

    #[test]
    fn quarantine_leaves_unrelated_deleting_files_alone() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("notes.deleting"), b"keep").unwrap();
        std::fs::write(dir.path().join("frame_000003.jpg.deleting"), b"old").unwrap();
        quarantine_staged_frames(dir.path()).unwrap();
        assert!(dir.path().join("notes.deleting").exists(), "only numbered timelapse frames are ours");
        assert!(!dir.path().join("frame_000003.jpg.deleting").exists());
    }

    #[test]
    fn quarantine_does_not_overwrite_an_earlier_trash_file() {
        let dir = tempfile::tempdir().unwrap();
        let trash = dir.path().join("trash");
        std::fs::create_dir_all(&trash).unwrap();
        std::fs::write(trash.join("frame_000001.jpg.deleting"), b"old").unwrap();
        std::fs::write(dir.path().join("frame_000001.jpg.deleting"), b"new").unwrap();
        quarantine_staged_frames(dir.path()).unwrap();
        assert_eq!(std::fs::read(trash.join("frame_000001.jpg.deleting")).unwrap(), b"old");
        assert_eq!(std::fs::read(trash.join("frame_000001.jpg.deleting.1")).unwrap(), b"new");
    }

    #[test]
    fn cleanup_retries_frames_left_in_trash() {
        let dir = tempfile::tempdir().unwrap();
        let trash = dir.path().join("trash");
        std::fs::create_dir_all(&trash).unwrap();
        std::fs::write(trash.join("frame_000003.jpg.deleting"), b"old").unwrap();
        clean_frames(dir.path(), None).unwrap();
        assert!(!trash.join("frame_000003.jpg.deleting").exists(), "a later cleanup retries the trash");
    }

    #[test]
    fn completed_cleanup_discards_leftovers_instead_of_restoring_them() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("frame_000001.jpg"), b"new").unwrap();
        std::fs::write(dir.path().join("frame_000003.jpg.deleting"), b"old").unwrap();
        std::fs::write(cleanup_marker(dir.path()), b"").unwrap();
        recover_staged_frames(dir.path()).unwrap();
        assert!(!dir.path().join("frame_000003.jpg").exists(), "a completed cleanup never restores an old frame");
        assert!(!dir.path().join("frame_000003.jpg.deleting").exists());
        assert!(dir.path().join("frame_000001.jpg").exists());
    }

    #[test]
    fn cleanup_marks_its_completion() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("frame_000001.jpg"), b"one").unwrap();
        clean_frames(dir.path(), None).unwrap();
        assert!(cleanup_marker(dir.path()).is_file(), "a finished cleanup is marked so recovery cannot restore it");
        assert!(!dir.path().join("frame_000001.jpg").exists());
    }

    #[test]
    fn interrupted_cleanup_restores_staged_frames() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("frame_000001.jpg.deleting"), b"one").unwrap();
        std::fs::write(dir.path().join("frame_000002.jpg"), b"two").unwrap();
        recover_staged_frames(dir.path()).unwrap();
        assert!(dir.path().join("frame_000001.jpg").exists(), "a live sequence restores what cleanup staged");
    }

    #[test]
    fn interrupted_cleanup_restores_even_when_no_frames_remain() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("frame_000001.jpg.deleting"), b"one").unwrap();
        recover_staged_frames(dir.path()).unwrap();
        assert!(dir.path().join("frame_000001.jpg").exists(), "an uncommitted cleanup restores every staged frame");
        assert!(!dir.path().join("frame_000001.jpg.deleting").exists());
    }

    #[test]
    fn encoded_frames_commit_in_sequence_order() {
        let dir = tempfile::tempdir().unwrap();
        let mut attached = attached();
        attached.folder = dir.path().to_path_buf();
        attached.state.frame_width = 8;
        attached.state.frame_height = 8;
        let mut r = Recorder { session: Some(attached), next_commit: 1, ..Default::default() };
        let second = dir.path().join("second.jpg");
        std::fs::write(&second, b"second").unwrap();
        r.ready.insert(2, EncodedFrame { seq: 2, revision: 2, forced: false, size: (8, 8), path: second, bytes: 6, hash: 2, attempts: 0, retry_at: None });
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        r.commit_ready(&mut app);
        assert!(!dir.path().join(frame_name(1)).exists() && !dir.path().join(frame_name(2)).exists(), "nothing commits before sequence 1");

        let first = dir.path().join("first.jpg");
        std::fs::write(&first, b"first").unwrap();
        r.ready.insert(1, EncodedFrame { seq: 1, revision: 1, forced: false, size: (8, 8), path: first, bytes: 5, hash: 1, attempts: 0, retry_at: None });
        r.commit_ready(&mut app);
        assert_eq!(std::fs::read(dir.path().join(frame_name(1))).unwrap(), b"first");
        assert_eq!(std::fs::read(dir.path().join(frame_name(2))).unwrap(), b"second");
        assert_eq!(r.session.as_ref().unwrap().state.frame_count, 2);
    }

    #[test]
    fn an_unchanged_frame_is_skipped_unless_forced() {
        let dir = tempfile::tempdir().unwrap();
        let mut attached = attached();
        attached.folder = dir.path().to_path_buf();
        attached.state.frame_width = 8;
        attached.state.frame_height = 8;
        let mut r = Recorder { session: Some(attached), next_commit: 1, ..Default::default() };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        for (seq, forced) in [(1, false), (2, false), (3, true)] {
            let path = dir.path().join(format!("ready-{seq}.jpg"));
            std::fs::write(&path, b"jpeg").unwrap();
            r.ready.insert(seq, EncodedFrame { seq, revision: seq, forced, size: (8, 8), path, bytes: 4, hash: 7, attempts: 0, retry_at: None });
        }
        r.commit_ready(&mut app);
        assert_eq!(r.session.as_ref().unwrap().state.frame_count, 2, "the duplicate is skipped, the forced frame is kept");
    }

    fn write_jpeg(path: &std::path::Path, width: u32, height: u32) {
        let doc = photocraft_doc::Document::new(
            "jpeg",
            photocraft_geom::Size::new(width, height),
            photocraft_color::ColorMode::Rgb,
            photocraft_color::SampleType::U8,
        );
        let bytes = photocraft_io::export(&doc, "jpg", &Default::default()).unwrap().bytes;
        std::fs::write(path, bytes).unwrap();
    }

    fn attached() -> Attached {
        Attached {
            doc: photocraft_doc::DocId::fresh(),
            path: "/tmp/test.psd".into(),
            name: "test.psd".into(),
            folder: std::env::temp_dir().join(format!("photocraft-tl-stop-{}", std::process::id())),
            state: SessionFile::fresh(),
            bytes: 0,
            fresh: false,
        }
    }

    #[test]
    fn closing_the_document_flushes_its_last_commits() {
        let dir = tempfile::tempdir().unwrap();
        let doc_path = dir.path().join("flush.png");
        std::fs::write(&doc_path, b"x").unwrap();
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", serde_json::json!({"width": 8, "height": 8})).unwrap();
        app.session.active_mut().unwrap().path = Some(doc_path.to_string_lossy().into_owned());
        app.run("layer.select", serde_json::json!({"layer": {"background": true}})).unwrap();
        app.session.set_pixel_commits_enabled(true);
        app.run("image.adjustments.invert", serde_json::json!({})).unwrap();
        let st = app.session.active().unwrap();
        let doc = st.doc.id;
        let revision = st.revision;
        let mut attached = attached();
        attached.doc = doc;
        attached.path = doc_path.to_string_lossy().into_owned();
        attached.folder = dir.path().join("flush_timelapse");
        let mut r = Recorder { recording: true, session: Some(attached), last_observed: 0, ..Default::default() };
        // The close hook clears pixel_commits_last but leaves the queued commit for tick to drain.
        app.session.close(0);
        let ctx = app.ctx().clone();
        r.tick(&mut app, &ctx);
        assert!(r.next_seq > 1, "the final commit was enqueued before the observer was disabled");
        assert!(r.last_observed >= revision);
    }

    #[test]
    fn starting_again_clears_the_watch_slot() {
        let dir = tempfile::tempdir().unwrap();
        let doc_path = dir.path().join("watch.png");
        std::fs::write(&doc_path, b"x").unwrap();
        let mut r = Recorder { export: Some(Arc::new(Mutex::new(("done".into(), true, true, true)))), export_notified: true, ..Default::default() };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", serde_json::json!({"width": 64, "height": 64})).unwrap();
        app.session.active_mut().unwrap().path = Some(doc_path.to_string_lossy().into_owned());
        r.set_recording(&mut app, true).unwrap();
        assert!(r.recording, "Start must actually start");
        assert!(r.export.is_none(), "Watch must flip back to Export on Start");
        assert!(!r.export_notified);
    }

    #[test]
    fn clip_time_comes_from_frames_and_fps() {
        let mut state = SessionFile::fresh();
        state.frame_count = 214;
        state.playback_fps = 24;
        assert!((clip_seconds(&state, 214) - (214.0 / 24.0 + 3.0)).abs() < 0.001);
        state.output_mode = "sped".into();
        state.length_mode = "custom".into();
        state.target_seconds = 30.0;
        // A target longer than the natural clip must not stretch it; preview and hold are included.
        assert!((clip_seconds(&state, 214) - (214.0 / 24.0 + 3.0)).abs() < 0.001);
        state.output_mode = "both".into();
        state.target_seconds = 5.0;
        // Both opens the Full clip, so the readout must show the Full duration, not the sped one.
        assert!((clip_seconds(&state, 214) - (214.0 / 24.0 + 3.0)).abs() < 0.001);
        // With no finished frame there is nothing to show, even with preview/hold configured.
        assert_eq!(clip_seconds(&state, 0), 0.0);
    }

    #[test]
    fn clearing_frames_resets_the_session_and_keeps_the_folder() {
        let mut r = Recorder::default();
        let dir = tempfile::tempdir().unwrap();
        let mut attached = attached();
        attached.folder = dir.path().to_path_buf();
        attached.state.frame_count = 5;
        attached.bytes = 500;
        std::fs::write(dir.path().join("frame_000001.jpg"), b"x").unwrap();
        std::fs::write(dir.path().join("frame_000002.jpg.part"), b"x").unwrap();
        std::fs::write(dir.path().join("session.json"), b"{}").unwrap();
        r.session = Some(attached);
        r.clear_frames().unwrap();
        let session = r.session.as_ref().unwrap();
        assert_eq!(session.state.frame_count, 0);
        assert_eq!(session.bytes, 0);
        assert!(!dir.path().join("frame_000001.jpg").exists());
        assert!(!dir.path().join("frame_000002.jpg.part").exists(), "interrupted writes must be cleaned too");
        let text = std::fs::read_to_string(dir.path().join("session.json")).unwrap();
        assert!(text.contains("\"frameCount\": 0"));
    }

    #[test]
    fn a_failed_export_never_inherits_clean_pending() {
        let mut r = Recorder {
            cleanup: Some(ExportCleanup { source: PathBuf::from("unused"), up_to: 1, doc: DocId::fresh() }),
            export: Some(Arc::new(Mutex::new(("failed".into(), true, false, false)))),
            ..Default::default()
        };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        r.finish_export(&mut app);
        assert!(r.cleanup.is_none(), "the cleanup target must clear even on failure");
    }

    #[test]
    fn a_successful_clean_clears_the_session() {
        let dir = tempfile::tempdir().unwrap();
        let mut attached = attached();
        attached.folder = dir.path().to_path_buf();
        attached.state.frame_count = 4;
        let mut r = Recorder {
            cleanup: Some(ExportCleanup { source: dir.path().to_path_buf(), up_to: 4, doc: attached.doc }),
            export: Some(Arc::new(Mutex::new(("done".into(), true, true, true)))),
            session: Some(attached),
            ..Default::default()
        };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        r.finish_export(&mut app);
        assert!(r.cleanup.is_none());
        assert_eq!(r.session.as_ref().unwrap().state.frame_count, 0, "cleaning keeps the session attached");
    }

    #[test]
    fn cleanup_removes_only_numbered_frames_up_to_the_export() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("frame_000001.jpg"), b"x").unwrap();
        std::fs::write(dir.path().join("frame_000002.jpg.part"), b"x").unwrap();
        std::fs::write(dir.path().join("frame_notes.txt"), b"keep").unwrap();
        std::fs::write(dir.path().join("session.json"), b"{}").unwrap();
        clean_frames(dir.path(), Some(1)).unwrap();
        assert!(!dir.path().join("frame_000001.jpg").exists());
        assert!(dir.path().join("frame_000002.jpg.part").exists(), "frames after the export stay");
        assert!(dir.path().join("frame_notes.txt").exists(), "unrelated files stay");
        assert!(dir.path().join("session.json").exists(), "settings survive frame cleanup");
        clean_frames(dir.path(), None).unwrap();
        assert!(!dir.path().join("frame_000002.jpg.part").exists());
    }

    #[test]
    fn preview_hold_and_main_frames_use_their_own_rates() {
        let opts =
            ExportOptions { frames: 900, width: 640, height: 640, playback_fps: 24, target_seconds: 30.0, hold_seconds: 2.0, preview_seconds: 1.0, crf: 23 };
        let jobs = ffmpeg_jobs(opts, Path::new("exports/1"), "sped");
        let args = &jobs[0].1;
        let graph = args.iter().find(|a| a.contains("concat=n=")).unwrap();
        assert!(graph.contains("setpts=N/(24.000*TB)[prev]"), "preview uses playback FPS");
        assert!(graph.contains("setpts=N/(24.000*TB)[tail]"), "hold uses playback FPS");
        assert!(graph.contains("setpts=N/(30.000*TB)[main]"), "the sped main sequence uses its own rate");
        let at = args.iter().position(|a| a == "frame_%06d.jpg").unwrap();
        assert_eq!(args[at - 4], "30.000", "the main input carries the sped rate");
        assert_eq!(args[at - 5], "-framerate");
        assert_eq!((args[at - 3].as_str(), args[at - 2].as_str()), ("-start_number", "1"));
    }

    #[test]
    fn watch_target_matches_the_output_mode() {
        assert_eq!(primary_video("full", "sped_up_30s.mp4"), "full_timelapse.mp4");
        assert_eq!(primary_video("both", "sped_up_30s.mp4"), "full_timelapse.mp4");
        assert_eq!(primary_video("sped", "sped_up_30s.mp4"), "sped_up_30s.mp4");
    }

    #[test]
    fn output_mode_selects_only_the_requested_clips() {
        let opts =
            ExportOptions { frames: 24, width: 640, height: 640, playback_fps: 24, target_seconds: 1.0, hold_seconds: 0.0, preview_seconds: 0.0, crf: 23 };
        let out = Path::new("exports/1");
        let sped = ffmpeg_jobs(opts, out, "sped");
        assert_eq!(sped.len(), 1);
        assert!(sped[0].1.iter().any(|a| a.contains("sped_up_1s.mp4")));
        let full = ffmpeg_jobs(opts, out, "full");
        assert_eq!(full.len(), 1);
        assert!(full[0].1.iter().any(|a| a.contains("full_timelapse.mp4")));
        assert_eq!(ffmpeg_jobs(opts, out, "both").len(), 2);
    }

    #[test]
    fn a_short_session_is_not_stretched_to_the_target_length() {
        // 12 frames at 24 fps is half a second. A 30 s target must not slow it to 0.4 fps and
        // duplicate every frame; the clip stays natural-length.
        let opts =
            ExportOptions { frames: 12, width: 640, height: 640, playback_fps: 24, target_seconds: 30.0, hold_seconds: 0.0, preview_seconds: 0.0, crf: 23 };
        let jobs = ffmpeg_jobs(opts, Path::new("."), "both");
        assert_eq!(jobs[1].1[jobs[1].1.iter().position(|a| a == "-framerate").unwrap() + 1], "24.000");
    }

    #[test]
    fn preview_and_hold_are_rendered_by_ffmpeg() {
        let opts =
            ExportOptions { frames: 12, width: 640, height: 640, playback_fps: 24, target_seconds: 15.0, hold_seconds: 2.0, preview_seconds: 1.0, crf: 18 };
        let jobs = ffmpeg_jobs(opts, Path::new("."), "both");
        let full = &jobs[0].1;
        assert!(full.iter().any(|a| a == "frame_000012.jpg"), "preview is the finished frame");
        assert!(full.iter().any(|a| a.contains("concat=n=3")), "preview, frames and hold are concatenated");
        assert_eq!(full.iter().filter(|a| **a == "frame_000012.jpg").count(), 2, "the finished frame is both preview and hold");
        assert!(full.iter().any(|a| a == "18"), "high quality uses CRF 18");
    }
}
