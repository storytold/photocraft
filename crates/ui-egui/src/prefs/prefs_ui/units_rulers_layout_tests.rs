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

/// The search shows only the rows a label matches; a name a row had before the page got its groups brings up the page.
#[test]
fn the_search_finds_the_rows_and_the_page() {
    let mut h = page();
    let id = craft::ui::dialog::dialog_id("photocraft.preferences");
    for (query, found, hidden) in [("gutter", "Gutter", Some("Print Resolution")), ("column width", "Width", None)] {
        let ctx = h.ctx.clone();
        h.state_mut().framework.dialogs.set_json_field(&ctx, id, "search", json!(query)).unwrap();
        h.run_steps(5);
        control(&h, Role::SpinButton, found);
        if let Some(hidden) = hidden {
            let all = h.query_all_by_role(Role::SpinButton).filter_map(|node| node.accesskit_node().label()).collect::<Vec<_>>();
            assert!(!all.iter().any(|name| name.trim_end_matches(':') == hidden), "{query}: {hidden} does not match, {all:?}");
        }
    }
}
