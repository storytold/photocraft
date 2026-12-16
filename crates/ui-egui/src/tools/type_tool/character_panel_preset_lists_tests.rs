//! The Character panel's size and kerning lists (#17961), as the reference application measures them: the size list
//! starts with a greyed, unclickable Other row and a separator; the kerning list is Metrics, Optical, then the negative
//! values, 0 and the positive values, each group set off by a separator, with the numbers greyed while a type layer is
//! only selected and enabled while its text is edited. Metrics and Optical stay enabled, and the tracking and leading
//! lists keep their rows.

use egui::accesskit::Role;
use egui::{Modifiers, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use photocraft_doc::text::Kerning;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp;

/// The kerning list the reference application shows, in its groups.
const KERNING_GROUPS: [&[&str]; 4] =
    [&["Metrics", "Optical"], &["-100", "-75", "-50", "-25", "-10", "-5"], &["0"], &["5", "10", "25", "50", "75", "100", "200"]];

fn new_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.sync_views();
    app.ui.tool = crate::state::Tool::Type;
    app
}

/// One type layer, selected (and active) but not edited.
fn one_layer() -> (Box<PhotocraftApp>, LayerId) {
    let mut app = new_app();
    let made = app.run("type.create", json!({"text": "Kern me", "font": "Inter", "size": 24, "x": 40, "y": 80})).unwrap();
    let id = LayerId(made["layer"].as_u64().unwrap());
    app.run("layer.select", json!({"layer": id.0, "mode": "replace"})).unwrap();
    (app, id)
}

/// The same layer with its text being edited, as a click into its text with the Type tool starts it.
fn edited_layer() -> Box<PhotocraftApp> {
    let (mut app, _) = one_layer();
    let ctx = app.ctx().clone();
    super::super::edit_active(&mut app, &ctx).unwrap();
    assert!(app.ui.text_edit.is_some(), "the layer's text is being edited");
    app
}

fn harness(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    // Wait for the font scan: while it runs the panels repaint every 100 ms and `Harness::run` gives up.
    let _ = photocraft_text::shared();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(760.0, 1200.0)).with_max_steps(16).build_app(
        move |ui, app: &mut PhotocraftApp| {
            ui.set_width(340.0);
            super::character_panel(app, ui, false);
        },
        app,
    );
    h.run_steps(4);
    h
}

/// Opens the presets list of the number field `field` from its chevron.
fn open_presets(h: &mut Harness<'static, Box<PhotocraftApp>>, field: &str) {
    h.get_by_role_and_label(Role::SpinButton, field).get_by_role_and_label(Role::Button, "Presets").click();
    h.run();
    assert!(h.query_all_by_role(Role::ListBoxOption).next().is_some(), "the {field} presets list opened");
}

/// A row of the open list as drawn: its name (a minus sign read as a hyphen), whether it is disabled, and where it is.
struct Shown {
    name: String,
    disabled: bool,
    rect: Rect,
}

/// The rows of the open list now in view, from top to bottom.
fn shown_rows(h: &Harness<'static, Box<PhotocraftApp>>) -> Vec<Shown> {
    let mut rows: Vec<Shown> = h
        .query_all_by_role(Role::ListBoxOption)
        .map(|n| Shown {
            name: n.accesskit_node().label().unwrap_or_default().replace('\u{2212}', "-"),
            disabled: n.accesskit_node().is_disabled(),
            rect: n.rect(),
        })
        .collect();
    rows.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
    rows
}

fn first_shown(h: &Harness<'static, Box<PhotocraftApp>>) -> Option<String> {
    shown_rows(h).first().map(|row| row.name.clone())
}

fn last_shown(h: &Harness<'static, Box<PhotocraftApp>>) -> Option<String> {
    shown_rows(h).last().map(|row| row.name.clone())
}

/// Turns the wheel over the open list by `lines` (positive scrolls up).
fn wheel(h: &mut Harness<'static, Box<PhotocraftApp>>, lines: f32) {
    let list = h.query_all_by_role(Role::ListBox).last().expect("an open list").rect();
    h.hover_at(list.center());
    h.event(egui::Event::MouseWheel {
        source: egui::MouseWheelSource::Unknown,
        unit: egui::MouseWheelUnit::Line,
        delta: vec2(0.0, lines),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
    });
    h.run();
}

/// Scrolls the open list to its top.
fn scroll_to_top(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    for _ in 0..40 {
        let top = first_shown(h);
        wheel(h, 3.0);
        if first_shown(h) == top {
            return;
        }
    }
    panic!("the list never reached its top");
}

/// A row of the whole list: its name, whether it is disabled, and the room above it (none for the first row). A
/// separator has no access node: it shows as more room above the row after it.
struct ListRow {
    name: String,
    disabled: bool,
    gap: Option<f32>,
}

/// The whole open list, from top to bottom. Lists draw only the rows in view, so this scrolls from the top to the end
/// and takes each row with the room above it from a pass that shows the row before it too.
fn whole_list(h: &mut Harness<'static, Box<PhotocraftApp>>) -> Vec<ListRow> {
    scroll_to_top(h);
    let mut list: Vec<ListRow> = Vec::new();
    for _ in 0..40 {
        let rows = shown_rows(h);
        for (at, row) in rows.iter().enumerate() {
            if list.iter().any(|seen| seen.name == row.name) {
                continue;
            }
            let gap = at.checked_sub(1).map(|before| row.rect.top() - rows[before].rect.bottom());
            assert!(list.is_empty() || gap.is_some(), "{} came into view with the row before it", row.name);
            list.push(ListRow { name: row.name.clone(), disabled: row.disabled, gap });
        }
        let last = last_shown(h);
        wheel(h, -3.0);
        if last_shown(h) == last {
            return list;
        }
    }
    panic!("the list never reached its end");
}

/// The names of `list` in the groups its separators set apart: a separator's room is wider than the room between
/// rows next to each other, the narrowest of the list.
fn groups(list: &[ListRow]) -> Vec<Vec<String>> {
    let tight = list.iter().filter_map(|row| row.gap).fold(f32::INFINITY, f32::min);
    let mut groups: Vec<Vec<String>> = Vec::new();
    for row in list {
        if groups.is_empty() || row.gap.is_some_and(|gap| gap > tight + 0.5) {
            groups.push(Vec::new());
        }
        if let Some(group) = groups.last_mut() {
            group.push(row.name.clone());
        }
    }
    groups
}

fn kerning_groups() -> Vec<Vec<String>> {
    KERNING_GROUPS.iter().map(|group| group.iter().map(|name| (*name).to_owned()).collect()).collect()
}

fn kernings(app: &PhotocraftApp, id: LayerId) -> Vec<Kerning> {
    let text = super::super::text_layer(&app.session.active().unwrap().doc, id).unwrap();
    text.char_runs().into_iter().map(|run| run.style.kerning).collect()
}

fn named(row: &ListRow) -> bool {
    row.name == "Metrics" || row.name == "Optical"
}

#[test]
fn the_size_list_starts_with_a_greyed_other_row_that_sets_nothing() {
    let (app, _) = one_layer();
    let mut h = harness(app);
    open_presets(&mut h, "Font size");
    let list = whole_list(&mut h);
    let grouped = groups(&list);
    assert_eq!(grouped.first().map(Vec::as_slice), Some(&["Other".to_owned()][..]), "Other heads the list alone: {grouped:?}");
    assert!(list[0].disabled, "the Other row is greyed");
    assert!(list.len() > 2, "the sizes follow Other");
    for row in &list[1..] {
        assert_ne!(row.name, "Other", "one Other row");
        assert!(!row.disabled, "the size {} stays enabled", row.name);
    }

    let (revision, steps) = (h.state().session.active().unwrap().revision, h.state().session.active().unwrap().history.entries().len());
    scroll_to_top(&mut h);
    h.get_by_role_and_label(Role::ListBoxOption, "Other").click();
    h.run();
    assert_eq!(h.state().session.active().unwrap().revision, revision, "a click on Other edits nothing");
    assert_eq!(h.state().session.active().unwrap().history.entries().len(), steps, "a click on Other makes no history step");
}

#[test]
fn the_kerning_list_sets_0_apart_between_the_negative_and_positive_values() {
    for app in [one_layer().0, edited_layer()] {
        let mut h = harness(app);
        open_presets(&mut h, "Kerning");
        let list = whole_list(&mut h);
        assert_eq!(groups(&list), kerning_groups(), "the kerning list and its separators");
    }
}

#[test]
fn the_kerning_numbers_are_greyed_while_the_layer_is_only_selected() {
    let (app, id) = one_layer();
    let mut h = harness(app);
    open_presets(&mut h, "Kerning");
    let list = whole_list(&mut h);
    assert_eq!(list.iter().filter(|row| named(row)).count(), 2, "Metrics and Optical are listed");
    for row in &list {
        assert_eq!(row.disabled, !named(row), "{} while the layer is only selected", row.name);
    }

    // Optical stays live: a pick sets the layer's kerning (a new layer kerns by Metrics).
    assert!(kernings(h.state(), id).iter().all(|k| *k == Kerning::Metrics), "a new layer kerns by Metrics");
    scroll_to_top(&mut h);
    h.get_by_role_and_label(Role::ListBoxOption, "Optical").click();
    h.run();
    assert!(kernings(h.state(), id).iter().all(|k| *k == Kerning::Optical), "a pick of Optical sets the layer's kerning");
}

#[test]
fn every_kerning_row_is_enabled_while_the_text_is_edited_and_without_a_type_layer() {
    for (state, app) in [("edited", edited_layer()), ("no type layer", new_app())] {
        let mut h = harness(app);
        open_presets(&mut h, "Kerning");
        let list = whole_list(&mut h);
        let disabled: Vec<&str> = list.iter().filter(|row| row.disabled).map(|row| row.name.as_str()).collect();
        assert!(disabled.is_empty(), "every kerning row is enabled ({state}): {disabled:?}");
        assert!(list.len() > 2, "the kerning numbers are listed ({state})");
    }
}

#[test]
fn the_tracking_and_leading_lists_keep_their_rows_while_the_layer_is_only_selected() {
    let (app, _) = one_layer();
    let mut h = harness(app);
    open_presets(&mut h, "Tracking");
    let tracking = whole_list(&mut h);
    assert!(tracking.len() > 1, "the tracking values are listed");
    assert!(tracking.iter().all(|row| !row.disabled), "every tracking row stays enabled");
    h.key_press(egui::Key::Escape);
    h.run();

    open_presets(&mut h, "Leading");
    let leading = whole_list(&mut h);
    assert!(leading.iter().all(|row| row.name != "Other"), "the leading list gets no Other row");
    assert!(leading.iter().all(|row| !row.disabled), "every leading row stays enabled");
}
