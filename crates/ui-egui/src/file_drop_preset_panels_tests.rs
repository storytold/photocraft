//! #30943: dropping `.abr`, `.aco`, `.act` or `.asl` imports the presets and updates the status
//! bar without opening a hidden panel or switching a front panel tab, including background `.abr`
//! imports; File › Open and panel imports keep opening/bringing their panels to the front.

use std::sync::Arc;
use std::time::{Duration, Instant};

use craft::color_ui::palette::{SwatchFormat, write_swatches};
use craft::host::{Picked, ScriptedFiles};
use craft::ui::dialog::{PromptChoice, StandardPrompt};
use craft_psd::abr::{LegacyBrush, LegacyTip, write_v12};
use photocraft_engine::presets::PresetsExt;
use serde_json::json;

use super::*;
use crate::panel_docking::{is_front, is_shown};

fn abr_bytes() -> Vec<u8> {
    let brush =
        LegacyBrush { name: "Tip".into(), spacing: 25, anti_alias: true, tip: LegacyTip::Computed { diameter: 9, hardness: 100, angle: 0, roundness: 100 } };
    write_v12(2, &[brush], true).unwrap()
}

fn aco_bytes(app: &PhotocraftApp) -> Vec<u8> {
    write_swatches(&app.session.presets().swatches[..1], SwatchFormat::Aco).unwrap().0
}

fn act_bytes() -> Vec<u8> {
    let mut bytes = vec![0u8; 768];
    bytes[0] = 255;
    bytes[1] = 64;
    bytes[2] = 32;
    bytes
}

fn asl_bytes(app: &mut PhotocraftApp) -> Vec<u8> {
    let data = app.run("style.presets.exportAsl", json!({"group": "Text Effects"})).unwrap()["data"].as_str().unwrap().to_string();
    photocraft_engine::paint::tile::b64_decode(&data).unwrap()
}

fn dropped_bytes(name: &str, bytes: Vec<u8>) -> OsFile {
    let mut f = OsFile::default();
    f.name = name.into();
    f.bytes = Some(bytes.into());
    f
}

fn panel_snapshot(app: &PhotocraftApp) -> (Option<String>, bool, bool, bool, bool, bool, bool) {
    (
        app.ui.flyout.clone(),
        is_front(app, "color"),
        is_front(app, "swatches"),
        is_front(app, "brushes"),
        is_front(app, "styles"),
        is_shown(app, "brushes"),
        is_shown(app, "styles"),
    )
}

fn tick_until_done(app: &mut PhotocraftApp, done: impl Fn(&PhotocraftApp) -> bool) {
    let (ctx, started) = (app.ctx().clone(), Instant::now());
    loop {
        crate::jobs_ui::tick(app, &ctx);
        if done(app) {
            return;
        }
        assert!(started.elapsed() < Duration::from_secs(30), "background import did not finish");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn dropping_preset_files_keeps_open_panels_and_front_tabs_and_reports_status() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    let asl = asl_bytes(&mut app);
    let aco = aco_bytes(&app);
    let initial = panel_snapshot(&app);

    assert!(!is_front(&app, "brushes"));
    assert!(!is_front(&app, "styles"));
    assert!(is_front(&app, "color"));
    assert!(!is_front(&app, "swatches"));

    app.open_dropped(&ctx, vec![dropped_bytes("DropKit.abr", abr_bytes())], DropTo::Window);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert!(app.ui.status.contains("DropKit"), "{}", app.ui.status);
    assert!(app.session.tools.presets.iter().any(|p| !p.builtin && p.group == "DropKit"));
    assert_eq!(panel_snapshot(&app), initial, "dropping .abr must keep panels and front tabs unchanged");

    app.open_dropped(&ctx, vec![dropped_bytes("DropCoral.aco", aco)], DropTo::Canvas { at: None });
    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert!(app.ui.status.contains("DropCoral.aco"), "{}", app.ui.status);
    assert!(app.session.presets().swatches.iter().any(|g| g.name == "DropCoral"));
    assert_eq!(panel_snapshot(&app), initial, "dropping .aco must keep panels and front tabs unchanged");

    app.open_dropped(&ctx, vec![dropped_bytes("DropAct.act", act_bytes())], DropTo::Window);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert!(app.ui.status.contains("DropAct.act"), "{}", app.ui.status);
    assert_eq!(panel_snapshot(&app), initial, "dropping .act must keep panels and front tabs unchanged");

    app.open_dropped(&ctx, vec![dropped_bytes("DropStyles.asl", asl)], DropTo::Canvas { at: None });
    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert!(app.ui.status.contains("DropStyles"), "{}", app.ui.status);
    assert!(app.session.presets().styles.iter().any(|g| g.name == "DropStyles"));
    assert_eq!(panel_snapshot(&app), initial, "dropping .asl must keep panels and front tabs unchanged");
}

#[test]
fn dropping_abr_in_background_keeps_brushes_panel_closed_and_updates_status() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = true;
    let ctx = app.ctx().clone();
    let initial = panel_snapshot(&app);
    assert!(!is_front(&app, "brushes"));

    app.open_dropped(&ctx, vec![dropped_bytes("BgDropKit.abr", abr_bytes())], DropTo::Window);
    tick_until_done(&mut app, |app| app.session.active_job().is_none() && app.session.tools.presets.iter().any(|p| p.group == "BgDropKit"));

    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert!(app.ui.status.contains("BgDropKit"), "{}", app.ui.status);
    assert_eq!(panel_snapshot(&app), initial, "background .abr drop must keep panels and front tabs unchanged");
}

#[test]
fn file_open_and_panel_imports_still_open_or_focus_their_panels() {
    // Inline File > Open (.abr, .aco, .act, .asl)
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let asl = asl_bytes(&mut app);
    let aco = aco_bytes(&app);

    app.open_file("OpenKit.abr", &abr_bytes()).unwrap();
    assert!(is_front(&app, "brushes"), "File > Open .abr brings Brushes to the front");

    app.open_file("OpenCoral.aco", &aco).unwrap();
    assert!(is_front(&app, "swatches"), "File > Open .aco focuses Swatches");

    // Background File > Open (.abr) after a drop on the same app still opens Brushes.
    let mut bg = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    bg.background_jobs = true;
    let ctx = bg.ctx().clone();
    let bg_initial = panel_snapshot(&bg);
    bg.open_dropped(&ctx, vec![dropped_bytes("DroppedFirst.abr", abr_bytes())], DropTo::Window);
    tick_until_done(&mut bg, |app| app.session.active_job().is_none() && app.session.tools.presets.iter().any(|p| p.group == "DroppedFirst"));
    assert_eq!(panel_snapshot(&bg), bg_initial);

    bg.open_file("OpenedSecond.abr", &abr_bytes()).unwrap();
    tick_until_done(&mut bg, |app| app.session.active_job().is_none() && app.session.tools.presets.iter().any(|p| p.group == "OpenedSecond"));
    assert!(is_front(&bg, "brushes"), "File > Open background .abr still brings Brushes to the front");

    // Inline File > Open (.act, .asl)
    let mut act_app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    act_app.open_file("OpenAct.act", &act_bytes()).unwrap();
    assert!(is_front(&act_app, "swatches"), "File > Open .act focuses Swatches");
    act_app.open_file("OpenStyles.asl", &asl).unwrap();
    assert!(is_front(&act_app, "styles"), "File > Open .asl brings Styles to the front");

    // Panel import (Brushes > Import Brushes…) keeps opening Brushes.
    let files = Arc::new(ScriptedFiles::answering([Picked::Contents(vec![("PanelKit.abr".into(), abr_bytes())])]));
    let mut panel_app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services { files: Some(files), ..Default::default() });
    crate::preset_files_ui::import_brushes(&mut panel_app).unwrap();
    panel_app.poll_file_dialog();
    assert!(is_front(&panel_app, "brushes"), "panel import still brings Brushes to the front");
}

/// Answers the open brush-group question with `choice`.
fn answer_group_question(app: &mut PhotocraftApp, choice: PromptChoice) {
    let id = crate::dialogs::alerts::prompt_tagged::<crate::preset_group_prompt::PresetClash>(app).expect("the group question is open");
    let ctx = app.ctx().clone();
    app.framework.dialogs.get_mut_by_id::<StandardPrompt>(id).expect("a standard prompt").set_choice(choice);
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

/// A library that already holds user brushes in the group "Kit", then `Kit.abr` dropped on it.
/// The library is seeded by a drop too, so Brushes is not in front and showing it is noticed.
fn kit_dropped(background: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    app.open_dropped(&ctx, vec![dropped_bytes("Kit.abr", abr_bytes())], DropTo::Window);
    assert!(!is_front(&app, "brushes"));
    app.background_jobs = background;
    let initial = panel_snapshot(&app);
    app.open_dropped(&ctx, vec![dropped_bytes("Kit.abr", abr_bytes())], DropTo::Window);
    assert!(crate::dialogs::alerts::prompt_tagged::<crate::preset_group_prompt::PresetClash>(&app).is_some(), "the group question opens");
    assert_eq!(panel_snapshot(&app), initial, "opening the group question for a dropped .abr must keep panels (background: {background})");
    app
}

#[test]
fn answering_the_group_question_of_a_dropped_brush_file_keeps_the_panels() {
    for (background, choice) in
        [(false, PromptChoice::Proceed), (false, PromptChoice::Alternate), (true, PromptChoice::Proceed), (true, PromptChoice::Alternate)]
    {
        let mut app = kit_dropped(background);
        app.ui.status.clear();
        let initial = panel_snapshot(&app);
        answer_group_question(&mut app, choice);
        if background {
            assert_eq!(app.jobs.dropped_brush_imports.len(), 1, "the answered import is marked as a drop ({choice:?})");
            tick_until_done(&mut app, |app| app.session.active_job().is_none() && app.jobs.dropped_brush_imports.is_empty());
        }
        assert!(!app.ui.status_error, "{}", app.ui.status);
        assert!(app.ui.status.contains("Kit"), "{}", app.ui.status);
        assert_eq!(panel_snapshot(&app), initial, "answering for a dropped .abr must keep panels (background: {background}, {choice:?})");
        assert!(!crate::file_open::in_preset_drop(), "the drop mark is not left behind");
    }
}

#[test]
fn answering_the_group_question_of_an_opened_brush_file_still_shows_brushes() {
    for background in [false, true] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        // Seeded by a drop, which leaves Brushes closed.
        let ctx = app.ctx().clone();
        app.open_dropped(&ctx, vec![dropped_bytes("Kit.abr", abr_bytes())], DropTo::Window);
        app.background_jobs = background;
        assert!(!is_front(&app, "brushes"));
        app.open_file("Kit.abr", &abr_bytes()).unwrap();
        assert!(crate::dialogs::alerts::prompt_tagged::<crate::preset_group_prompt::PresetClash>(&app).is_some(), "the group question opens");
        answer_group_question(&mut app, PromptChoice::Proceed);
        if background {
            tick_until_done(&mut app, |app| app.session.active_job().is_none() && app.session.tools.presets.iter().any(|p| p.group == "Kit 2"));
        }
        assert!(is_front(&app, "brushes"), "File > Open answer shows Brushes (background: {background})");
    }
}

#[test]
fn failed_and_cancelled_background_brush_drops_release_their_marker() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = true;
    let ctx = app.ctx().clone();
    let initial = panel_snapshot(&app);

    app.open_dropped(&ctx, vec![dropped_bytes("Broken.abr", b"not a brush file".to_vec())], DropTo::Window);
    assert_eq!(app.jobs.dropped_brush_imports.len(), 1, "the drop is marked while its job runs");
    tick_until_done(&mut app, |app| app.jobs.dropped_brush_imports.is_empty() && app.session.active_job().is_none());
    assert_eq!(panel_snapshot(&app), initial);

    app.open_dropped(&ctx, vec![dropped_bytes("Cancelled.abr", abr_bytes())], DropTo::Window);
    let job = app.jobs.last_started.expect("the import started a job");
    assert!(app.jobs.dropped_brush_imports.contains(&job));
    crate::jobs_ui::cancel(&mut app, job);
    tick_until_done(&mut app, |app| app.jobs.dropped_brush_imports.is_empty() && app.session.active_job().is_none());
    assert_eq!(panel_snapshot(&app), initial);
}

#[test]
fn preset_bytes_from_the_web_inbox_keep_panels_and_report_status() {
    let inbox: crate::services::Inbox = Arc::default();
    let services = crate::Services { inbox: Some(inbox.clone()), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    let initial = panel_snapshot(&app);
    let asl = asl_bytes(&mut app);
    let aco = aco_bytes(&app);

    for (name, bytes) in [("WebKit.abr", abr_bytes()), ("WebCoral.aco", aco), ("WebAct.act", act_bytes()), ("WebStyles.asl", asl)] {
        inbox.lock().unwrap().push((name.into(), bytes));
        app.drain_inbox();
        assert!(inbox.lock().unwrap().is_empty());
        assert!(!app.ui.status_error, "{name}: {}", app.ui.status);
        assert!(app.ui.status.contains(name.split('.').next().unwrap()), "{name}: {}", app.ui.status);
        assert_eq!(panel_snapshot(&app), initial, "{name} arriving through the inbox must keep panels and front tabs unchanged");
    }
    assert!(!crate::file_open::in_preset_drop());

    // Bytes opened without a drop still show their panel.
    app.open_bytes("Picked.abr", &abr_bytes()).unwrap();
    assert!(is_front(&app, "brushes"));
}

#[test]
fn dropping_an_ase_file_keeps_showing_swatches() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    let ase = write_swatches(&app.session.presets().swatches[..1], SwatchFormat::Ase).unwrap().0;
    assert!(!is_front(&app, "swatches"));
    app.open_dropped(&ctx, vec![dropped_bytes("DropSet.ase", ase)], DropTo::Window);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert!(is_front(&app, "swatches"), ".ase keeps today's behaviour: it is not measured");
}
