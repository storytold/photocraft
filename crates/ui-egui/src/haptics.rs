//! Pulses on a haptic mouse: when something snaps to an alignment, a lasso closes into a
//! selection, Object Selection selects, and a Content-Aware Move lands.
//!
//! The desktop app plays them through [`craft_haptics`] ([`Services::haptics`]); the web build and
//! tests have none, and every call here does nothing then.
//!
//! [`Services::haptics`]: crate::Services::haptics

use craft::behavior::Axis;
use craft::behavior::geometry::{SnapKind, SnapLine};
pub use craft_haptics::Waveform;
use photocraft_engine::jobs::{JobEvent, JobOutcome};
use photocraft_raster::Surface;
use serde_json::Value;

use crate::PhotocraftApp;

/// Plays `waveform` on the haptic mouse, if the app has one. The preference may have changed since the frame began
/// (a `prefs.set` over the control channel), so it applies here again.
pub(crate) fn play(app: &PhotocraftApp, waveform: Waveform) {
    apply_preference(app);
    if let Some(h) = &app.services.haptics {
        h.play(waveform);
    }
}

/// Applies Preferences › Enhanced Controls › Enable Haptic Feedback. Called every frame; only a change
/// reaches the mouse.
pub(crate) fn apply_preference(app: &PhotocraftApp) {
    if let Some(h) = &app.services.haptics {
        h.set_enabled(app.session.prefs().enhanced_controls.haptic_feedback);
    }
}

/// What tells one snap line's alignment from another's: the axis it runs along, where, and to what.
pub(crate) type Alignment = (Axis, f64, SnapKind);

/// Pulses when the canvas tools' snap lines show an alignment the previous pass didn't, and
/// remembers this pass's alignments in `before`.
pub(crate) fn on_snap_lines(app: &PhotocraftApp, before: &mut Vec<Alignment>, lines: &[SnapLine]) {
    let now: Vec<Alignment> = lines.iter().map(|l| (l.along, l.position, l.kind)).collect();
    if new_alignment(before, &now) {
        play(app, Waveform::Step);
    }
    *before = now;
}

/// Whether `now` shows an alignment `before` didn't: the moment a guide appears is the moment to
/// pulse, once, however many lines it brings. Grid lines don't count: a drag crosses one every few
/// pixels.
fn new_alignment(before: &[Alignment], now: &[Alignment]) -> bool {
    let same = |a: &Alignment, b: &Alignment| a.0 == b.0 && a.2 == b.2 && (a.1 - b.1).abs() < 1e-6;
    now.iter().filter(|l| l.2 != SnapKind::Grid).any(|l| !before.iter().any(|b| same(b, l)))
}

/// The active document's selection, to hand to [`on_selection`] after the command. The copy shares its tiles.
pub(crate) fn selection(app: &PhotocraftApp) -> Option<Surface> {
    app.session.active().and_then(|state| state.doc.selection.clone())
}

/// Pulses for a selection command that changed the selection from `before` and left one. A command that went to the
/// background hasn't selected anything yet: its pulse comes when the job lands ([`on_job_event`]).
pub(crate) fn on_selection(app: &PhotocraftApp, before: Option<&Surface>, result: &Result<Value, String>) {
    // Comparing the selections reads their pixels: only when a pulse can play.
    let on = app.services.haptics.is_some() && app.session.prefs().enhanced_controls.haptic_feedback;
    if on && selection_pulses(app, before, result) {
        play(app, Waveform::Success);
    }
}

/// Whether the command selected something: the reply alone can't tell, since a lasso that adds or subtracts nothing
/// still reports the selection that was there.
fn selection_pulses(app: &PhotocraftApp, before: Option<&Surface>, result: &Result<Value, String>) -> bool {
    result.as_ref().is_ok_and(selected_now) && app.session.active().is_some_and(|state| state.doc.selection.as_ref() != before)
}

/// Pulses for a Content-Aware Move that ran, unless it went to the background: then
/// [`on_job_event`] pulses when the result lands.
pub(crate) fn on_move(app: &PhotocraftApp, result: &Result<Value, String>) {
    if result.as_ref().is_ok_and(|v| !pending(v)) {
        play(app, Waveform::Success);
    }
}

/// A background job ended: Content-Aware Move and the selection commands pulse when their result
/// lands, not when they start; cancelled and failed jobs stay silent.
pub(crate) fn on_job_event(app: &PhotocraftApp, e: &JobEvent) {
    if job_pulses(&e.command, &e.outcome) {
        play(app, Waveform::Success);
    }
}

fn job_pulses(command: &str, outcome: &JobOutcome) -> bool {
    let JobOutcome::Done(result) = outcome else { return false };
    match command {
        "paint.contentAwareMove" => true,
        "select.object" | "select.lasso" | "select.magneticLasso" => selected_now(result),
        _ => false,
    }
}

/// Whether a selection command's reply selected something: it didn't go to the background, and
/// reported neither `changed: false` (nothing found) nor `selected: false` (no selection left).
fn selected_now(v: &Value) -> bool {
    let is_false = |key: &str| v.get(key).and_then(Value::as_bool) == Some(false);
    !pending(v) && !is_false("changed") && !is_false("selected")
}

/// A command's reply when it was started as a background job (`jobs_ui::run`).
fn pending(result: &Value) -> bool {
    result.get("pending").and_then(Value::as_bool) == Some(true)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn line(along: Axis, position: f64, kind: SnapKind) -> Alignment {
        (along, position, kind)
    }

    #[test]
    fn a_new_guide_pulses_once() {
        let guide = line(Axis::Y, 40.0, SnapKind::Guide);
        assert!(new_alignment(&[], &[guide]));
        assert!(!new_alignment(&[guide], &[guide]));
        assert!(!new_alignment(&[guide], &[]));
    }

    #[test]
    fn moving_to_another_alignment_pulses_again() {
        let edge = line(Axis::X, 12.0, SnapKind::LayerEdge);
        let center = line(Axis::X, 50.0, SnapKind::LayerCenter);
        assert!(new_alignment(&[edge], &[center]));
        assert!(new_alignment(&[edge], &[edge, line(Axis::Y, 3.0, SnapKind::Bounds)]));
    }

    #[test]
    fn grid_lines_never_pulse() {
        assert!(!new_alignment(&[], &[line(Axis::Y, 8.0, SnapKind::Grid)]));
        assert!(new_alignment(&[], &[line(Axis::Y, 8.0, SnapKind::Grid), line(Axis::X, 0.0, SnapKind::Guide)]));
    }

    #[test]
    fn only_a_selection_that_found_something_now_pulses() {
        assert!(selected_now(&json!({"changed": true})));
        assert!(selected_now(&json!({})));
        assert!(selected_now(&json!({"selected": true})));
        assert!(!selected_now(&json!({"changed": false})));
        assert!(!selected_now(&json!({"selected": false})), "a lasso that intersected to nothing");
        assert!(!selected_now(&json!({"job": 4, "pending": true})), "a background job hasn't selected yet");
    }

    #[test]
    fn a_lasso_that_leaves_the_selection_as_it_was_is_silent() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 100, "height": 100})).unwrap();
        let mut pulses = |mode: &str, points: Value| {
            let before = selection(&app);
            let made = app.run("select.lasso", json!({"points": points, "mode": mode, "polygonal": true}));
            assert!(made.is_ok(), "{mode}: {made:?}");
            selection_pulses(&app, before.as_ref(), &made)
        };
        let inside = json!([[10, 10], [40, 10], [40, 40], [10, 40]]);
        let away = json!([[60, 60], [90, 60], [90, 90], [60, 90]]);
        assert!(pulses("replace", inside));
        assert!(!pulses("subtract", away.clone()), "nothing there to subtract");
        assert!(!pulses("add", json!([[60, 60], [90, 90]])), "a two-point line selects nothing");
        assert!(pulses("add", away.clone()));
        assert!(pulses("subtract", away));
    }

    #[test]
    fn background_moves_and_selections_pulse_when_they_land() {
        let done = |v: Value| JobOutcome::Done(v);
        assert!(job_pulses("paint.contentAwareMove", &done(json!({}))));
        assert!(job_pulses("select.object", &done(json!({"changed": true}))));
        assert!(!job_pulses("select.object", &done(json!({"changed": false}))));
        assert!(!job_pulses("paint.contentAwareMove", &JobOutcome::Cancelled));
        assert!(!job_pulses("paint.contentAwareMove", &JobOutcome::Failed("no".into())));
        assert!(!job_pulses("filter.gaussianBlur", &done(json!({}))));
    }
}
