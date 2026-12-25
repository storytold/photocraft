//! #25980: Preferences › Scratch Disks shows the computer's drives in a table with their free space.
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_engine::prefs::ScratchDisk;
use photocraft_raster::drives::{Drive, SCRATCH_FOLDER};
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

/// The folders the drives' names stand for. The engine makes the scratch folder of what the tests store, so all of them
/// are in a temporary folder that goes with the test.
struct Computer {
    dir: tempfile::TempDir,
}

impl Computer {
    fn new() -> Self {
        Computer { dir: tempfile::tempdir().unwrap() }
    }

    fn path(&self, name: &str) -> String {
        self.dir.path().join(name.trim_start_matches('/')).display().to_string()
    }

    /// PhotoCraft's folder on the drive `name`, as ticking it stores it.
    fn folder(&self, name: &str) -> String {
        std::path::Path::new(&self.path(name)).join(SCRATCH_FOLDER).display().to_string()
    }

    /// Preferences open on Scratch Disks with `stored`, on a computer with three drives, the first the startup one.
    fn open(&self, stored: &[ScratchDisk], missing: &[&str]) -> H {
        self.open_with_temp(stored, missing, true)
    }

    fn open_with_temp(&self, stored: &[ScratchDisk], missing: &[&str], temp_on_startup: bool) -> H {
        let drive = |name: &'static str, free, startup| (name, Drive { root: self.path(name).into(), free, startup, uses_temp: startup && temp_on_startup });
        set_test_drives(&[drive(C, 10 * GB + GB / 2, true), drive(D, 875 * GB, false), drive(E, 3 * GB, false)], missing);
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

    fn open_default(&self) -> H {
        self.open(&photocraft_engine::prefs::ScratchDisks::default().disks, &[])
    }
}

impl Drop for Computer {
    /// Closes the scratch file, which Windows doesn't delete while it is open.
    fn drop(&mut self) {
        photocraft_engine::Session::new().edit_prefs(|prefs| prefs.scratch_disks.disks.clear());
    }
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
    let computer = Computer::new();
    let h = computer.open_default();
    let columns = ["Active?", "Drive", "Free Space", "Information"].map(|name| at(&h, name).x);
    assert!(columns.is_sorted(), "{columns:?}");
    assert_eq!(order(&h), [C, D, E]);
    assert_eq!([C, D, E].map(|root| ticked(&h, root)), [true, false, false]);
    assert!((at(&h, "10,50GB").y - at(&h, C).y).abs() < 2.0, "the free space stands in its drive's row");
    assert!((at(&h, "Startup").y - at(&h, C).y).abs() < 2.0, "so does Startup");
}

#[test]
fn active_drives_come_first_in_their_stored_order() {
    let computer = Computer::new();
    let h = computer.open(&[off("(system temp)"), on(&computer.folder(E)), on(&computer.folder(D))], &[]);
    assert_eq!(order(&h), [E, D, C]);
    assert_eq!([C, D, E].map(|root| ticked(&h, root)), [false, true, true]);
}

#[test]
fn ticking_a_drive_and_ok_stores_photocrafts_folder_on_it() {
    let computer = Computer::new();
    let mut h = computer.open_default();
    tick(&mut h, D);
    assert!(ticked(&h, D));
    assert_eq!(active(&h), ["(system temp)"], "nothing is saved before OK");
    ok(&mut h);
    assert_eq!(active(&h), ["(system temp)".to_owned(), computer.folder(D)]);
}

#[test]
fn cancel_drops_a_tick() {
    let computer = Computer::new();
    let mut h = computer.open_default();
    let before = saved(&h);
    tick(&mut h, D);
    reopen(&mut h);
    assert_eq!(saved(&h), before);
    assert!(!ticked(&h, D));
}

#[test]
fn the_last_active_drive_stays_ticked() {
    let computer = Computer::new();
    let mut h = computer.open_default();
    tick(&mut h, C);
    assert!(ticked(&h, C));
    // A stored drive that is gone is no disk to fall back on.
    let gone = computer.folder("/gone");
    let mut h = computer.open(&[on(&gone), on("(system temp)")], &[&gone]);
    tick(&mut h, C);
    assert!(ticked(&h, C));
}

#[test]
fn startup_is_shown_for_what_was_active_at_opening() {
    let computer = Computer::new();
    let mut h = computer.open(&[on(&computer.folder(D))], &[]);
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
    let computer = Computer::new();
    let mut h = computer.open_default();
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
    assert_eq!(active(&h), [computer.folder(E), "(system temp)".to_owned()]);
    tick(&mut h, E);
    assert_eq!(order(&h), [E, C, D], "unticked it stays in its row");
    ok(&mut h);
    reopen(&mut h);
    assert_eq!(order(&h), [C, D, E]);
}

#[test]
fn a_stored_drive_that_is_gone_is_kept_but_not_shown() {
    let computer = Computer::new();
    let gone = computer.folder("/gone");
    let mut h = computer.open(&[on(&gone), on("(system temp)")], &[&gone]);
    assert!(h.query_by_role_and_label(Role::TextInput, "Path").is_none(), "nor is it a folder below the table");
    tick(&mut h, D);
    ok(&mut h);
    assert_eq!(active(&h), ["(system temp)".to_owned(), computer.folder(D), gone], "a drive that is there is used before it");
}

#[test]
fn a_folder_of_the_users_own_stays_below_the_table_in_the_same_order() {
    let computer = Computer::new();
    let mine = computer.path("mine");
    let mut h = computer.open(&[on(&mine), on("(system temp)")], &[]);
    let field = h.get_by_role_and_label(Role::TextInput, "Path").rect();
    assert!(field.top() > at(&h, E).y, "the folder is under the drives");
    // It is first in the order, and moving it down puts the startup drive before it.
    h.get_by_role_and_label(Role::RadioButton, "1").click();
    h.run_steps(4);
    h.get_by_role_and_label(Role::Button, "Move selected Scratch Disk down").click();
    h.run_steps(4);
    assert!(h.query_by_role_and_label(Role::RadioButton, "2").is_some());
    ok(&mut h);
    assert_eq!(active(&h), ["(system temp)".to_owned(), mine]);
}

#[test]
fn a_tick_or_a_new_folder_below_the_table_puts_a_stored_drive_that_is_gone_last() {
    let computer = Computer::new();
    let (gone, mine) = (computer.folder("/gone"), computer.path("mine"));
    let stored = [on(&gone), off(&mine), on("(system temp)")];
    let place = |h: &H, path: &str| saved(h).iter().position(|disk| disk.path == path);

    let mut h = computer.open(&stored, &[&gone]);
    h.get_by_role_and_label(Role::CheckBox, "Enabled").click();
    h.run_steps(4);
    ok(&mut h);
    assert_eq!(active(&h), [mine, "(system temp)".to_owned(), gone.clone()]);

    let mut h = computer.open(&stored, &[&gone]);
    h.get_by_role_and_label(Role::Button, "Add disk").click();
    h.run_steps(4);
    ok(&mut h);
    assert!(place(&h, "").is_some() && place(&h, "") < place(&h, &gone), "{:?}", saved(&h));

    let typed = computer.path("typed");
    let mut h = computer.open(&stored, &[&gone]);
    h.get_by_role_and_label(Role::TextInput, "Path").click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.get_by_role_and_label(Role::TextInput, "Path").type_text(&typed);
    // The press commits the text, and the click still ticks the box.
    h.get_by_role_and_label(Role::CheckBox, "Enabled").click();
    h.run_steps(4);
    ok(&mut h);
    assert_eq!(active(&h), [typed, "(system temp)".to_owned(), gone]);
}

#[test]
fn a_second_entry_for_a_drive_is_kept_and_goes_off_with_it() {
    let computer = Computer::new();
    let root = computer.path(D);
    let mut h = computer.open(&[on(&root), on("(system temp)"), on(&computer.folder(D))], &[]);
    assert_eq!(order(&h), [D, C, E], "one row stands for the drive");
    let field = h.get_by_role_and_label(Role::TextInput, "Path").rect();
    assert!(field.top() > at(&h, E).y, "the other entry is a folder under the drives");
    tick(&mut h, E);
    ok(&mut h);
    assert_eq!(active(&h), [root.clone(), "(system temp)".to_owned(), computer.folder(D), computer.folder(E)]);
    tick(&mut h, D);
    assert!(!ticked(&h, D));
    ok(&mut h);
    assert_eq!(active(&h), ["(system temp)".to_owned(), computer.folder(E)]);
    assert!(saved(&h).contains(&off(&root)) && saved(&h).contains(&off(&computer.folder(D))), "{:?}", saved(&h));
}

#[test]
fn a_drive_whose_two_entries_are_the_only_active_ones_stays_ticked() {
    let computer = Computer::new();
    let stored = [on(&computer.path(D)), on(&computer.folder(D))];
    let mut h = computer.open(&stored, &[]);
    tick(&mut h, D);
    assert!(ticked(&h, D));
    ok(&mut h);
    assert_eq!(active(&h), stored.map(|disk| disk.path));
}

#[test]
fn the_startup_drive_gets_a_folder_of_its_own_when_the_temporary_folder_is_elsewhere() {
    let computer = Computer::new();
    let mut h = computer.open_with_temp(&[on(&computer.folder(D))], &[], false);
    tick(&mut h, C);
    ok(&mut h);
    assert_eq!(active(&h), [computer.folder(D), computer.folder(C)]);
}
