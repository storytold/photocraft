//! A notice stays up for its whole auto-hide delay however long the command that posted it ran, or the app idled before
//! it (#12589). The command runs after its frame read the clock, so the next frame's clock is late by the whole command.

use egui::vec2;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;

const TITLE: &str = "Opened big.jpg with 1 warning";

type H = Harness<'static, Box<PhotocraftApp>>;

fn app_harness(auto_hide: bool, delay: u32) -> H {
    let mut h = Harness::builder().with_size(vec2(1280.0, 800.0)).with_step_dt(1.0 / 60.0).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 32, "height": 24})).unwrap();
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default());
        app.session.prefs.edit(|p| {
            p.interface.notification_auto_hide = auto_hide;
            p.interface.notification_duration_seconds = delay;
        });
        app
    });
    h.run_steps(4);
    h
}

/// One frame whose clock reads `seconds` after the last frame's.
fn frame_after(h: &mut H, seconds: f64) {
    let now = h.ctx.input(|input| input.time);
    h.input_mut().time = Some(now + seconds);
    h.step();
    h.input_mut().time = None;
}

/// Whether the notice is up: waiting for its first frame, or a card.
fn noticed(h: &H) -> bool {
    crate::notices::shown(h.state(), &h.ctx).iter().any(|(title, ..)| title == TITLE)
}

/// Whether the notice is a card in the window.
fn on_screen(h: &H) -> bool {
    noticed(h) && !h.state().ui.notices.iter().any(|notice| notice.title == TITLE)
}

/// Posts the notice in a frame that comes after `idle` seconds, from a command that runs for `ran` seconds.
fn notice_from_command(h: &mut H, idle: f64, ran: f64) {
    crate::notices::post(h.state_mut(), TITLE, vec!["The file is cut short".into()], craft::theme::variant::Tone::Neutral, None);
    frame_after(h, idle);
    frame_after(h, ran);
    h.run_steps(2);
}

#[test]
fn a_notice_keeps_its_whole_delay_after_a_long_command_or_a_long_idle() {
    for delay in [1, 6] {
        let seconds = f64::from(delay);
        for idle in [0.02, seconds * 3.0] {
            for ran in [0.02, seconds * 0.7, seconds * 3.0] {
                let case = format!("delay {delay} s, idle {idle} s, command {ran} s");
                let mut h = app_harness(true, delay);
                notice_from_command(&mut h, idle, ran);
                assert!(on_screen(&h), "{case}: the notice is shown");
                frame_after(&mut h, seconds * 0.6);
                assert!(on_screen(&h), "{case}: neither the idle time nor the command counts against its delay");
                frame_after(&mut h, seconds * 0.6);
                assert!(!noticed(&h), "{case}: it still hides once its delay is over");
            }
        }
    }
}

/// The next command starts in the frame after the one that posted the notice.
#[test]
fn a_notice_keeps_its_whole_delay_after_commands_in_a_row() {
    let mut h = app_harness(true, 6);
    crate::notices::post(h.state_mut(), TITLE, Vec::new(), craft::theme::variant::Tone::Neutral, None);
    for ran in [0.02, 20.0, 20.0, 20.0] {
        frame_after(&mut h, ran);
    }
    h.run_steps(2);
    frame_after(&mut h, 4.0);
    assert!(on_screen(&h), "none of the commands counts against its delay");
}

#[test]
fn a_notice_stays_after_a_long_command_with_auto_hide_off() {
    let mut h = app_harness(false, 1);
    notice_from_command(&mut h, 0.02, 3.0);
    frame_after(&mut h, 30.0);
    assert!(on_screen(&h), "only the user closes it");
}
