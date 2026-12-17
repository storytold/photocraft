//! #18646: the gear menu of the Gradient tool's preset picker lists New Gradient Preset… ― Rename Gradient… · Delete
//! Gradient… ― Text Only · Small Thumbnail · Large Thumbnail · Small List · Large List ― Append Default Gradients… ·
//! Import Gradients… · Export Selected Gradients…, with Rename, Delete and Export greyed while no gradient is selected;
//! the five views change how the picker shows the presets, and Append and Export run the Gradients library's commands.

use std::sync::{Arc, Mutex};

use craft::host::{Picked, ScriptedFiles};
use egui::accesskit::{Role, Toggled};
use egui::{Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::presets::PresetsExt;
use serde_json::json;

use crate::state::Tool;
use crate::{PhotocraftApp, Services};

const ARROW: &str = "Gradient presets";
const GEAR: &str = "Gradient Options";
const PRESET: &str = "Black, White";
/// The menu's rows in order, a section per inner list (a separator between sections).
const SECTIONS: [&[&str]; 4] = [
    &["New Gradient Preset…"],
    &["Rename Gradient…", "Delete Gradient…"],
    &["Text Only", "Small Thumbnail", "Large Thumbnail", "Small List", "Large List"],
    &["Append Default Gradients…", "Import Gradients…", "Export Selected Gradients…"],
];
/// The rows that act on the selected gradient.
const ON_SELECTION: [&str; 3] = ["Rename Gradient…", "Delete Gradient…", "Export Selected Gradients…"];

type H = Harness<'static, Box<PhotocraftApp>>;
type Writes = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

/// The options bar of the Gradient tool over an RGB document, with the app's dialogs; files are answered by `files`
/// and written into the returned list.
fn bar(files: Arc<ScriptedFiles>) -> (H, Writes) {
    let writes: Writes = Arc::default();
    let sink = writes.clone();
    let services = Services {
        files: Some(files),
        write: Some(Box::new(move |path: &str, bytes: &[u8]| {
            sink.lock().map_err(|e| e.to_string())?.push((path.to_string(), bytes.to_vec()));
            Ok(())
        })),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 300, "height": 200})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Gradient;
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_size(vec2(1600.0, 900.0)).with_step_dt(1.0 / 60.0).with_context(ctx).build_ui_state(
        |ui, app| {
            crate::panels::options_bar(app, ui);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    h.run_steps(4);
    (h, writes)
}

fn open_picker(h: &mut H) {
    if h.query_by_label(PRESET).is_none() {
        h.get_by_label(ARROW).click();
        h.run_steps(3);
    }
}

fn open_gear(h: &mut H) {
    open_picker(h);
    h.get_by_label(GEAR).click();
    h.run_steps(3);
}

/// The open gear menu's row labelled `label`.
fn row<'a>(h: &'a H, label: &'a str) -> egui_kittest::Node<'a> {
    h.query_all_by_label(label)
        .find(|node| matches!(node.accesskit_node().role(), Role::MenuItem | Role::MenuItemRadio | Role::MenuItemCheckBox))
        .unwrap_or_else(|| panic!("the gear menu has no row labelled {label:?}"))
}

fn enabled(h: &H, label: &str) -> bool {
    !row(h, label).accesskit_node().is_disabled()
}

fn checked(h: &H, label: &str) -> bool {
    row(h, label).accesskit_node().toggled() == Some(Toggled::True)
}

/// Opens the gear and picks its row `label`.
fn choose(h: &mut H, label: &str) {
    open_gear(h);
    row(h, label).click();
    h.run_steps(4);
}

fn close_menu(h: &mut H) {
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
}

/// Activate a mounted picker row using the same double-click gesture as the tool picker tests.
fn activate_picker_row(h: &mut H, at: egui::Pos2) {
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(1);
    for _ in 0..2 {
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
            h.run_steps(1);
        }
    }
    h.run_steps(3);
}

/// Picks `PRESET` and closes the picker.
fn select_preset(h: &mut H) {
    open_picker(h);
    let at = h.get_by_label(PRESET).rect().center();
    activate_picker_row(h, at);
    assert_eq!(h.state().ui.presets_ui.selected.get("gradients").map(String::as_str), Some(PRESET), "the click selected the gradient");
}

/// The rect of `PRESET`'s tile or row in the open picker.
fn preset_rect(h: &H) -> Rect {
    h.query_all_by_label(PRESET).map(|node| node.rect()).next().expect("the preset is shown")
}

fn group_count(h: &H) -> usize {
    h.state().session.presets().gradients.len()
}

#[test]
fn the_gear_lists_the_sections_in_order_and_greys_the_selection_rows_until_a_gradient_is_selected() {
    let (mut h, _) = bar(Arc::new(ScriptedFiles::held()));
    open_gear(&mut h);
    let rects: Vec<Vec<Rect>> = SECTIONS.iter().map(|rows| rows.iter().map(|label| row(&h, label).rect()).collect()).collect();
    let all: Vec<Rect> = rects.iter().flatten().copied().collect();
    assert!(all.windows(2).all(|pair| pair[0].top() < pair[1].top()), "the rows stand in the listed order");
    let gaps_within: Vec<f32> = rects.iter().flat_map(|rows| rows.windows(2).map(|pair| pair[1].top() - pair[0].bottom())).collect();
    let widest_within = gaps_within.iter().copied().fold(0.0_f32, f32::max);
    for pair in rects.windows(2) {
        let across = pair[1][0].top() - pair[0].last().unwrap().bottom();
        assert!(across > widest_within, "a separator parts each section from the next ({across} vs {widest_within})");
    }
    for label in SECTIONS.iter().flat_map(|rows| rows.iter()) {
        assert_eq!(enabled(&h, label), !ON_SELECTION.contains(label), "{label}: greyed only when it needs a selected gradient");
    }
    for old in ["Grid View", "List View", "Load Gradients…"] {
        assert!(h.query_by_label(old).is_none(), "{old} is gone");
    }
    close_menu(&mut h);

    select_preset(&mut h);
    open_gear(&mut h);
    for label in ON_SELECTION {
        assert!(enabled(&h, label), "{label} acts on the selected gradient");
    }
}

#[test]
fn the_picker_opens_in_small_thumbnail_and_each_view_changes_how_it_shows_the_presets() {
    let (mut h, _) = bar(Arc::new(ScriptedFiles::held()));
    open_gear(&mut h);
    let views = SECTIONS[2];
    for label in views {
        assert_eq!(checked(&h, label), *label == "Small Thumbnail", "{label}: the picker opens in Small Thumbnail");
    }
    close_menu(&mut h);
    let mut shown = std::collections::BTreeMap::new();
    for label in views {
        choose(&mut h, label);
        open_gear(&mut h);
        let on: Vec<&str> = views.iter().copied().filter(|view| checked(&h, view)).collect();
        assert_eq!(on, vec![*label], "one view is checked at a time");
        close_menu(&mut h);
        open_picker(&mut h);
        shown.insert(*label, preset_rect(&h));
    }
    let (small, large) = (shown["Small Thumbnail"], shown["Large Thumbnail"]);
    assert!(large.width() > small.width() && large.height() > small.height(), "Large Thumbnail draws larger tiles: {small:?} vs {large:?}");
    for list in ["Text Only", "Small List", "Large List"] {
        assert!(shown[list].width() > large.width(), "{list} shows rows across the picker, wider than a tile");
    }
    assert!(shown["Large List"].height() > shown["Small List"].height(), "Large List has taller rows than Small List");
    assert!(shown["Small List"].height() >= shown["Text Only"].height(), "Text Only has no room for a thumbnail");
    assert_ne!(
        h.state().ui.presets_ui.browsers.get("gradients").map(|state| state.view),
        Some(craft::ui::patterns::presets::PresetView::List),
        "the panel keeps its own view"
    );
}

#[test]
fn append_default_gradients_asks_first_and_appends_the_default_library_on_ok() {
    let (mut h, _) = bar(Arc::new(ScriptedFiles::held()));
    let before = group_count(&h);
    choose(&mut h, "Append Default Gradients…");
    assert!(h.state().dialog_open(), "it asks first");
    assert_eq!(group_count(&h), before, "nothing is appended before the answer");
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(4);
    assert!(!h.state().dialog_open());
    assert_eq!(group_count(&h), before, "Cancel appends nothing");

    choose(&mut h, "Append Default Gradients…");
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);
    let defaults = photocraft_engine::Session::new().presets().gradients.len();
    assert_eq!(group_count(&h), before + defaults, "OK appends the default groups after the ones there");
}

#[test]
fn export_selected_gradients_writes_the_selected_gradient_where_the_save_dialog_says() {
    let files = Arc::new(ScriptedFiles::held());
    let (mut h, writes) = bar(files.clone());
    select_preset(&mut h);
    choose(&mut h, "Export Selected Gradients…");
    let path = std::env::temp_dir().join("photocraft-gradient-gear-export.grd");
    files.answer(Picked::Paths(vec![path.clone()])).expect("the save dialog is open");
    h.state_mut().poll_file_dialog();
    h.run_steps(3);
    let writes = writes.lock().unwrap().clone();
    assert_eq!(writes.len(), 1, "one file is written");
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
    // The file reads back as a gradient library holding the selected gradient alone.
    let mut reader = photocraft_engine::Session::new();
    let data = photocraft_engine::paint::tile::b64_encode(&writes[0].1);
    let reply = reader.execute("gradient.presets.importGrd", json!({"data": data, "group": "Exported"})).expect("a .grd file");
    assert_eq!(reply["count"], json!(1), "one gradient");
    let group = reader.presets().gradients.iter().find(|group| group.name == "Exported").expect("the imported group");
    let items = group.all_items();
    let original = h.state().session.presets().gradients.iter().flat_map(|group| group.all_items()).find(|preset| preset.name == PRESET).cloned().unwrap();
    assert_eq!(items.len(), 1, "the selected gradient alone");
    // The import names it apart from the library's own copy ("Black, White 2"), with the same stops.
    assert!(items[0].name.starts_with(PRESET), "{}", items[0].name);
    assert_eq!((&items[0].stops, &items[0].opacity), (&original.stops, &original.opacity), "the selected gradient's stops");
}

#[test]
fn import_gradients_asks_for_a_gradient_library_as_load_did() {
    let files = Arc::new(ScriptedFiles::held());
    let (mut h, _) = bar(files.clone());
    choose(&mut h, "Import Gradients…");
    let request = files.requests().pop().expect("an open dialog was asked");
    assert!(format!("{request:?}").to_lowercase().contains("grd"), "it asks for .grd files: {request:?}");
}

#[test]
fn qualified_picker_gear_exports_renames_and_deletes_only_the_selected_subgroup_row() {
    use photocraft_engine::presets::{Group, gradients::GradientPreset};

    let files = Arc::new(ScriptedFiles::held());
    let (mut h, writes) = bar(files.clone());
    let top = GradientPreset::new("Shared", &["000000", "ffffff"]);
    let legacy = GradientPreset::new("Shared", &["ff0000", "0000ff"]);
    let expected = legacy.clone();
    let mut group = Group::new("User", vec![top.clone()]);
    group.subgroups = vec![Group::new("Legacy", vec![legacy])];
    h.state_mut().session.presets_mut().gradients = vec![group];
    h.run_steps(3);
    h.get_by_label(ARROW).click();
    h.run_steps(3);
    let folder = h.query_all_by_label("Legacy").next().expect("the subgroup").rect();
    h.query_all_by_label("Legacy").next().unwrap().click();
    h.run_steps(3);
    let selected_row = h
        .query_all_by_label("Shared")
        .filter(|node| node.rect().top() > folder.top())
        .min_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
        .expect("the subgroup preset");
    let at = selected_row.rect().center();
    activate_picker_row(&mut h, at);
    let key = "User\u{1f}Legacy\u{1f}Shared";
    assert_eq!(h.state().ui.presets_ui.selected.get("gradients").map(String::as_str), Some(key));

    let choose_gear = |h: &mut H, label: &str| {
        open_picker(h);
        h.get_by_label(GEAR).click();
        h.run_steps(3);
        row(h, label).click();
        h.run_steps(4);
    };
    choose_gear(&mut h, "Export Selected Gradients…");
    files.answer(Picked::Paths(vec![std::env::temp_dir().join("qualified-gradient.grd")])).expect("save dialog");
    h.state_mut().poll_file_dialog();
    h.run_steps(3);
    let writes = writes.lock().unwrap();
    assert_eq!(writes.len(), 1);
    let mut reader = photocraft_engine::Session::new();
    let data = photocraft_engine::paint::tile::b64_encode(&writes[0].1);
    let reply = reader.execute("gradient.presets.importGrd", json!({"data": data, "group": "Exported"})).unwrap();
    assert_eq!(reply["count"], 1);
    let exported = reader.presets().gradients.iter().find(|g| g.name == "Exported").unwrap();
    assert_eq!(exported.all_items()[0].stops, expected.stops);
    drop(writes);

    choose_gear(&mut h, "Rename Gradient…");
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("Renamed".into()));
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(h.state().ui.presets_ui.selected.get("gradients").map(String::as_str), Some("User\u{1f}Legacy\u{1f}Renamed"));
    choose_gear(&mut h, "Delete Gradient…");
    let groups = &h.state().session.presets().gradients;
    assert_eq!(groups[0].items[0], top);
    assert!(groups[0].subgroups[0].items.is_empty());
}
