//! #16433, #27031: Edit › Menus lists only Clear Recent File List under File › Open Recent, not a row per recent file,
//! and a mark stored for a recent file's place in the list has no effect.

use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::shortcut_capture_tests::harness;

#[test]
fn recent_files_are_no_rows_of_the_menus_tab_and_take_no_marks() {
    let mut h = harness();
    let app = h.state_mut();
    // A folder that is not there, like an unplugged drive: the check for missing files keeps both.
    app.push_recent("/dir/b.psd");
    app.push_recent("/dir/a.png");
    let marks = json!({"hide": ["file.openRecent.0", "edit.fade"], "color": {"file.openRecent.1": "red", "file.clearRecent": "blue"}});
    app.run("edit.menus", marks).unwrap();

    let rows = crate::menus::menu_rows(app);
    let row = |id: &str| rows.iter().find(|r| r.command.id == id);
    assert!(row("file.openRecent.0").is_some(), "the mark of the first place hides no file");
    assert!(row("file.openRecent.1").expect("the second file").tint.is_none(), "nor does a colour stay on the second");
    assert!(row("edit.fade").is_none() && row("file.clearRecent").expect("Clear Recent File List").tint.is_some(), "other marks work");

    app.prefs_rt.menus_tree.expanded = ["File", "File > Open Recent"].map(String::from).into();
    crate::prefs_ui::open_shortcuts(app, 1);
    h.run_steps(2);
    assert!(crate::menus::menu_rows(h.state()).iter().any(|r| r.label == "1 b.psd"), "File › Open Recent still lists the files");
    assert!(h.query_all_by_label("Clear Recent File List").next().is_some(), "Open Recent is open in the tree");
    for file in ["a.png", "b.psd"] {
        // The numbered label is the menu's; the Home screen shows the bare name.
        assert!(h.query_all_by_label_contains(&format!(" {file}")).next().is_none(), "{file} is no row");
    }
}
