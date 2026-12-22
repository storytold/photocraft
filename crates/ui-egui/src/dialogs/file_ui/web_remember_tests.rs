//! #26520: holding Alt in Save for Web turns Done into Remember, which keeps the settings for the next opening and
//! leaves the dialog open, writing no file and adding no history step. Cancel or Escape after it drops only the later
//! edits.

use craft::ui::patterns::form_dialogs::HostedSaveForWeb;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::tests::{app, set_option};
use super::*;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A JPEG Save for Web opened at quality 80 on the document "web", drawn with the app's dialogs and takers.
fn opened() -> (H, DialogId) {
    let mut app = app();
    app.session.prefs.edit(|p| {
        p.dialogs.insert(WEB_COMMAND.into(), json!({"format": "jpeg", "quality": 80}));
    });
    let id = open_web(&mut app).expect("an open document");
    let ctx = app.ctx().clone();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1600.0, 1000.0))
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(64)
        .with_context(ctx)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    h.run_steps(4);
    (h, id)
}

fn quality(h: &mut H, id: DialogId, quality: u8) {
    set_option(h.state_mut(), id, "quality", json!(quality));
    h.run_steps(4);
}

fn current_quality(h: &H, id: DialogId) -> u8 {
    h.state().framework.dialogs.get_by_id::<HostedSaveForWeb>(id).expect("Save for Web is open").current().quality
}

fn is_open(h: &H, id: DialogId) -> bool {
    h.state().framework.dialogs.get_by_id::<HostedSaveForWeb>(id).is_some()
}

/// The quality the next opening seeds from.
fn kept_quality(h: &H) -> Option<u64> {
    h.state().session.prefs().dialogs.get(WEB_COMMAND).and_then(|p| p.get("quality")).and_then(Value::as_u64)
}

/// Holds Alt, presses the button Done turns into, and lets go of Alt.
fn remember(h: &mut H) {
    h.event(Event::ModifiersChanged(Modifiers::ALT));
    h.run_steps(2);
    assert!(h.query_by_label("Done").is_none(), "Alt relabels Done");
    h.get_by_role_and_label(Role::Button, "Remember").click_modifiers(Modifiers::ALT);
    h.run_steps(4);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(2);
}

#[test]
fn remember_keeps_the_settings_and_the_dialog_open_without_a_file_or_a_history_step() {
    let (mut h, id) = opened();
    quality(&mut h, id, 40);
    let (steps, runs) = (h.state().session.active().unwrap().history.past_len(), h.state().session.journal.len());
    remember(&mut h);
    assert!(is_open(&h, id), "Remember keeps the dialog open");
    assert_eq!(kept_quality(&h), Some(40), "Remember keeps the settings for the next opening");
    assert_eq!(current_quality(&h, id), 40, "the settings stay as they were");
    assert_eq!(h.state().session.journal.len(), runs, "Remember runs no export");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps, "Remember adds no history step");
    h.get_by_role_and_label(Role::Button, "Done");
}

#[test]
fn cancel_or_escape_after_remember_reopens_with_the_remembered_settings() {
    for escape in [false, true] {
        let (mut h, id) = opened();
        quality(&mut h, id, 40);
        remember(&mut h);
        quality(&mut h, id, 70);
        if escape {
            h.key_press(Key::Escape);
        } else {
            h.get_by_role_and_label(Role::Button, "Cancel").click();
        }
        h.run_steps(4);
        assert!(!is_open(&h, id), "escape {escape}: the dialog closes");
        assert_eq!(kept_quality(&h), Some(40), "escape {escape}: the later edit is not kept");
        let reopened = open_web(h.state_mut()).expect("an open document");
        h.run_steps(2);
        assert_eq!(current_quality(&h, reopened), 40, "escape {escape}: the next opening shows the remembered settings");
    }
}
