//! Turning View › Pixel Aspect Ratio Correction on by hand notes that the stretched view is only a preview (#27928).
//! Automation never sees the note. Reset All Warning Dialogs brings a silenced one back.

use crate::PhotocraftApp;
use crate::dialogs::alerts;

/// The dialog preference of its "Don't show again" box.
pub(crate) const PREF: &str = "view.pixelAspectRatioCorrection.note";

/// Shows the note after Correction went from off to on. Square pixels are not stretched, so there is nothing to note.
pub(crate) fn turned_on(app: &mut PhotocraftApp) {
    let by_hand = !app.automation_input && !app.programmatic_playback && !app.control_invoked && app.session.authorize.is_none();
    if !by_hand || crate::view_cmds::nothing_to_correct(app, "view.pixelAspectRatioCorrection") {
        return;
    }
    let message = tl!("Pixel Aspect Ratio Correction stretches the view as a preview only. Turn it off to see the image at its best quality.");
    let _ = alerts::info_once(app, message, PREF);
}
