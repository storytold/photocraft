//! Panel flyout commands in the mounted shortcut editor.
use craft::keymap::{Binding, Policy};
use super::shortcut_capture_tests::harness;
use super::shortcuts::{MENU_AREA, PANEL_AREA, category_of, press_ok, rebind, set_area};

#[test]
fn plain_flyout_commands_move_to_panel_menus_and_can_be_rebound() {
    let mut h = harness();
    let ctx = h.ctx.clone();
    let flyout = crate::panels::panel_docking::shortcut_panel_rows(h.state());
    crate::prefs_ui::open_shortcuts(h.state_mut(), 0);
    set_area(h.state_mut(), &ctx, PANEL_AREA).expect("select Panel Menus");
    h.run_steps(3);
    let session = h.state().prefs_rt.shortcuts.as_ref().expect("open editor");
    let row = session.keymap.catalog().iter().find(|row| {
        category_of(row) == PANEL_AREA && flyout.iter().any(|(_, _, cmd)| cmd.key() == row.command.key())
    }).expect("a panel command");
    assert_ne!(category_of(row), MENU_AREA);
    let command = row.command.clone();
    rebind(h.state_mut(), &command, Binding::parse("Ctrl+Shift+F12").expect("binding"), Policy::Steal).expect("rebind");
    press_ok(h.state_mut(), &ctx);
    h.run_steps(2);
    assert!(h.state().session.prefs().shortcuts.contains_key(&command.key()), "the panel binding is saved");
}
