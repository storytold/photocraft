//! #25918: Preferences › General has the dropdowns, then a titled Options box with the reference application's check
//! boxes in two columns, then Reset All Warning Dialogs and Automatically Check for Updates. The three zoom settings
//! show on Tools and are still stored under `general`.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use serde_json::json;

use super::PrefPages;
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const LEFT: [&str; 5] = [
    "Auto-Update Open File-based Documents",
    "Auto show the Home Screen",
    "Use Legacy “New Document” Interface",
    "Skip Transform when Placing",
    "Use Legacy Free Transform",
];
const RIGHT: [&str; 5] =
    ["Beep When Done", "Export Clipboard", "Resize Image During Place", "Always Create Smart Objects when Placing", "Create new layer when brushing"];
const ZOOM: [&str; 3] = ["Zoom with Scroll Wheel", "Animated Zoom", "Zoom Resizes Windows"];

fn page(name: &str) -> H {
    page_with(name, json!({}))
}

/// The page `name` with `values` already saved.
fn page_with(name: &str, values: serde_json::Value) -> H {
    let name = name.to_string();
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1200.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("prefs.set", json!({"values": {"interface.language": "en"}})).unwrap();
        if values.as_object().is_some_and(|v| !v.is_empty()) {
            app.run("prefs.set", json!({"values": values})).unwrap();
        }
        crate::prefs_ui::open_preferences(&mut app, &name);
        app
    });
    h.run_steps(5);
    h
}

fn label(node: &egui_kittest::Node<'_>) -> String {
    node.accesskit_node().label().unwrap_or_default().trim_end_matches(':').to_string()
}

fn names(rows: &[(String, egui::Rect)]) -> Vec<&str> {
    rows.iter().map(|(name, _)| name.as_str()).collect()
}

#[test]
fn the_options_box_holds_the_reference_check_boxes_in_two_columns() {
    let h = page("general");
    let options = h.get_by_role_and_label(Role::Group, "Options");
    let mut boxes: Vec<(String, egui::Rect)> = options.query_all_by_role(Role::CheckBox).map(|node| (label(&node), node.rect())).collect();
    boxes.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()));
    let first = boxes.iter().map(|(_, rect)| rect.left()).fold(f32::INFINITY, f32::min);
    let (left, right): (Vec<_>, Vec<_>) = boxes.into_iter().partition(|(_, rect)| (rect.left() - first).abs() < 2.0);
    assert_eq!(names(&left), LEFT, "the left column, in the reference order");
    assert_eq!(names(&right), RIGHT, "the right column, in the reference order");
    assert!((right[0].1.top() - left[0].1.top()).abs() < 4.0, "the columns start level: {right:?} vs {left:?}");

    let interpolation = h.get_by_role_and_label(Role::ComboBox, "Image Interpolation").rect();
    assert!(interpolation.bottom() <= options.rect().top(), "the dropdowns come before the box");
    for dropdown in h.query_all_by_role(Role::ComboBox) {
        // #26366
        assert!((dropdown.rect().width() - 250.0).abs() <= 1.0, "{} is 250 points wide, as measured: {:?}", label(&dropdown), dropdown.rect());
    }
    let updates = h.get_by_role_and_label(Role::CheckBox, "Automatically Check for Updates").rect();
    assert!(updates.top() >= options.rect().bottom(), "Automatically Check for Updates is below the box: {updates:?}");
    for zoom in ZOOM {
        assert!(h.query_by_label(zoom).is_none(), "{zoom} is on Tools, not General");
    }
}

#[test]
fn the_zoom_rows_on_tools_edit_the_general_settings() {
    let (values, resets) = PrefPages::edits_to_values(vec![
        ("tools.zoomWithScrollWheel".to_string(), Some(true)),
        ("tools.animatedZoom".to_string(), Some(false)),
        ("tools.zoomResizesWindows".to_string(), Some(true)),
    ]);
    assert_eq!(
        values,
        json!({"general.zoomWithScrollWheel": true, "general.animatedZoom": false, "general.zoomResizesWindows": true}),
        "the stored keys stay under general"
    );
    assert!(resets.is_empty());
    let (_, resets) = PrefPages::edits_to_values::<bool>(vec![("tools.animatedZoom".to_string(), None)]);
    assert_eq!(resets, ["general.animatedZoom"], "a reset goes to the stored key");
}

#[test]
fn a_zoom_box_ticked_on_tools_is_saved_under_general() {
    let mut h = page("tools");
    let before = h.state().session.prefs().general.zoom_with_scroll_wheel;
    h.get_by_role_and_label(Role::CheckBox, "Zoom with Scroll Wheel").click();
    h.run_steps(3);
    h.get_by_label("OK").click();
    h.run_steps(5);
    assert_ne!(h.state().session.prefs().general.zoom_with_scroll_wheel, before, "the Tools box changes the General setting");
}

#[test]
fn search_finds_the_moved_and_relabelled_settings_on_their_pages() {
    for (query, page_name, row) in [
        ("animated zoom", "Tools", "Animated Zoom"),
        ("scroll wheel", "Tools", "Zoom with Scroll Wheel"),
        ("beep when done", "General", "Beep When Done"),
        ("brushing", "General", "Create new layer when brushing"),
    ] {
        let mut h = page("general");
        h.get_by_label("Search settings").click();
        h.run_steps(2);
        h.get_by_label("Search settings").type_text(query);
        h.run_steps(5);
        let entry = h.query_all_by_label(page_name).min_by(|a, b| a.rect().left().total_cmp(&b.rect().left()));
        let Some(entry) = entry else { panic!("searching {query:?} lists {page_name}") };
        entry.click();
        h.run_steps(4);
        assert_eq!(h.query_all_by_role_and_label(Role::CheckBox, row).count(), 1, "searching {query:?} shows {row} on {page_name}");
    }
}

/// The three zoom settings, each saved as the opposite of its default.
fn zoom_values_off_default() -> serde_json::Value {
    let d = photocraft_engine::prefs::General::default();
    json!({"general.zoomWithScrollWheel": !d.zoom_with_scroll_wheel, "general.animatedZoom": !d.animated_zoom, "general.zoomResizesWindows": !d.zoom_resizes_windows})
}

fn zoom_settings(h: &H) -> (bool, bool, bool) {
    let g = &h.state().session.prefs().general;
    (g.zoom_with_scroll_wheel, g.animated_zoom, g.zoom_resizes_windows)
}

/// Reset Section on General doesn't touch the zoom settings that show on Tools: their stored keys are hidden on
/// General, so a reset there would change them with nothing on the page to show it (and the Tools boxes would keep
/// the old values until Apply). A setting General shows still resets.
#[test]
fn reset_section_on_general_leaves_the_zoom_settings_shown_on_tools() {
    let d = photocraft_engine::prefs::General::default();
    let mut values = zoom_values_off_default();
    // A setting that shows on General, to prove the reset ran.
    values["general.beepWhenDone"] = json!(!d.beep_when_done);
    let mut h = page_with("general", values);
    let saved = (!d.zoom_with_scroll_wheel, !d.animated_zoom, !d.zoom_resizes_windows);
    assert_eq!(zoom_settings(&h), saved, "the three are saved off their defaults");
    h.get_by_label("Reset Section").click();
    h.run_steps(2);
    h.get_by_label("OK").click();
    h.run_steps(5);
    assert_eq!(h.state().session.prefs().general.beep_when_done, d.beep_when_done, "Reset Section on General reset a setting it shows");
    assert_eq!(zoom_settings(&h), saved, "Reset Section on General left the zoom settings alone");
}
