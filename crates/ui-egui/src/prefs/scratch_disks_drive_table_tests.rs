//! #25980: Preferences › Scratch Disks shows the computer's drives in a table with their free space.
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_engine::prefs::ScratchDisk;
use serde_json::json;

use super::scratch_drives::set_test_drives;
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const GB: u64 = 1 << 30;
const C: &str = "/c";
const D: &str = "/d";
const E: &str = "/e";

fn on(path: &str) -> ScratchDisk {
    ScratchDisk { path: path.into(), enabled: true }
}

fn off(path: &str) -> ScratchDisk {
    ScratchDisk { path: path.into(), enabled: false }
}

/// PhotoCraft's folder on the drive at `root`, as ticking it stores it.
fn folder(root: &str) -> String {
    std::path::Path::new(root).join(photocraft_raster::drives::SCRATCH_FOLDER).display().to_string()
}

/// Preferences open on Scratch Disks with `stored`, on a computer with three drives, the first the startup one.
fn harness(stored: &[ScratchDisk], missing: &[&str]) -> H {
    set_test_drives(&[(C, 10 * GB + GB / 2, true), (D, 875 * GB, false), (E, 3 * GB, false)], missing);
    let stored = stored.to_vec();
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1000.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.background_jobs = false;
        app.run("prefs.set", json!({"values": {"interface.language": "en", "scratchDisks.disks": stored}})).unwrap();
        crate::prefs_ui::open_preferences(&mut app, "scratchDisks");
        app
    });
    h.run_steps(5);
    h
}

fn default_harness() -> H {
    harness(&photocraft_engine::prefs::ScratchDisks::default().disks, &[])
}

fn saved(h: &H) -> Vec<ScratchDisk> {
    h.state().session.prefs().scratch_disks.disks.clone()
}

fn active(h: &H) -> Vec<String> {
    saved(h).into_iter().filter(|disk| disk.enabled).map(|disk| disk.path).collect()
}

fn check_box(root: &str) -> String {
    format!("Active? {root}")
}

fn ticked(h: &H, root: &str) -> bool {
    h.get_by_role_and_label(Role::CheckBox, &check_box(root)).accesskit_node().toggled() == Some(Toggled::True)
}

fn tick(h: &mut H, root: &str) {
    h.get_by_role_and_label(Role::CheckBox, &check_box(root)).click();
    h.run_steps(4);
}

fn ok(h: &mut H) {
    crate::prefs_ui::apply_window(h.state_mut()).unwrap();
    h.run_steps(3);
}

fn reopen(h: &mut H) {
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(4);
    crate::prefs_ui::open_preferences(h.state_mut(), "scratchDisks");
    h.run_steps(5);
}

/// The texts painted inside the window, with where they are.
fn painted(h: &H) -> Vec<(String, egui::Pos2)> {
    fn collect(shape: &egui::Shape, out: &mut Vec<(String, egui::Pos2)>) {
        match shape {
            egui::Shape::Text(text) => out.push((text.galley.text().to_owned(), text.galley.rect.translate(text.pos.to_vec2()).center())),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, out)),
            egui::Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| collect(&clipped.shape, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    h.output().shapes.iter().for_each(|clipped| collect(&clipped.shape, &mut out));
    out
}

fn at(h: &H, text: &str) -> egui::Pos2 {
    let painted = painted(h);
    painted.iter().find(|(shown, _)| shown == text).unwrap_or_else(|| panic!("{text:?} is not painted: {painted:?}")).1
}

/// The drives from top to bottom.
fn order(h: &H) -> Vec<&'static str> {
    let mut drives: Vec<_> = [C, D, E].into_iter().filter(|root| painted(h).iter().any(|(text, _)| text == root)).collect();
    drives.sort_by(|a, b| at(h, a).y.total_cmp(&at(h, b).y));
    drives
}

#[test]
fn the_default_shows_every_drive_with_the_startup_one_ticked() {
    let h = default_harness();
    let columns = ["Active?", "Drive", "Free Space", "Information"].map(|name| at(&h, name).x);
    assert!(columns.is_sorted(), "{columns:?}");
    assert_eq!(order(&h), [C, D, E]);
    assert_eq!([C, D, E].map(|root| ticked(&h, root)), [true, false, false]);
    assert!((at(&h, "10,50GB").y - at(&h, C).y).abs() < 2.0, "the free space stands in its drive's row");
    assert!((at(&h, "Startup").y - at(&h, C).y).abs() < 2.0, "so does Startup");
}

#[test]
fn active_drives_come_first_in_their_stored_order() {
    let h = harness(&[off("(system temp)"), on(&folder(E)), on(&folder(D))], &[]);
    assert_eq!(order(&h), [E, D, C]);
    assert_eq!([C, D, E].map(|root| ticked(&h, root)), [false, true, true]);
}

#[test]
fn ticking_a_drive_and_ok_stores_photocrafts_folder_on_it() {
    let mut h = default_harness();
    tick(&mut h, D);
    assert!(ticked(&h, D));
    assert_eq!(active(&h), ["(system temp)"], "nothing is saved before OK");
    ok(&mut h);
    assert_eq!(active(&h), ["(system temp)".to_owned(), folder(D)]);
}

#[test]
fn cancel_drops_a_tick() {
    let mut h = default_harness();
    let before = saved(&h);
    tick(&mut h, D);
    reopen(&mut h);
    assert_eq!(saved(&h), before);
    assert!(!ticked(&h, D));
}

#[test]
fn the_last_active_drive_stays_ticked() {
    let mut h = default_harness();
    tick(&mut h, C);
    assert!(ticked(&h, C));
    // A stored drive that is gone is no disk to fall back on.
    let gone = folder("/gone");
    let mut h = harness(&[on(&gone), on("(system temp)")], &[&gone]);
    tick(&mut h, C);
    assert!(ticked(&h, C));
}

#[test]
fn startup_is_shown_for_what_was_active_at_opening() {
    let mut h = harness(&[on(&folder(D))], &[]);
    let startup = |h: &H| painted(h).iter().any(|(text, _)| text == "Startup");
    assert!(!startup(&h), "the startup drive was off");
    tick(&mut h, C);
    assert!(ticked(&h, C) && !startup(&h), "ticking it doesn't change the cell");
    ok(&mut h);
    reopen(&mut h);
    assert!(startup(&h), "the next opening shows it");
}

#[test]
fn a_picked_drive_moves_and_an_unticked_one_loses_its_place_at_the_next_opening() {
    let mut h = default_harness();
    let up = "Move selected Scratch Disk up";
    assert!(h.get_by_role_and_label(Role::Button, up).accesskit_node().is_disabled(), "no row is picked at first");
    tick(&mut h, E);
    assert!(h.get_by_role_and_label(Role::Button, up).accesskit_node().is_disabled(), "a tick picks no row");
    let row = at(&h, E);
    h.hover_at(row);
    h.drag_at(row);
    h.drop_at(row);
    h.run_steps(4);
    for _ in 0..2 {
        h.get_by_role_and_label(Role::Button, up).click();
        h.run_steps(4);
    }
    assert_eq!(order(&h), [E, C, D], "the pick follows the drive");
    ok(&mut h);
    assert_eq!(active(&h), [folder(E), "(system temp)".to_owned()]);
    tick(&mut h, E);
    assert_eq!(order(&h), [E, C, D], "unticked it stays in its row");
    ok(&mut h);
    reopen(&mut h);
    assert_eq!(order(&h), [C, D, E]);
}

#[test]
fn a_stored_drive_that_is_gone_is_kept_but_not_shown() {
    let gone = folder("/gone");
    let mut h = harness(&[on(&gone), on("(system temp)")], &[&gone]);
    assert!(h.query_by_role_and_label(Role::TextInput, "Path").is_none(), "nor is it a folder below the table");
    tick(&mut h, D);
    ok(&mut h);
    assert_eq!(active(&h), ["(system temp)".to_owned(), folder(D), gone], "a drive that is there is used before it");
}

#[test]
fn a_folder_of_the_users_own_stays_below_the_table_in_the_same_order() {
    let mut h = harness(&[on("/scratch/mine"), on("(system temp)")], &[]);
    let field = h.get_by_role_and_label(Role::TextInput, "Path").rect();
    assert!(field.top() > at(&h, E).y, "the folder is under the drives");
    // It is first in the order, and moving it down puts the startup drive before it.
    h.get_by_role_and_label(Role::RadioButton, "1").click();
    h.run_steps(4);
    h.get_by_role_and_label(Role::Button, "Move selected Scratch Disk down").click();
    h.run_steps(4);
    assert!(h.query_by_role_and_label(Role::RadioButton, "2").is_some());
    ok(&mut h);
    assert_eq!(active(&h), ["(system temp)", "/scratch/mine"]);
}
