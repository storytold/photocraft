//! #28939: the Gradient tool's Gradient Editor shows the Gradients panel's presets in a Presets box, folders in the
//! library's order, all closed and nothing selected at opening. A click on a preset loads its name and stops into the
//! dialog, a right-click only selects it. The gear menu and the preset's and folder's right-click menus hold the
//! measured entries; Export Selected Gradients… is greyed while nothing is selected; Delete Gradient… asks first.

use egui::accesskit::{Role, Toggled};
use egui::{Event, Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::presets::PresetsExt as _;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const GEAR: &str = "Gradient Options";
const FOLDERS: [&str; 12] = ["Basics", "Blues", "Purples", "Pinks", "Reds", "Oranges", "Greens", "Grays", "Cloud", "Iridescent", "Pastels", "Neutrals"];
const PRESET_MENU: [&str; 7] = [
    "Append Default Gradients…",
    "Import Gradients…",
    "Export Selected Gradients…",
    "Rename Gradient…",
    "Delete Gradient…",
    "New Gradient Preset…",
    "New Gradient Group…",
];
const FOLDER_MENU: [&str; 7] = [
    "Append Default Gradients…",
    "Import Gradients…",
    "Export Selected Gradients…",
    "Rename Group…",
    "Delete Group…",
    "New Gradient Preset…",
    "New Gradient Group…",
];
const GEAR_MENU: [&str; 8] = [
    "Text Only",
    "Small Thumbnail",
    "Large Thumbnail",
    "Small List",
    "Large List",
    "Append Default Gradients…",
    "Import Gradients…",
    "Export Selected Gradients…",
];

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

fn click_with(h: &mut H, at: Pos2, button: PointerButton) {
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(4);
}

fn click_at(h: &mut H, at: Pos2) {
    click_with(h, at, PointerButton::Primary);
}

/// Opens the Gradient Editor from the options bar's gradient preview.
fn open_editor(h: &mut H) {
    let at = h.get_by_label("Gradient picker").rect().center();
    click_at(h, at);
    assert!(h.state().framework.dialogs.get_dyn(dialog()).is_some(), "the editor is open");
}

fn window(h: &H) -> Rect {
    h.get_by_role_and_label(Role::Dialog, "Gradient Editor").rect()
}

/// The rects of the nodes labelled `label` inside the editor's window.
fn in_editor(h: &H, label: &str) -> Vec<Rect> {
    let window = window(h);
    h.query_all_by_label(label).map(|node| node.rect()).filter(|rect| window.contains_rect(*rect)).collect()
}

/// The centre of `label`'s row or tile in the editor.
fn row_at(h: &H, label: &str) -> Pos2 {
    in_editor(h, label).first().unwrap_or_else(|| panic!("the editor shows {label:?}")).center()
}

/// Opens the folder `folder` of the Presets box with a click on its header.
fn open_folder(h: &mut H, folder: &str) {
    let at = row_at(h, folder);
    click_at(h, at);
}

/// The open menu's row labelled `label`.
fn menu_row<'a>(h: &'a H, label: &'a str) -> egui_kittest::Node<'a> {
    h.query_all_by_label(label)
        .find(|node| matches!(node.accesskit_node().role(), Role::MenuItem | Role::MenuItemRadio | Role::MenuItemCheckBox))
        .unwrap_or_else(|| panic!("the open menu has no row labelled {label:?}"))
}

fn menu_enabled(h: &H, label: &str) -> bool {
    !menu_row(h, label).accesskit_node().is_disabled()
}

/// The labels of the open menu's rows among `labels`, top to bottom.
fn menu_order(h: &H, labels: &[&str]) -> Vec<String> {
    let mut rows: Vec<(f32, String)> = labels
        .iter()
        .filter_map(|label| {
            h.query_all_by_label(label)
                .find(|node| matches!(node.accesskit_node().role(), Role::MenuItem | Role::MenuItemRadio | Role::MenuItemCheckBox))
                .map(|node| (node.rect().top(), (*label).to_owned()))
        })
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, label)| label).collect()
}

fn close_menu(h: &mut H) {
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
}

fn open_gear(h: &mut H) {
    let at = in_editor(h, GEAR).first().expect("the Presets box has a gear").center();
    click_at(h, at);
}

fn fields(h: &H) -> serde_json::Value {
    crate::gradient_ui::editor::open_dialog(h.state()).and_then(craft::ui::dialog::StackDialog::json_fields).expect("the editor lists its fields")
}

fn editor_stops(h: &H) -> craft::color_ui::gradient::GradientStops {
    crate::gradient_ui::editor::open_dialog(h.state()).expect("the editor is open").current().stops.clone()
}

fn preset_stops(h: &H, name: &str) -> craft::color_ui::gradient::GradientStops {
    let app = h.state();
    let preset = app.session.presets().gradients.iter().flat_map(|g| &g.items).find(|p| p.name == name).cloned().expect("the preset exists");
    crate::gradient_ui::stops::of_preset(&preset, app.session.tools.foreground, app.session.tools.background)
}

fn selected(h: &H) -> Vec<crate::panels::preset_browser::PresetKey> {
    crate::gradient_ui::editor::open_dialog(h.state()).map_or_else(Vec::new, |d| d.selected_presets())
}

/// The open question's id: the one `StandardPrompt` the app shows at a time.
fn prompt(h: &H) -> craft::ui::dialog::DialogId {
    use craft::ui::dialog::StackDialog as _;
    h.state().framework.dialogs.get::<craft::ui::dialog::StandardPrompt>().map(|p| p.id()).expect("a question is open")
}

fn has_preset(h: &H, name: &str) -> bool {
    h.state().session.presets().gradients.iter().flat_map(|g| &g.items).any(|p| p.name == name)
}

#[test]
fn the_presets_box_lists_the_folders_in_order_all_closed_with_nothing_selected() {
    let mut h = app();
    open_editor(&mut h);
    // The library's folders in its order, each one a closed folder at the top level.
    let (_, source, _) = crate::panels::preset_browser::gradient_editor_source(h.state());
    let ctx = h.ctx.clone();
    let rows = source.rows(&ctx, &craft::ui::runtime::env::Env::of_root(&ctx));
    let folders: Vec<&str> = rows.iter().filter(|row| row.depth == 0).map(|row| row.label.as_str()).collect();
    assert_eq!(folders, FOLDERS.to_vec(), "the folders in the library's order");
    // The box shows them top to bottom, as far as it has room before it scrolls.
    let tops: Vec<f32> = FOLDERS.iter().map_while(|folder| in_editor(&h, folder).first().map(|rect| rect.top())).collect();
    assert!(tops.len() >= 4, "the box shows the first folders: {tops:?}");
    assert!(tops.windows(2).all(|pair| pair[0] < pair[1]), "one under another, in order: {tops:?}");
    for preset in ["Foreground to Background", "Black, White", "Foreground to Transparent"] {
        assert!(in_editor(&h, preset).is_empty(), "{preset} stays hidden in its closed folder");
    }
    assert!(selected(&h).is_empty(), "nothing is selected at opening");
}

#[test]
fn a_click_loads_a_preset_and_a_right_click_only_selects_one() {
    let mut h = app();
    open_editor(&mut h);
    assert_eq!(fields(&h)["name"], "Foreground to Background");
    open_folder(&mut h, "Basics");
    let at = row_at(&h, "Black, White");
    click_at(&mut h, at);
    assert_eq!(editor_stops(&h), preset_stops(&h, "Black, White"), "the click loaded the preset's stops");
    assert_eq!(fields(&h)["name"], "Black, White", "the click loaded the preset's name");

    let loaded = editor_stops(&h);
    let at = row_at(&h, "Foreground to Transparent");
    click_with(&mut h, at, PointerButton::Secondary);
    close_menu(&mut h);
    assert_eq!(editor_stops(&h), loaded, "a right-click loads nothing");
    assert_eq!(fields(&h)["name"], "Black, White", "the name stays");
    assert_eq!(selected(&h), vec![crate::panels::preset_browser::PresetKey::Item("Foreground to Transparent".into())], "the right-click selected the preset");
}

#[test]
fn a_loaded_preset_reaches_the_tool_only_with_ok() {
    let mut h = app();
    let ctx = h.ctx.clone();
    open_editor(&mut h);
    open_folder(&mut h, "Basics");
    let at = row_at(&h, "Black, White");
    click_at(&mut h, at);
    assert_eq!(h.state().session.presets().gradient.name, "Foreground to Background", "the tool keeps its gradient while the editor is open");
    crate::dialogs::confirm(h.state_mut(), &ctx, dialog()).unwrap();
    h.run_steps(3);
    let tool = h.state().session.presets().gradient.clone();
    assert_eq!(tool.name, "Black, White", "OK stores the loaded preset's name");
    let expected = &h.state().session.presets().gradients.iter().flat_map(|g| &g.items).find(|p| p.name == "Black, White").unwrap().stops;
    assert_eq!(&tool.stops, expected, "OK stores the loaded preset's stops");
}

#[test]
fn the_gear_and_both_row_menus_hold_the_measured_entries_in_order() {
    let mut h = app();
    open_editor(&mut h);
    open_gear(&mut h);
    assert_eq!(menu_order(&h, &GEAR_MENU), GEAR_MENU.to_vec(), "the gear menu's entries in order");
    assert_eq!(menu_row(&h, "Small Thumbnail").accesskit_node().toggled(), Some(Toggled::True), "Small Thumbnail is checked");
    for old in ["New Gradient Preset…", "Rename Gradient…", "Delete Gradient…"] {
        assert!(h.query_all_by_label(old).all(|n| !matches!(n.accesskit_node().role(), Role::MenuItem)), "{old} is not in the editor's gear menu");
    }
    close_menu(&mut h);

    let at = row_at(&h, "Blues");
    click_with(&mut h, at, PointerButton::Secondary);
    assert_eq!(menu_order(&h, &FOLDER_MENU), FOLDER_MENU.to_vec(), "a folder's menu");
    close_menu(&mut h);
    assert_eq!(selected(&h), vec![crate::panels::preset_browser::PresetKey::Group("Blues".into())], "the right-click selected the folder");

    open_folder(&mut h, "Basics");
    let at = row_at(&h, "Black, White");
    click_with(&mut h, at, PointerButton::Secondary);
    assert_eq!(menu_order(&h, &PRESET_MENU), PRESET_MENU.to_vec(), "a preset's menu");
    close_menu(&mut h);
}

#[test]
fn append_from_the_editor_asks_over_it_and_appends_the_default_gradients() {
    let mut h = app();
    let ctx = h.ctx.clone();
    let groups = h.state().session.presets().gradients.len();
    open_editor(&mut h);
    open_gear(&mut h);
    menu_row(&h, "Append Default Gradients…").click();
    h.run_steps(4);
    assert!(crate::dialogs::alerts::prompt_open(h.state()), "Append asks first");
    let top = prompt(&h);
    assert_eq!(h.state().framework.dialogs.stack().parent(top), Some(dialog()), "the question opens over the editor");
    crate::dialogs::confirm(h.state_mut(), &ctx, top).unwrap();
    h.run_steps(4);
    assert_eq!(h.state().session.presets().gradients.len(), groups * 2, "OK appended the default folders");
    assert!(h.state().framework.dialogs.get_dyn(dialog()).is_some(), "the editor stays open");
}

#[test]
fn export_selected_gradients_is_greyed_until_a_preset_is_selected() {
    let mut h = app();
    open_editor(&mut h);
    open_gear(&mut h);
    assert!(!menu_enabled(&h, "Export Selected Gradients…"), "greyed with nothing selected");
    close_menu(&mut h);
    open_folder(&mut h, "Basics");
    let at = row_at(&h, "Black, White");
    click_with(&mut h, at, PointerButton::Secondary);
    close_menu(&mut h);
    open_gear(&mut h);
    assert!(menu_enabled(&h, "Export Selected Gradients…"), "a selected preset can be exported");
}

#[test]
fn deleting_from_the_editor_asks_first_names_the_preset_and_cancel_keeps_it() {
    let mut h = app();
    let ctx = h.ctx.clone();
    open_editor(&mut h);
    open_folder(&mut h, "Basics");
    for ok in [false, true] {
        let at = row_at(&h, "Black, White");
        click_with(&mut h, at, PointerButton::Secondary);
        menu_row(&h, "Delete Gradient…").click();
        h.run_steps(4);
        assert!(crate::dialogs::alerts::prompt_open(h.state()), "Delete Gradient… asks first");
        assert!(h.query_by_label("Delete the gradient “Black, White”?").is_some(), "the question names the preset");
        let titled = h.query_all_by(|n| matches!(n.role(), Role::Dialog | Role::AlertDialog) && n.label().as_deref() == Some("Gradient Editor")).count();
        assert_eq!(titled, 2, "the question is a window titled Gradient Editor, as the editor is");
        assert!(has_preset(&h, "Black, White"), "nothing is deleted before the answer");
        let top = prompt(&h);
        assert_eq!(h.state().framework.dialogs.stack().parent(top), Some(dialog()), "the question opens over the editor");
        if ok {
            crate::dialogs::confirm(h.state_mut(), &ctx, top).unwrap();
        } else {
            crate::dialogs::cancel(h.state_mut(), &ctx, top).unwrap();
        }
        h.run_steps(4);
        assert_eq!(has_preset(&h, "Black, White"), !ok, "OK deletes the preset, Cancel keeps it");
        assert!(h.state().framework.dialogs.get_dyn(dialog()).is_some(), "the editor stays open");
    }
}

#[test]
fn renaming_the_selected_preset_keeps_it_selected() {
    let mut h = app();
    open_editor(&mut h);
    open_folder(&mut h, "Basics");
    let at = row_at(&h, "Black, White");
    click_with(&mut h, at, PointerButton::Secondary);
    menu_row(&h, "Rename Gradient…").click();
    h.run_steps(4);
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.event(Event::Text("Ink Wash".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(6);
    assert!(has_preset(&h, "Ink Wash"), "the rename reached the library");
    assert_eq!(selected(&h), vec![crate::panels::preset_browser::PresetKey::Item("Ink Wash".into())], "the renamed preset stays selected");
}

#[test]
fn ok_on_a_loaded_preset_selects_it_with_its_own_midpoints() {
    let mut h = app();
    let ctx = h.ctx.clone();
    // The tool's gradient has off-centre midpoints and the same stop locations as the preset.
    h.state_mut().session.presets_mut().gradient.color_midpoints = vec![0.2];
    open_editor(&mut h);
    open_folder(&mut h, "Basics");
    let at = row_at(&h, "Black, White");
    click_at(&mut h, at);
    crate::dialogs::confirm(h.state_mut(), &ctx, dialog()).unwrap();
    h.run_steps(3);
    let library = h.state().session.presets().gradients.iter().flat_map(|g| g.all_items()).find(|p| p.name == "Black, White").unwrap().clone();
    assert_eq!(h.state().session.presets().gradient.color_midpoints, library.color_midpoints, "the preset's midpoints, not the old gradient's");
    assert_eq!(h.state().session.presets().gradient.name, "Black, White");
}

#[test]
fn undo_after_a_load_brings_back_the_opened_gradient_and_its_name() {
    let mut h = app();
    open_editor(&mut h);
    open_folder(&mut h, "Basics");
    let at = row_at(&h, "Black, White");
    click_at(&mut h, at);
    assert_eq!(fields(&h)["name"], "Black, White");
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::Z);
    h.run_steps(4);
    assert_eq!(fields(&h)["name"], "Foreground to Background", "the opened stops come back with their own name");
}

#[test]
fn a_ctrl_click_that_deselects_a_loaded_preset_loads_nothing() {
    let mut h = app();
    open_editor(&mut h);
    open_folder(&mut h, "Basics");
    let at = row_at(&h, "Black, White");
    click_at(&mut h, at);
    let at = row_at(&h, "Foreground to Transparent");
    click_at(&mut h, at);
    assert_eq!(fields(&h)["name"], "Foreground to Transparent");
    // An edit of the loaded gradient, then a Ctrl-click that takes its row out of the selection: a reload would undo
    // the edit, so the edit staying shows the click loaded nothing.
    let ramp = h.get_by_label("Gradient stops").rect().center();
    click_at(&mut h, ramp);
    let shown = editor_stops(&h);
    assert_eq!(fields(&h)["name"], "Custom", "the stop bar click is an edit");
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::COMMAND });
        h.run_steps(1);
    }
    h.run_steps(4);
    assert!(selected(&h).is_empty(), "the row left the selection: {:?}", selected(&h));
    assert_eq!(editor_stops(&h), shown, "the edit stays");
    assert_eq!(fields(&h)["name"], "Custom");
}
