//! Pulses on a haptic mouse, at moments the reference application lists for its own haptic feedback: a rotation snaps
//! to an angle, a dragged layer reaches a new position in the Layers panel, a tool group's flyout opens, and a
//! progress bar appears or goes away.
//!
//! The desktop app plays them through [`craft_haptics`] ([`Services::haptics`]); the web build and
//! tests have none, and every call here does nothing then.
//!
//! [`Services::haptics`]: crate::Services::haptics

use craft::behavior::geometry::Point;
use craft::ui::rails::SlotId;
use craft_haptics::Waveform;
use photocraft_doc::LayerId;

use crate::PhotocraftApp;

/// The layer move a release in the Layers panel would make.
type LayerMove = craft::layers::ui::panel::LayerMove<LayerId>;

/// What showed when a pulse was last decided: only a change pulses.
#[derive(Default)]
pub(crate) struct Shown {
    layer_drop: Option<LayerMove>,
    flyout: Option<SlotId>,
    progress: bool,
}

/// Plays a pulse on the haptic mouse, if the app has one. The preference may have changed since the frame began
/// (a `prefs.set` over the control channel), so it applies here again.
fn play(app: &PhotocraftApp) {
    apply_preference(app);
    #[cfg(test)]
    tests::PULSES.with(|pulses| pulses.set(pulses.get() + 1));
    if let Some(h) = &app.services.haptics {
        h.play(Waveform::Step);
    }
}

/// Applies Preferences › Enhanced Controls › Enable Haptic Feedback. Called every frame; only a change
/// reaches the mouse.
pub(crate) fn apply_preference(app: &PhotocraftApp) {
    if let Some(h) = &app.services.haptics {
        h.set_enabled(app.session.prefs().enhanced_controls.haptic_feedback);
    }
}

/// A rotation drag went from `before` to `after` degrees in this pass. Shift holds the angle to steps, so with it any
/// change is a snap; a free turn is silent.
pub(crate) fn on_rotation(app: &PhotocraftApp, shift: bool, before: f64, after: f64) {
    let turned = (after - before + 180.0).rem_euclid(360.0) - 180.0;
    if shift && turned.abs() > 0.01 {
        play(app);
    }
}

/// The angle of a transform box's top edge, in degrees.
pub(crate) fn box_angle(quad: [Point; 4]) -> f64 {
    (quad[1] - quad[0]).atan2().to_degrees()
}

/// The Layers panel's drag would land at `drop` now.
pub(crate) fn on_layer_drop(app: &mut PhotocraftApp, drop: Option<LayerMove>) {
    if drop != app.haptics_shown.layer_drop {
        let pulse = drop.is_some();
        app.haptics_shown.layer_drop = drop;
        if pulse {
            play(app);
        }
    }
}

/// The toolbar shows `flyout` open. An open flyout's button reports in every pass.
pub(crate) fn on_flyout(app: &mut PhotocraftApp, flyout: Option<SlotId>) {
    if flyout != app.haptics_shown.flyout {
        app.haptics_shown.flyout = flyout;
        if flyout.is_some() {
            play(app);
        }
    }
}

/// Whether a progress bar shows: pulses as it appears and as it goes away.
pub(crate) fn on_progress(app: &mut PhotocraftApp, showing: bool) {
    if std::mem::replace(&mut app.haptics_shown.progress, showing) != showing {
        play(app);
    }
}

#[cfg(test)]
#[path = "haptics_tests.rs"]
mod tests;
