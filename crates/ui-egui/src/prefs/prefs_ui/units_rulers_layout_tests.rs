//! Edit › Preferences › Units & Rulers (#26003): the four groups in two columns and the search.
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::prefs_ui::open_preferences;

type H = Harness<'static, Box<PhotocraftApp>>;

const POSTSCRIPT: &str = "PostScript (72 points/inch)";
const TRADITIONAL: &str = "Traditional (72.27 points/inch)";

fn page() -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 1000.0)).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut session = photocraft_engine::Session::new();
        session.execute("prefs.set", json!({"values": {"interface.language": "en", "interface.density": "comfortable"}})).unwrap();
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), session, Default::default());
        app.background_jobs = false;
        open_preferences(&mut app, "unitsAndRulers");
        app
    });
    h.run_steps(5);
    h
}

/// The boxes of the four groups: Units, Column Size, the resolutions, the point size.
fn boxes(h: &H) -> [egui::Rect; 4] {
    // The radio group inside the last box has the box's name too; the box is the outer one.
    ["Units", "Column Size", "New Document Preset Resolutions", "Point/Pica Size"].map(|title| {
        h.query_all_by_role_and_label(Role::Group, title)
            .map(|node| node.rect())
            .max_by(|a, b| a.area().total_cmp(&b.area()))
            .unwrap_or_else(|| panic!("no group {title}"))
    })
}

#[test]
fn the_four_groups_stand_in_two_columns_with_their_controls() {
    let h = page();
    let [units, column, resolutions, points] = boxes(&h);
    assert!(units.bottom() <= column.top() && resolutions.bottom() <= points.top(), "{units:?} {column:?} {resolutions:?} {points:?}");
    for (left, right) in [(units, resolutions), (units, points), (column, resolutions), (column, points)] {
        assert!(left.right() <= right.left(), "{left:?} is left of {right:?}");
    }
    assert!((units.top() - resolutions.top()).abs() < 1.0, "the columns start level");
    for (group, role, first, second) in [
        (units, Role::ComboBox, "Rulers", "Type"),
        (column, Role::SpinButton, "Width", "Gutter"),
        (resolutions, Role::SpinButton, "Print Resolution", "Screen Resolution"),
        (points, Role::RadioButton, POSTSCRIPT, TRADITIONAL),
    ] {
        let rects = [first, second].map(|label| control(&h, role, label).rect());
        assert!(rects.iter().all(|rect| group.contains_rect(*rect)), "{first} and {second} are in their group");
        assert!(rects[0].bottom() <= rects[1].top(), "{first} is over {second}");
    }
}

/// The control named `label`, with or without the colon its field shows.
fn control<'a>(h: &'a H, role: Role, label: &str) -> egui_kittest::Node<'a> {
    h.query_all_by_role(role)
        .find(|node| node.accesskit_node().label().is_some_and(|name| name.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("no {role:?} {label}"))
}

/// Sets the Preferences search field and lets the page settle.
fn search(h: &mut H, query: &str) {
    let ctx = h.ctx.clone();
    let id = craft::ui::dialog::dialog_id("photocraft.preferences");
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "search", json!(query)).unwrap();
    h.run_steps(5);
}

fn has_control(h: &H, role: Role, label: &str) -> bool {
    h.query_all_by_role(role).any(|node| node.accesskit_node().label().is_some_and(|name| name.trim_end_matches(':') == label))
}

fn assert_only(h: &H, query: &str, role: Role, found: &str, hidden: &[(Role, &str)]) {
    assert!(has_control(h, role, found), "{query}: {found} should be shown");
    for (hidden_role, hidden_label) in hidden {
        assert!(!has_control(h, *hidden_role, hidden_label), "{query}: {hidden_label} should be hidden");
    }
}

fn assert_rows(h: &H, query: &str, shown: &[(Role, &str)], hidden: &[(Role, &str)]) {
    for (role, label) in shown {
        assert!(has_control(h, *role, label), "{query}: {label} should be shown");
    }
    for (role, label) in hidden {
        assert!(!has_control(h, *role, label), "{query}: {label} should be hidden");
    }
}

/// Old row names are row-level aliases: a word finds its own row only, while group titles and the page title
/// still bring up the page.
#[test]
fn the_search_finds_the_rows_and_the_page() {
    let mut h = page();
    // Empty search shows every row.
    search(&mut h, "");
    for (role, label) in [(Role::ComboBox, "Rulers"), (Role::ComboBox, "Type"), (Role::SpinButton, "Width"), (Role::SpinButton, "Gutter"), (Role::SpinButton, "Print Resolution"), (Role::SpinButton, "Screen Resolution"), (Role::RadioButton, POSTSCRIPT)] {
        assert!(has_control(&h, role, label), "empty search: {label} should be shown");
    }
    // Row-level aliases and labels find only their own row.
    search(&mut h, "width");
    assert_only(&h, "width", Role::SpinButton, "Width", &[(Role::ComboBox, "Rulers"), (Role::ComboBox, "Type"), (Role::SpinButton, "Gutter"), (Role::SpinButton, "Print Resolution"), (Role::SpinButton, "Screen Resolution"), (Role::RadioButton, POSTSCRIPT)]);
    search(&mut h, "type units");
    assert_only(&h, "type units", Role::ComboBox, "Type", &[(Role::ComboBox, "Rulers"), (Role::SpinButton, "Width"), (Role::SpinButton, "Print Resolution"), (Role::RadioButton, POSTSCRIPT)]);
    search(&mut h, "point size");
    assert_only(&h, "point size", Role::RadioButton, POSTSCRIPT, &[(Role::ComboBox, "Rulers"), (Role::ComboBox, "Type"), (Role::SpinButton, "Width"), (Role::SpinButton, "Print Resolution")]);
    search(&mut h, "gutter");
    assert_only(&h, "gutter", Role::SpinButton, "Gutter", &[(Role::SpinButton, "Print Resolution")]);
    // Group titles find only their own group's rows.
    search(&mut h, "Column Size");
    assert_rows(&h, "Column Size", &[(Role::SpinButton, "Width"), (Role::SpinButton, "Gutter")], &[(Role::ComboBox, "Rulers"), (Role::ComboBox, "Type"), (Role::SpinButton, "Print Resolution"), (Role::SpinButton, "Screen Resolution"), (Role::RadioButton, POSTSCRIPT)]);
    search(&mut h, "New Document Preset Resolutions");
    assert_rows(&h, "New Document Preset Resolutions", &[(Role::SpinButton, "Print Resolution"), (Role::SpinButton, "Screen Resolution")], &[(Role::ComboBox, "Rulers"), (Role::ComboBox, "Type"), (Role::SpinButton, "Width"), (Role::SpinButton, "Gutter"), (Role::RadioButton, POSTSCRIPT)]);
    search(&mut h, "Point/Pica Size");
    assert_rows(&h, "Point/Pica Size", &[(Role::RadioButton, POSTSCRIPT)], &[(Role::ComboBox, "Rulers"), (Role::ComboBox, "Type"), (Role::SpinButton, "Width"), (Role::SpinButton, "Gutter"), (Role::SpinButton, "Print Resolution"), (Role::SpinButton, "Screen Resolution")]);
    // Shorter inputs sharing a group's words find only the relevant rows.
    search(&mut h, "column");
    assert_rows(&h, "column", &[(Role::SpinButton, "Width"), (Role::SpinButton, "Gutter")], &[(Role::ComboBox, "Rulers"), (Role::ComboBox, "Type"), (Role::SpinButton, "Print Resolution"), (Role::RadioButton, POSTSCRIPT)]);
    search(&mut h, "point");
    assert_rows(&h, "point", &[(Role::RadioButton, POSTSCRIPT)], &[(Role::ComboBox, "Rulers"), (Role::ComboBox, "Type"), (Role::SpinButton, "Width"), (Role::SpinButton, "Print Resolution")]);
    search(&mut h, "resolution");
    assert_rows(&h, "resolution", &[(Role::SpinButton, "Print Resolution"), (Role::SpinButton, "Screen Resolution")], &[(Role::ComboBox, "Rulers"), (Role::ComboBox, "Type"), (Role::SpinButton, "Width"), (Role::RadioButton, POSTSCRIPT)]);
    search(&mut h, "preset");
    assert_rows(&h, "preset", &[(Role::SpinButton, "Print Resolution"), (Role::SpinButton, "Screen Resolution")], &[(Role::ComboBox, "Rulers"), (Role::ComboBox, "Type"), (Role::SpinButton, "Width"), (Role::RadioButton, POSTSCRIPT)]);
    search(&mut h, "size");
    assert_rows(&h, "size", &[(Role::SpinButton, "Width"), (Role::SpinButton, "Gutter"), (Role::RadioButton, POSTSCRIPT)], &[(Role::ComboBox, "Rulers"), (Role::ComboBox, "Type"), (Role::SpinButton, "Print Resolution"), (Role::SpinButton, "Screen Resolution")]);
    // The genuine page title still brings up every row.
    search(&mut h, "Units & Rulers");
    for (role, label) in [(Role::ComboBox, "Rulers"), (Role::ComboBox, "Type"), (Role::SpinButton, "Width"), (Role::SpinButton, "Gutter"), (Role::SpinButton, "Print Resolution"), (Role::SpinButton, "Screen Resolution"), (Role::RadioButton, POSTSCRIPT)] {
        assert!(has_control(&h, role, label), "page title: {label} should be shown");
    }
}
