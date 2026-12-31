//! Properties › Type Options' OpenType rows (#31509): the Stylistic Sets menu (check marks, several at once, greyed where
//! the font lacks the set), the Figure list and the Position list, each with a greyed first row for mixed values. A
//! choice is one history step, Set Character Style, on every selected type layer. The positions are engine commands
//! (`type.openType.position.*`) that turn the font's own feature on and the other positions' off.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use photocraft_engine::type_extra_cmds::{NumeralsStyle, OpenTypePosition, POSITION_FEATURE_TAGS, feature_on, numerals_style_of, position_of};
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const FIGURE: &str = "Figure";
const POSITION: &str = "Position";
const SETS: &str = "Stylistic Sets";
const FIGURES: [&str; 5] = ["Default Figure", "Tabular Lining", "Proportional Oldstyle", "Proportional Lining", "Tabular Oldstyle"];
const POSITIONS: [&str; 5] = ["Default Position", "Superscript/Superior", "Subscript/Inferior", "Numerator", "Denominator"];

/// A new document with the Move tool, as in the measurements.
fn new_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.sync_views();
    app.ui.tool = crate::state::Tool::Move;
    app
}

/// `n` type layers in Inter, all selected.
fn layers(n: usize) -> (Box<PhotocraftApp>, Vec<LayerId>) {
    let mut app = new_app();
    let ids: Vec<LayerId> = (0..n)
        .map(|i| {
            let made = app.run("type.create", json!({"text": "Hello 0123", "font": "Inter", "size": 24, "x": 40, "y": 60 + i * 80})).unwrap();
            LayerId(made["layer"].as_u64().unwrap())
        })
        .collect();
    for (i, id) in ids.iter().enumerate() {
        app.run("layer.select", json!({"layer": id.0, "mode": if i == 0 { "replace" } else { "add" }})).unwrap();
    }
    (app, ids)
}

/// The Properties panel's type sections.
fn harness(app: Box<PhotocraftApp>) -> H {
    // Wait for the font scan: while it runs the panels repaint every 100 ms and `Harness::run` gives up.
    let _ = photocraft_text::shared();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(760.0, 1600.0)).with_max_steps(16).build_app(
        move |ui, app: &mut PhotocraftApp| {
            ui.set_width(340.0);
            super::type_properties(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

fn style(app: &PhotocraftApp, id: LayerId) -> photocraft_doc::text::CharStyle {
    super::super::text_layer(&app.session.active().unwrap().doc, id).unwrap().char_runs()[0].style.clone()
}

fn history(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

fn last_step(app: &PhotocraftApp) -> String {
    app.session.active().unwrap().history.current_label().to_string()
}

fn shown(h: &H, list: &str) -> String {
    h.get_by_role_and_label(Role::ComboBox, list).value().unwrap_or_default()
}

/// The rows of the open list, top to bottom: (label, greyed).
fn open_rows(h: &mut H, list: &str) -> Vec<(String, bool)> {
    h.get_by_role_and_label(Role::ComboBox, list).click();
    h.run();
    let mut rows: Vec<(String, bool, f32)> = h
        .query_all_by_role(Role::ListBoxOption)
        .map(|n| (n.accesskit_node().label().unwrap_or_default(), n.accesskit_node().is_disabled(), n.rect().top()))
        .collect();
    rows.sort_by(|a, b| a.2.total_cmp(&b.2));
    rows.into_iter().map(|(label, greyed, _)| (label, greyed)).collect()
}

fn pick(h: &mut H, list: &str, row: &str) {
    h.get_by_role_and_label(Role::ComboBox, list).click();
    h.run();
    h.get_by_role_and_label(Role::ListBoxOption, row).click();
    h.run();
}

/// Whether the face of `id`'s first run has stylistic set `n`, asked of the font engine.
fn font_has_set(app: &PhotocraftApp, id: LayerId, n: usize) -> bool {
    let st = style(app, id);
    photocraft_text::shared()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .fonts
        .style_has_feature(&st, photocraft_engine::type_extra_cmds::STYLISTIC_SET_TAGS[n - 1])
}

// ---------- Stylistic Sets ----------

#[test]
fn the_sets_menu_greys_the_sets_the_font_lacks() {
    let (app, ids) = layers(1);
    let _ = photocraft_text::shared();
    let has: Vec<bool> = (1..=20).map(|n| font_has_set(&app, ids[0], n)).collect();
    assert!(has.iter().any(|h| *h) && has.iter().any(|h| !*h), "the test font has some sets and lacks others: {has:?}");
    let entries = super::stylistic_set_entries(&app);
    assert_eq!(entries.len(), 20);
    let enabled: Vec<bool> = entries.iter().map(|e| e.is_enabled()).collect();
    assert_eq!(enabled, has, "a set is offered exactly where the font has it");
}

#[test]
fn several_sets_can_be_checked_at_once_from_the_menu() {
    let (app, ids) = layers(1);
    let have: Vec<usize> = (1..=20).filter(|n| font_has_set(&app, ids[0], *n)).take(2).collect();
    assert_eq!(have.len(), 2, "the test font has two sets");
    let steps = history(&app);
    let mut h = harness(app);
    for (i, n) in have.iter().enumerate() {
        h.get_by_label(SETS).click();
        h.run();
        h.get_by_label(&format!("Set {n}")).click();
        h.run();
        assert_eq!(history(h.state()), steps + i + 1, "one history step for a pick");
        assert_eq!(last_step(h.state()), "Set Character Style");
    }
    let st = style(h.state(), ids[0]);
    assert!(feature_on(&st, &format!("ss{:02}", have[0])) && feature_on(&st, &format!("ss{:02}", have[1])), "both sets are on");
    let checked: Vec<usize> = super::stylistic_set_entries(h.state()).iter().enumerate().filter(|(_, e)| e.is_checked()).map(|(i, _)| i + 1).collect();
    assert_eq!(checked, have, "the menu checks both");
    // A click on a checked set takes it off again.
    super::pick_stylistic_set(h.state_mut(), have[0]);
    let st = style(h.state(), ids[0]);
    assert!(!feature_on(&st, &format!("ss{:02}", have[0])) && feature_on(&st, &format!("ss{:02}", have[1])));
}

#[test]
fn a_set_the_font_lacks_is_not_set_by_a_pick() {
    let (mut app, ids) = layers(1);
    let lacking = (1..=20).find(|n| !font_has_set(&app, ids[0], *n)).expect("the test font lacks a set");
    let steps = history(&app);
    super::pick_stylistic_set(&mut app, lacking);
    assert!(!feature_on(&style(&app, ids[0]), &format!("ss{lacking:02}")));
    assert_eq!(history(&app), steps, "no history step");
}

// ---------- Figure ----------

#[test]
fn the_figure_list_has_the_five_styles_in_order_after_a_greyed_mixed_row() {
    let (app, _) = layers(1);
    let mut h = harness(app);
    assert_eq!(shown(&h, FIGURE), "Default Figure");
    let rows = open_rows(&mut h, FIGURE);
    let names: Vec<&str> = rows.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names[1..], FIGURES);
    assert!(rows[0].1, "the first row, for mixed values, is greyed: {rows:?}");
    assert!(rows[1..].iter().all(|(_, greyed)| !greyed), "{rows:?}");
}

#[test]
fn a_figure_pick_sets_every_selected_type_layer_in_one_history_step() {
    let (mut app, ids) = layers(2);
    let made = app.run("type.create", json!({"text": "Other", "font": "Inter", "size": 24, "x": 40, "y": 400})).unwrap();
    let other = LayerId(made["layer"].as_u64().unwrap());
    for (i, id) in ids.iter().enumerate() {
        app.run("layer.select", json!({"layer": id.0, "mode": if i == 0 { "replace" } else { "add" }})).unwrap();
    }
    let steps = history(&app);
    let mut h = harness(app);
    pick(&mut h, FIGURE, "Tabular Oldstyle");
    for id in &ids {
        assert_eq!(numerals_style_of(&style(h.state(), *id)), Some(NumeralsStyle::TabularOldstyle));
    }
    assert_eq!(numerals_style_of(&style(h.state(), other)), Some(NumeralsStyle::Default), "an unselected type layer keeps its figures");
    assert_eq!(history(h.state()), steps + 1, "one history step for the pick");
    assert_eq!(last_step(h.state()), "Set Character Style");
    assert_eq!(shown(&h, FIGURE), "Tabular Oldstyle");
}

// ---------- Position ----------

#[test]
fn the_position_list_has_the_five_positions_in_order_after_a_greyed_mixed_row() {
    let (app, _) = layers(1);
    let mut h = harness(app);
    assert_eq!(shown(&h, POSITION), "Default Position");
    let rows = open_rows(&mut h, POSITION);
    let names: Vec<&str> = rows.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names[1..], POSITIONS);
    assert!(rows[0].1, "the first row, for mixed values, is greyed: {rows:?}");
    assert!(rows[1..].iter().all(|(_, greyed)| !greyed), "{rows:?}");
}

#[test]
fn a_position_pick_turns_its_feature_on_and_the_other_positions_off() {
    let (app, ids) = layers(2);
    let steps = history(&app);
    let mut h = harness(app);
    pick(&mut h, POSITION, "Numerator");
    for id in &ids {
        let st = style(h.state(), *id);
        assert_eq!(position_of(&st), Some(OpenTypePosition::Numerator));
        let on: Vec<&str> = POSITION_FEATURE_TAGS.into_iter().filter(|tag| feature_on(&st, tag)).collect();
        assert_eq!(on, ["numr"]);
    }
    assert_eq!(history(h.state()), steps + 1, "one history step for the pick, for both layers");
    assert_eq!(last_step(h.state()), "Set Character Style");
    assert_eq!(shown(&h, POSITION), "Numerator");
    pick(&mut h, POSITION, "Subscript/Inferior");
    let st = style(h.state(), ids[0]);
    let on: Vec<&str> = POSITION_FEATURE_TAGS.into_iter().filter(|tag| feature_on(&st, tag)).collect();
    assert_eq!(on, ["subs", "sinf"], "the numerator went off");
    pick(&mut h, POSITION, "Default Position");
    let st = style(h.state(), ids[0]);
    assert!(POSITION_FEATURE_TAGS.into_iter().all(|tag| !feature_on(&st, tag)));
    assert_eq!(history(h.state()), steps + 3);
}

#[test]
fn the_positions_are_engine_commands() {
    let (mut app, ids) = layers(2);
    // Without the GUI: a named layer, the other untouched.
    for position in OpenTypePosition::ALL {
        let spec = photocraft_engine::commands::find(&format!("type.openType.position.{}", position.id())).expect("registered");
        assert_eq!(spec.label, position.label());
        let steps = history(&app);
        let out = app.session.execute(spec.id, json!({"layer": ids[0].0})).unwrap();
        assert_eq!(out["position"], position.id());
        assert_eq!(position_of(&style(&app, ids[0])), Some(position));
        assert_eq!(position_of(&style(&app, ids[1])), Some(OpenTypePosition::Default));
        assert_eq!(history(&app), steps + 1);
    }
    // A range sets only those characters.
    app.session.execute("type.openType.position.denominator", json!({"layer": ids[1].0, "range": [6, 10]})).unwrap();
    let text = super::super::text_layer(&app.session.active().unwrap().doc, ids[1]).unwrap();
    assert_eq!(photocraft_engine::type_extra_cmds::position_at(text, 0), Some(OpenTypePosition::Default));
    assert_eq!(photocraft_engine::type_extra_cmds::position_at(text, 7), Some(OpenTypePosition::Denominator));
    assert!(photocraft_engine::commands::find("type.openType.position.unknown").is_none());
}

#[test]
fn a_position_command_refuses_bad_parameters_without_a_change() {
    let (mut app, ids) = layers(1);
    let (steps, before) = (history(&app), style(&app, ids[0]));
    for bad in [json!({"layer": 999_999}), json!({"layer": "x"}), json!({"layers": []}), json!({"nope": 1})] {
        assert!(app.session.execute("type.openType.position.superior", bad.clone()).is_err(), "{bad}");
    }
    assert_eq!(history(&app), steps);
    assert_eq!(style(&app, ids[0]), before);
    // No document: an error, not a panic.
    let mut empty = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    assert!(empty.session.execute("type.openType.position.superior", json!({})).is_err());
}

// ---------- mixed values ----------

#[test]
fn layers_with_different_values_show_the_mixed_row() {
    let (mut app, ids) = layers(2);
    app.session.execute("type.openType.numerals.tabularLining", json!({"layer": ids[0].0})).unwrap();
    app.session.execute("type.openType.position.superior", json!({"layer": ids[1].0})).unwrap();
    assert_eq!(super::shown_figure(&app), None);
    assert_eq!(super::shown_position(&app), None);
    let h = harness(app);
    assert_eq!(shown(&h, FIGURE), "Mixed");
    assert_eq!(shown(&h, POSITION), "Mixed");
}

#[test]
fn runs_of_one_layer_with_different_values_show_the_mixed_row() {
    let (mut app, ids) = layers(1);
    app.session.execute("type.openType.position.numerator", json!({"layer": ids[0].0, "range": [0, 3]})).unwrap();
    app.session.execute("type.openType.numerals.proportionalLining", json!({"layer": ids[0].0, "range": [6, 10]})).unwrap();
    assert_eq!(super::shown_position(&app), None);
    assert_eq!(super::shown_figure(&app), None);
    // A pick makes them one value again.
    super::pick_position(&mut app, OpenTypePosition::Numerator);
    assert_eq!(super::shown_position(&app), Some(OpenTypePosition::Numerator));
}

#[test]
fn a_numerals_style_the_figure_list_does_not_offer_shows_the_mixed_row() {
    let (mut app, ids) = layers(1);
    app.session.execute("type.openType.numerals.lining", json!({"layer": ids[0].0})).unwrap();
    assert_eq!(super::shown_figure(&app), None, "Lining alone is a Type menu style, not one of the list's five");
}

// ---------- unchanged behaviour ----------

#[test]
fn a_position_leaves_the_scaled_superscript_and_the_other_features_alone() {
    let (mut app, ids) = layers(1);
    app.run("type.setStyle", json!({"layer": ids[0].0, "baseline": "superscript"})).unwrap();
    app.session.execute("type.openType.fractions", json!({"layer": ids[0].0, "on": true})).unwrap();
    app.session.execute("type.openType.numerals.tabularLining", json!({"layer": ids[0].0})).unwrap();
    let before = style(&app, ids[0]);
    super::pick_position(&mut app, OpenTypePosition::Denominator);
    let after = style(&app, ids[0]);
    assert_eq!(after.baseline, before.baseline, "the Character panel's superscript is another setting");
    assert!(feature_on(&after, "frac"));
    assert_eq!(numerals_style_of(&after), Some(NumeralsStyle::TabularLining));
    assert_eq!((after.size_pt, after.font_family.clone(), after.color), (before.size_pt, before.font_family.clone(), before.color));
}

#[test]
fn type_options_keeps_its_anti_aliasing_and_orientation_rows() {
    let (app, _) = layers(1);
    let h = harness(app);
    assert_eq!(h.query_all_by_role_and_label(Role::ComboBox, "Anti-aliasing method").count(), 1);
    assert_eq!(h.query_all_by_role_and_label(Role::ComboBox, FIGURE).count(), 1);
    assert_eq!(h.query_all_by_role_and_label(Role::ComboBox, POSITION).count(), 1);
    assert_eq!(h.query_all_by_label(SETS).count(), 1);
}
