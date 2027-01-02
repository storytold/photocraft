//! #25903: Preferences › File Handling is the reference application's page: a File Saving Options box and a File
//! Compatibility box with its labels and dropdowns, the Recent File List row below them, and PhotoCraft's own rows in a
//! group after them. File Extension is a dropdown over the stored lower-case check box.

use craft::ui::patterns::preferences::{PreferencesModel, RowKind, SettingsDocument};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_engine::prefs;
use serde_json::json;

use super::{FILE_EXTENSION, PrefPages, rules};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const SAVING: [&str; 6] = [
    "Image Previews",
    "File Extension",
    "Save in Background",
    "Automatically Save Recovery Information Every",
    "Recovery Interval",
    "Do not append \"copy\" to filename when saving a copy",
];

const COMPATIBILITY: [&str; 5] = [
    "Ignore EXIF Profile Tag",
    "Ignore Rotation Metadata",
    "Ask Before Saving Layered TIFF Files",
    "Disable Compression of PSD and PSB Files",
    "Maximize PSD and PSB File Compatibility",
];

fn page() -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1400.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("prefs.set", json!({"values": {"interface.language": "en"}})).unwrap();
        crate::prefs_ui::open_preferences(&mut app, "fileHandling");
        app
    });
    h.run_steps(5);
    h
}

fn label(node: &egui_kittest::Node<'_>) -> String {
    node.accesskit_node().label().unwrap_or_default().trim_end_matches(':').to_string()
}

/// The labels of the check boxes and dropdowns inside `group`, top to bottom.
fn rows_in(group: &egui_kittest::Node<'_>) -> Vec<(String, egui::Rect)> {
    let mut rows: Vec<(String, egui::Rect)> =
        group.query_all_by_role(Role::CheckBox).chain(group.query_all_by_role(Role::ComboBox)).map(|node| (label(&node), node.rect())).collect();
    rows.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()));
    rows
}

fn names(rows: &[(String, egui::Rect)]) -> Vec<&str> {
    rows.iter().map(|(name, _)| name.as_str()).collect()
}

#[test]
fn the_two_boxes_hold_the_reference_rows_in_order_and_the_other_rows_follow() {
    let h = page();
    let saving = rows_in(&h.get_by_role_and_label(Role::Group, "File Saving Options"));
    assert_eq!(names(&saving), SAVING, "File Saving Options, in the reference order");
    let compatibility = rows_in(&h.get_by_role_and_label(Role::Group, "File Compatibility"));
    assert_eq!(names(&compatibility), COMPATIBILITY, "File Compatibility, in the reference order");
    assert!(compatibility[0].1.top() > saving.last().unwrap().1.bottom(), "File Compatibility follows File Saving Options: {compatibility:?} vs {saving:?}");

    let compatibility = h.get_by_role_and_label(Role::Group, "File Compatibility").rect();
    let recent = h.get_by_role_and_label(Role::SpinButton, "Recent File List Contains").rect();
    assert!(recent.top() >= compatibility.bottom(), "the row is below the boxes: {recent:?} vs {compatibility:?}");
    let more = h.get_by_role_and_label(Role::Group, "More Options");
    assert!(more.rect().top() >= recent.bottom(), "PhotoCraft's own rows come after the reference rows");
    let own: Vec<String> = rows_in(&more).into_iter().map(|(name, _)| name).collect();
    for name in ["Open color-less EXR as ACEScg", "Save Full-Size Composite in .pcraft Files"] {
        assert!(own.contains(&name.to_string()), "{name} is in PhotoCraft's group: {own:?}");
    }
    // A row left out of the list in `file_handling_page` has no group, which the window draws above the boxes.
    let scripts = more.query_all_by_role(Role::TextInput).any(|node| label(&node).to_lowercase().contains("scripts"));
    assert!(scripts, "the Scripts Folder field is in PhotoCraft's group");
}

/// #26363: resting on the check box tells both sides of the choice, larger files and faster saves.
#[test]
fn disable_compression_explains_its_cost_and_gain_on_hover() {
    let mut h = page();
    let row = h.get_by_role_and_label(Role::CheckBox, "Disable Compression of PSD and PSB Files").rect();
    h.hover_at(row.center());
    h.step();
    let now = h.ctx.input(|input| input.time);
    h.input_mut().time = Some(now + 0.75);
    h.run_steps(2);
    let tips: Vec<String> = h.query_all_by_role(Role::Tooltip).filter_map(|node| node.accesskit_node().label()).filter(|label| !label.is_empty()).collect();
    assert_eq!(tips.len(), 1, "one tooltip: {tips:?}");
    assert!(tips[0].contains("faster") && tips[0].contains("larger"), "it names the gain and the cost: {tips:?}");
}

/// The entries of the dropdown at `key`, and its value, as the window builds them from the default preferences.
fn dropdown(key: &str, prefs: &prefs::Preferences) -> (String, Vec<String>) {
    let ctx = egui::Context::default();
    let doc = SettingsDocument::new(PrefPages::of(prefs)).expect("the pages serialize").rules(rules(&ctx));
    let pages = PreferencesModel::pages(&doc);
    let row = pages.iter().flat_map(|page| page.groups.iter().flat_map(|group| group.rows.iter())).find(|row| row.key == key).expect("the row");
    let RowKind::Choice { value, options, .. } = &row.kind else { panic!("{key} is a dropdown") };
    (value.to_string(), options.iter().filter(|option| option.value().is_some()).map(|option| option.label().as_str().to_owned()).collect())
}

#[test]
fn the_dropdowns_list_the_reference_entries_in_its_order() {
    let defaults = prefs::Preferences::default();
    assert_eq!(dropdown("fileHandling.imagePreviews", &defaults).1, ["Never Save", "Always Save", "Ask When Saving"]);
    assert_eq!(dropdown("fileHandling.maximizePsdCompatibility", &defaults).1, ["Never", "Always", "Ask"]);
    assert_eq!(dropdown(FILE_EXTENSION, &defaults).1, ["Use Lower Case", "Use Upper Case"]);
    let mut h = page();
    h.get_by_role_and_label(Role::ComboBox, "Recovery Interval").click();
    h.run_steps(3);
    let intervals: Vec<String> = h.query_all_by_role(Role::ListBoxOption).filter_map(|node| node.accesskit_node().label()).collect();
    assert_eq!(intervals.len(), craft::platform::autosave::INTERVAL_CHOICES_MINUTES.len(), "one entry per stored interval: {intervals:?}");
}

#[test]
fn file_extension_shows_and_edits_the_stored_check_box() {
    let mut upper = prefs::Preferences::default();
    upper.file_handling.lowercase_extension = false;
    assert_eq!(dropdown(FILE_EXTENSION, &upper).0, "upper");
    upper.file_handling.lowercase_extension = true;
    assert_eq!(dropdown(FILE_EXTENSION, &upper).0, "lower");

    let (values, resets) = PrefPages::edits_to_values(vec![(FILE_EXTENSION.to_string(), Some("upper"))]);
    assert_eq!(values, json!({"fileHandling.lowercaseExtension": false}), "Use Upper Case turns the stored check box off");
    assert!(resets.is_empty());
    let (values, _) = PrefPages::edits_to_values(vec![(FILE_EXTENSION.to_string(), Some("lower"))]);
    assert_eq!(values, json!({"fileHandling.lowercaseExtension": true}));
}

#[test]
fn the_stored_file_handling_keys_do_not_change() {
    let mut s = photocraft_engine::Session::new();
    let before = s.execute("prefs.get", json!({"path": "fileHandling"})).unwrap();
    let (values, _) = PrefPages::edits_to_values(vec![(FILE_EXTENSION.to_string(), Some("upper"))]);
    s.execute("prefs.set", json!({"values": values})).unwrap();
    let after = s.execute("prefs.get", json!({"path": "fileHandling"})).unwrap();
    let keys = |v: &serde_json::Value| v.as_object().map(|o| o.keys().cloned().collect::<Vec<_>>()).unwrap_or_default();
    assert_eq!(keys(&before), keys(&after), "no key is added or dropped");
    assert!(after.get("fileExtension").is_none(), "the dropdown's stand-in is never stored");
    assert_eq!(after["lowercaseExtension"], false);
}
