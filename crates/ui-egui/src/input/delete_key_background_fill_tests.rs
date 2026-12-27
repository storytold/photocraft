//! #18438: Delete / Backspace with a selection on the Background opens Fill, not Clear.

use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog};
use craft::ui::runtime::commands::{CommandRef, EditCommands, FirePhase, FireSource, Fired};
use craft::ui::runtime::memory::{SaveKey, set_saved_value};
use egui::{Key, Modifiers};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::input::shortcut_dispatch::delete_key_command;
use crate::input::shortcut_dispatch::tests::{app_harness, tap};
use crate::state::Tool;

/// #11885: an explicit Delete binding to Edit › Clear must follow the menu even
/// when Clear is disabled. The independent Backspace binding still deletes layers.
#[test]
fn explicit_delete_binding_to_clear_keeps_the_active_layer() {
    let mut app = white_background();
    app.run("layer.new.layer", json!({"name": "Keep me"})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    app.session.edit_prefs(|prefs| {
        prefs.shortcuts.insert("edit.clear".into(), "Delete".into());
    });
    testing::shown(&mut app);
    assert!(!crate::menus::is_enabled(&app, "edit.clear"));
    testing::key(&mut app, Key::Delete, Modifiers::NONE);
    let st = app.session.active().unwrap();
    assert_eq!(st.active_layer, Some(id));
    assert_eq!(st.doc.layers.len(), 2);
    assert_eq!(st.doc.layer(id).unwrap().surface().unwrap().rgba(10, 10)[3], 1.0);

    app.run("select.rect", json!({"x": 0, "y": 0, "width": 50, "height": 50})).unwrap();
    testing::key(&mut app, Key::Delete, Modifiers::NONE);
    let surface = app.session.active().unwrap().doc.layer(id).unwrap().surface().unwrap();
    assert_eq!(surface.rgba(10, 10)[3], 0.0);
    assert_eq!(surface.rgba(60, 60)[3], 1.0);
    app.run("select.deselect", json!({})).unwrap();
    testing::key(&mut app, Key::Backspace, Modifiers::NONE);
    assert!(app.session.active().unwrap().doc.layer(id).is_none());
}

/// What a press of Delete or Backspace fires, run without a drawn window.
pub(super) fn press_delete(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    super::run_fired(app, &ctx, &[Fired::new(CommandRef::from(EditCommands::Delete), FireSource::Key, FirePhase::Press, 0.0)]);
}

fn white_background() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    app
}

fn app_with_background_selection() -> Box<PhotocraftApp> {
    let mut app = white_background();
    app.run("layer.new.layer", json!({"name": "Layer 1"})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    let bg = app.session.active().unwrap().doc.background().unwrap().id;
    app.run("layer.select", json!({"layer": bg.0})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 100, "height": 100})).unwrap();
    app
}

#[test]
fn delete_on_a_normal_layer_keeps_clear() {
    let mut app = white_background();
    app.run("layer.new.layer", json!({"name": "Layer 1"})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 100, "height": 100})).unwrap();
    assert_eq!(delete_key_command(&app, "edit.clear".into()), "edit.clear");
}

/// Indexed Color and Bitmap documents refuse Content-Aware, so Delete there keeps clearing the selection instead of
/// opening a Fill whose OK would fail.
#[test]
fn delete_on_an_indexed_background_keeps_clear() {
    let mut app = app_with_background_selection();
    app.run("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": false})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 100, "height": 100})).unwrap();
    assert_eq!(delete_key_command(&app, "edit.clear".into()), "edit.clear");

    let mut app = app_with_background_selection();
    app.run("image.mode.grayscale", json!({})).unwrap();
    app.run("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 100, "height": 100})).unwrap();
    assert_eq!(delete_key_command(&app, "edit.clear".into()), "edit.clear");
}

/// The fields of the open Fill dialog.
fn fill_fields(app: &PhotocraftApp) -> DialogFields {
    let dialog = app.framework.dialogs.open_dialogs().into_iter().rev().find(|d| d.key.as_deref() == Some(crate::fill_ui::COMMAND)).expect("Fill is open");
    app.framework.dialogs.get_by_id::<HostedParamDialog>(dialog.id).expect("a parameter dialog").fields().clone()
}

/// An earlier Fill remembered Pattern at 40 % Multiply, under the key the dialog remembers its values by
/// (`dialogs::params::memory_scope`).
fn remember_another_fill(app: &PhotocraftApp) {
    let mut saved = DialogFields::new();
    saved.set("contents", "pattern");
    saved.set("mode", "multiply");
    saved.set("opacity", 40.0);
    saved.set("preserveTransparency", true);
    set_saved_value::<Option<DialogFields>>(app.ctx(), &SaveKey::named(format!("photocraft.{}", crate::fill_ui::COMMAND)), Some(saved));
}

/// The Delete key opens Fill on Content-Aware, Color Adaptation on, Normal, 100 % and Preserve Transparency off, over
/// whatever an earlier Fill remembered. Cancelling it leaves no History step.
#[test]
fn delete_opens_fill_on_content_aware_over_remembered_values() {
    let app = app_with_background_selection();
    remember_another_fill(&app);
    let mut h = app_harness(app);
    let before = history_len(h.state());
    tap(&mut h, Key::Delete, Modifiers::NONE);
    let f = fill_fields(h.state());
    assert_eq!(f.text("contents"), Some("contentAware"));
    assert_eq!(f.bool("colorAdaptation"), Some(true));
    assert_eq!(f.text("mode"), Some("normal"));
    assert_eq!(f.number("opacity"), Some(100.0));
    assert_eq!(f.bool("preserveTransparency"), Some(false));
    tap(&mut h, Key::Escape, Modifiers::NONE);
    assert!(!fill_is_open(h.state()), "Escape closed Fill");
    assert_eq!(history_len(h.state()), before);
}

/// Edit › Fill keeps its own opening on the Background: the remembered values.
#[test]
fn edit_fill_on_the_background_keeps_its_opening_values() {
    let mut app = app_with_background_selection();
    remember_another_fill(&app);
    crate::fill_ui::open(&mut app);
    let f = fill_fields(&app);
    assert_eq!((f.text("contents"), f.number("opacity")), (Some("pattern"), Some(40.0)));
}

fn fill_is_open(app: &PhotocraftApp) -> bool {
    app.framework.dialogs.open_dialogs().iter().any(|d| d.key.as_deref() == Some(crate::fill_ui::COMMAND))
}

fn history_len(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

fn background_pixels(app: &PhotocraftApp) -> Vec<f32> {
    let doc = &app.session.active().unwrap().doc;
    doc.background().unwrap().surface().unwrap().read_region(doc.bounds())
}

#[test]
fn confirming_delete_fill_matches_the_direct_content_aware_command() {
    let marked_background = || {
        let mut app = white_background();
        app.run("select.rect", json!({"x": 190, "y": 140, "width": 8, "height": 8})).unwrap();
        app.run("edit.fill", json!({"contents": "black"})).unwrap();
        app
    };
    let mut direct = marked_background();
    direct.run("edit.fill", json!({"contents": "contentAware", "colorAdaptation": true})).unwrap();

    let mut app = marked_background();
    let before = background_pixels(&app);
    press_delete(&mut app);
    let dialog = app.framework.dialogs.open_dialogs().into_iter().find(|d| d.key.as_deref() == Some(crate::fill_ui::COMMAND)).expect("Delete opened Fill");
    crate::dialogs::testing::confirm(&mut app, dialog.id).unwrap();

    let after = background_pixels(&app);
    assert!(before != after, "confirming Fill changes the Background pixels");
    assert!(after == background_pixels(&direct), "the dialog produces the same Background pixels as Fill");
    assert_eq!(app.session.active().unwrap().history.entries(), direct.session.active().unwrap().history.entries());
}

#[test]
fn background_without_selection_or_with_a_channel_target_keeps_its_existing_key_command() {
    assert_eq!(delete_key_command(&white_background(), "edit.clear".into()), "layer.delete");
    let mut app = app_with_background_selection();
    app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    assert_eq!(delete_key_command(&app, "edit.clear".into()), "layer.delete");
    app.run("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    app.run("channel.new", json!({"name": "Alpha", "fill": "selection"})).unwrap();
    assert!(matches!(app.session.active().unwrap().channel_view.target, photocraft_engine::channel_cmds::ChannelTarget::Alpha(_)));
    assert_eq!(delete_key_command(&app, "edit.clear".into()), "edit.clear");
}

#[test]
fn custom_clear_shortcut_matches_menu_clear_on_a_background_selection() {
    let mut expected = app_with_background_selection();
    expected.run("tools.setColors", json!({ "background": "#00ff00" })).unwrap();
    let ctx = expected.ctx().clone();
    crate::menus::invoke(&mut expected, &ctx, "edit.clear", json!({})).unwrap();
    assert!(!fill_is_open(&expected));
    let doc = &expected.session.active().unwrap().doc;
    assert_eq!(&doc.background().unwrap().surface().unwrap().pixel(150, 150)[..3], &[0.0, 1.0, 0.0]);

    let mut app = app_with_background_selection();
    app.run("tools.setColors", json!({ "background": "#00ff00" })).unwrap();
    app.session.edit_prefs(|prefs| {
        prefs.shortcuts.insert("edit.clear".into(), "Shift+F9".into());
    });
    let expected_pixels = background_pixels(&expected);
    assert!(background_pixels(&app) != expected_pixels, "menu Clear changed the selected pixels");

    testing::shown(&mut app);
    testing::key(&mut app, Key::F9, Modifiers::SHIFT);
    assert!(!fill_is_open(&app), "Clear must not open the Delete key's Fill dialog");
    assert!(background_pixels(&app) == expected_pixels, "the shortcut clears the same pixels as the menu");
    assert_eq!(app.session.active().unwrap().history.entries(), expected.session.active().unwrap().history.entries());
}

/// The path tools own Delete, also one held with its letter from Brush: it deletes the selected path or anchors, so a
/// selection on the Background does not open Fill under them. With another tool a selected path does not matter.
#[test]
fn delete_belongs_to_the_active_path_tool() {
    let mut app = app_with_background_selection();
    app.run("path.set", json!({"name": "Saved", "path": {"subpaths": [{"closed": true, "knots": [{"anchor": [180.0, 130.0]}, {"anchor": [220.0, 170.0]}]}]}}))
        .unwrap();
    app.ui.selected_path = Some("Saved".into());
    app.ui.tool = Tool::Move;
    assert_eq!(delete_key_command(&app, "edit.clear".into()), crate::fill_ui::COMMAND);

    for tool in [Tool::Pen, Tool::FreeformPen, Tool::CurvaturePen, Tool::AddAnchorPoint, Tool::DeleteAnchorPoint, Tool::PathSelection, Tool::DirectSelection] {
        app.ui.tool = tool;
        assert_eq!(delete_key_command(&app, "edit.clear".into()), "edit.clear", "{tool:?}");
    }
    app.ui.tool = Tool::Pen;
    app.ui.spring = Some(crate::input::spring_tools::Spring {
        previous: Tool::Brush,
        tool: Tool::Pen,
        keys: vec!['P'],
        commands: vec![],
        since: 0.0,
        up: None,
        used: false,
        released: false,
        commits_pencil_normal: false,
    });
    assert_eq!(delete_key_command(&app, "edit.clear".into()), "edit.clear", "held");
}
