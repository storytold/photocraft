//! The Character panel's size and kerning lists (#17961): the size list starts with a greyed Other row that sets
//! nothing, then a separator; the kerning list is Metrics, Optical, then the negative values, 0 and the positive values,
//! each set apart by a separator, and its numbers are greyed while the type layer is only selected, not edited. Metrics,
//! Optical and the tracking list stay enabled either way.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp;

/// One selected 24 pt type layer, not being edited.
fn one_layer() -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.sync_views();
    app.ui.tool = crate::state::Tool::Type;
    let made = app.run("type.create", json!({"text": "Room 42", "font": "Inter", "size": 24, "x": 40, "y": 80})).unwrap();
    let id = LayerId(made["layer"].as_u64().unwrap());
    app.run("layer.select", json!({"layer": id.0, "mode": "replace"})).unwrap();
    (app, id)
}

/// The layer in an edit with the caret at `caret` and the other end of the selection at `anchor`.
fn editing(app: &mut PhotocraftApp, id: LayerId, caret: usize, anchor: usize) {
    app.ui.text_edit = Some(crate::state::TextEdit {
        layer: id.0,
        document: None,
        caret,
        anchor,
        session: "lists-edit".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
        vertical_mask: false,
    });
}

fn harness(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    // Wait for the font scan: while it runs the panels repaint every 100 ms and `Harness::run` gives up.
    let _ = photocraft_text::shared();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(760.0, 1600.0)).with_max_steps(16).build_app(
        move |ui, app: &mut PhotocraftApp| {
            ui.set_width(340.0);
            super::character_panel(app, ui, false);
        },
        app,
    );
    h.run_steps(4);
    h
}

/// A row of the open list: its name (a minus sign read as a hyphen), whether it is greyed, and where it is.
struct Row {
    name: String,
    disabled: bool,
    rect: egui::Rect,
}

/// Opens the presets list of the field `field` and returns its rows from top to bottom.
fn open(h: &mut Harness<'static, Box<PhotocraftApp>>, field: &str) -> Vec<Row> {
    h.get_by_role_and_label(Role::SpinButton, field).get_by_role_and_label(Role::Button, "Presets").click();
    h.run();
    let mut rows: Vec<Row> = h
        .query_all_by_role(Role::ListBoxOption)
        .map(|n| Row {
            name: n.accesskit_node().label().unwrap_or_default().replace('\u{2212}', "-"),
            disabled: n.accesskit_node().is_disabled(),
            rect: n.rect(),
        })
        .collect();
    rows.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
    assert!(!rows.is_empty(), "the {field} list opens");
    rows
}

/// The rows' names in the groups separators set apart: a separator makes the gap between two rows wider than the gap
/// between rows next to each other (the narrowest gap of the list).
fn groups(rows: &[Row]) -> Vec<Vec<&str>> {
    let gaps: Vec<f32> = rows.windows(2).map(|pair| pair[1].rect.top() - pair[0].rect.bottom()).collect();
    let tight = gaps.iter().copied().fold(f32::INFINITY, f32::min);
    let mut groups: Vec<Vec<&str>> = vec![Vec::new()];
    for (at, row) in rows.iter().enumerate() {
        if at > 0 && gaps[at - 1] > tight + 1.0 {
            groups.push(Vec::new());
        }
        groups.last_mut().unwrap().push(row.name.as_str());
    }
    groups
}

fn size(app: &PhotocraftApp, id: LayerId) -> f32 {
    super::super::text_layer(&app.session.active().unwrap().doc, id).unwrap().char_runs()[0].style.size_pt
}

#[test]
fn the_size_list_starts_with_a_greyed_other_row_that_sets_nothing() {
    let (app, id) = one_layer();
    let steps = app.session.active().unwrap().history.entries().len();
    let mut h = harness(app);
    let rows = open(&mut h, "Font size");
    assert_eq!(rows[0].name, "Other", "the list starts with Other");
    assert!(rows[0].disabled, "Other is greyed");
    assert!(rows[1..].iter().all(|row| !row.disabled), "the sizes are enabled");
    assert_eq!(rows[1].name, "6 pt", "the sizes follow as before");
    let grouped = groups(&rows);
    assert_eq!(grouped[0], ["Other"], "a separator follows Other: {grouped:?}");
    assert_eq!(grouped.len(), 2, "the sizes are one group: {grouped:?}");

    h.get_by_label("Other").click();
    h.run();
    assert_eq!(size(h.state(), id), 24.0, "Other sets no size");
    assert_eq!(h.state().session.active().unwrap().history.entries().len(), steps, "and makes no history step");
}

#[test]
fn the_kerning_list_sets_0_apart_and_greys_its_numbers_unless_the_text_is_edited() {
    let order = ["Metrics", "Optical", "-100", "-75", "-50", "-25", "-10", "-5", "0", "5", "10", "25", "50", "75", "100", "200"];
    // Only selected; a caret in the text; a range of characters (not measured: the numbers stay enabled).
    for (caret, numbers_enabled) in [(None, false), (Some((3, 3)), true), (Some((5, 1)), true)] {
        let (mut app, id) = one_layer();
        if let Some((caret, anchor)) = caret {
            editing(&mut app, id, caret, anchor);
        }
        let mut h = harness(app);
        let rows = open(&mut h, "Kerning");
        let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, order, "the kerning list's order");
        let grouped = groups(&rows);
        assert_eq!(grouped, [vec!["Metrics", "Optical"], order[2..8].to_vec(), vec!["0"], order[9..].to_vec()], "separators after Optical and around 0");
        assert!(rows[..2].iter().all(|row| !row.disabled), "Metrics and Optical stay enabled ({caret:?})");
        assert!(
            rows[2..].iter().all(|row| row.disabled != numbers_enabled),
            "the numbers are {} ({caret:?})",
            if numbers_enabled { "enabled" } else { "greyed" }
        );
    }
}

#[test]
fn the_tracking_list_stays_enabled_while_the_layer_is_only_selected() {
    let (app, _) = one_layer();
    let mut h = harness(app);
    let rows = open(&mut h, "Tracking");
    assert!(rows.len() > 1 && rows.iter().all(|row| !row.disabled), "every tracking row is enabled");
    assert_ne!(rows[0].name, "Other", "the tracking list has no Other row");
}
