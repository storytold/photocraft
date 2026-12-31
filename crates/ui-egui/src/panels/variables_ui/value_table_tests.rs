//! Exercise the Data Sets table through the controls and the accessible rows and cells.

use super::{Cell, LayerRow, VariablesDialog, data_sets_page, value_summary};
use crate::PhotocraftApp;
use craft::ui::dialog::StackDialog as _;
use egui::accesskit::{Role, SortDirection};
use egui::{Event, Key, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

type PageHarness = Harness<'static, VariablesDialog>;

fn page() -> PageHarness {
    harness(false)
}

fn harness(with_tabs: bool) -> PageHarness {
    // The definition order, set order, names and layer labels deliberately differ.
    let state = serde_json::from_value(json!({
        "page": "dataSets", "cur": 0,
        "defs": [
            {"name": "Title", "layer": 1, "type": "textReplacement"},
            {"name": "Badge", "layer": 2, "type": "visibility"},
            {"name": "Photo", "layer": 3, "type": "pixelReplacement"}
        ],
        "dataSets": [
            {"name": "First", "values": [
                {"variable": "Photo", "kind": "pixels", "value": r"C:\images\img-a.png"},
                {"variable": "Title", "kind": "text", "value": "Alpha\r\nLine2"},
                {"variable": "Badge", "kind": "visibility", "value": false}
            ]},
            {"name": "Second", "values": [
                {"variable": "Title", "kind": "text", "value": "Beta"}
            ]}
        ]
    }))
    .expect("dialog state");
    let layers = [(3, "Artwork", false), (2, "Mark", false), (1, "Heading", true)];
    let layers = layers.into_iter().map(|(id, name, text)| LayerRow { id, name: name.into(), visibility: true, pixel: !text, text }).collect();
    let dialog = VariablesDialog::new(state, true, layers);
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let mut ready = false;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(800.0, 600.0)).build_ui_state(
        move |ui, dialog: &mut VariablesDialog| {
            if !ready {
                PhotocraftApp::setup_context(ui.ctx(), Default::default());
                ready = true;
                return;
            }
            if with_tabs {
                let _ = dialog.show(ui, app.framework.dialogs.stack());
            } else {
                data_sets_page(ui, &mut dialog.state, &dialog.layers, &mut dialog.table);
            }
        },
        dialog,
    );
    h.run_steps(4);
    h
}

fn order(h: &PageHarness) -> Vec<String> {
    let mut rows: Vec<_> = h
        .query_all_by_role(Role::ListItem)
        .map(|row| {
            let name = row.accesskit_node().label().expect("named row");
            (row.rect().top(), name.split(',').next().unwrap().to_owned())
        })
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, name)| name).collect()
}

#[track_caller]
fn sorted(h: &PageHarness, header: &str, direction: SortDirection, expected: [&str; 3]) {
    assert_eq!(h.get_by_role_and_label(Role::ColumnHeader, header).accesskit_node().sort_direction(), Some(direction), "{header}");
    assert_eq!(order(h), expected, "{header} {direction:?}");
}

fn click_header(h: &mut PageHarness, name: &str) {
    h.get_by_role_and_label(Role::ColumnHeader, name).click();
    h.run_steps(3);
}

fn has_cell(h: &PageHarness, text: &str) -> bool {
    h.query_all_by_role(Role::Cell).any(|n| n.accesskit_node().label().as_deref() == Some(text))
}

#[test]
fn sorting_uses_the_displayed_cells_and_never_reorders_saved_values() {
    use SortDirection::{Ascending, Descending};
    let mut h = page();
    let original = h.state().state.params();
    assert!(h.query_by_role_and_label(Role::Table, "Data Set Values").is_some());
    assert_eq!(h.query_all_by_role(Role::ColumnHeader).count(), 3);
    sorted(&h, "Name", Ascending, ["Badge", "Photo", "Title"]);
    for cell in ["Alpha", r"C:\...\img-a.png", "Invisible", "Heading", "Mark", "Artwork"] {
        assert!(has_cell(&h, cell), "missing {cell}");
    }
    click_header(&mut h, "Name");
    sorted(&h, "Name", Descending, ["Title", "Photo", "Badge"]);
    click_header(&mut h, "Value");
    sorted(&h, "Value", Ascending, ["Title", "Photo", "Badge"]);
    click_header(&mut h, "Layer");
    sorted(&h, "Layer", Ascending, ["Photo", "Title", "Badge"]);
    // Route Enter to the header explicitly. A pointer pick alone need not move keyboard focus.
    h.get_by_role_and_label(Role::ColumnHeader, "Layer").focus();
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
    sorted(&h, "Layer", Descending, ["Badge", "Title", "Photo"]);
    click_header(&mut h, "Value");
    h.get_by_label("Next Data Set").click();
    h.run_steps(3);
    sorted(&h, "Value", Ascending, ["Photo", "Title", "Badge"]);
    assert!(has_cell(&h, "Visible") && has_cell(&h, "Beta"));
    assert!(!has_cell(&h, r"C:\...\img-a.png"));
    h.get_by_label("Previous Data Set").click();
    h.run_steps(3);
    sorted(&h, "Value", Ascending, ["Title", "Photo", "Badge"]);
    assert!(has_cell(&h, "Alpha") && !has_cell(&h, "Beta"));
    assert_eq!(h.state().state.params(), original);
    sorted(&page(), "Name", Ascending, ["Badge", "Photo", "Title"]);
}

#[test]
fn returning_to_data_sets_resets_the_order_but_keeps_the_selected_variable() {
    use SortDirection::{Ascending, Descending};
    let mut h = harness(true);
    h.get_by_role_and_label(Role::ListItem, "Title, Text Replacement").click();
    h.run_steps(3);
    click_header(&mut h, "Name");
    sorted(&h, "Name", Descending, ["Title", "Photo", "Badge"]);
    h.get_by_role_and_label(Role::Tab, "Define").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::Tab, "Data Sets").click();
    h.run_steps(3);
    sorted(&h, "Name", Ascending, ["Badge", "Photo", "Title"]);
    assert_eq!(h.get_by_role_and_label(Role::ListItem, "Title, Text Replacement").accesskit_node().is_selected(), Some(true));

    click_header(&mut h, "Layer");
    let ctx = egui::Context::default();
    h.state_mut().set_json_field(&ctx, "page", json!("dataSets")).unwrap();
    h.run_steps(3);
    sorted(&h, "Layer", Ascending, ["Photo", "Title", "Badge"]);
    h.state_mut().set_json_field(&ctx, "page", json!("define")).unwrap();
    h.state_mut().set_json_field(&ctx, "page", json!("dataSets")).unwrap();
    h.run_steps(3);
    sorted(&h, "Name", Ascending, ["Badge", "Photo", "Title"]);
    assert_eq!(h.state().table.selected, Some(0));
}

#[test]
fn reset_from_define_restores_data_sets_in_name_order() {
    let mut h = harness(true);
    click_header(&mut h, "Layer");
    sorted(&h, "Layer", SortDirection::Ascending, ["Photo", "Title", "Badge"]);

    h.get_by_role_and_label(Role::Tab, "Define").click();
    h.run_steps(3);
    assert!(h.query_by_role_and_label(Role::ColumnHeader, "Layer").is_none());

    h.event(Event::ModifiersChanged(Modifiers::ALT));
    h.run_steps(2);
    let reset = h.get_by_role_and_label(Role::Button, "Reset").rect().center();
    h.event(Event::PointerMoved(reset));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: reset, button: PointerButton::Primary, pressed, modifiers: Modifiers::ALT });
        h.run_steps(1);
    }
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(3);

    sorted(&h, "Name", SortDirection::Ascending, ["Badge", "Photo", "Title"]);
}

fn edit_title(h: &mut PageHarness) {
    h.get_by_role_and_label(Role::ListItem, "Title, Text Replacement").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::TextInput, "Title").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.event(Event::Text("Zulu".into()));
    h.run_steps(2);
    let title = h.get_by_role_and_label(Role::TextInput, "Title");
    assert!(title.is_focused());
    assert_eq!(title.accesskit_node().value().as_deref(), Some("Zulu"));
    assert!(has_cell(h, "Alpha") && !has_cell(h, "Zulu"));
}

#[test]
fn enter_without_blur_keeps_the_summary_and_value_order_frozen() {
    let mut h = page();
    click_header(&mut h, "Value");
    edit_title(&mut h);
    h.key_down(Key::Enter);
    h.step();
    assert!(h.get_by_role_and_label(Role::TextInput, "Title").is_focused());
    assert_eq!(h.state().table.editing.as_deref(), Some("Alpha"));
    h.key_up(Key::Enter);
    h.run_steps(2);
    assert!(has_cell(&h, "Alpha") && !has_cell(&h, "Zulu"));
    assert_eq!(order(&h), ["Title", "Photo", "Badge"]);
    h.get_by_role_and_label(Role::TextInput, "Name").click();
    h.run_steps(3);
    assert!(has_cell(&h, "Zulu") && !has_cell(&h, "Alpha"));
    assert_eq!(order(&h), ["Photo", "Badge", "Title"]);
}

#[test]
fn table_updates_the_first_saved_value_and_fills_missing_names_once() {
    let mut h = page();
    let ctx = h.ctx.clone();
    let mut sets = h.state().state.data_sets.clone();
    let mut duplicate_title = sets[0].values[1].clone();
    duplicate_title.value = Cell::Text("Later entry".into());
    sets[0].values.push(duplicate_title.clone());
    sets[1].values.truncate(1);
    h.state_mut().set_json_field(&ctx, "dataSets", json!(sets)).unwrap();
    h.run_steps(2);

    let second = &h.state().state.data_sets[1].values;
    assert_eq!(second.iter().map(|v| v.variable.as_str()).collect::<Vec<_>>(), ["Title", "Badge", "Photo"]);
    assert_eq!(second[0].value, Cell::Text("Beta".into()));
    assert_eq!(second[1].value, Cell::Flag(true));
    assert_eq!(second[2].value, Cell::Text(String::new()));

    edit_title(&mut h);
    let first = &h.state().state.data_sets[0].values;
    assert_eq!(first.iter().map(|v| v.variable.as_str()).collect::<Vec<_>>(), ["Photo", "Title", "Badge", "Title"]);
    assert_eq!(first[1].value, Cell::Text("Zulu".into()));
    assert_eq!(first[3], duplicate_title);

    let mut defs = h.state().state.defs.clone();
    let mut new = defs[2].clone();
    new.name = "Other Photo".into();
    defs.extend([new.clone(), new]);
    h.state_mut().set_json_field(&ctx, "defs", json!(defs)).unwrap();
    h.run_steps(2);
    for set in &h.state().state.data_sets {
        let added: Vec<_> = set.values.iter().filter(|cell| cell.variable == "Other Photo").collect();
        assert_eq!(added.len(), 1);
        assert_eq!(added[0].value, Cell::Text(String::new()));
    }
}

#[test]
fn setting_the_current_data_set_does_not_commit_a_focused_value() {
    let mut h = page();
    click_header(&mut h, "Value");
    edit_title(&mut h);

    let ctx = h.ctx.clone();
    h.state_mut().set_json_field(&ctx, "cur", json!(0)).unwrap();
    h.run_steps(3);
    assert!(h.get_by_role_and_label(Role::TextInput, "Title").is_focused());
    assert!(has_cell(&h, "Alpha") && !has_cell(&h, "Zulu"));
    sorted(&h, "Value", SortDirection::Ascending, ["Title", "Photo", "Badge"]);

    h.get_by_role_and_label(Role::TextInput, "Name").click();
    h.run_steps(3);
    assert!(has_cell(&h, "Zulu") && !has_cell(&h, "Alpha"));
    sorted(&h, "Value", SortDirection::Ascending, ["Photo", "Badge", "Title"]);
    h.get_by_role_and_label(Role::TextInput, "Title").click();
    h.run_steps(2);
    assert_eq!(h.state().table.editing.as_deref(), Some("Zulu"));
    h.state_mut().set_json_field(&ctx, "cur", json!(1)).unwrap();
    assert!(h.state().table.editing.is_none(), "a real switch discards the previous set's snapshot");
    h.run_steps(3);
    sorted(&h, "Value", SortDirection::Ascending, ["Photo", "Title", "Badge"]);
    assert!(has_cell(&h, "Beta") && !has_cell(&h, "Zulu"));
}

#[test]
fn leaving_the_editor_refreshes_the_summary_without_changing_the_selected_row() {
    let mut h = page();
    edit_title(&mut h);
    h.get_by_role_and_label(Role::TextInput, "Name").click();
    h.run_steps(3);
    assert!(has_cell(&h, "Zulu") && !has_cell(&h, "Alpha"));
    assert_eq!(h.get_by_role_and_label(Role::TextInput, "Title").accesskit_node().value().as_deref(), Some("Zulu"));
}

#[test]
fn escape_without_blur_keeps_the_summary_frozen() {
    let mut h = page();
    edit_title(&mut h);
    h.key_down(Key::Escape);
    h.step();
    assert!(h.get_by_role_and_label(Role::TextInput, "Title").is_focused());
    // Check the Escape pass itself, before the next pass could start a new edit.
    assert_eq!(h.state().table.editing.as_deref(), Some("Alpha"));
    h.key_up(Key::Escape);
    h.run_steps(2);
    assert!(has_cell(&h, "Alpha"));
}

#[test]
fn removing_an_earlier_definition_keeps_the_surviving_variable_selected() {
    let mut h = page();
    click_header(&mut h, "Name"); // Badge stays selected but is no longer the default first row.
    assert_eq!(h.get_by_role_and_label(Role::ListItem, "Badge, Visibility").accesskit_node().is_selected(), Some(true));
    // The same removal as on Define: Photo now occupies Badge's old index.
    let dialog = h.state_mut();
    dialog.table.remove_definition(&mut dialog.state.defs, 0);
    h.run_steps(3);
    assert_eq!(h.get_by_role_and_label(Role::ListItem, "Badge, Visibility").accesskit_node().is_selected(), Some(true));
    h.get_by_role_and_label(Role::CheckBox, "Visible").click();
    h.run_steps(3);
    assert_eq!(h.state().state.data_sets[0].values[2].value, Cell::Flag(true));
}

#[test]
fn a_rename_and_duplicate_names_keep_the_exact_definition_selected() {
    let mut h = harness(true);
    h.get_by_role_and_label(Role::Tab, "Define").click();
    h.run_steps(3);
    // Rename Badge to an existing name. The first row in name order is now Photo, not Title.
    h.state_mut().state.defs[1].name = "Title".into();
    h.get_by_role_and_label(Role::Tab, "Data Sets").click();
    h.run_steps(3);
    let badge = h.get_by_role_and_label(Role::ListItem, "Title, Visibility");
    assert_eq!(badge.accesskit_node().is_selected(), Some(true));
    click_header(&mut h, "Layer");
    assert_eq!(h.get_by_role_and_label(Role::ListItem, "Title, Visibility").accesskit_node().is_selected(), Some(true));
    assert_eq!(h.state().state.data_sets[0].values[2].variable, "Badge");

    // A wholesale replacement can reuse the index for a different definition.
    let mut defs = h.state().state.defs.clone();
    defs.swap(1, 2);
    h.state_mut().set_json_field(&egui::Context::default(), "defs", json!(defs)).unwrap();
    h.run_steps(3);
    assert_eq!(h.state().table.selected, Some(1)); // Photo, first by layer.
    assert_eq!(h.get_by_role_and_label(Role::ListItem, "Photo, Pixel Replacement").accesskit_node().is_selected(), Some(true));
}

#[test]
fn deleting_the_selected_definition_falls_back_to_the_first_displayed_row() {
    let mut h = page();
    click_header(&mut h, "Name");
    let dialog = h.state_mut();
    dialog.table.remove_definition(&mut dialog.state.defs, 1);
    h.run_steps(3);
    // Photo inherited the removed index, but Title comes first in descending order.
    assert_eq!(h.get_by_role_and_label(Role::ListItem, "Title, Text Replacement").accesskit_node().is_selected(), Some(true));
}

#[test]
fn a_row_pick_commits_the_old_editor_before_the_value_sort_moves_its_target() {
    let mut h = page();
    click_header(&mut h, "Value");
    edit_title(&mut h);
    assert_eq!(order(&h), ["Title", "Photo", "Badge"]);
    h.get_by_role_and_label(Role::ListItem, "Photo, Pixel Replacement").click();
    h.run_steps(3);
    assert_eq!(order(&h), ["Photo", "Badge", "Title"]);
    assert!(has_cell(&h, "Zulu"));
    assert_eq!(h.get_by_role_and_label(Role::TextInput, "Photo").accesskit_node().value().as_deref(), Some(r"C:\images\img-a.png"));
    h.key_press(Key::ArrowDown);
    h.run_steps(3);
    h.get_by_role_and_label(Role::CheckBox, "Visible").click();
    h.run_steps(3);
    assert!(has_cell(&h, "Visible"));
    assert_eq!(h.state().state.data_sets[0].values[2].value, Cell::Flag(true));
}

fn right_click(h: &mut PageHarness, pos: egui::Pos2) {
    h.event(Event::PointerMoved(pos));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
    assert!(h.query_all_by_role(Role::Menu).next().is_none());
}

#[test]
fn secondary_click_selects_a_row_and_leaves_the_selection_alone_below_the_rows() {
    let mut h = page();
    let title = h.get_by_role_and_label(Role::ListItem, "Title, Text Replacement").rect();
    right_click(&mut h, title.center());
    assert_eq!(h.get_by_role_and_label(Role::ListItem, "Title, Text Replacement").accesskit_node().is_selected(), Some(true));
    let below = title.center() + egui::vec2(0.0, title.height());
    assert!(h.get_by_role_and_label(Role::Table, "Data Set Values").rect().contains(below));
    right_click(&mut h, below);
    assert_eq!(h.get_by_role_and_label(Role::ListItem, "Title, Text Replacement").accesskit_node().is_selected(), Some(true));
}

#[test]
fn summary_preserves_empty_and_short_values_and_understands_foreign_paths() {
    for path in ["", "photo.png", r"C:\photo.png", "/photo.png"] {
        assert_eq!(value_summary(&Cell::Text(path.into()), "pixelReplacement"), path);
    }
    assert_eq!(value_summary(&Cell::Text("/images/été/photo.png".into()), "pixelReplacement"), "/.../photo.png");
    assert_eq!(value_summary(&Cell::Text("first\rsecond".into()), "textReplacement"), "first");
    assert_eq!(value_summary(&Cell::Text("\nsecond".into()), "textReplacement"), "");
}

#[test]
fn parking_a_type_rebases_the_selected_row_across_all_its_definitions() {
    let mut h = page();
    let ctx = h.ctx.clone();
    let mut defs = h.state().state.defs.clone();
    let other = super::VarDef { name: "Other Title".into(), ..defs[0].clone() };
    defs.insert(1, other);
    h.state_mut().set_json_field(&ctx, "defs", json!(defs)).unwrap();
    h.run_steps(2);

    let dialog = h.state_mut();
    assert_eq!(dialog.table.selected, Some(2));
    dialog.set_json_field(&ctx, "layer", json!(1)).unwrap();
    dialog.set_json_field(&ctx, "textReplacement", json!(false)).unwrap();
    assert_eq!(dialog.table.selected, Some(0));
    assert_eq!(dialog.state.defs[0].name, "Badge");
    dialog.set_json_field(&ctx, "textReplacement", json!(true)).unwrap();
    assert_eq!(dialog.table.selected, Some(0));
    dialog.set_json_field(&ctx, "layer", json!(2)).unwrap();
    dialog.set_json_field(&ctx, "visibility", json!(false)).unwrap();
    assert_eq!(dialog.table.selected, None);
}

#[test]
fn flat_edits_fill_new_names_on_display_but_not_on_confirm() {
    let mut h = page();
    let ctx = h.ctx.clone();
    let dialog = h.state_mut();
    dialog.set_json_field(&ctx, "layer", json!(1)).unwrap();
    dialog.set_json_field(&ctx, "visibility", json!(true)).unwrap();
    let name = dialog.state.defs.last().unwrap().name.clone();
    let answer = dialog.confirm(&ctx).unwrap();
    assert!(answer.state.data_sets.iter().all(|set| set.values.iter().all(|v| v.variable != name)));
    h.run_steps(2);
    for set in &h.state().state.data_sets {
        assert!(set.values.iter().any(|v| v.variable == name && v.value == Cell::Flag(true)));
    }

    h.state_mut().set_json_field(&ctx, "visibilityName", json!("Shown")).unwrap();
    h.run_steps(2);
    for set in &h.state().state.data_sets {
        assert!(set.values.iter().any(|v| v.variable == name));
        assert!(set.values.iter().any(|v| v.variable == "Shown" && v.value == Cell::Flag(true)));
    }
}
