//! #14479: Image ▸ Apply Image's Blending dropdown lists the reference application's modes in its
//! order and with its names, a line above each group, and still starts at Multiply.
//! The reference list has 23 rows in six groups, Darker Color and Lighter Color included: the
//! engine blends them for Apply Image (#14478).
//!
//! Since #15449 the dialog is a framework parameter form and the row is a blend select
//! (`ParamKind::Blend`): the framework draws the group lines from the modes' Shift+Alt
//! positions, the same rule as every other blend list, and Add, which has no position, heads its
//! own group (`heads_group`).

use craft::ui::contract::Entry;
use craft::ui::patterns::blend_keys::{BlendKeyEntry, blend_entries};
use craft::ui::patterns::form_dialogs::{Param, ParamKind};
use craft::ui::runtime::env::Label;
use serde_json::json;

use super::channel_form;
use crate::PhotocraftApp;

/// The reference application's Apply Image Blending list, a group per row, as the command's keys.
const GROUPS: [&[&str]; 6] = [
    &["normal"],
    &["darken", "multiply", "colorBurn", "linearBurn", "darkerColor"],
    &["lighten", "screen", "colorDodge", "linearDodge", "lighterColor"],
    &["overlay", "softLight", "hardLight", "vividLight", "linearLight", "pinLight", "hardMix"],
    &["add", "subtract"],
    &["difference", "exclusion", "divide"],
];

/// The same groups as the reference application names them.
const GROUP_LABELS: [&[&str]; 6] = [
    &["Normal"],
    &["Darken", "Multiply", "Color Burn", "Linear Burn", "Darker Color"],
    &["Lighten", "Screen", "Color Dodge", "Linear Dodge (Add)", "Lighter Color"],
    &["Overlay", "Soft Light", "Hard Light", "Vivid Light", "Linear Light", "Pin Light", "Hard Mix"],
    &["Add", "Subtract"],
    &["Difference", "Exclusion", "Divide"],
];

fn flat(groups: &[&[&str]]) -> Vec<String> {
    groups.iter().flat_map(|g| g.iter().map(|s| (*s).to_string())).collect()
}

/// The rows `command` opens with on a fresh document made by `new`, with `steps` run on it first.
fn rows_on(command: &str, new: serde_json::Value, steps: &[(&str, serde_json::Value)]) -> Vec<Param> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", new).unwrap();
    for (id, params) in steps {
        app.run(id, params.clone()).unwrap();
    }
    app.sync_views();
    crate::i18n::with_language(crate::i18n::Lang::EN, || channel_form(&app, command).expect("the dialog opens on a document").0)
}

fn rows(command: &str) -> Vec<Param> {
    rows_on(command, json!({"width": 8, "height": 8}), &[])
}

fn row<'a>(rows: &'a [Param], key: &str) -> &'a Param {
    rows.iter().find(|p| p.key == key).unwrap_or_else(|| panic!("the dialog has a {key} row"))
}

/// The Blending row's modes and the mode it opens on.
fn blend(rows: &[Param]) -> (Vec<(BlendKeyEntry<String>, Label)>, Option<String>) {
    match &row(rows, "blending").kind {
        ParamKind::Blend { modes, default, .. } => (modes.clone(), default.clone()),
        other => panic!("Blending is a blend select, not {other:?}"),
    }
}

fn keys(modes: &[(BlendKeyEntry<String>, Label)]) -> Vec<String> {
    modes.iter().map(|(e, _)| e.key.clone()).collect()
}

fn names(modes: &[(BlendKeyEntry<String>, Label)]) -> Vec<String> {
    modes.iter().map(|(_, l)| l.as_str().to_string()).collect()
}

/// The modes in the reference order under their reference names, and the lines of the open list as the framework
/// builds its entries for this row (the rule every blend list uses): a separator above the head of each group.
#[test]
fn the_apply_image_list_is_the_reference_list_with_its_names_and_group_lines() {
    let (modes, default) = blend(&rows("image.applyImage"));
    assert_eq!(keys(&modes), flat(&GROUPS), "the modes, in the reference order");
    assert_eq!(names(&modes), flat(&GROUP_LABELS));
    assert_eq!(default.as_deref(), Some("multiply"));
    let entries_in: Vec<BlendKeyEntry<String>> = modes.iter().map(|(e, _)| e.clone()).collect();
    let entries: Vec<Entry<String>> = blend_entries(&entries_in, |e| Label::from(e.key.clone()));
    let mut lines = Vec::new();
    for (at, e) in entries.iter().enumerate() {
        if e.is_separator() {
            let before = entries[at - 1].value().cloned().unwrap_or_default();
            let after = entries[at + 1].value().cloned().unwrap_or_default();
            lines.push((before, after));
        }
    }
    let want: Vec<(String, String)> = GROUPS.windows(2).map(|w| (w[0][w[0].len() - 1].to_string(), w[1][0].to_string())).collect();
    assert_eq!(lines, want, "a line between each two groups, Hard Mix | Add included");
}

#[test]
fn every_listed_mode_blends_in_the_engine() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 4, "height": 4})).unwrap();
    app.sync_views();
    let rows = channel_form(&app, "image.applyImage").expect("the dialog opens on a document").0;
    for key in keys(&blend(&rows).0) {
        assert!(app.run("image.applyImage", json!({"blending": key})).is_ok(), "{key} is listed but the engine refuses it");
    }
}

/// A document layer named after one of the blending keys keeps its own name in Source layer, and
/// the Blending row keeps the mode's reference name: each row carries its own labels (#14479 review).
#[test]
fn a_layer_named_after_a_blend_key_leaves_both_lists_right() {
    let rows = rows_on(
        "image.applyImage",
        json!({"width": 8, "height": 8}),
        &[("edit.fill", json!({"color": "#c08040"})), ("layer.new.layer", json!({"name": "colorBurn"})), ("edit.fill", json!({"color": "#406080"}))],
    );
    match &row(&rows, "sourceLayer").kind {
        ParamKind::Choice { options, .. } => {
            let layer = options.iter().find(|(id, _)| id == "colorBurn").expect("the layer is offered");
            assert_eq!(layer.1.as_str(), "colorBurn", "by its own name");
            assert!(!options.iter().any(|(_, l)| l.as_str() == "Color Burn"), "and no blend-mode name leaks into Source layer");
        }
        other => panic!("Source layer is a plain select, not {other:?}"),
    }
    let (modes, _) = blend(&rows);
    let burn = modes.iter().find(|(e, _)| e.key == "colorBurn").expect("Color Burn is listed under its command key");
    assert_eq!(burn.1.as_str(), "Color Burn", "the Blending row shows the mode's reference name");
}
