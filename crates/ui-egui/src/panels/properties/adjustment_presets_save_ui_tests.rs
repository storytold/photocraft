//! #27438: the Presets tab's own presets and groups. The three buttons above the grid (New Preset, New Group, Delete),
//! the name dialog they open, the menus of a tile and of a group header's "…" button, and the question Delete asks.

use craft::ui::dialog::StackDialog as _;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::cmd::adjustment_presets_cmds::library;
use serde_json::json;

use crate::PhotocraftApp;

type App = Harness<'static, Box<PhotocraftApp>>;

const NEW_PRESET: &str = "Create a new preset";
const NEW_GROUP: &str = "Create a new preset group";
const DELETE: &str = "Delete";

/// The Adjustments panel on its Presets tab, with the dialogs it opens, in English; `mode` empty for no document, else
/// a new document of it.
fn app(mode: &str) -> App {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(720.0, 900.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if !ui.ctx().fonts(|fonts| fonts.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            app.frame += 1;
            crate::i18n::with_language(crate::i18n::Lang::EN, || {
                super::super::panel(app, ui);
                crate::dialogs::run(app, ui);
            });
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    if !mode.is_empty() {
        run(&mut h, "file.new", json!({"width": 16, "height": 16, "mode": mode}));
    }
    h.get_by_role_and_label(Role::Tab, "Presets").click();
    h.run_steps(4);
    h
}

fn tap(h: &mut App, key: Key) {
    h.key_press(key);
    h.run_steps(4);
}

fn run(h: &mut App, id: &str, params: serde_json::Value) -> serde_json::Value {
    let out = h.state_mut().session.execute(id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
    h.run_steps(4);
    out
}

fn click(h: &mut App, role: Role, label: &str) {
    h.get_by_role_and_label(role, label).click();
    h.run_steps(4);
}

fn enabled(h: &App, label: &str) -> bool {
    !h.get_by_role_and_label(Role::Button, label).accesskit_node().is_disabled()
}

/// The open name dialog's title and its name field's value.
fn name_dialog(h: &App) -> Option<(String, String)> {
    let dialogs = &h.state().framework.dialogs;
    let dialog = dialogs.get::<HostedParamDialog>()?;
    let name = dialog.json_fields()?["name"].as_str().unwrap_or_default().to_owned();
    let title = h.query_all_by_role(Role::Dialog).filter_map(|node| node.accesskit_node().label()).next().unwrap_or_default();
    Some((title, name))
}

fn set_name(h: &mut App, name: &str) {
    let ctx = h.state().ctx().clone();
    let app = h.state_mut();
    let id = app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).next().unwrap();
    app.framework.dialogs.set_json_field(&ctx, id, "name", json!(name)).unwrap();
    h.run_steps(2);
}

/// The names of the tiles shown, in order.
fn tiles(h: &App) -> Vec<String> {
    h.query_all_by_role(Role::ListItem).filter_map(|tile| tile.accesskit_node().label()).collect()
}

fn selected_tiles(h: &App) -> Vec<String> {
    h.query_all_by_role(Role::ListItem)
        .filter(|tile| tile.accesskit_node().is_selected() == Some(true))
        .filter_map(|tile| tile.accesskit_node().label())
        .collect()
}

/// The ids and names of the library's top-level groups.
fn top_groups(h: &App) -> Vec<(String, String)> {
    library(&h.state().session).groups.iter().map(|group| (group.id.clone(), group.name.clone())).collect()
}

#[test]
fn the_three_buttons_are_named_and_enabled_as_measured() {
    // No document: New Group works, New Preset has nothing to keep, Delete has nothing selected.
    let mut h = app("");
    // Each says what it does on hover too.
    for label in [NEW_PRESET, NEW_GROUP, DELETE] {
        let center = h.get_by_role_and_label(Role::Button, label).rect().center();
        h.hover_at(center);
        h.run_steps(45);
        assert!(h.query_by_role_and_label(Role::Tooltip, label).is_some(), "hovering {label} shows its tooltip");
    }
    assert!(!enabled(&h, NEW_PRESET), "no document");
    assert!(enabled(&h, NEW_GROUP), "New Group needs no document");
    assert!(!enabled(&h, DELETE), "nothing selected");
    click(&mut h, Role::Button, NEW_GROUP);
    assert_eq!(name_dialog(&h).map(|(_, name)| name).as_deref(), Some("Group 1"));
    tap(&mut h, Key::Enter);
    assert!(h.state().framework.dialogs.is_empty(), "Enter saves");
    assert_eq!(top_groups(&h).last().map(|(_, name)| name.as_str()), Some("Group 1"));
    assert!(enabled(&h, DELETE), "the new group is selected");

    // A document whose active layer holds pixels: nothing to keep.
    let mut h = app("rgb");
    assert!(!enabled(&h, NEW_PRESET), "the Background is active");
    run(&mut h, "layer.newAdjustmentLayer.curves", json!({}));
    assert!(enabled(&h, NEW_PRESET), "an adjustment layer is active");

    // The keyboard reaches the buttons and presses them.
    h.get_by_role_and_label(Role::Button, NEW_PRESET).focus();
    h.run_steps(2);
    tap(&mut h, Key::Enter);
    assert_eq!(name_dialog(&h).map(|(_, name)| name).as_deref(), Some("Preset 1"), "Enter on the focused button opens the dialog");
}

#[test]
fn plus_asks_for_a_name_and_save_adds_the_first_tile_selected() {
    let mut h = app("rgb");
    run(&mut h, "layer.newAdjustmentLayer.hueSaturation", json!({"saturation": -50}));
    let history = h.state().session.active().unwrap().history.past_len();
    click(&mut h, Role::Button, NEW_PRESET);
    let (title, name) = name_dialog(&h).expect("the name dialog");
    assert_eq!((title.as_str(), name.as_str()), ("New Preset", "Preset 1"));
    assert!(h.query_by_label("Only adjustment layers are included in the preset.").is_some(), "the note");
    assert!(h.query_by_role_and_label(Role::Button, "Save").is_some() && h.query_by_role_and_label(Role::Button, "Cancel").is_some());

    // Cancel keeps nothing.
    click(&mut h, Role::Button, "Cancel");
    assert_eq!(tiles(&h)[0], "Open Shadows");

    click(&mut h, Role::Button, NEW_PRESET);
    click(&mut h, Role::Button, "Save");
    assert!(h.state().framework.dialogs.is_empty());
    assert_eq!(tiles(&h)[0], "Preset 1", "first in the first group");
    assert_eq!(selected_tiles(&h), ["Preset 1"], "and selected");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), history, "no History state");
    // The next one is offered as "Preset 2".
    click(&mut h, Role::Button, NEW_PRESET);
    assert_eq!(name_dialog(&h).map(|(_, name)| name).as_deref(), Some("Preset 2"));
}

#[test]
fn the_folder_asks_for_a_group_name_and_enter_saves_it_closed_and_inside_the_selected_group() {
    let mut h = app("rgb");
    // The selected preset's group takes the new group.
    let id = run(&mut h, "adjustment.presets.newGroup", json!({"name": "Mine"}))["id"].as_str().unwrap().to_owned();
    run(&mut h, "layer.newAdjustmentLayer.curves", json!({}));
    run(&mut h, "adjustment.presets.save", json!({"name": "Inside", "group": id}));
    // A click on the header selects the group (and closes it).
    h.get_by_role_and_label(Role::Heading, "Mine").click();
    h.run_steps(4);
    assert!(!tiles(&h).contains(&"Inside".to_string()));
    click(&mut h, Role::Button, NEW_GROUP);
    let (title, name) = name_dialog(&h).unwrap();
    assert_eq!((title.as_str(), name.as_str()), ("New Group", "Group 1"));
    tap(&mut h, Key::Enter);
    let mine = library(&h.state().session).group(&id).unwrap().clone();
    assert_eq!(mine.groups.iter().map(|group| group.name.as_str()).collect::<Vec<_>>(), ["Group 1"], "inside the selected group");
    let heading = h.get_by_role_and_label(Role::Heading, "Group 1");
    assert_eq!(heading.accesskit_node().data().is_expanded(), Some(false), "a new group starts closed");
    // The header's disclosure sits further in than its parent's.
    let parent_x = h.get_by_role_and_label(Role::Button, "Mine").rect().min.x;
    assert!(h.get_by_role_and_label(Role::Button, "Group 1").rect().min.x > parent_x, "indented under its parent");
    assert!(tiles(&h).contains(&"Inside".to_string()), "the parent opened to show it");
}

#[test]
fn an_empty_name_keeps_the_dialog_open_with_a_message() {
    let mut h = app("rgb");
    click(&mut h, Role::Button, NEW_GROUP);
    let before = top_groups(&h);
    for blank in ["", "   "] {
        set_name(&mut h, blank);
        tap(&mut h, Key::Enter);
        assert!(name_dialog(&h).is_some(), "{blank:?}: the dialog stays open");
        assert!(h.query_by_label_contains("Enter a name.").is_some(), "{blank:?}: and says why");
        assert_eq!(top_groups(&h), before, "{blank:?}: nothing added");
    }
}

#[test]
fn a_tile_menu_and_the_group_button_offer_rename_and_delete() {
    let mut h = app("rgb");
    h.get_by_role_and_label(Role::ListItem, "Open Shadows").click_secondary();
    h.run_steps(4);
    assert!(h.query_by_role_and_label(Role::MenuItem, "Rename…").is_some());
    assert!(h.query_by_role_and_label(Role::MenuItem, "Delete…").is_some());
    click(&mut h, Role::MenuItem, "Rename…");
    let (title, name) = name_dialog(&h).unwrap();
    assert_eq!((title.as_str(), name.as_str()), ("Rename Preset", "Open Shadows"));
    set_name(&mut h, "Lift");
    tap(&mut h, Key::Enter);
    assert_eq!(tiles(&h)[0], "Lift");

    // The "…" at the end of a group's header: the same two, for the group; the group stays open.
    click_more(&mut h, "Color");
    assert!(h.query_by_role_and_label(Role::MenuItem, "Delete…").is_some());
    assert_eq!(h.get_by_role_and_label(Role::Heading, "Color").accesskit_node().data().is_expanded(), Some(true));
    click(&mut h, Role::MenuItem, "Rename…");
    let (title, name) = name_dialog(&h).unwrap();
    assert_eq!((title.as_str(), name.as_str()), ("Rename Group", "Color"));
    set_name(&mut h, "Colour");
    tap(&mut h, Key::Enter);
    assert!(h.query_by_role_and_label(Role::Heading, "Colour").is_some());
    // A right click on the header opens it too.
    h.get_by_role_and_label(Role::Heading, "Colour").click_secondary();
    h.run_steps(4);
    assert!(h.query_by_role_and_label(Role::MenuItem, "Rename…").is_some());
}

#[test]
fn delete_asks_first_names_the_item_and_cancel_keeps_it() {
    let mut h = app("rgb");
    h.get_by_role_and_label(Role::ListItem, "Soft Contrast").click_secondary();
    h.run_steps(4);
    click(&mut h, Role::MenuItem, "Delete…");
    let dialog = h.get_by_role_and_label(Role::Dialog, "Delete Preset");
    assert_eq!(dialog.get_by_label_contains("“Soft Contrast”").accesskit_node().label().unwrap(), "Delete the preset “Soft Contrast”?");
    click(&mut h, Role::Button, "Cancel");
    assert!(tiles(&h).contains(&"Soft Contrast".to_string()), "Cancel keeps it");

    h.get_by_role_and_label(Role::ListItem, "Soft Contrast").click_secondary();
    h.run_steps(4);
    click(&mut h, Role::MenuItem, "Delete…");
    click(&mut h, Role::Button, "OK");
    assert!(!tiles(&h).contains(&"Soft Contrast".to_string()), "OK deletes it");

    // A group, by its "…" button: the question names it and its presets.
    click_more(&mut h, "Stylized");
    click(&mut h, Role::MenuItem, "Delete…");
    let dialog = h.get_by_role_and_label(Role::Dialog, "Delete Group");
    assert_eq!(dialog.get_by_label_contains("“Stylized”").accesskit_node().label().unwrap(), "Delete the group “Stylized” and its presets?");
    click(&mut h, Role::Button, "OK");
    assert!(h.query_by_role_and_label(Role::Heading, "Stylized").is_none());
    assert!(!top_groups(&h).iter().any(|(id, _)| id == "stylized"));

    // The trash deletes the selection after the same question.
    h.get_by_role_and_label(Role::Heading, "Monochrome").click();
    h.run_steps(4);
    assert!(enabled(&h, DELETE));
    click(&mut h, Role::Button, DELETE);
    assert!(h.query_by_role_and_label(Role::Dialog, "Delete Group").is_some());
}

/// A click on the "…" at the end of a group's header.
fn click_more(h: &mut App, group: &str) {
    let rect = h.get_by_role_and_label(Role::Heading, group).rect();
    let at = egui::pos2(rect.right() - 14.0, rect.center().y);
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(4);
}

/// A question asked before the stored presets load holds an id that loading may give to another entry: answered
/// after, it deletes nothing and says to ask again.
#[test]
fn a_delete_asked_before_the_stored_presets_load_deletes_nothing_after_they_load() {
    use photocraft_engine::preset_store::{MemBackend, PresetStoreExt as _, open};
    let mem = MemBackend::default();
    let mut stored = photocraft_engine::Session::new();
    stored.attach_preset_store(open(Box::new(mem.clone())));
    let kept = stored.execute("adjustment.presets.newGroup", json!({"name": "Stored"})).unwrap()["id"].as_str().unwrap().to_owned();

    let mut h = app("rgb");
    let early = run(&mut h, "adjustment.presets.newGroup", json!({"name": "Early"}))["id"].as_str().unwrap().to_owned();
    assert_eq!(early, kept, "the same id as the stored group");
    click_more(&mut h, "Early");
    click(&mut h, Role::MenuItem, "Delete…");
    let warnings = h.state_mut().session.attach_preset_store(open(Box::new(mem.clone())));
    assert!(warnings.is_empty(), "{warnings:?}");
    h.run_steps(4);
    click(&mut h, Role::Button, "OK");
    let groups = top_groups(&h);
    assert!(groups.iter().any(|(id, name)| *id == kept && name == "Stored"), "the stored group is kept: {groups:?}");
    assert!(groups.iter().any(|(_, name)| name == "Early"), "{groups:?}");
    assert!(h.state().ui.status_error, "the answer says why nothing was deleted");
}

/// The menu Shift+F10 asks of a tile hangs by that tile, not at the corner of the grid.
#[test]
fn shift_f10_opens_a_tile_menu_by_the_tile() {
    let mut h = app("rgb");
    h.get_by_role_and_label(Role::Tab, "Presets").focus();
    h.run_steps(4);
    // Past the New Group button, into the grid, onto its first tile, then to the last: far from the grid's top left.
    for key in [Key::Tab, Key::Tab, Key::ArrowDown] {
        tap(&mut h, key);
    }
    let first_name = tiles(&h).first().cloned().unwrap();
    let first = h.get_by_role_and_label(Role::ListItem, &first_name).rect();
    tap(&mut h, Key::End);
    let last = tiles(&h).last().cloned().unwrap();
    let tile = h.get_by_role_and_label(Role::ListItem, &last).rect();
    h.key_press_modifiers(Modifiers::SHIFT, Key::F10);
    h.run_steps(4);
    let menu = h.get_by_role_and_label(Role::MenuItem, "Rename…").rect();
    assert!(tile.min.y > first.max.y + 60.0, "the tile {tile:?} is well below the first {first:?}");
    assert!(tile.expand(60.0).contains(menu.min) && !first.expand(60.0).contains(menu.min), "the menu row {menu:?} hangs by the tile {tile:?}");
}

/// A group the library no longer holds has no entry left in the closed-groups map, so an id made anew later starts open.
#[test]
fn deleting_a_group_drops_its_closed_entry() {
    use photocraft_engine::preset_store::{MemBackend, PresetStoreExt as _, open};
    let mut h = app("rgb");
    let warnings = h.state_mut().session.attach_preset_store(open(Box::new(MemBackend::default())));
    assert!(warnings.is_empty(), "{warnings:?}");
    let id = run(&mut h, "adjustment.presets.newGroup", json!({"name": "Mine"}))["id"].as_str().unwrap().to_owned();
    super::set_closed(&h.ctx, &id, true);
    h.run_steps(4);
    assert!(super::saved_value::<std::collections::BTreeMap<String, bool>>(&h.ctx, &super::CLOSED).contains_key(&id));
    run(&mut h, "adjustment.presets.delete", json!({"id": id}));
    assert!(!super::saved_value::<std::collections::BTreeMap<String, bool>>(&h.ctx, &super::CLOSED).contains_key(&id));
}

/// A group made before the stored presets load keeps its closed state under its new id, and the stored group that
/// had the old id keeps the one it had.
#[test]
fn a_group_made_before_the_load_keeps_its_closed_state_and_the_stored_one_is_not_touched() {
    use photocraft_engine::preset_store::{MemBackend, PresetStoreExt as _, open};
    use std::collections::BTreeMap;
    let mem = MemBackend::default();
    let mut stored = photocraft_engine::Session::new();
    stored.attach_preset_store(open(Box::new(mem.clone())));
    let kept = stored.execute("adjustment.presets.newGroup", json!({"name": "Stored"})).unwrap()["id"].as_str().unwrap().to_owned();

    let mut h = app("rgb");
    h.run_steps(2);
    // What the last session saved for the stored group.
    super::set_saved_value(&h.ctx, &super::CLOSED, BTreeMap::from([(kept.clone(), true)]));
    h.run_steps(2);
    let early = run(&mut h, "adjustment.presets.newGroup", json!({"name": "Early"}))["id"].as_str().unwrap().to_owned();
    assert_eq!(early, kept);
    h.run_steps(2);
    super::set_closed(&h.ctx, &early, false);
    h.run_steps(2);
    let warnings = h.state_mut().session.attach_preset_store(open(Box::new(mem.clone())));
    assert!(warnings.is_empty(), "{warnings:?}");
    h.run_steps(4);
    let now = photocraft_engine::cmd::adjustment_presets_cmds::library(&h.state().session).remapped(&early).unwrap();
    assert_ne!(now, kept);
    let closed = super::saved_value::<BTreeMap<String, bool>>(&h.ctx, &super::CLOSED);
    assert_eq!(closed.get(&now), Some(&false), "the group made before the load stays open");
    assert_eq!(closed.get(&kept), Some(&true), "the stored group keeps the state it had");
}

/// Save's refusal of the selected layers comes before the name dialog.
#[test]
fn plus_on_a_layer_save_would_refuse_says_so_and_asks_for_no_name() {
    let mut h = app("rgb");
    let id = run(&mut h, "layer.newAdjustmentLayer.brightnessContrast", json!({}))["layer"].as_u64().unwrap();
    let doc_id = h.state().session.active().unwrap().doc.id;
    let doc = std::sync::Arc::make_mut(h.state_mut().session.document_mut(doc_id).unwrap().doc_mut());
    if let photocraft_doc::LayerContent::Adjustment(photocraft_doc::Adjustment::BrightnessContrast { brightness, .. }) =
        &mut doc.layer_mut(photocraft_doc::LayerId(id)).unwrap().content
    {
        *brightness = 9999.0;
    }
    h.run_steps(4);
    click(&mut h, Role::Button, NEW_PRESET);
    assert!(name_dialog(&h).is_none(), "no name is asked");
    assert!(h.state().ui.status_error && h.state().ui.status.contains("can't be kept"), "{}", h.state().ui.status);
}
