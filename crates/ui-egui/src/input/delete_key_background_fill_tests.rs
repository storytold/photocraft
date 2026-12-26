//! #18438: Delete / Backspace with a selection on the Background opens Fill, not Clear.

use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog};
use craft::ui::runtime::memory::{SaveKey, set_saved_value};
use egui::{Key, Modifiers};
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::delete_key_command;
use crate::input::shortcut_dispatch::tests::{app_harness, tap};
use crate::state::Tool;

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
fn delete_on_background_with_a_selection_opens_fill() {
    let app = app_with_background_selection();
    assert_eq!(delete_key_command(&app, "edit.clear".into()), crate::fill_ui::COMMAND);
}

#[test]
fn delete_on_a_normal_layer_keeps_clear() {
    let mut app = white_background();
    app.run("layer.new.layer", json!({"name": "Layer 1"})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 100, "height": 100})).unwrap();
    assert_eq!(delete_key_command(&app, "edit.clear".into()), "edit.clear");

    let alpha = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().pixel(150, 150)[3]
    };
    let mut h = app_harness(app);
    h.hover_at(h.state().last_canvas_rect.center());
    h.run_steps(2);
    for key in [Key::Delete, Key::Backspace] {
        h.state_mut().run("edit.fill", json!({"contents": "black"})).unwrap();
        assert_eq!(alpha(h.state()), 1.0);
        tap(&mut h, key, Modifiers::NONE);
        assert!(!fill_is_open(h.state()));
        assert_eq!(alpha(h.state()), 0.0);
        assert_eq!(h.state().session.active().unwrap().history.entries().last().map(String::as_str), Some("Clear"));
    }
}

/// Indexed Color and Bitmap documents refuse Content-Aware, so Delete there keeps clearing the selection instead of
/// opening a Fill whose OK would fail.
#[test]
fn delete_on_an_indexed_or_bitmap_background_keeps_clear() {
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

#[test]
fn delete_key_command_passes_other_commands_through() {
    let app = app_with_background_selection();
    assert_eq!(delete_key_command(&app, "layer.delete".into()), "layer.delete");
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
/// whatever an earlier Fill remembered.
#[test]
fn delete_opens_fill_on_content_aware_over_remembered_values() {
    let app = app_with_background_selection();
    remember_another_fill(&app);
    let mut h = app_harness(app);
    tap(&mut h, Key::Delete, Modifiers::NONE);
    let f = fill_fields(h.state());
    assert_eq!(f.text("contents"), Some("contentAware"));
    assert_eq!(f.bool("colorAdaptation"), Some(true));
    assert_eq!(f.text("mode"), Some("normal"));
    assert_eq!(f.number("opacity"), Some(100.0));
    assert_eq!(f.bool("preserveTransparency"), Some(false));
}

/// Edit › Fill keeps its own opening: the default Contents on the Background, and the remembered values once there are
/// some.
#[test]
fn edit_fill_on_the_background_keeps_its_opening_values() {
    let mut app = app_with_background_selection();
    crate::fill_ui::open(&mut app);
    assert_eq!(fill_fields(&app).text("contents"), Some("contentAware"), "the default Contents (#14642)");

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

/// Backspace is Delete's other key: it opens Fill the same way.
#[test]
fn backspace_on_background_with_a_selection_opens_fill() {
    let mut h = app_harness(app_with_background_selection());
    tap(&mut h, Key::Backspace, Modifiers::NONE);
    assert!(fill_is_open(h.state()));
    assert_eq!(fill_fields(h.state()).text("contents"), Some("contentAware"));
}

/// Cancelling the dialog the key opened changes nothing: no History step.
#[test]
fn escape_on_the_delete_fill_dialog_leaves_no_history_step() {
    let mut h = app_harness(app_with_background_selection());
    let before = history_len(h.state());
    tap(&mut h, Key::Delete, Modifiers::NONE);
    assert!(fill_is_open(h.state()));
    tap(&mut h, Key::Escape, Modifiers::NONE);
    assert!(!fill_is_open(h.state()), "Escape closed Fill");
    assert_eq!(history_len(h.state()), before);
}

/// Edit › Clear is not the key: it still clears at once, with no dialog.
#[test]
fn edit_clear_on_the_background_still_clears_without_fill() {
    let mut app = app_with_background_selection();
    let before = history_len(&app);
    app.run("edit.clear", json!({})).unwrap();
    assert!(!fill_is_open(&app));
    assert!(history_len(&app) > before, "Clear made a History step");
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

    let mut h = app_harness(marked_background());
    h.hover_at(h.state().last_canvas_rect.center());
    h.run_steps(2);
    let before = background_pixels(h.state());
    tap(&mut h, Key::Delete, Modifiers::NONE);
    let dialog =
        h.state().framework.dialogs.open_dialogs().into_iter().find(|d| d.key.as_deref() == Some(crate::fill_ui::COMMAND)).expect("Delete opened Fill");
    crate::dialogs::testing::confirm(h.state_mut(), dialog.id).unwrap();

    let after = background_pixels(h.state());
    assert!(before != after, "confirming Fill changes the Background pixels");
    assert!(after == background_pixels(&direct), "the dialog produces the same Background pixels as Fill");
    assert_eq!(h.state().session.active().unwrap().history.entries(), direct.session.active().unwrap().history.entries());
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
    let mut h = app_harness(app);
    h.hover_at(h.state().last_canvas_rect.center());
    h.run_steps(2);
    let before = background_pixels(h.state());
    let expected_pixels = background_pixels(&expected);
    assert!(before != expected_pixels, "menu Clear changed the selected pixels");

    tap(&mut h, Key::F9, Modifiers::SHIFT);
    assert!(!fill_is_open(h.state()), "Clear must not open the Delete key's Fill dialog");
    assert!(background_pixels(h.state()) == expected_pixels, "the shortcut clears the same pixels as the menu");
    assert_eq!(h.state().session.active().unwrap().history.entries(), expected.session.active().unwrap().history.entries());
}

/// The path tools own Delete: it deletes the selected path or anchors, so a selection on the Background does not
/// open Fill under them.
#[test]
fn delete_under_a_path_tool_does_not_open_fill() {
    for tool in [Tool::Pen, Tool::PathSelection, Tool::DirectSelection] {
        let mut app = app_with_background_selection();
        app.ui.tool = tool;
        assert_eq!(delete_key_command(&app, "edit.clear".into()), "edit.clear", "{tool:?}");
        let mut h = app_harness(app);
        tap(&mut h, Key::Delete, Modifiers::NONE);
        assert!(!fill_is_open(h.state()), "{tool:?}");
    }
}

/// A path tool held with its letter from Brush is the active tool: Delete belongs to the path, so Fill stays closed.
#[test]
fn delete_under_a_held_path_tool_does_not_open_fill() {
    let mut app = app_with_background_selection();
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
    assert_eq!(delete_key_command(&app, "edit.clear".into()), "edit.clear");
}

#[test]
fn a_saved_path_keeps_delete_with_the_path_tool_and_allows_fill_with_move() {
    let mut app = app_with_background_selection();
    app.run(
        "path.set",
        json!({"name": "Saved", "path": {"subpaths": [{"closed": true, "knots": [
            {"anchor": [180.0, 130.0]}, {"anchor": [220.0, 130.0]}, {"anchor": [220.0, 170.0]}, {"anchor": [180.0, 170.0]}
        ]}]}}),
    )
    .unwrap();
    app.ui.tool = Tool::Pen;
    app.ui.selected_path = Some("Saved".into());
    assert_eq!(delete_key_command(&app, "edit.clear".into()), "edit.clear");

    app.ui.selected_path = Some("Missing".into());
    assert_eq!(delete_key_command(&app, "edit.clear".into()), "edit.clear");

    app.ui.selected_path = Some("Saved".into());
    app.ui.tool = Tool::Move;
    assert_eq!(delete_key_command(&app, "edit.clear".into()), crate::fill_ui::COMMAND);
}
