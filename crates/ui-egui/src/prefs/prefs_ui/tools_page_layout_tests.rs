//! #18997: Preferences › Tools is the reference application's page: an Options box with two columns of Title Case
//! check boxes, the Show Transformation Values dropdown below it (#18999), and PhotoCraft's own rows in a group after
//! them. Enable Gestures edits the one touch gestures setting, and Use WinTab is a check box over the tablet input.

use craft::ui::patterns::preferences::{PreferencesModel, RowKind, SettingsDocument};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_engine::prefs;
use serde_json::json;

use super::{PrefPages, TRANSFORMATION_VALUES, rules};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The left column of the Options box, top to bottom, with the reference application's labels. Use WinTab is
/// Windows only; Timing Sensitivity (a field, not a check box) follows Spring-loaded Tool Shortcuts.
fn left_column() -> Vec<&'static str> {
    let mut boxes = vec![
        "Enable Gestures",
        "Use Shift Key for Tool Switch",
        "Overscroll",
        "Enable Flick Panning",
        "Double Click Layer Mask Launches Select and Mask Workspace",
        "Vary Round Brush Hardness based on HUD vertical movement",
        "Disable brush opacity based on HUD vertical movement",
        "Arrow Keys Rotate Brush Tip",
        "Use Paintbrush Tip to Erase While Using a Stylus Eraser",
    ];
    if cfg!(target_os = "windows") {
        boxes.push("Use WinTab");
    }
    boxes.extend([
        "Snap Vector Tools and Transforms to Pixel Grid",
        "Show Reference Point when using Transform",
        "Show Tool Groups on Hover in the Toolbar",
        "Spring-loaded Tool Shortcuts",
    ]);
    boxes
}

/// The right column, top to bottom: General's three zoom settings, then Zoom Clicked Point to Center (#25918).
const RIGHT_COLUMN: [&str; 4] = ["Zoom with Scroll Wheel", "Animated Zoom", "Zoom Resizes Windows", "Zoom Clicked Point to Center"];

fn page() -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1200.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("prefs.set", json!({"values": {"interface.language": "en"}})).unwrap();
        crate::prefs_ui::open_preferences(&mut app, "tools");
        app
    });
    h.run_steps(5);
    h
}

fn label(node: &egui_kittest::Node<'_>) -> String {
    node.accesskit_node().label().unwrap_or_default().trim_end_matches(':').to_string()
}

/// `(label, rect)` of the check boxes inside `group`, top to bottom.
fn boxes_in(group: &egui_kittest::Node<'_>) -> Vec<(String, egui::Rect)> {
    let mut boxes: Vec<(String, egui::Rect)> = group.query_all_by_role(Role::CheckBox).map(|node| (label(&node), node.rect())).collect();
    boxes.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()));
    boxes
}

#[test]
fn the_options_box_holds_the_reference_rows_in_two_columns_and_the_other_rows_follow() {
    let h = page();
    let options = h.get_by_role_and_label(Role::Group, "Options");
    let boxes = boxes_in(&options);
    let right_rows: Vec<&(String, egui::Rect)> = boxes.iter().filter(|(name, _)| RIGHT_COLUMN.contains(&name.as_str())).collect();
    assert_eq!(right_rows.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), RIGHT_COLUMN, "the right column, in the reference order");
    let right = right_rows[0].1;
    let left: Vec<&(String, egui::Rect)> = boxes.iter().filter(|(name, _)| !RIGHT_COLUMN.contains(&name.as_str())).collect();
    assert_eq!(left.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), left_column(), "the left column, in the reference order");
    let first = left[0].1;
    assert!(left.iter().all(|(_, rect)| (rect.left() - first.left()).abs() < 2.0), "the left column's boxes line up: {left:?}");
    assert!(right_rows.iter().all(|(_, rect)| rect.left() > first.left() + 100.0), "the right column stands right of the others: {right_rows:?}");
    assert!((right.top() - first.top()).abs() < 4.0, "the right column starts level with the left: {right:?} vs {first:?}");
    let spring = left.iter().find(|(name, _)| name == "Spring-loaded Tool Shortcuts").map(|(_, rect)| *rect).unwrap();
    let timing = options.get_by_role_and_label(Role::SpinButton, "Timing Sensitivity").rect();
    assert!(timing.top() >= spring.bottom() && timing.left() < right.left(), "Timing Sensitivity sits under Spring-loaded Tool Shortcuts");

    let options = options.rect();
    let values = h.get_by_role_and_label(Role::ComboBox, "Show Transformation Values").rect();
    assert!(values.top() >= options.bottom(), "the dropdown is below the Options box: {values:?} vs {options:?}");
    let more = h.get_by_role_and_label(Role::Group, "More Options");
    assert!(more.rect().top() >= values.bottom(), "PhotoCraft's own rows come after the reference rows");
    let own: Vec<String> = boxes_in(&more).into_iter().map(|(name, _)| name).collect();
    for name in ["Show highlight on rollover", "Double-click closes lasso outlines", "Use tablet pressure", "Bundle Arrow-Key Nudges"] {
        assert!(own.contains(&name.to_string()), "{name} is in PhotoCraft's group: {own:?}");
    }
}

#[test]
fn the_transformation_values_menu_lists_never_a_separator_then_the_corners() {
    let ctx = egui::Context::default();
    let doc = SettingsDocument::new(PrefPages::of(&prefs::Preferences::default())).expect("the pages serialize").rules(rules(&ctx));
    let pages = PreferencesModel::pages(&doc);
    let row = pages
        .iter()
        .flat_map(|page| page.groups.iter().flat_map(|group| group.rows.iter()))
        .find(|row| row.key == TRANSFORMATION_VALUES)
        .expect("the Show Transformation Values row");
    let RowKind::Choice { value, options, .. } = &row.kind else { panic!("a dropdown") };
    assert_eq!(value.to_string(), "topRight", "Top Right by default");
    let shown: Vec<Option<String>> = options.iter().map(|option| option.value().map(|_| option.label().as_str().to_owned())).collect();
    let words = |names: &[&str]| names.iter().map(|name| Some(name.to_string())).collect::<Vec<_>>();
    assert_eq!(shown[..1], words(&["Never"]));
    assert_eq!(shown[1], None, "a separator after Never");
    assert_eq!(shown[2..], words(&["Top Left", "Top Right", "Bottom Left", "Bottom Right"]));
}

#[test]
fn the_boxes_that_show_a_setting_stored_elsewhere_edit_that_setting() {
    let mut h = page();
    let zoom = h.state().session.prefs().general.zoom_with_scroll_wheel;
    h.get_by_role_and_label(Role::CheckBox, "Zoom with Scroll Wheel").click();
    if cfg!(target_os = "windows") {
        h.get_by_role_and_label(Role::CheckBox, "Use WinTab").click();
    }
    h.get_by_role_and_label(Role::CheckBox, "Enable Gestures").click();
    h.run_steps(2);
    h.get_by_label("OK").click();
    h.run_steps(4);
    let prefs = h.state().session.prefs();
    assert!(!prefs.enhanced_controls.touch_gestures, "the touch gestures setting turned off");
    assert!(prefs.to_json()["tools"].get("enableGestures").is_none(), "no copy is stored under Tools");
    assert_ne!(prefs.general.zoom_with_scroll_wheel, zoom, "the zoom box changes the General setting");
    if cfg!(target_os = "windows") {
        assert_eq!(prefs.tools.tablet_input, prefs::TabletInput::WinTab, "on: WinTab");
    }

    crate::prefs_ui::open_preferences(h.state_mut(), "enhancedControls");
    h.run_steps(4);
    assert!(
        !h.query_all_by_role(Role::CheckBox).any(|node| label(&node).to_lowercase().contains("gesture")),
        "Enhanced Controls no longer shows a second switch for it"
    );
}
