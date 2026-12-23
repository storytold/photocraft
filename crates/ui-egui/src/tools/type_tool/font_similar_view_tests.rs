//! #17347: Show similar fonts in the options bar's font popup. With the toggle on, a "Similar to <family>..." line
//! names the reference family (the hovered row, else the current font), the class column collapses, the Variable and
//! Favorites toggles are disabled until the view is off again, and the rows have no disclosure.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::{PhotocraftApp, Services};

/// Frames a harness may take to settle: opening the list loads the rows' samples over several passes.
const SETTLE_STEPS: u64 = 64;
const SIMILAR: &str = "Show similar fonts";
const VARIABLE: &str = "Show Variable Fonts";
const FAVORITES: &str = "Show favorite fonts";
const COLLAPSE: &str = "Collapse Class and Tag List";
const ALL_CLASSES: &str = "All Classes";
/// The start of the line that names the reference family.
const SIMILAR_TO: &str = "Similar to ";

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// The Type tool on a type layer set in Inter, the full app frame over it.
fn type_tool_harness() -> AppHarness {
    let mut h = Harness::builder().with_size(vec2(1600.0, 1000.0)).with_max_steps(SETTLE_STEPS).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
        app.run("type.create", json!({"text": "Sample", "font": "Inter", "size": 18})).unwrap();
        app.ui.tool = crate::state::Tool::Type;
        app.sync_views();
        app
    });
    h.run_steps(8);
    h
}

/// Opens the options bar's family field (the first one; the Character section shows the other), typing `query` into
/// its search when one is given.
fn open_list(h: &mut AppHarness, query: Option<&str>) {
    h.query_all_by_label("Font family").next().expect("the options bar's family field").click();
    h.run();
    if let Some(query) = query {
        h.query_all_by_label("Font family").next().expect("the options bar's family field").type_text(query);
        h.run();
    }
}

fn toggle_similar(h: &mut AppHarness) {
    h.query_all_by_label(SIMILAR).next().expect("the filter bar shows the Similar toggle").click();
    h.run();
}

fn disabled(h: &AppHarness, label: &str) -> bool {
    h.query_all_by_label(label).next().unwrap_or_else(|| panic!("the filter bar shows {label}")).accesskit_node().is_disabled()
}

/// The text of the line naming the reference family, if the popup shows one. A text node keeps its words as its
/// value, which is what the label query matched.
fn reference_line(h: &AppHarness) -> Option<String> {
    h.query_all_by_label_contains(SIMILAR_TO).find_map(|node| {
        let node = node.accesskit_node();
        if node.role() == Role::Label { node.value() } else { node.label() }
    })
}

fn shows(h: &AppHarness, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

/// The similar family the pickers keep, as the pass stored it in the UI state.
fn kept_reference(h: &AppHarness) -> Option<String> {
    h.state().ui.font_filters.similar.clone()
}

/// The expanded states of the family rows called `family`: `Some` for a row that can open its styles.
fn disclosures(h: &AppHarness, family: &str) -> Vec<Option<bool>> {
    h.query_all_by_role_and_label(Role::TreeItem, family).map(|row| row.accesskit_node().data().is_expanded()).collect()
}

#[test]
fn with_no_row_hovered_the_view_names_the_current_font() {
    let mut h = type_tool_harness();
    open_list(&mut h, None);
    assert_eq!(reference_line(&h), None, "no reference is named while the view is off");
    toggle_similar(&mut h);
    assert_eq!(kept_reference(&h).as_deref(), Some("Inter"), "the view compares with the layer's font");
    let line = reference_line(&h).expect("the popup names the reference family");
    assert!(line.contains("Similar to Inter"), "the line names the current font: {line:?}");
}

#[test]
fn the_view_names_the_row_the_pointer_hovered() {
    let mut h = type_tool_harness();
    open_list(&mut h, Some("JetBrains"));
    // A typed search lists "Family Style" rows (#17345), not family rows.
    h.get_by_role_and_label(Role::ListBoxOption, "JetBrains Mono Regular").hover();
    h.run();
    // The pointer leaves the rows for the toggle: the row it hovered stays the reference, not the layer's Inter.
    toggle_similar(&mut h);
    assert_eq!(kept_reference(&h).as_deref(), Some("JetBrains Mono"), "the view compares with the hovered row");
    let line = reference_line(&h).expect("the popup names the reference family");
    assert!(line.contains("Similar to JetBrains Mono"), "the line names the hovered family: {line:?}");
    assert!(!line.contains("Similar to Inter"), "the current font is not the reference: {line:?}");
}

#[test]
fn the_view_collapses_the_classes_and_disables_two_toggles_until_it_is_off() {
    let mut h = type_tool_harness();
    open_list(&mut h, None);
    assert!(shows(&h, ALL_CLASSES), "the class column shows before the view");
    for label in [VARIABLE, FAVORITES, COLLAPSE] {
        assert!(!disabled(&h, label), "{label} takes a press before the view");
    }

    toggle_similar(&mut h);
    assert!(kept_reference(&h).is_some(), "the view is on");
    assert!(!shows(&h, ALL_CLASSES), "the class column is collapsed in the view");
    for label in [VARIABLE, FAVORITES, COLLAPSE] {
        assert!(disabled(&h, label), "{label} is disabled in the view");
    }

    toggle_similar(&mut h);
    assert_eq!(kept_reference(&h), None, "the view is off");
    assert_eq!(reference_line(&h), None, "the line goes with the view");
    assert!(shows(&h, ALL_CLASSES), "the class column is back");
    for label in [VARIABLE, FAVORITES, COLLAPSE] {
        assert!(!disabled(&h, label), "{label} takes a press again");
    }
}

#[test]
fn rows_have_no_disclosure_in_the_view() {
    let mut h = type_tool_harness();
    // The unfiltered list: a search lists "Family Style" rows, which never have a disclosure.
    open_list(&mut h, None);
    assert!(disclosures(&h, "Inter").iter().any(Option::is_some), "Inter, with several styles, can open outside the view");

    toggle_similar(&mut h);
    assert_eq!(kept_reference(&h).as_deref(), Some("Inter"));
    // The reference family is listed in the view (first when it can be compared, else among the unranked rows).
    let rows = disclosures(&h, "Inter");
    assert!(!rows.is_empty(), "the view lists Inter");
    assert!(rows.iter().all(Option::is_none), "no row opens in the view: {rows:?}");

    toggle_similar(&mut h);
    assert!(disclosures(&h, "Inter").iter().any(Option::is_some), "the family can open again once the view is off");
}
