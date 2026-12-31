//! #29213: Fill Path's Contents has Content-Aware, greyed where it cannot fill (without a selection, and in Indexed
//! Color, Bitmap and Multichannel documents), with a Color Adaptation check box in an Options section.

use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::pen_dialogs::{self, FILL_CONTENTS};
use crate::PhotocraftApp;
use crate::smart_filter_dialog::tests::{cancel, confirm, newest, open_count, pass, set};

type H = Harness<'static, Box<PhotocraftApp>>;

/// An 80 x 60 layer, opaque red above y = 30 and empty below, with a Work Path from 20,10 to 60,50.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 60, "background": "transparent"})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 80, "height": 30})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    let knots = json!([[20, 10], [60, 10], [60, 50], [20, 50]]);
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": knots}]}})).unwrap();
    app
}

/// Selects 30,20 to 50,40, inside the path: half on the red, half on the empty area.
fn select(app: &mut PhotocraftApp) {
    app.run("select.rect", json!({"x": 30, "y": 20, "width": 20, "height": 20})).unwrap();
}

fn open(app: &mut PhotocraftApp) -> craft::ui::dialog::DialogId {
    pen_dialogs::open(app, "path.fill", "work");
    pass(app);
    newest(app)
}

fn close(app: &mut PhotocraftApp) {
    while open_count(app) > 0 {
        let top = newest(app);
        cancel(app, top);
    }
}

/// Whether the open dialog's Contents list takes Content-Aware.
fn choosable(app: &mut PhotocraftApp) -> bool {
    let id = open(app);
    let ctx = app.ctx().clone();
    let taken = app.framework.dialogs.set_json_field(&ctx, id, "contents", json!("contentAware")).is_ok();
    close(app);
    taken
}

fn contents(app: &PhotocraftApp) -> Option<String> {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(newest(app))?.fields().text("contents").map(str::to_string)
}

fn pixel(app: &PhotocraftApp, x: i32, y: i32) -> [u8; 4] {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y).map(|v| (v * 255.0).round() as u8)
}

#[test]
fn content_aware_is_the_first_entry_of_the_second_group_labelled_as_in_edit_fill() {
    let keys: Vec<&str> = FILL_CONTENTS.iter().map(|(key, _)| *key).collect();
    assert_eq!(keys[..5], ["foreground", "background", "color", "contentAware", "pattern"]);
    assert_eq!(FILL_CONTENTS[3], ("contentAware", "Content-Aware"));
    assert_eq!(FILL_CONTENTS[3], crate::dialogs::fill_ui::CONTENTS[3], "the label of Edit › Fill");
}

#[test]
fn it_is_greyed_without_a_selection_and_enabled_with_one() {
    let mut app = app();
    assert!(!choosable(&mut app), "no selection");
    assert!(app.run("path.fill", json!({"contents": "contentAware"})).is_err(), "and the command refuses it");
    select(&mut app);
    assert!(choosable(&mut app), "with a selection");
}

#[test]
fn it_is_greyed_in_indexed_bitmap_and_multichannel_documents_also_with_a_selection() {
    let cases: [&[&str]; 3] =
        [&["image.mode.indexedColor"], &["image.mode.grayscale", "image.mode.bitmap"], &["layer.flattenImage", "image.mode.multichannel"]];
    for convert in cases {
        let mut app = app();
        for command in convert {
            app.run(command, json!({})).unwrap_or_else(|e| panic!("{command}: {e}"));
        }
        select(&mut app);
        assert!(!choosable(&mut app), "{convert:?}");
        assert!(app.run("path.fill", json!({"contents": "contentAware"})).is_err(), "{convert:?}: the command refuses it too");
    }
}

#[test]
fn color_adaptation_shows_only_for_content_aware_and_starts_on() {
    let mut app = app();
    select(&mut app);
    let id = open(&mut app);
    let ctx = app.ctx().clone();
    let draw = |ui: &mut egui::Ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui);
    let mut h: H = Harness::builder().with_size(egui::vec2(900.0, 900.0)).with_context(ctx).build_ui_state(draw, app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    let shows = |h: &H, label: &str| h.query_all_by_label(label).next().is_some();
    assert!(!shows(&h, "Color Adaptation") && !shows(&h, "Options"), "with Foreground Color");
    set(h.state_mut(), id, "contents", json!("contentAware"));
    h.run_steps(4);
    assert!(shows(&h, "Color Adaptation") && shows(&h, "Options"));
    assert!(!shows(&h, "Custom Pattern"));
    let rows = ["Contents", "Options", "Color Adaptation", "Blending"];
    let tops = rows.map(|label| h.get_all_by_label(label).next().unwrap().rect().top());
    assert!(tops.is_sorted(), "Options stands between Contents and Blending: {tops:?}");
    let on = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().bool("colorAdaptation");
    assert_eq!(on, Some(true));
    for contents in ["pattern", "black", "history"] {
        set(h.state_mut(), id, "contents", json!(contents));
        h.run_steps(4);
        assert!(!shows(&h, "Color Adaptation"), "{contents}");
    }
}

/// On a layer that is red all over, with a blue square inside the selection and one inside the path only.
#[test]
fn ok_fills_the_selected_part_of_the_path_from_its_surroundings() {
    let mut app = app();
    for (rect, color) in [([0, 0, 80, 60], "#ff0000"), ([36, 26, 8, 8], "#0000ff"), ([22, 12, 6, 6], "#0000ff")] {
        app.run("select.rect", json!({"x": rect[0], "y": rect[1], "width": rect[2], "height": rect[3]})).unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": color})).unwrap();
    }
    select(&mut app);
    let before = app.session.active().unwrap().history.past_len();
    let id = open(&mut app);
    set(&mut app, id, "contents", json!("contentAware"));
    confirm(&mut app, id);
    assert_eq!(open_count(&app), 0);
    let (command, params): (String, Value) = app.session.journal.last().cloned().unwrap();
    assert_eq!((command.as_str(), &params["contents"], &params["colorAdaptation"]), ("path.fill", &json!("contentAware"), &json!(true)));
    let filled = pixel(&app, 40, 30);
    assert!(filled[0] > 200 && filled[2] < 50 && filled[3] == 255, "the selected blue square is red as its surroundings: {filled:?}");
    assert_eq!(pixel(&app, 25, 15), [0, 0, 255, 255], "inside the path, outside the selection");
    assert_eq!(app.session.active().unwrap().history.past_len(), before + 1);
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Fill Path"));
    open(&mut app);
    assert_eq!(contents(&app).as_deref(), Some("contentAware"), "remembered with a selection");
}

#[test]
fn a_remembered_content_aware_opens_as_foreground_color_without_a_selection() {
    let mut app = app();
    select(&mut app);
    let id = open(&mut app);
    set(&mut app, id, "contents", json!("contentAware"));
    confirm(&mut app, id);
    app.run("select.deselect", json!({})).unwrap();
    open(&mut app);
    assert_eq!(contents(&app).as_deref(), Some("foreground"));
}
