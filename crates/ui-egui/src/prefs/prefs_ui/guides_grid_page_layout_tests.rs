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
    // #19807: the artboard rows follow the canvas guides' row, above the smart guides'.
    let rows = ["Canvas guide color", "Artboard guide color", "Show Inactive Artboard Guides", "Inactive artboard guide color", "Smart guide color"];
    let tops = rows.map(|label| guides.query_all_by_label(label).next().unwrap_or_else(|| panic!("{label}")).rect().top());
    assert!(tops.is_sorted_by(|a, b| a < b), "top to bottom {rows:?}: {tops:?}");
}

/// Every colour row is drawn by one function, so one row with Custom… and the one without it stand for all.
#[test]
fn the_rows_list_their_colours_and_styles_and_ok_saves_the_picks() {
    let mut h = page(json!({
        "guidesGridAndSlices.gridColor": "#FF4AFF", "guidesGridAndSlices.smartGuideColor": "#4affff", "guidesGridAndSlices.sliceColor": "#123abc",
    }));
    let mut with_custom = vec!["Custom…".to_string()];
    with_custom.extend(NAMED.map(String::from));
    assert_eq!(listed(&mut h, "Grid color"), with_custom);
    assert_eq!(listed(&mut h, "Slice line color"), NAMED.map(String::from));
    assert_eq!(listed(&mut h, "Canvas guide style"), ["Lines", "Dashed Lines"]);
    assert_eq!(listed(&mut h, "Grid style"), ["Lines", "Dashed Lines", "Dots"]);
    assert_eq!(shown(&h, "Grid color").as_deref(), Some("Magenta"), "a stored preset reads as its name");
    assert_eq!(shown(&h, "Smart guide color").as_deref(), Some("Cyan"));
    assert_eq!(shown(&h, "Slice line color").as_deref(), Some("#123abc"), "a colour the list lacks reads as it is stored");
    assert!(group(&h, "Slices").query_all_by_role(Role::ColorWell).next().is_none(), "Slices has no swatch");
    assert!(group(&h, "Grid").query_all_by_role(Role::ColorWell).next().is_some(), "the grid colour has its swatch");
    // Smart Guides has a colour and a swatch but no style on its row.
    let smart = h.get_by_role_and_label(Role::ComboBox, "Smart guide color").rect();
    let on_row = h.query_all_by_role(Role::ComboBox).filter(|n| (n.rect().center().y - smart.center().y).abs() < smart.height() / 2.0).count();
    assert_eq!(on_row, 1, "only the colour select on the Smart Guides row");

    pick(&mut h, "Canvas guide color", "Green");
    assert_eq!(shown(&h, "Canvas guide color").as_deref(), Some("Green"));
    // The artboard rows edit their own settings, not the canvas guides'.
    pick(&mut h, "Artboard guide color", "Yellow");
    pick(&mut h, "Artboard guide style", "Dashed Lines");
    assert_eq!(shown(&h, "Canvas guide style").as_deref(), Some("Lines"));
    pick(&mut h, "Canvas guide style", "Dashed Lines");
    pick(&mut h, "Grid style", "Dots");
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
    assert_eq!(saved.artboard_guide_color, "#ffff4a");
    assert_eq!(saved.artboard_guide_style, GuideLineStyle::Dashed);
    assert_eq!(saved.smart_guide_color, "#123456");
    assert_eq!(saved.slice_color, "#123abc", "a colour the list lacks is kept");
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
