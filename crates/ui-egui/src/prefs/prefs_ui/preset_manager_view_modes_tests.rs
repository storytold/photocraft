//! #26027: the Preset Manager's views. Tools offers Text Only, Small List and Large List and opens on Small List;
//! Contours offers all five and opens on Small Thumbnail. Each kind keeps its view while the app runs, the gear menu
//! and the dialog's `view` field set it, and the rows carry the thumbnails the views draw: a tool preset's tool icon, a
//! contour's curve.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::presets::PresetManagerView as V;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::*;

const GEAR: &str = "Preset Manager options";

fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default())
}

fn manager(app: &PhotocraftApp) -> &Manager {
    app.framework.dialogs.get::<Manager>().expect("the Preset Manager is open")
}

fn view(app: &PhotocraftApp, kind: &str) -> Option<V> {
    manager(app).view(&kind.to_string())
}

/// The views `kind` offers, as the dialog's fields report them.
fn offered(app: &PhotocraftApp, kind: &str) -> Value {
    let fields = manager(app).json_fields().expect("the manager reports its fields");
    fields["views"].as_array().unwrap().iter().find(|views| views["kind"] == kind).map(|views| views["offered"].clone()).unwrap_or(Value::Null)
}

fn set(app: &mut PhotocraftApp, id: DialogId, field: &str, value: Value) -> Result<(), String> {
    let ctx = app.ctx().clone();
    let set = app.framework.dialogs.set_json_field(&ctx, id, field, value);
    take(app, &ctx);
    set
}

#[test]
fn each_kind_opens_on_its_default_view_and_offers_its_views_in_order() {
    let mut app = app();
    open_manager(&mut app);
    assert_eq!(view(&app, "contours"), Some(V::SmallThumbnail));
    assert_eq!(view(&app, "tools"), Some(V::SmallList));
    assert_eq!(offered(&app, "contours"), json!(["text_only", "small_thumbnail", "large_thumbnail", "small_list", "large_list"]));
    assert_eq!(offered(&app, "tools"), json!(["text_only", "small_list", "large_list"]));
}

#[test]
fn each_kind_keeps_its_own_view_while_the_app_runs() {
    let mut app = app();
    let id = open_manager(&mut app);
    set(&mut app, id, "view", json!("large_list")).expect("Contours offers Large List");
    set(&mut app, id, "kind", json!("tools")).unwrap();
    assert_eq!(view(&app, "contours"), Some(V::LargeList), "Contours keeps the view it was changed to");
    assert_eq!(view(&app, "tools"), Some(V::SmallList), "changing Contours leaves Tools alone");
    assert!(set(&mut app, id, "view", json!("small_thumbnail")).is_err(), "Tools has no thumbnail views");
    set(&mut app, id, "view", json!("text_only")).expect("Tools offers Text Only");
    assert_eq!(view(&app, "contours"), Some(V::LargeList), "changing Tools leaves Contours alone");

    let ctx = app.ctx().clone();
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    assert!(app.framework.dialogs.get::<Manager>().is_none());
    open_manager(&mut app);
    assert_eq!(view(&app, "contours"), Some(V::LargeList), "a reopened manager shows Contours as it was left");
    assert_eq!(view(&app, "tools"), Some(V::TextOnly), "a reopened manager shows Tools as it was left");
}

#[test]
fn the_rows_carry_a_thumbnail_per_preset_and_a_contour_thumbnail_follows_its_curve() {
    let mut app = app();
    for kind in VIEW_KINDS {
        let (names, rows) = load_list(&mut app, kind);
        let rows = rows.unwrap_or_else(|| panic!("{kind} has thumbnail rows"));
        assert_eq!(rows.iter().map(|row| row.label.clone()).collect::<Vec<_>>(), names, "{kind}: one row per name, in order");
        assert!(rows.iter().all(|row| row.preview.is_some()), "{kind}: every row has a thumbnail");
        assert!(!rows.is_empty(), "{kind} lists presets");
    }
    let (names, rows) = load_list(&mut app, "contours");
    let key = |name: &str| {
        let at = names.iter().position(|each| each == name).unwrap_or_else(|| panic!("{name} is listed"));
        rows.as_ref().unwrap()[at].preview.as_ref().unwrap().paint.key()
    };
    assert_ne!(key("Linear"), key("Cone"), "two contours with different curves have different thumbnails");
    assert_ne!(key("Cone"), key("Gaussian"), "two contours with different curves have different thumbnails");

    // A user contour follows the standard ones, with its own thumbnail.
    app.run("layer.layerStyle.contours.new", json!({"contour": "Gaussian", "name": "My Gaussian"})).unwrap();
    let (names, rows) = load_list(&mut app, "contours");
    let rows = rows.expect("the user's contour keeps the thumbnails");
    assert_eq!(names.last().map(String::as_str), Some("My Gaussian"), "the user's contour is listed after the standard ones");
    assert!(rows.last().is_some_and(|row| row.preview.is_some()), "the user's contour has a thumbnail");
}

#[test]
fn a_tools_edit_uses_the_displayed_list_version() {
    for reordered in [false, true] {
        let mut app = app();
        app.session.presets_mut().tool_presets = ["brush", "crop"].map(|tool| ToolPreset { name: "Twin".into(), tool: tool.into(), options: json!({}) }).into();
        let ctx = app.ctx().clone();
        let id = open_manager(&mut app);
        show_tools(&mut app, &ctx);
        if reordered {
            app.session.presets_mut().tool_presets.swap(0, 1);
        }
        let mut expected = app.session.presets().tool_presets.clone();
        if !reordered {
            expected[0].name = "New name".into();
        }
        run_loaded_events(&mut app, id, "tools", [PresetEvent::rename(0, "New name")]);
        assert_eq!(app.session.presets().tool_presets, expected);
    }
}

#[test]
fn the_gear_menu_lists_the_kinds_views_in_order_and_a_pick_changes_only_that_kind() {
    let mut app = app();
    open_manager(&mut app);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    h.get_by_label(GEAR).click();
    h.run_steps(4);
    let tops: Vec<f32> =
        ["Text Only", "Small Thumbnail", "Large Thumbnail", "Small List", "Large List"].iter().map(|entry| h.get_by_label(entry).rect().top()).collect();
    assert!(tops.windows(2).all(|pair| pair[0] < pair[1]), "Contours' views, in the reference order: {tops:?}");
    h.get_by_label("Large Thumbnail").click();
    h.run_steps(4);
    assert_eq!(view(h.state(), "contours"), Some(V::LargeThumbnail), "the pick is Contours' view");
    assert_eq!(view(h.state(), "tools"), Some(V::SmallList), "Tools keeps its view");
}
