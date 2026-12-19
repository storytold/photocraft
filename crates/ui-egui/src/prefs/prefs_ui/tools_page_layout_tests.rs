//! #18997: Preferences › Tools is the reference application's page: an Options box with two columns of Title Case
//! check boxes, the Show Transformation Values dropdown below it (#18999), and PhotoCraft's own rows in a group after
//! them. Enable Gestures edits the one touch gestures setting, and Use WinTab is a check box over the tablet input.

use craft::host::target::Os;
use craft::ui::patterns::preferences::{PreferencesModel, RowKind, SettingsDocument};
use egui::accesskit::{Role, Toggled};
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
    boxes.extend(["Snap Vector Tools and Transforms to Pixel Grid", "Show Reference Point when using Transform", "Spring-loaded Tool Shortcuts"]);
    boxes
}

const RIGHT_COLUMN: &str = "Zoom Clicked Point to Center";

fn page() -> H {
    page_on(None)
}

fn page_on(os: Option<Os>) -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1200.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        if let Some(os) = os {
            craft::ui::testing::windows::set_os(app.ctx(), os);
        }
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
fn the_options_box_holds_the_reference_rows_in_two_columns() {
    let h = page();
    let options = h.get_by_role_and_label(Role::Group, "Options");
    let boxes = boxes_in(&options);
    let right = boxes.iter().find(|(name, _)| name == RIGHT_COLUMN).map(|(_, rect)| *rect).expect("Zoom Clicked Point to Center is in the box");
    let left: Vec<&(String, egui::Rect)> = boxes.iter().filter(|(name, _)| name != RIGHT_COLUMN).collect();
    assert_eq!(left.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), left_column(), "the left column, in the reference order");
    let first = left[0].1;
    assert!(left.iter().all(|(_, rect)| (rect.left() - first.left()).abs() < 2.0), "the left column's boxes line up: {left:?}");
    assert!(right.left() > first.left() + 100.0, "Zoom Clicked Point to Center stands in a column right of the others");
    assert!((right.top() - first.top()).abs() < 4.0, "the right column starts level with the left: {right:?} vs {first:?}");
    for absent in ["Zoom with Scroll Wheel", "Animated Zoom", "Zoom Resizes Windows"] {
        assert!(!boxes.iter().any(|(name, _)| name == absent), "{absent} stays on General until it moves here");
    }
    let spring = left.iter().find(|(name, _)| name == "Spring-loaded Tool Shortcuts").map(|(_, rect)| *rect).unwrap();
    let timing = options.get_by_role_and_label(Role::SpinButton, "Timing Sensitivity").rect();
    assert!(timing.top() >= spring.bottom() && timing.left() < right.left(), "Timing Sensitivity sits under Spring-loaded Tool Shortcuts");
}

#[test]
fn show_transformation_values_stands_below_the_box_and_photocraft_rows_follow() {
    let h = page();
    let options = h.get_by_role_and_label(Role::Group, "Options").rect();
    let values = h.get_by_role_and_label(Role::ComboBox, "Show Transformation Values").rect();
    assert!(values.top() >= options.bottom(), "the dropdown is below the Options box: {values:?} vs {options:?}");
    let more = h.get_by_role_and_label(Role::Group, "More Options");
    assert!(more.rect().top() >= values.bottom(), "PhotoCraft's own rows come after the reference rows");
    let own: Vec<String> = boxes_in(&more).into_iter().map(|(name, _)| name).collect();
    for name in ["Show highlight on rollover", "Use tablet pressure", "Bundle Arrow-Key Nudges"] {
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
fn enable_gestures_edits_the_one_touch_gestures_setting() {
    let mut h = page();
    h.get_by_role_and_label(Role::CheckBox, "Enable Gestures").click();
    h.run_steps(2);
    h.get_by_label("OK").click();
    h.run_steps(4);
    let prefs = h.state().session.prefs();
    assert!(!prefs.enhanced_controls.touch_gestures, "the touch gestures setting turned off");
    assert!(prefs.to_json()["tools"].get("enableGestures").is_none(), "no copy is stored under Tools");

    crate::prefs_ui::open_preferences(h.state_mut(), "enhancedControls");
    h.run_steps(4);
    assert!(
        !h.query_all_by_role(Role::CheckBox).any(|node| label(&node).to_lowercase().contains("gesture")),
        "Enhanced Controls no longer shows a second switch for it"
    );
}

#[test]
fn ctrl_alt_drag_resize_checkbox_is_keyboard_accessible_and_applies_on_ok() {
    const LABEL: &str = "Resize brush with Ctrl+Alt+left-drag";
    let mut h = page_on(Some(Os::Linux));
    let more = h.get_by_role_and_label(Role::Group, "More Options");
    assert_eq!(more.get_by_role_and_label(Role::CheckBox, LABEL).accesskit_node().toggled(), Some(Toggled::False));
    h.get_by_role_and_label(Role::CheckBox, LABEL).scroll_to_me();
    h.run_steps(3);
    h.get_by_role_and_label(Role::CheckBox, LABEL).focus();
    h.run_steps(2);
    assert!(h.get_by_role_and_label(Role::CheckBox, LABEL).is_focused());
    h.key_press(egui::Key::Space);
    h.run_steps(2);
    assert_eq!(h.get_by_role_and_label(Role::CheckBox, LABEL).accesskit_node().toggled(), Some(Toggled::True));
    assert!(!h.state().session.prefs().tools.ctrl_alt_drag_resizes_brush, "the checkbox edits the draft");
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);
    assert!(h.state().session.prefs().tools.ctrl_alt_drag_resizes_brush);

    let mac = page_on(Some(Os::Mac));
    assert!(mac.query_by_role_and_label(Role::CheckBox, LABEL).is_none(), "macOS already has a distinct Control+Option gesture");
}

#[cfg(target_os = "windows")]
#[test]
fn use_wintab_is_a_check_box_over_the_tablet_input() {
    let mut h = page();
    h.get_by_role_and_label(Role::CheckBox, "Use WinTab").click();
    h.run_steps(2);
    h.get_by_label("OK").click();
    h.run_steps(4);
    assert_eq!(h.state().session.prefs().tools.tablet_input, prefs::TabletInput::WinTab, "on: WinTab");
}
