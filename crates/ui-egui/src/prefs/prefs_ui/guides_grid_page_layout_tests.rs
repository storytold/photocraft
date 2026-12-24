//! The Guides, Grid & Slices page: its Guides, Grid and Slices groups, the named colour lists of its colour rows and
//! the guide and grid style lists.
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_engine::prefs::{GuideLineStyle, LineStyle, SavedPrefsExt as _};
use serde_json::{Value, json};

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const NAMED: [&str; 9] = ["Light Blue", "Light Red", "Green", "Medium Blue", "Yellow", "Magenta", "Cyan", "Light Gray", "Black"];

/// The page open in a window, over settings with `stored` (dotted keys) set.
fn page(stored: Value) -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1200.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        let mut values = json!({"interface.language": "en"});
        values.as_object_mut().unwrap().extend(stored.as_object().cloned().unwrap_or_default());
        app.run("prefs.set", json!({ "values": values })).unwrap();
        crate::prefs_ui::open_preferences(&mut app, "guidesGridAndSlices");
        app
    });
    h.run_steps(5);
    h
}

fn group<'a>(h: &'a H, title: &'a str) -> egui_kittest::Node<'a> {
    h.get_by_role_and_label(Role::Group, title)
}

/// The labels of the entries `combo` lists, in order; the list is closed again after.
fn listed(h: &mut H, combo: &str) -> Vec<String> {
    h.get_by_role_and_label(Role::ComboBox, combo).click();
    h.run_steps(3);
    let labels = h.query_all_by_role(Role::ListBoxOption).filter_map(|n| n.accesskit_node().label()).collect();
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    labels
}

fn pick(h: &mut H, combo: &str, entry: &str) {
    h.get_by_role_and_label(Role::ComboBox, combo).click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, entry).click();
    h.run_steps(3);
}

fn shown(h: &H, combo: &str) -> Option<String> {
    h.get_by_role_and_label(Role::ComboBox, combo).accesskit_node().value()
}

fn ok(h: &mut H) {
    h.get_by_label("OK").click();
    h.run_steps(5);
    assert!(!crate::prefs_ui::window_open(h.state()), "Preferences closed");
}

#[test]
fn guides_grid_and_slices_groups_hold_their_rows_in_order() {
    let h = page(json!({}));
    let (guides, grid, slices) = (group(&h, "Guides"), group(&h, "Grid"), group(&h, "Slices"));
    assert!(guides.rect().bottom() <= grid.rect().top() && grid.rect().bottom() <= slices.rect().top());
    for combo in ["Canvas guide color", "Artboard guide color", "Smart guide color"] {
        guides.get_by_role_and_label(Role::ComboBox, combo);
    }
    grid.get_by_role_and_label(Role::ComboBox, "Grid color");
    for label in ["Gridline Every", "Subdivisions"] {
        assert!(grid.query_all_by_role(Role::SpinButton).any(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with(label))), "{label} in Grid");
    }
    slices.get_by_role_and_label(Role::ComboBox, "Slice line color");
    slices.get_by_role_and_label(Role::CheckBox, "Show Slice Numbers");
}

#[test]
fn colour_rows_list_custom_then_the_named_colours_and_show_what_is_stored() {
    let mut h = page(json!({"guidesGridAndSlices.gridColor": "#FF4AFF", "guidesGridAndSlices.smartGuideColor": "#4affff"}));
    let mut with_custom = vec!["Custom…".to_string()];
    with_custom.extend(NAMED.map(String::from));
    for combo in ["Canvas guide color", "Smart guide color", "Grid color"] {
        assert_eq!(listed(&mut h, combo), with_custom, "{combo}");
    }
    assert_eq!(shown(&h, "Grid color").as_deref(), Some("Magenta"), "a stored preset reads as its name");

    assert_eq!(shown(&h, "Smart guide color").as_deref(), Some("Cyan"));
    pick(&mut h, "Canvas guide color", "Green");
    assert_eq!(shown(&h, "Canvas guide color").as_deref(), Some("Green"));
    h.get_by_label("Choose smart guide color").click();
    h.run_steps(3);
    let picker = h.state().top_dialog().expect("the smart guide colour picker");
    crate::color_picker_ui::testing::set_color(h.state_mut(), picker, "#123456");
    h.key_press(egui::Key::Enter);
    h.run_steps(5);
    assert_eq!(shown(&h, "Smart guide color").as_deref(), Some("Custom…"), "a picked colour reads as Custom…");
    ok(&mut h);
    let saved = &h.state().session.prefs().guides_grid_and_slices;
    assert_eq!(saved.guide_color, "#4aff4a");
    assert_eq!(saved.smart_guide_color, "#123456");
}

#[test]
fn slice_colour_lists_the_named_colours_only_and_keeps_another_stored_colour() {
    let mut h = page(json!({"guidesGridAndSlices.sliceColor": "#123abc"}));
    assert_eq!(listed(&mut h, "Slice line color"), NAMED.map(String::from));
    assert_eq!(shown(&h, "Slice line color").as_deref(), Some("#123abc"));
    assert!(group(&h, "Slices").query_all_by_role(Role::ColorWell).next().is_none(), "Slices has no swatch");
    assert!(group(&h, "Grid").query_all_by_role(Role::ColorWell).next().is_some(), "the grid colour has its swatch");
    h.get_by_role_and_label(Role::CheckBox, "Show Slice Numbers").click();
    h.run_steps(3);
    ok(&mut h);
    let saved = &h.state().session.prefs().guides_grid_and_slices;
    assert_eq!(saved.slice_color, "#123abc");
    assert!(!saved.show_slice_numbers);

    let mut h = page(json!({}));
    pick(&mut h, "Slice line color", "Yellow");
    ok(&mut h);
    assert_eq!(h.state().session.prefs().guides_grid_and_slices.slice_color, "#ffff4a");
}

#[test]
fn guides_offer_lines_and_dashed_lines_and_the_grid_also_dots() {
    let mut h = page(json!({}));
    assert_eq!(listed(&mut h, "Canvas guide style"), ["Lines", "Dashed Lines"]);
    assert_eq!(listed(&mut h, "Grid style"), ["Lines", "Dashed Lines", "Dots"]);
    // Smart Guides has a colour and a swatch but no style on its row.
    let smart = h.get_by_role_and_label(Role::ComboBox, "Smart guide color").rect();
    let on_row = h.query_all_by_role(Role::ComboBox).filter(|n| (n.rect().center().y - smart.center().y).abs() < smart.height() / 2.0).count();
    assert_eq!(on_row, 1, "only the colour select on the Smart Guides row");
    pick(&mut h, "Canvas guide style", "Dashed Lines");
    pick(&mut h, "Grid style", "Dots");
    ok(&mut h);
    let saved = &h.state().session.prefs().guides_grid_and_slices;
    assert_eq!(saved.guide_style, GuideLineStyle::Dashed);
    assert_eq!(saved.grid_style, LineStyle::Dots);
}

#[test]
fn a_saved_dotted_guide_style_loads_as_lines_and_hex_colours_still_set() {
    let mut session = photocraft_engine::Session::new();
    let saved = json!({"guidesGridAndSlices": {"guideStyle": "dots", "gridStyle": "dots", "gridColor": "#010203"}});
    assert!(session.load_prefs_json(&saved.to_string()).unwrap().is_empty(), "nothing in the file is invalid");
    let get = |session: &mut photocraft_engine::Session, key: &str| session.execute("prefs.get", json!({ "path": key })).unwrap();
    assert_eq!(get(&mut session, "guidesGridAndSlices.guideStyle"), "lines");
    assert_eq!(get(&mut session, "guidesGridAndSlices.gridStyle"), "dots");
    assert_eq!(get(&mut session, "guidesGridAndSlices.gridColor"), "#010203");

    let dashed = json!({"guidesGridAndSlices": {"guideStyle": "dashedLines"}});
    assert!(session.load_prefs_json(&dashed.to_string()).unwrap().is_empty());
    assert_eq!(get(&mut session, "guidesGridAndSlices.guideStyle"), "dashedLines");

    let set = |session: &mut photocraft_engine::Session, key: &str, value: &str| session.execute("prefs.set", json!({ "path": key, "value": value }));
    assert!(set(&mut session, "guidesGridAndSlices.guideStyle", "dots").is_err(), "guides have no dots");
    assert!(set(&mut session, "guidesGridAndSlices.gridStyle", "lines").is_ok());
    for key in ["guideColor", "smartGuideColor", "gridColor", "sliceColor"] {
        let key = format!("guidesGridAndSlices.{key}");
        set(&mut session, &key, "#a1b2c3").unwrap();
        assert_eq!(get(&mut session, &key), "#a1b2c3");
    }
}
