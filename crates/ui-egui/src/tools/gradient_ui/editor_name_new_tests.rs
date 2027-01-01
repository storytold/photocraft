//! #28940: the Gradient tool's Gradient Editor shows the edited gradient's name in a Name field, "Custom" once it is
//! edited, and New saves the gradient under the typed name after the last folder, outside every folder, selected in the
//! Presets box, at once (it stays after Cancel). `gradient.presets.new {"outside": true}` does the same without the
//! GUI; calls with and without `group` behave as before. The Gradients panel and the tool's preset picker list a
//! top-level gradient after the last folder, and the gradient library keeps it. New takes Save As Preset's place.

use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::presets::PresetsExt as _;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::panels::preset_browser::PresetKey;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

fn dialog() -> craft::ui::dialog::DialogId {
    crate::gradient_ui::editor::dialog()
}

/// The whole app over a 400 x 300 white document, the Gradient tool in Classic gradient.
fn app() -> H {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut session = photocraft_engine::Session::new();
        session.prefs.edit(|prefs| {
            prefs.tools.enable_flick_panning = false;
            prefs.general.animated_zoom = false;
        });
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), session, crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
        app.ui.tool = Tool::Gradient;
        app.ui.tool_options.gradient_classic = true;
        app
    });
    h.run_steps(8);
    h
}

fn click_at(h: &mut H, at: Pos2) {
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(4);
}

fn open_editor(h: &mut H) {
    let at = h.get_by_label("Gradient picker").rect().center();
    click_at(h, at);
    assert!(h.state().framework.dialogs.get_dyn(dialog()).is_some(), "the editor is open");
}

fn name(h: &H) -> Value {
    crate::gradient_ui::editor::open_dialog(h.state()).and_then(craft::ui::dialog::StackDialog::json_fields).expect("the editor lists its fields")["name"]
        .clone()
}

fn set_field(h: &mut H, field: &str, value: Value) -> Result<(), String> {
    let ctx = h.ctx.clone();
    let set = h.state_mut().framework.dialogs.set_json_field(&ctx, dialog(), field, value);
    h.run_steps(3);
    set
}

/// Clicks the editor's New button.
fn press_new(h: &mut H) {
    let at = h.get_by_role_and_label(Role::Button, "New").rect().center();
    click_at(h, at);
}

/// The names of the gradients outside every folder, as `gradient.presets.list` answers them.
fn ungrouped(session: &mut photocraft_engine::Session) -> Vec<String> {
    let list = session.execute("gradient.presets.list", json!({})).unwrap();
    list["ungrouped"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap().to_owned()).collect()
}

fn folder_names(session: &mut photocraft_engine::Session) -> Vec<String> {
    let list = session.execute("gradient.presets.list", json!({})).unwrap();
    list["groups"].as_array().unwrap().iter().map(|g| g["name"].as_str().unwrap().to_owned()).collect()
}

fn session() -> photocraft_engine::Session {
    photocraft_engine::Session::new()
}

#[test]
fn the_name_field_shows_the_gradient_and_reads_custom_after_an_edit() {
    let mut h = app();
    open_editor(&mut h);
    assert_eq!(name(&h), "Foreground to Background", "the reset tool's gradient");
    let field = h.get_all_by_role(Role::TextInput).find(|n| n.accesskit_node().label().as_deref() == Some("Name")).expect("the editor shows a Name field");
    assert_eq!(field.accesskit_node().value().as_deref(), Some("Foreground to Background"), "the field shows the name");
    set_field(&mut h, "stops", json!([[0, "#112233"], [0.6, "#aa5500"], [1, "#336699"]])).unwrap();
    assert_eq!(name(&h), "Custom", "an edited gradient is called Custom");
}

#[test]
fn an_edit_in_the_stop_bar_or_by_the_eyedropper_reads_custom_and_undo_brings_the_name_back() {
    let mut h = app();
    open_editor(&mut h);
    let ramp = h.get_by_label("Gradient stops").rect().center();
    click_at(&mut h, ramp);
    assert_eq!(name(&h), "Custom", "a stop added in the stop bar is an edit");
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::Z);
    h.run_steps(4);
    assert_eq!(name(&h), "Foreground to Background", "the dialog's Undo brings the stops and the name back");
    let at = h.get_by_role_and_label(Role::GraphicsObject, "Color stop 1 of 2").rect().center();
    click_at(&mut h, at);
    assert_eq!(name(&h), "Foreground to Background", "selecting a stop is no edit");
    let pos = crate::canvas::testing::to_screen(h.state(), [10.5, 150.5]);
    click_at(&mut h, pos);
    assert_eq!(name(&h), "Custom", "the Eyedropper's sample is an edit");
}

#[test]
fn ok_with_an_empty_name_stores_custom() {
    let mut h = app();
    let ctx = h.ctx.clone();
    open_editor(&mut h);
    set_field(&mut h, "stops", json!([[0, "#112233"], [1, "#336699"]])).unwrap();
    set_field(&mut h, "name", json!("")).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, dialog()).unwrap();
    h.run_steps(3);
    assert_eq!(h.state().session.presets().gradient.name, "Custom", "an edited gradient with no name is called Custom");
}

#[test]
fn a_stop_edit_by_command_names_the_tool_gradient_custom() {
    let mut s = session();
    s.execute("gradient.presets.stop", json!({"action": "move", "index": 0, "location": 0.2})).unwrap();
    assert_eq!(s.presets().gradient.name, "Custom", "the moved stop makes the gradient Custom");
}

#[test]
fn ok_stores_the_name_with_the_gradient() {
    let mut h = app();
    let ctx = h.ctx.clone();
    open_editor(&mut h);
    set_field(&mut h, "stops", json!([[0, "#112233"], [1, "#336699"]])).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, dialog()).unwrap();
    h.run_steps(3);
    assert_eq!(h.state().session.presets().gradient.name, "Custom", "the tool's edited gradient is called Custom");
}

#[test]
fn new_saves_the_typed_name_after_the_last_folder_and_selects_it() {
    let mut h = app();
    open_editor(&mut h);
    let folders = h.state().session.presets().gradients.len();
    set_field(&mut h, "stops", json!([[0, "#112233"], [1, "#336699"]])).unwrap();
    set_field(&mut h, "name", json!("Spec Test")).unwrap();
    press_new(&mut h);
    assert_eq!(ungrouped(&mut h.state_mut().session), vec!["Spec Test".to_owned()], "New added the preset outside every folder");
    assert_eq!(folder_names(&mut h.state_mut().session).len(), folders, "no folder was added or changed");
    let saved = h.state().session.presets().gradients.iter().flat_map(|g| &g.items).find(|p| p.name == "Spec Test").cloned().unwrap();
    let colours: Vec<[u8; 3]> = saved
        .stops
        .iter()
        .map(|(_, colour)| match colour {
            photocraft_engine::presets::gradients::StopColor::Rgb(rgb) => rgb.map(|v| (v * 255.0).round() as u8),
            other => panic!("the edited stops are fixed colours: {other:?}"),
        })
        .collect();
    assert_eq!(colours, vec![[0x11, 0x22, 0x33], [0x33, 0x66, 0x99]], "the preset holds the edited gradient");
    let selected = crate::gradient_ui::editor::open_dialog(h.state()).unwrap().selected_presets();
    assert_eq!(selected, vec![PresetKey::Item("Spec Test".into())], "the new preset is selected in the Presets box");
    assert!(h.state().framework.dialogs.get_dyn(dialog()).is_some(), "the editor stays open");
    assert_eq!(h.state().session.presets().gradient.name, "Foreground to Background", "the tool's gradient waits for OK");
    // The box lists it after the last folder, at the top level.
    let (_, source, _) = crate::panels::preset_browser::gradient_editor_source(h.state());
    let ctx = h.ctx.clone();
    let rows = source.rows(&ctx, &craft::ui::runtime::env::Env::of_root(&ctx));
    let last = rows.last().expect("the rows");
    assert_eq!((&last.key, last.depth), (&PresetKey::Item("Spec Test".into()), 0), "the new preset is the last row, in no folder");
}

#[test]
fn a_new_preset_stays_after_cancel_and_a_taken_name_is_numbered() {
    let mut h = app();
    let ctx = h.ctx.clone();
    open_editor(&mut h);
    set_field(&mut h, "name", json!("Black, White")).unwrap();
    press_new(&mut h);
    assert_eq!(name(&h), "Black, White 2", "the Name shows the name New saved under");
    crate::dialogs::cancel(h.state_mut(), &ctx, dialog()).unwrap();
    h.run_steps(3);
    assert_eq!(ungrouped(&mut h.state_mut().session), vec!["Black, White 2".to_owned()], "the preset stays after Cancel, numbered as today");
    assert_eq!(h.state().session.presets().gradient.name, "Foreground to Background", "Cancel leaves the tool's gradient");
}

#[test]
fn the_editor_has_new_and_no_save_as_preset() {
    let mut h = app();
    open_editor(&mut h);
    assert!(h.query_by_role_and_label(Role::Button, "New").is_some(), "the editor has New");
    assert!(h.query_by_label("Save As Preset").is_none(), "Save As Preset is gone");
}

#[test]
fn the_command_adds_outside_every_folder_and_keeps_calls_with_and_without_a_group() {
    let mut s = session();
    let first = s.presets().gradients[0].name.clone();
    let reply = s.execute("gradient.presets.new", json!({"name": "Plain"})).unwrap();
    assert_eq!(reply["group"], json!(first), "without a group it goes into the first folder, as before");
    let reply = s.execute("gradient.presets.new", json!({"name": "Blue one", "group": "Blues"})).unwrap();
    assert_eq!(reply["group"], "Blues", "a named group keeps today's behaviour");
    let reply = s.execute("gradient.presets.new", json!({"name": "Top", "outside": true})).unwrap();
    assert_eq!(reply["group"], Value::Null, "outside every folder");
    let reply = s.execute("gradient.presets.new", json!({"name": "Top", "outside": true})).unwrap();
    assert_eq!(reply["name"], "Top 2", "a taken name is numbered");
    assert_eq!(ungrouped(&mut s), vec!["Top".to_owned(), "Top 2".to_owned()]);
    assert!(!folder_names(&mut s).contains(&String::new()), "no folder without a name is listed");
    // A folder added later still lists before the top-level gradients.
    s.execute("gradient.presets.edit", json!({"action": "newGroup", "name": "Later"})).unwrap();
    assert_eq!(folder_names(&mut s).last().map(String::as_str), Some("Later"));
    // Deleting the last top-level gradient leaves no empty folder behind.
    for name in ["Top", "Top 2"] {
        s.execute("gradient.presets.edit", json!({"action": "delete", "preset": name})).unwrap();
    }
    assert!(s.presets().gradients.iter().all(|g| !g.name.is_empty()), "the empty outside folder is gone");
}

#[test]
fn without_a_group_a_new_preset_goes_into_the_first_folder_even_after_every_folder_was_deleted() {
    let mut s = session();
    s.execute("gradient.presets.new", json!({"name": "Top", "outside": true})).unwrap();
    for folder in folder_names(&mut s) {
        s.execute("gradient.presets.edit", json!({"action": "deleteGroup", "group": folder})).unwrap();
    }
    let reply = s.execute("gradient.presets.new", json!({"name": "First"})).unwrap();
    assert_eq!(reply["group"], "Presets", "with no folder left, a new one takes it");
    s.execute("gradient.presets.edit", json!({"action": "deleteGroup", "group": "Presets"})).unwrap();
    s.execute("gradient.presets.edit", json!({"action": "newGroup", "name": "Later"})).unwrap();
    let reply = s.execute("gradient.presets.new", json!({"name": "Plain"})).unwrap();
    assert_eq!(reply["group"], "Later", "the first folder, not the gradients outside every folder");
    assert_eq!(ungrouped(&mut s), vec!["Top".to_owned()], "nothing joined the gradients outside every folder");
}

#[test]
fn bad_new_and_set_params_are_refused() {
    let mut s = session();
    let library = s.presets().gradients.clone();
    for params in [json!({"outside": "x"}), json!({"outside": 3}), json!({"outside": true, "group": "Blues"}), json!({"outside": true, "group": 3}), json!({"outside": [true]})] {
        assert!(s.execute("gradient.presets.new", params.clone()).is_err(), "{params} is refused");
    }
    assert_eq!(s.presets().gradients, library, "a refused call changes nothing");
    let stops = json!([[0, "#000000"], [1, "#ffffff"]]);
    for name in [json!(""), json!("   "), json!(3), json!(["a"]), json!("x".repeat(256))] {
        let params = json!({"action": "set", "stops": stops, "name": name});
        assert!(s.execute("gradient.presets.stop", params).is_err(), "name {name} is refused");
    }
    s.execute("gradient.presets.stop", json!({"action": "set", "stops": stops, "name": "Mine"})).unwrap();
    assert_eq!(s.presets().gradient.name, "Mine", "set takes the name");
    s.execute("gradient.presets.stop", json!({"action": "set", "stops": stops})).unwrap();
    assert_eq!(s.presets().gradient.name, "Mine", "without a name the gradient keeps its own");
    let long = "x".repeat(10_000);
    let reply = s.execute("gradient.presets.new", json!({"name": long, "outside": true}));
    assert!(reply.is_ok(), "a long name is taken as the command takes names today");
}

#[test]
fn the_editor_refuses_a_name_that_is_not_text() {
    let mut h = app();
    open_editor(&mut h);
    for value in [json!(3), json!(null), json!(["a"]), json!("x".repeat(300))] {
        assert!(set_field(&mut h, "name", value.clone()).is_err(), "name {value} is refused");
    }
    assert_eq!(name(&h), "Foreground to Background", "a refused name changes nothing");
}

#[test]
fn a_top_level_gradient_follows_the_last_folder_in_the_panel_and_the_picker() {
    let mut app = PhotocraftApp::new(session(), crate::Services::default());
    app.run("gradient.presets.new", json!({"name": "Spec Test", "outside": true})).unwrap();
    let (_, source, _) = crate::panels::preset_browser::gradient_editor_source(&app);
    let ctx = egui::Context::default();
    let rows = source.rows(&ctx, &craft::ui::runtime::env::Env::of_root(&ctx));
    let last = rows.last().expect("the rows");
    assert_eq!(last.key, PresetKey::Item("Spec Test".into()), "the top-level gradient is the last row");
    assert_eq!(last.depth, 0, "at the top level, in no folder");
    assert!(rows.iter().all(|row| !row.label.is_empty()), "no folder without a name");
}

#[test]
fn the_gradient_library_keeps_a_top_level_gradient() {
    let mut s = session();
    s.execute("gradient.presets.new", json!({"name": "Spec Test", "outside": true})).unwrap();
    let saved = s.presets().to_json(&s);
    let mut restored = session();
    restored.load_presets_json(saved);
    assert_eq!(ungrouped(&mut restored), vec!["Spec Test".to_owned()], "the saved library holds the top-level gradient");
}

#[test]
fn a_colour_that_follows_the_foreground_or_an_empty_name_is_no_edit_to_name() {
    let mut h = app();
    let ctx = h.ctx.clone();
    open_editor(&mut h);
    h.state_mut().session.tools.foreground = [1.0, 0.0, 0.0, 1.0];
    h.run_steps(4);
    assert_eq!(name(&h), "Foreground to Background", "a live stop following the foreground is not an edit");
    set_field(&mut h, "name", json!("")).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, dialog()).unwrap();
    h.run_steps(3);
    assert_eq!(h.state().session.presets().gradient.name, "Foreground to Background", "OK with nothing edited keeps the tool's name");
}
