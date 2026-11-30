//! Window › Timeline: the panel that creates and drives the document timeline. The registry shows `body` in the
//! dock. All actions run the engine `timeline.*` commands, so the control channel drives it the same way.

use craft::behavior::IconId;
use craft::theme::variant::Tone;
use craft::timeline::PlaybackClock;
use craft::timeline::time::{FrameRate, Tick, TimeRange};
#[cfg(test)]
use craft::timeline::ui::TransportWords;
use craft::timeline::ui::{TransportBar, TransportButton};
use craft::ui::buttons::{Button, IconButton};
use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _, clicked};
use craft::ui::display::{Shade, Text};
use craft::ui::layout::RowAlign;
use craft::ui::layout_components::{Row, Stack};
use craft::ui::notices::{Notice, NoticeLayout};
use craft::ui::runtime::frame::request_repaint_after;
use craft::ui::style::TypeRole;
use craft::ui::value_drag::Slider;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::PhotocraftApp;

/// Timeline panel view state: the playback clock. Whether the panel is open is the workspace's.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TimelineUi {
    /// Drives playback; the playhead follows its position while it runs.
    #[serde(skip)]
    clock: PlaybackClock,
    /// The layer tracks' zoom, scroll and bar drag.
    #[serde(skip)]
    pub(crate) layers: super::timeline_layers::LayerTracksUi,
}

/// `PlaybackClock` has no equality; two states are equal when both play or both are stopped.
impl PartialEq for TimelineUi {
    fn eq(&self, other: &Self) -> bool {
        self.playing() == other.playing()
    }
}

impl TimelineUi {
    /// Whether playback runs.
    pub fn playing(&self) -> bool {
        self.clock.is_playing()
    }
}

/// Stops playback with the playhead at the frame the active document shows. For a stop that comes from outside
/// the body (the panel closing), where no frame time is at hand.
pub(crate) fn stop(app: &mut PhotocraftApp) {
    let at = app.session.active().and_then(|d| d.doc.timeline.as_ref()).map_or(Tick(0), |tl| FrameRate::from_f64(f64::from(tl.fps)).tick_of(tl.current as i64));
    app.ui.timeline.clock.halt(at);
}

/// Next Frame and Previous Frame by their keys wherever keyboard focus is: the runtime leaves Page Up and Page Down to
/// a focused control, so after a click on the timeline (or any other control) the frame keys did nothing. Runs from
/// `raw_input_hook`, before any widget sees the keys; a key is taken only while it is the command's effective shortcut
/// (a user's rebinding is kept), a timeline exists, no transform is under way, and no text is being typed and no
/// dialog or popup is open.
pub(crate) fn frame_step_raw_keys(app: &mut PhotocraftApp, ctx: &egui::Context, raw: &mut egui::RawInput) {
    if app.session.active().is_none_or(|st| st.doc.timeline.is_none())
        || app.ui.transform.is_some()
        || ctx.text_edit_focused()
        || app.ui.text_edit.is_some()
        || app.dialog_open()
        || ctx.any_popup_open()
    {
        return;
    }
    // Page Down / Page Up are no keymap shortcut: one would take the key from every tool that pages (the Warp
    // points) even with no timeline. A key the user gave the command instead takes it over through the keymap.
    let bound = |app: &PhotocraftApp, id: &str, key: &str| crate::shortcuts::effective_shortcut(app, id, Some(key)).as_deref() == Some(key);
    let next = bound(app, "timeline.nextFrame", "PageDown");
    let previous = bound(app, "timeline.previousFrame", "PageUp");
    raw.events.retain(|event| {
        let egui::Event::Key { key, pressed, modifiers, .. } = event else { return true };
        if !modifiers.is_none() {
            return true;
        }
        let id = match key {
            egui::Key::PageDown if next => "timeline.nextFrame",
            egui::Key::PageUp if previous => "timeline.previousFrame",
            _ => return true,
        };
        if *pressed && let Err(e) = app.run(id, serde_json::json!({})) {
            app.ui.status = e;
            app.ui.status_error = true;
        }
        false
    });
}

/// Playback, once per frame from the app's logic: the playhead follows the clock, and the next frame is asked for at
/// the next frame boundary. Not in the panel body, which replays while nothing it shows changes, so it would never
/// run to move the playhead on.
pub(crate) fn tick(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if !app.ui.timeline.playing() {
        return;
    }
    let now = ctx.input(|i| i.time);
    let Some(tl) = app.session.active().and_then(|d| d.doc.timeline.as_ref()).map(|t| (t.fps, t.duration, t.current)) else {
        app.ui.timeline.clock.stop(now);
        return;
    };
    let (fps, duration, current) = tl;
    let rate = FrameRate::from_f64(f64::from(fps));
    let clock = &mut app.ui.timeline.clock;
    clock.set_loop(Some(TimeRange::new(Tick(0), rate.tick_of((duration as i64).max(1)))));
    // Play starts prerolling; the frames are built when the playhead lands on them, so they count as ready and
    // the clock runs at once (without this step it never leaves preroll and the playhead stays put).
    let _ = clock.step(now, true);
    let at = clock.position(now);
    let frame = rate.frame_at(at);
    request_repaint_after(ctx, rate.tick_of(frame + 1).saturating_sub(at).seconds());
    if frame != current as i64
        && let Err(e) = app.run("timeline.setFrame", json!({ "frame": frame.max(0) as u64 }))
    {
        app.ui.timeline.clock.stop(now);
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

/// The transport row: Play/Pause, Stop, then the frame steps.
fn buttons() -> [TransportButton; 4] {
    [TransportButton::PlayStop, TransportButton::custom("stop", IconId::new("square"), "Stop"), TransportButton::StepBack, TransportButton::StepForward]
}

/// The `timeline` panel body.
pub(crate) fn body(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let now = ui.ctx().input(|i| i.time);
    if app.session.active().is_none() {
        app.ui.timeline.clock.stop(now);
        let _ = Notice::new(Tone::Neutral, tl!("Open a document to use the timeline.")).layout(NoticeLayout::Centred).show(ui);
        return;
    }
    let tl = app.session.active().and_then(|d| d.doc.timeline.clone());
    let mut act: Option<(&'static str, Value)> = None;
    let Some(tl) = tl else {
        app.ui.timeline.clock.stop(now);
        Row::new().fill_width().align(RowAlign::Center).show(ui, |ui, _| {
            Stack::new().show(ui, |ui, _| {
                if clicked(&Button::new(tl!("Create Video Timeline")).show(ui)) {
                    act = Some(("timeline.create", json!({ "duration": 30, "fps": 30.0 })));
                }
                Text::new(tl!("30 frames @ 30 fps")).shade(Shade::Muted).show(ui);
            });
        });
        if let Some((cmd, p)) = act {
            let _ = app.run(cmd, p);
        }
        return;
    };

    let rate = FrameRate::from_f64(f64::from(tl.fps));
    let duration = tl.duration as i64;
    let current = tl.current as i64;
    app.ui.timeline.clock.set_loop(Some(TimeRange::new(Tick(0), rate.tick_of(duration.max(1)))));

    let playing = app.ui.timeline.playing();
    let mut stop = false;
    let mut toggle = false;
    let buttons = buttons();
    Row::new().fill_width().align(RowAlign::SpaceBetween).show(ui, |ui, _| {
        Row::new().show(ui, |ui, _| {
            let bar = TransportBar::new(tl!("Transport"), &buttons).playing(playing).editable(false).show(ui);
            match bar.pressed {
                Some(TransportButton::PlayStop) => toggle = true,
                Some(TransportButton::Custom { id, .. }) if id == "stop" => {
                    if !playing {
                        act = Some(("timeline.setFrame", json!({ "frame": 0 })));
                    }
                    stop = true;
                }
                Some(TransportButton::StepBack) => {
                    stop = true;
                    act = Some(("timeline.previousFrame", json!({})));
                }
                Some(TransportButton::StepForward) => {
                    stop = true;
                    act = Some(("timeline.nextFrame", json!({})));
                }
                _ => {}
            }
            let shown =
                crate::i18n::fmt(crate::i18n::t("Frame {current} / {total}"), &[("current", &(current + 1).to_string()), ("total", &tl.duration.to_string())]);
            Text::new(shown).role(TypeRole::Mono).show(ui);
            Text::new(format!("{:.2}s", tl.time())).role(TypeRole::Mono).shade(Shade::Muted).show(ui);
        });
        Row::new().show(ui, |ui, _| {
            // Paint prep's everyday step: a clean layer for the frame under the playhead.
            if clicked(&Button::new(tl!("New Layer for This Frame")).show(ui)) {
                stop = true;
                act = Some(("layer.frameRange.newLayerForFrame", json!({})));
            }
            if clicked(&IconButton::new(IconId::new("trash")).label(tl!("Delete Timeline")).tooltip(tl!("Delete Timeline")).show(ui)) {
                stop = true;
                act = Some(("timeline.delete", json!({})));
            }
            Text::new(format!("{:.0} fps", tl.fps)).shade(Shade::Muted).show(ui);
        });
    });

    // Scrubber: the playhead across the duration.
    if duration > 1 {
        let slid = Slider::new(Bind::given(current as f64), 0.0..=(duration - 1) as f64).step(1.0).label(tl!("Playhead")).show(ui);
        if slid.events.began() {
            stop = true;
        }
        if let Some(value) = slid.value().copied() {
            stop = true;
            act = Some(("timeline.setFrame", json!({ "frame": value.round() as u64 })));
        }
    }

    if stop {
        app.ui.timeline.clock.stop(now);
    } else if toggle {
        app.ui.timeline.clock.toggle(now, rate.tick_of(current));
    }
    if let Some((cmd, p)) = act {
        let _ = app.run(cmd, p);
    }

    // An image sequence frame whose file is missing or changed shows empty: say which and why.
    let problem = app.session.active().and_then(|d| {
        d.doc.walk().into_iter().find_map(|(_, _, l)| l.video.as_ref().and_then(|v| v.plate_problem.clone()).map(|p| (l.name.clone(), p)))
    });
    if let Some((layer, why)) = problem {
        let text = crate::i18n::fmt(crate::i18n::t("{layer} can't show this frame of its image sequence: {reason}"), &[("layer", &layer), ("reason", &why)]);
        let _ = Notice::new(Tone::Warn, text).show(ui);
    }

    // The layers, each with a bar over the frames it shows on.
    let current = app.session.active().and_then(|d| d.doc.timeline.as_ref()).map_or(tl.current, |t| t.current);
    super::timeline_layers::show(app, ui, tl.fps, tl.duration, current);
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::vec2;
    use egui_kittest::{Harness, kittest::Queryable};

    fn frame(h: &Harness<'static, Box<PhotocraftApp>>) -> u64 {
        h.state().session.active().unwrap().doc.timeline.as_ref().unwrap().current as u64
    }

    /// Starts playback with the Play button, so the clock starts from the playhead's frame.
    fn play(h: &mut Harness<'static, Box<PhotocraftApp>>) {
        h.get_by_label(TransportWords::default().play_stop.as_str()).click();
        h.run_steps(2);
        assert!(h.state().ui.timeline.playing());
    }

    #[test]
    fn stop_step_and_scrub_pause_playback_and_second_stop_rewinds() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 100, "height": 80})).unwrap();
        app.run("timeline.create", json!({"duration": 10, "fps": 30.0})).unwrap();
        let mut h =
            Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1000.0, 700.0)).with_step_dt(0.001).build_ui_state(|ui, app| body(app, ui), app);
        h.run_steps(2);

        // The Play button starts playback.
        play(&mut h);

        // The first Stop pauses; a second one rewinds to frame 0.
        h.get_by_label("Stop").click();
        h.run_steps(2);
        assert!(!h.state().ui.timeline.playing(), "first Stop pauses playback");
        h.state_mut().run("timeline.setFrame", json!({"frame": 5})).unwrap();
        h.run_steps(1);
        assert_eq!(frame(&h), 5, "a stopped clock leaves the playhead alone");
        h.get_by_label("Stop").click();
        h.run_steps(2);
        assert!(!h.state().ui.timeline.playing());
        assert_eq!(frame(&h), 0);

        // The frame steps pause playback.
        let words = TransportWords::default();
        play(&mut h);
        h.get_by_label(words.step_forward.as_str()).click();
        h.run_steps(2);
        assert!(!h.state().ui.timeline.playing(), "Next frame pauses playback");
        assert_eq!(frame(&h), 1);
        play(&mut h);
        h.get_by_label(words.step_back.as_str()).click();
        h.run_steps(2);
        assert!(!h.state().ui.timeline.playing(), "Previous frame pauses playback");
        assert_eq!(frame(&h), 0);

        // Scrubbing the playhead pauses playback and moves the frame.
        play(&mut h);
        let slider = h.get_by_role_and_label(egui::accesskit::Role::Slider, "Playhead").rect();
        let target = egui::pos2(slider.right() - 8.0, slider.center().y);
        h.event(egui::Event::PointerMoved(target));
        h.event(egui::Event::PointerButton { pos: target, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
        h.step();
        h.event(egui::Event::PointerButton { pos: target, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
        h.run_steps(2);
        assert!(!h.state().ui.timeline.playing(), "scrubbing pauses playback");
        assert!(frame(&h) > 0);
    }
}
