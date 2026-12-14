//! #14523: Image › Calculations' Blending list holds the reference application's modes in six
//! groups with a line between each group (with Darker Color and Lighter Color omitted until
//! #14513 adds them to the engine), and defaults to Multiply. Apply Image keeps its own list.

use craft::ui::patterns::form_dialogs::{Param, ParamKind};
use serde_json::json;

use super::channel_form;
use crate::PhotocraftApp;

/// The reference application's Calculations Blending groups, omitting Darker Color and Lighter
/// Color until the engine accepts them (#14513).
const GROUPS: [&[&str]; 6] = [
    &["Normal"],
    &["Darken", "Multiply", "Color Burn", "Linear Burn"],
    &["Lighten", "Screen", "Color Dodge", "Linear Dodge (Add)"],
    &["Overlay", "Soft Light", "Hard Light", "Vivid Light", "Linear Light", "Pin Light", "Hard Mix"],
    &["Add", "Subtract"],
    &["Difference", "Exclusion", "Divide"],
];

fn app_with_doc() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 24})).unwrap();
    app.sync_views();
    app
}

fn blending(app: &PhotocraftApp, command: &str) -> Param {
    let rows = crate::i18n::with_language(crate::i18n::Lang::EN, || channel_form(app, command).expect("the command has a form").0);
    rows.into_iter().find(|p| p.key == "blending").expect("the dialog has a Blending row")
}

/// `(key, label, heads a group)` of each mode of a blend row, and the mode it opens on.
fn modes(row: &Param) -> (Vec<(String, String, bool)>, Option<String>) {
    let ParamKind::Blend { modes, default, .. } = &row.kind else { panic!("Blending is a blend row, not {:?}", row.kind) };
    (modes.iter().map(|(e, l)| (e.key.clone(), l.as_str().to_owned(), e.is_group_head())).collect(), default.clone())
}

#[test]
fn calculations_blending_lists_the_reference_groups_in_order_with_lines_between() {
    let app = app_with_doc();
    let (list, default) = modes(&blending(&app, "image.calculations"));
    let labels: Vec<&str> = list.iter().map(|(_, l, _)| l.as_str()).collect();
    assert_eq!(labels, GROUPS.concat());
    // The row draws a line above every group head except the first entry.
    let heads: Vec<&str> = list.iter().skip(1).filter(|(_, _, head)| *head).map(|(_, l, _)| l.as_str()).collect();
    let want: Vec<&str> = GROUPS.iter().skip(1).map(|g| g[0]).collect();
    assert_eq!(heads, want, "group lines");
    assert_eq!(default.as_deref(), Some("multiply"));
}

#[test]
fn every_listed_calculations_blending_mode_is_accepted_by_the_engine() {
    let mut app = app_with_doc();
    let (list, _) = modes(&blending(&app, "image.calculations"));
    for (mode, _, _) in list {
        let res =
            app.run("image.calculations", json!({"source1": {"channel": "red"}, "source2": {"channel": "green"}, "blending": mode, "result": "newChannel"}));
        assert!(res.is_ok(), "engine rejected Calculations blending mode `{mode}`: {res:?}");
    }
}

/// Apply Image has its own list: the two whole-pixel modes the engine blends there but not yet in Calculations (#14513).
#[test]
fn apply_image_keeps_its_own_blending_list() {
    let app = app_with_doc();
    let (apply_image, _) = modes(&blending(&app, "image.applyImage"));
    let (calculations, _) = modes(&blending(&app, "image.calculations"));
    for key in ["darkerColor", "lighterColor"] {
        assert!(apply_image.iter().any(|(k, _, _)| k == key), "Apply Image lists {key}");
        assert!(!calculations.iter().any(|(k, _, _)| k == key), "Calculations does not list {key} yet");
    }
}
