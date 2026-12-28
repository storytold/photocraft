//! #30932: after an entry is picked from Content-Aware Scale's Protect list, the keys go back to the canvas: Enter
//! commits (at the latest on the second press, one history step) and Escape cancels.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A 64x48 document with a `Mask` channel and a Content-Aware Scale box on its layer, the box already narrowed so
/// that a commit makes a history step.
fn scale_box() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#c03020"})).unwrap();
    app.run("channel.new", json!({"name": "Mask", "fill": "black"})).unwrap();
    app.sync_views();
    let mut h =
        Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1400.0, 900.0)).with_max_steps(64).with_step_dt(1.0 / 60.0).build_eframe(
            move |cc| {
                PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
                app
            },
        );
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.contentAwareScale", json!({})).unwrap();
    h.run_steps(4);
    h.state_mut().ui.transform.as_mut().unwrap().edit_box(|b| {
        let half = (b.quad[1].x - b.quad[0].x) / 2.0;
        b.quad[1].x -= half;
        b.quad[2].x -= half;
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while h.state().transform_preview.as_ref().and_then(|pv| pv.content_aware.as_ref()).is_some_and(|l| l.shown_serial().is_none()) {
        assert!(std::time::Instant::now() < deadline, "no live preview");
        h.run_steps(1);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    h
}

fn history(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn protect(h: &H) -> Option<String> {
    h.state().ui.transform.as_ref().and_then(|t| t.content_aware.as_ref()).and_then(|o| o.protect.clone())
}

fn open_list(h: &mut H) {
    h.get_by_role_and_label(Role::ComboBox, "Protect").click();
    h.run_steps(3);
}

/// Picks `Mask` with the pointer.
fn pick_with_pointer(h: &mut H) {
    open_list(h);
    h.get_by_label("Mask").click();
    h.run_steps(4);
    assert_eq!(protect(h).as_deref(), Some("Mask"));
}

/// Picks `Mask` with the keyboard: focus the list, Enter opens it, the arrow goes to the entry, Enter picks.
fn pick_with_keyboard(h: &mut H) {
    h.get_by_role_and_label(Role::ComboBox, "Protect").focus();
    h.run_steps(2);
    for key in [egui::Key::Enter, egui::Key::ArrowDown, egui::Key::ArrowDown, egui::Key::Enter] {
        h.key_press(key);
        h.run_steps(3);
        if protect(h).is_some() {
            break;
        }
    }
    h.run_steps(3);
    assert_eq!(protect(h).as_deref(), Some("Mask"));
}

/// Presses `key` up to twice and reports on which press the session ended (0: it did not).
fn press_until_closed(h: &mut H, key: egui::Key) -> usize {
    for press in 1..=2 {
        h.key_press(key);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        for _ in 0..8 {
            h.run_steps(2);
            if h.state().ui.transform.is_none() {
                return press;
            }
        }
        // A commit may still be running in the background.
        while h.state().transform_preview.as_ref().is_some_and(|pv| pv.committing.is_some()) {
            assert!(std::time::Instant::now() < deadline, "the commit did not finish");
            h.run_steps(2);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        if h.state().ui.transform.is_none() {
            return press;
        }
    }
    0
}

#[test]
fn enter_commits_after_a_pointer_pick() {
    let mut h = scale_box();
    pick_with_pointer(&mut h);
    let before = history(&h);
    let pressed = press_until_closed(&mut h, egui::Key::Enter);
    assert!((1..=2).contains(&pressed), "Enter committed at the latest on the second press, got {pressed}");
    assert_eq!(history(&h), before + 1);
}

#[test]
fn enter_commits_after_a_keyboard_pick() {
    let mut h = scale_box();
    pick_with_keyboard(&mut h);
    let before = history(&h);
    let pressed = press_until_closed(&mut h, egui::Key::Enter);
    assert!((1..=2).contains(&pressed), "Enter committed at the latest on the second press, got {pressed}");
    assert_eq!(history(&h), before + 1);
}

#[test]
fn escape_cancels_after_a_pick() {
    for keyboard in [false, true] {
        let mut h = scale_box();
        if keyboard {
            pick_with_keyboard(&mut h);
        } else {
            pick_with_pointer(&mut h);
        }
        let before = history(&h);
        let pressed = press_until_closed(&mut h, egui::Key::Escape);
        assert!((1..=2).contains(&pressed), "keyboard {keyboard}: Escape cancelled at the latest on the second press, got {pressed}");
        assert_eq!(history(&h), before, "keyboard {keyboard}");
    }
}

#[test]
fn escape_closes_an_open_list_before_it_cancels_and_the_list_stays_usable_by_keyboard() {
    let mut h = scale_box();
    pick_with_pointer(&mut h);
    open_list(&mut h);
    assert!(h.query_by_label("Mask").is_some(), "the list is open");
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(h.state().ui.transform.is_some(), "the first Escape only closed the list");
    // Reachable again by keyboard: focus, Enter opens.
    h.get_by_role_and_label(Role::ComboBox, "Protect").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(h.state().ui.transform.is_some());
    assert!(h.query_all_by_role(Role::MenuItem).count() > 0 || h.query_all_by_role(Role::ListBoxOption).count() > 0, "the list opened by keyboard");
}
