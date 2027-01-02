//! #27196: with no document open, Tab in the empty workspace hides the options bar, the toolbar and the panels, and Tab
//! again brings them back, as over a document. The real window, the real keys.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;
use crate::theme::AppTheme;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The window with no document: the empty workspace, or the Home screen with `home`.
fn window(home: bool) -> H {
    let mut session = photocraft_engine::Session::new();
    session.edit_prefs(|prefs| {
        // A release found on the network would open a dialog.
        prefs.general.automatically_check_updates = false;
        prefs.general.auto_show_home_screen = home;
    });
    let mut h = Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, AppTheme::pro());
        crate::canvas::testing::not_a_mac(&cc.egui_ctx);
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), session, Default::default());
        app.background_jobs = false;
        app.ui.tool = Tool::Brush;
        app
    });
    h.run_steps(6);
    assert_eq!(h.state_mut().home_screen_up(), home);
    h
}

fn press(h: &mut H, key: Key, modifiers: Modifiers) {
    h.key_press_modifiers(modifiers, key);
    h.run_steps(6);
}

fn tab(h: &mut H) {
    press(h, Key::Tab, Modifiers::NONE);
}

/// Whether the options bar (the Brush's Flow field), the toolbar and the dock (the Layers panel's footer) show.
fn chrome(h: &H) -> [bool; 3] {
    [
        h.query_all_by_role_and_label(Role::SpinButton, "Flow").next().is_some(),
        h.query_all_by_label_contains("Move Tool").next().is_some(),
        h.query_all_by_label_contains("Create a new layer").next().is_some(),
    ]
}

const SHOWN: [bool; 3] = [true; 3];
const HIDDEN: [bool; 3] = [false; 3];

fn menu_bar_shown(h: &H) -> bool {
    h.query_by_label("File").is_some() && h.query_by_label("Help").is_some()
}

/// No control has the focus, as in a window just opened: Tab would move on from one and hide nothing.
fn drop_focus(h: &mut H) {
    craft::ui::runtime::focus::release_keyboard(&h.ctx);
    h.run_steps(1);
    assert!(!craft::ui::runtime::focus::has_any(&h.ctx));
}

/// One window for the empty workspace's rules, each step from the state the one before left.
#[test]
fn tab_hides_the_chrome_of_the_empty_workspace_and_moves_on_from_controls() {
    let mut h = window(false);
    assert_eq!(chrome(&h), SHOWN);
    tab(&mut h);
    assert_eq!(chrome(&h), HIDDEN, "Tab hides the options bar, the toolbar and the panels");
    assert!(menu_bar_shown(&h), "the menu bar stays");
    tab(&mut h);
    assert_eq!(chrome(&h), SHOWN, "Tab again brings them back");
    assert!(!craft::ui::runtime::focus::has_any(&h.ctx), "neither press moved the focus");

    press(&mut h, Key::Tab, Modifiers::SHIFT);
    assert_eq!(chrome(&h), SHOWN, "Shift+Tab hides nothing");
    assert!(craft::ui::runtime::focus::has_any(&h.ctx), "Shift+Tab moves the focus");

    drop_focus(&mut h);
    crate::layers_panel_nodes::click(&mut h, egui::pos2(500.0, 500.0), Modifiers::NONE);
    tab(&mut h);
    assert_eq!(chrome(&h), HIDDEN, "also after a click on the empty workspace");
    press(&mut h, Key::F10, Modifiers::NONE);
    assert!(h.get_by_label("File").is_focused(), "F10 goes to the menu bar");
    press(&mut h, Key::Escape, Modifiers::NONE);
    tab(&mut h);
    assert_eq!(chrome(&h), SHOWN, "after Escape on the menu bar, Tab brings the panels back");

    let at = h.get_by_role_and_label(Role::SpinButton, "Flow").rect().center();
    crate::layers_panel_nodes::click(&mut h, at, Modifiers::NONE);
    assert!(h.get_by_role_and_label(Role::SpinButton, "Flow").is_focused());
    tab(&mut h);
    assert_eq!(chrome(&h), SHOWN, "Tab in a field keeps the panels");
    assert!(!h.get_by_role_and_label(Role::SpinButton, "Flow").is_focused(), "and moves on");
    // The control Tab arrived at has the focus by the keyboard.
    tab(&mut h);
    assert_eq!(chrome(&h), SHOWN, "Tab from that control moves on too");
    assert!(craft::ui::runtime::focus::has_any(&h.ctx));

    drop_focus(&mut h);
    crate::dialogs::alerts::alert(h.state_mut(), "Still here");
    h.run_steps(4);
    assert!(h.state().dialog_open());
    tab(&mut h);
    assert_eq!(chrome(&h), SHOWN, "Tab in a dialog hides nothing behind it");
}

#[test]
fn tab_on_the_home_screen_still_moves_the_focus() {
    let mut h = window(true);
    tab(&mut h);
    assert!(craft::ui::runtime::focus::has_any(&h.ctx), "Tab on Home moves the focus");
    h.state_mut().run("file.new", json!({"width": 8, "height": 8})).unwrap();
    h.run_steps(6);
    assert_eq!(chrome(&h), SHOWN, "Tab on Home hid nothing");
}
