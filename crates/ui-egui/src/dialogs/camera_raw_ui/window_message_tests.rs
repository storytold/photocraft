//! #28703: what RAW Develop has to say about settings files and Done shows in its own window, and goes after a while.

use std::sync::Arc;

use craft::host::{Picked, ScriptedFiles};
use craft::ui::runtime::frame::take_output;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::{PhotocraftApp, describe, filmstrip, menu};

type Window = Harness<'static, Box<PhotocraftApp>>;

/// The app with one opened raw in RAW Develop. The file dialogs answer `picked`.
fn window(picked: Vec<Picked>, write: impl FnMut(&str, &[u8]) -> Result<(), String> + 'static) -> Window {
    let (mut app, dng) = super::tests::raw_app_with_files(Some(Arc::new(ScriptedFiles::answering(picked))));
    app.services.write = Some(Box::new(write));
    app.open_bytes("IMG_0001.cr2", &dng).unwrap();
    app.raw_shelf[0].raw.path = Some("/raws/IMG_0001.cr2".into());
    let ctx = app.ctx().clone();
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    // The app's own frame: only that delivers the preview, whose progress stands where the messages go.
    let mut h = Harness::builder().with_context(ctx).with_size(egui::vec2(1400.0, 1000.0)).with_step_dt(1.0).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        app
    });
    h.run_steps(5);
    h
}

/// Sends the workspace `request` and answers the file dialog it opens: what was announced meanwhile.
fn ask(h: &mut Window, request: Value) -> Vec<String> {
    let ctx = h.ctx.clone();
    let _ = take_output(&ctx);
    menu(h.state_mut(), &ctx, "filter.cameraRaw", &json!({ "ui": request })).unwrap().unwrap();
    let mut said = Vec::new();
    for _ in 0..6 {
        h.run_steps(1);
        craft::ui::runtime::pending::finish_jobs(&ctx, std::time::Duration::from_secs(30));
        said.extend(take_output(&ctx).announcements);
    }
    said
}

/// Whether RAW Develop's window, not the main one with its status line, shows a text with `text` in it.
fn shows(h: &Window, text: &str) -> bool {
    h.get_by_role(Role::Dialog).query_all_by_label_contains(text).next().is_some()
}

#[test]
fn a_settings_file_that_cannot_be_used_is_named_in_the_window_for_a_while() {
    let mut h = window(vec![Picked::Contents(vec![("Broken.xmp".into(), b"<nope".to_vec())])], |_, _| Ok(()));
    let said = ask(&mut h, json!({"loadSettings": true}));
    assert!(shows(&h, "Broken.xmp"), "the window says why nothing was loaded");
    assert!(said.iter().any(|text| text.contains("Broken.xmp")), "and announces it: {said:?}");
    h.run_steps(15);
    assert!(!shows(&h, "Broken.xmp"), "the message goes after a while");
}

#[test]
fn save_settings_confirms_with_the_files_name() {
    let mut h = window(vec![Picked::Paths(vec!["/out/Look.xmp".into()])], |_, _| Ok(()));
    let said = ask(&mut h, json!({"saveSettings": true}));
    assert!(shows(&h, "Look.xmp") && said.iter().any(|text| text.contains("Look.xmp")), "{said:?}");
}

#[test]
fn done_that_cannot_save_says_so_in_the_window_that_stays_open() {
    let mut h = window(Vec::new(), |_, _| Err("read-only volume".into()));
    ask(&mut h, json!({"set": {"contrast": 20}}));
    ask(&mut h, json!({"done": true}));
    assert!(!describe(h.state()).is_null(), "the window stays open");
    let status = h.state().ui.status.clone();
    assert!(!status.is_empty() && shows(&h, &status), "{status}");
}

#[test]
fn a_settings_file_that_cannot_be_read_is_named_in_the_window() {
    let mut h = window(vec![Picked::Paths(vec!["/no such folder/Missing.xmp".into()])], |_, _| Ok(()));
    let said = ask(&mut h, json!({"loadSettings": true}));
    assert!(shows(&h, "Missing.xmp"), "the window says why nothing was loaded: {}", h.state().ui.status);
    assert!(said.iter().any(|text| text.contains("Missing.xmp")), "and announces it: {said:?}");
}

#[test]
fn a_message_waits_for_the_preview_that_hides_it() {
    let mut h = window(vec![Picked::Paths(vec!["/out/Look.xmp".into()])], |_, _| Ok(()));
    ask(&mut h, json!({"saveSettings": true}));
    // As while a slow develop runs, whose progress stands where the message goes.
    let running = h.state().raw.as_ref().unwrap().source.running.clone();
    running.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    h.run_steps(15);
    running.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    h.run_steps(5);
    assert!(shows(&h, "Look.xmp"), "still there for the person to read");
    h.run_steps(15);
    assert!(!shows(&h, "Look.xmp"), "and goes after a while");
}
