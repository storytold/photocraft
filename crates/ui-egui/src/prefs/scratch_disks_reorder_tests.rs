//! #25983: Preferences › Scratch Disks moves a picked disk up or down with two arrows. With no row picked both
//! arrows are greyed; at either end the arrow does nothing; OK keeps the new order and Cancel drops it.
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const UP: &str = "Move selected Scratch Disk up";
const DOWN: &str = "Move selected Scratch Disk down";

/// Preferences open on Scratch Disks with three invented folders, the last one off.
fn harness() -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1000.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.background_jobs = false;
        let disks = json!([
            {"enabled": true, "path": "/scratch/alpha"},
            {"enabled": true, "path": "/scratch/bravo"},
            {"enabled": false, "path": "/scratch/charlie"},
        ]);
        app.run("prefs.set", json!({"values": {"interface.language": "en", "scratchDisks.disks": disks}})).unwrap();
        crate::prefs_ui::open_preferences(&mut app, "scratchDisks");
        app
    });
    h.run_steps(5);
    h
}

fn saved(h: &H) -> Vec<String> {
    h.state().session.prefs().scratch_disks.disks.iter().map(|disk| disk.path.clone()).collect()
}

fn arrow_enabled(h: &H, name: &str) -> bool {
    !h.get_by_role_and_label(Role::Button, name).accesskit_node().is_disabled()
}

fn click(h: &mut H, role: Role, name: &str) {
    h.get_by_role_and_label(role, name).scroll_to_me();
    h.run_steps(3);
    h.get_by_role_and_label(role, name).click();
    h.run_steps(4);
}

fn ok(h: &mut H) {
    crate::prefs_ui::apply_window(h.state_mut()).unwrap();
    h.run_steps(3);
}

#[test]
fn arrows_are_greyed_until_a_row_is_picked_and_ticking_a_disk_picks_none() {
    let mut h = harness();
    assert!(!arrow_enabled(&h, UP) && !arrow_enabled(&h, DOWN), "no row is picked when the page opens");
    h.query_all_by_role_and_label(Role::CheckBox, "Enabled").nth(2).unwrap().click();
    h.run_steps(4);
    assert!(!arrow_enabled(&h, UP) && !arrow_enabled(&h, DOWN), "ticking a disk doesn't pick its row");
    click(&mut h, Role::RadioButton, "2");
    assert!(arrow_enabled(&h, UP) && arrow_enabled(&h, DOWN), "picking a row enables both arrows");
}

#[test]
fn up_and_down_move_the_picked_disk_and_ok_keeps_the_order() {
    let mut h = harness();
    let before = saved(&h);
    click(&mut h, Role::RadioButton, "2");
    click(&mut h, Role::Button, UP);
    // The pick follows the disk to the top, where Up does nothing more.
    click(&mut h, Role::Button, UP);
    assert!(arrow_enabled(&h, UP), "Up stays enabled at the top");
    ok(&mut h);
    let after = saved(&h);
    assert_eq!(after[0], before[1], "the second disk is first now: {after:?}");
    assert_eq!(after[1], before[0], "and the first one second: {after:?}");
    assert_eq!(after.len(), before.len(), "no disk is lost");
}

#[test]
fn a_disk_that_is_off_moves_too_and_down_at_the_bottom_does_nothing() {
    let mut h = harness();
    let before = saved(&h);
    click(&mut h, Role::RadioButton, "3");
    click(&mut h, Role::Button, DOWN);
    ok(&mut h);
    assert_eq!(saved(&h), before, "Down at the bottom changes nothing");
    click(&mut h, Role::RadioButton, "3");
    click(&mut h, Role::Button, UP);
    ok(&mut h);
    let after = saved(&h);
    assert_eq!(after[1], before[2], "the disk that is off moved up one place: {after:?}");
}

#[test]
fn cancel_drops_a_move() {
    let mut h = harness();
    let before = saved(&h);
    click(&mut h, Role::RadioButton, "1");
    click(&mut h, Role::Button, DOWN);
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(4);
    assert_eq!(saved(&h), before, "Cancel keeps the saved order");
}

fn picked_arrows_enabled(h: &H) -> bool {
    arrow_enabled(h, UP) && arrow_enabled(h, DOWN)
}

/// autocraft: the pick must not take Browse into a keyboard group; Tab from a disk's path reaches its Browse button.
#[test]
fn tab_from_a_disks_path_field_reaches_its_browse_button() {
    let mut h = harness();
    h.query_all_by_role_and_label(Role::TextInput, "Path").next().expect("a path field").click();
    h.run_steps(3);
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
    let browse = h.query_all_by_role_and_label(Role::Button, "Browse…").next().expect("a Browse button");
    assert!(browse.accesskit_node().is_focused(), "Tab from the first path field lands on its own Browse button");
}

/// autocraft: an arrow clicked in the pass that commits a typed path moves the list as the draft holds it, so the path stays.
#[test]
fn a_path_typed_in_the_pass_of_a_move_is_kept() {
    let mut h = harness();
    click(&mut h, Role::RadioButton, "2");
    let field = h.query_all_by_role_and_label(Role::TextInput, "Path").nth(1).expect("the second path field");
    field.click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.query_all_by_role_and_label(Role::TextInput, "Path").nth(1).unwrap().type_text("/scratch/typed");
    // The click on the arrow takes the focus away in the pass that commits the text.
    h.get_by_role_and_label(Role::Button, UP).click();
    h.run_steps(4);
    ok(&mut h);
    let after = saved(&h);
    assert_eq!(after[0], "/scratch/typed", "the typed path moved up with its disk: {after:?}");
    assert_eq!(after[1], "/scratch/alpha", "{after:?}");
}

/// CodeRabbit: Preferences closed and opened again before the page is drawn starts with no row picked.
#[test]
fn a_window_opened_again_starts_with_no_row_picked() {
    let mut h = harness();
    click(&mut h, Role::RadioButton, "2");
    assert!(picked_arrows_enabled(&h));
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.step();
    crate::prefs_ui::open_preferences(h.state_mut(), "scratchDisks");
    h.run_steps(5);
    assert!(!picked_arrows_enabled(&h), "the arrows are greyed again: no row is picked");
}
