//! Ticking File Handling's "Do not append copy" warns once over the Preferences window (#25907), through the real
//! window, dialog host and saved preferences.
use std::sync::Arc;

use craft::settings::testing::MemoryFiles;
use egui::accesskit::{Role, Toggled};
use egui::{Key, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::prefs::RESET_WARNING_DIALOGS;
use serde_json::json;

use crate::PhotocraftApp;
use crate::dialogs::alerts;

const ROW: &str = "Do not append \"copy\" to filename when saving a copy";
const SKIP: &str = "Don't show again";

type H = Harness<'static, Box<PhotocraftApp>>;

fn harness(files: &Arc<MemoryFiles>) -> H {
    let files = Arc::clone(files);
    let mut h = Harness::builder().with_size(vec2(1280.0, 1000.0)).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::testing::services_over(&files));
        super::open_preferences(&mut app, "fileHandling");
        app
    });
    h.run_steps(4);
    h
}

fn click_row(h: &mut H) {
    h.get_by_role_and_label(Role::CheckBox, ROW).click();
    h.run_steps(4);
}

fn row_ticked(h: &H) -> bool {
    h.get_by_role_and_label(Role::CheckBox, ROW).accesskit_node().toggled() == Some(Toggled::True)
}

fn warning_open(h: &H) -> bool {
    h.query_all_by_label(SKIP).next().is_some()
}

#[test]
fn ticking_warns_once_over_the_window_and_the_box_stays_ticked() {
    let files = Arc::new(MemoryFiles::new());
    let mut h = harness(&files);
    assert!(!row_ticked(&h));
    click_row(&mut h);
    assert!(warning_open(&h), "ticking the box warns");
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert!(!warning_open(&h));
    assert!(super::window_open(h.state()), "OK closes only the warning");
    assert!(row_ticked(&h), "the box stays ticked after OK");

    click_row(&mut h);
    assert!(!row_ticked(&h));
    assert!(!warning_open(&h), "unticking shows nothing");

    click_row(&mut h);
    assert!(warning_open(&h), "without Don't show again, the next tick warns again");
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(!warning_open(&h));
    assert!(row_ticked(&h), "the box stays ticked after Escape");
}

#[test]
fn dont_show_again_lasts_across_a_restart_until_warnings_are_reset() -> Result<(), String> {
    let files = Arc::new(MemoryFiles::new());
    let mut h = harness(&files);
    click_row(&mut h);
    h.get_by_role_and_label(Role::CheckBox, SKIP).click();
    h.run_steps(4);
    h.key_press(Key::Enter);
    h.run_steps(4);
    click_row(&mut h);
    click_row(&mut h);
    assert!(row_ticked(&h));
    assert!(!warning_open(&h), "a dismissed warning stays away");
    drop(h);

    let mut restarted = harness(&files);
    if row_ticked(&restarted) {
        click_row(&mut restarted);
    }
    click_row(&mut restarted);
    assert!(row_ticked(&restarted));
    assert!(!warning_open(&restarted), "the dismissal is kept after a restart");

    click_row(&mut restarted);
    restarted.state_mut().run(RESET_WARNING_DIALOGS, json!({}))?;
    restarted.run_steps(4);
    click_row(&mut restarted);
    assert!(warning_open(&restarted), "resetting warnings brings it back");
    Ok(())
}

#[test]
fn prefs_set_turns_it_on_without_a_warning() -> Result<(), String> {
    let files = Arc::new(MemoryFiles::new());
    let mut h = harness(&files);
    h.state_mut().run("prefs.set", json!({"path": "fileHandling.doNotAppendCopy", "value": true}))?;
    h.run_steps(4);
    assert!(row_ticked(&h), "the window follows the saved value");
    assert!(!warning_open(&h));
    assert!(alerts::alerts(h.state()).is_empty());
    Ok(())
}
