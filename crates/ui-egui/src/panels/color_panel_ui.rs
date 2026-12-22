//! The Color panel's options kept in the preferences (#9592); the panel itself is
//! [`crate::panels::color`].

use crate::PhotocraftApp;

/// Remember the Color panel's options in the preferences when they change, so they survive a
/// restart (#9592). Cheap: a small JSON compare per frame.
pub fn persist(app: &mut PhotocraftApp) {
    if adopt_outside_change(app) {
        return;
    }
    let stored = app.session.prefs().color_panel.clone();
    if stored.is_null() && app.ui.color_panel == crate::state::ColorPanelState::default() {
        app.ui.color_panel_synced = Some(stored);
        return;
    }
    let Ok(now) = serde_json::to_value(app.ui.color_panel) else { return };
    if stored != now {
        app.session.prefs.remember(|p| p.color_panel = now.clone());
        // prefs_ui::tick ran before the panels; ensure it can flush this new revision.
        app.ctx().request_repaint();
    }
    app.ui.color_panel_synced = Some(now);
}

/// Changed outside the panel since the last sync (`prefs.set`, a reset): the panel takes it, and `true`. Also run
/// before each automation request, so a panel edit after a `prefs.set` in the same frame lands on top of it instead
/// of being overwritten by it at the frame's end (#22756).
pub fn adopt_outside_change(app: &mut PhotocraftApp) -> bool {
    let changed = app.ui.color_panel_synced.as_ref().is_some_and(|synced| *synced != app.session.prefs().color_panel);
    if changed {
        restore(app);
    }
    changed
}

/// Restore the remembered Color panel options (at launch, or after a preference change made
/// outside the panel); none stored (a reset) or unreadable ones are the defaults.
pub fn restore(app: &mut PhotocraftApp) {
    let stored = app.session.prefs().color_panel.clone();
    app.ui.color_panel = serde_json::from_value(stored.clone()).unwrap_or_default();
    app.ui.color_panel_synced = Some(stored);
}
