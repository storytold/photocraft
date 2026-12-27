//! #30921: Content-Aware Scale remembers Amount, Protect (by channel name) and Protect Skin Tones for the next
//! session, after Commit and after Cancel. A first session starts at 100 %, None, off.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::ContentAwareOptions;

type H = Harness<'static, Box<PhotocraftApp>>;

/// An app with a 64x48 document that has an alpha channel named `Mask`, and a harness around it.
fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#c03020"})).unwrap();
    app.run("channel.new", json!({"name": "Mask", "fill": "black"})).unwrap();
    app.run("layer.select", json!({"layer": app.session.active().unwrap().doc.layers.last().unwrap().id.0})).ok();
    app.sync_views();
    let mut h =
        Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1400.0, 900.0)).with_max_steps(64).with_step_dt(1.0 / 60.0).build_eframe(
            move |cc| {
                PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
                app
            },
        );
    h.run_steps(4);
    h
}

fn open(h: &mut H) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.contentAwareScale", json!({})).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.transform.as_ref().is_some_and(|t| t.content_aware.is_some()));
}

fn options(h: &H) -> ContentAwareOptions {
    h.state().ui.transform.as_ref().and_then(|t| t.content_aware.clone()).expect("a Content-Aware Scale session")
}

fn type_amount(h: &mut H, text: &str) {
    let field =
        h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Amount")).expect("Amount");
    field.click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
}

fn pick_protect(h: &mut H, name: &str) {
    h.get_by_role_and_label(Role::ComboBox, "Protect").click();
    h.run_steps(3);
    h.get_by_label(name).click();
    h.run_steps(3);
}

fn cancel(h: &mut H) {
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(h.state().ui.transform.is_none(), "the session ended");
}

/// Ends the session with Done after halving the box (an untouched box commits nothing), waiting for the commit.
fn commit(h: &mut H) {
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
    // The bar's Done: the key would go to the control a click left focused.
    crate::transform_tool::apply_box(h.state_mut());
    while h.state().ui.transform.is_some() {
        assert!(std::time::Instant::now() < deadline, "the commit did not finish");
        h.run_steps(2);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[test]
fn the_first_session_of_a_fresh_install_starts_at_100_none_off() {
    let mut h = harness();
    open(&mut h);
    let o = options(&h);
    assert_eq!((o.amount, o.protect, o.protect_skin_tones), (100.0, None, false));
}

#[test]
fn amount_protect_and_skin_tones_open_as_left_after_cancel() {
    let mut h = harness();
    open(&mut h);
    type_amount(&mut h, "30");
    pick_protect(&mut h, "Mask");
    h.get_by_label("Protect skin tones").click();
    h.run_steps(3);
    let o = options(&h);
    assert_eq!((o.amount, o.protect.as_deref(), o.protect_skin_tones), (30.0, Some("Mask"), true));
    cancel(&mut h);
    open(&mut h);
    let o = options(&h);
    assert_eq!((o.amount, o.protect.as_deref(), o.protect_skin_tones), (30.0, Some("Mask"), true), "after Cancel");
}

#[test]
fn amount_protect_and_skin_tones_open_as_left_after_commit() {
    let mut h = harness();
    open(&mut h);
    type_amount(&mut h, "30");
    pick_protect(&mut h, "Mask");
    h.get_by_label("Protect skin tones").click();
    h.run_steps(3);
    commit(&mut h);
    open(&mut h);
    let o = options(&h);
    assert_eq!((o.amount, o.protect.as_deref(), o.protect_skin_tones), (30.0, Some("Mask"), true), "after Commit");
}

#[test]
fn protect_is_matched_by_name_and_shows_none_in_a_document_without_that_channel() {
    let mut h = harness();
    open(&mut h);
    pick_protect(&mut h, "Mask");
    cancel(&mut h);
    // A second document without any channel.
    h.state_mut().run("file.new", json!({"width": 40, "height": 30})).unwrap();
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    h.state_mut().run("edit.fill", json!({"color": "#2040c0"})).unwrap();
    h.state_mut().sync_views();
    h.run_steps(3);
    open(&mut h);
    assert_eq!(options(&h).protect, None, "no such channel: None, so the command runs without protection");
    cancel(&mut h);
    // The name is still remembered for a document that has such a channel.
    h.state_mut().run("document.activate", json!({"document": 0})).unwrap();
    h.run_steps(3);
    open(&mut h);
    assert_eq!(options(&h).protect.as_deref(), Some("Mask"));
}

#[test]
fn a_remembered_amount_that_is_not_a_number_opens_at_100() {
    let mut stored = crate::state::ToolOptions::default();
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        stored.content_aware_amount = bad;
        assert_eq!(ContentAwareOptions::remembered(&stored, &[]).amount, 100.0, "{bad}");
    }
    stored.content_aware_amount = 250.0;
    assert_eq!(ContentAwareOptions::remembered(&stored, &[]).amount, 100.0);
    stored.content_aware_amount = -4.0;
    assert_eq!(ContentAwareOptions::remembered(&stored, &[]).amount, 0.0);
}
