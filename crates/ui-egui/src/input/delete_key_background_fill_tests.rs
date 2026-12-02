//! #18438: Delete and Backspace open the Fill dialog for a Background pixel selection.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use serde_json::json;

use super::tests::{app_harness, tap};
use crate::PhotocraftApp;

fn background() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    app.run("tools.setColors", json!({"background": "#ff0000"})).unwrap();
    let st = app.session.active().unwrap();
    assert!(st.doc.is_background(st.active_layer.unwrap()));
    app
}

fn fill_dialog(app: &PhotocraftApp) -> Option<DialogId> {
    app.framework.dialogs.open_dialogs().into_iter().find(|d| d.key.as_deref() == Some(crate::fill_ui::COMMAND)).map(|d| d.id)
}

fn with_canvas_hovered(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = app_harness(app);
    h.hover_at(h.state().last_canvas_rect.center());
    h.run_steps(2);
    h
}

fn pixel(app: &PhotocraftApp, x: i32, y: i32) -> Vec<f32> {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().pixel(x, y)
}

fn pixels(app: &PhotocraftApp) -> Vec<f32> {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(st.doc.bounds())
}

fn mark_pixel_selection(app: &mut PhotocraftApp) {
    app.run("select.rect", json!({"x": 190, "y": 140, "width": 8, "height": 8})).unwrap();
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
}

#[test]
fn background_delete_and_backspace_open_content_aware_fill_and_escape_preserves_layers() {
    let mut app = background();
    let id = crate::fill_ui::open(&mut app);
    crate::dialogs::testing::show(&mut app);
    let ctx = app.ctx().clone();
    for (key, value) in [("contents", json!("white")), ("mode", json!("multiply")), ("opacity", json!(37.0))] {
        app.framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
    }
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    mark_pixel_selection(&mut app);

    let mut h = with_canvas_hovered(app);
    let before = pixels(h.state());
    let before_history = h.state().session.active().unwrap().history.entries();
    for key in [Key::Delete, Key::Backspace] {
        tap(&mut h, key, Modifiers::NONE);
        let id = fill_dialog(h.state()).expect("the keyboard opened Fill");
        let app = h.state_mut();
        let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields();
        assert_eq!(fields.text("contents"), Some("contentAware"));
        assert_eq!(fields.bool("colorAdaptation"), Some(true));
        assert_eq!(fields.text("mode"), Some("normal"));
        assert_eq!(fields.number("opacity"), Some(100.0));
        assert_eq!(fields.bool("preserveTransparency"), Some(false));
        assert!(app.framework.dialogs.set_json_field(&ctx, id, "preserveTransparency", json!(true)).is_err(), "Preserve Transparency is disabled");
        tap(&mut h, Key::Escape, Modifiers::NONE);
        assert!(fill_dialog(h.state()).is_none());
        assert!(pixels(h.state()) == before, "Escape preserves every Background pixel");
        let st = h.state().session.active().unwrap();
        assert_eq!(st.history.entries(), before_history);
        assert!(st.doc.selection.is_some());
    }

    let app = h.state_mut();
    let id = crate::fill_ui::open(app);
    crate::dialogs::testing::show(app);
    let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields();
    assert_eq!(fields.text("contents"), Some("white"));
    assert_eq!(fields.text("mode"), Some("multiply"));
    assert_eq!(fields.number("opacity"), Some(37.0));
}

#[test]
fn background_delete_confirm_runs_fill_and_menu_clear_uses_background_color() {
    let mut direct = background();
    mark_pixel_selection(&mut direct);
    direct.run("edit.fill", json!({"contents": "contentAware", "colorAdaptation": true})).unwrap();

    let mut app = background();
    mark_pixel_selection(&mut app);
    let before = pixel(&app, 193, 143);
    let mut h = with_canvas_hovered(app);
    tap(&mut h, Key::Delete, Modifiers::NONE);
    let id = fill_dialog(h.state()).expect("the keyboard opened Fill");
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    assert_ne!(pixel(h.state(), 193, 143), before);
    assert!(pixels(h.state()) == pixels(&direct), "the dialog produces the same Background pixels as Fill");
    assert_eq!(h.state().session.active().unwrap().history.entries(), direct.session.active().unwrap().history.entries());

    let app = h.state_mut();
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "edit.clear", json!({})).unwrap();
    assert!(fill_dialog(app).is_none());
    assert_eq!(&pixel(app, 193, 143)[..3], &[1.0, 0.0, 0.0]);
    assert_eq!(app.session.active().unwrap().history.entries().last().map(String::as_str), Some("Clear"));
}

#[test]
fn custom_clear_shortcut_matches_menu_clear_on_a_background_selection() {
    let mut expected = background();
    mark_pixel_selection(&mut expected);
    let ctx = expected.ctx().clone();
    crate::menus::invoke(&mut expected, &ctx, "edit.clear", json!({})).unwrap();
    assert_eq!(&pixel(&expected, 193, 143)[..3], &[1.0, 0.0, 0.0]);

    let mut app = background();
    mark_pixel_selection(&mut app);
    app.session.edit_prefs(|prefs| {
        prefs.shortcuts.insert("edit.clear".into(), "Shift+F9".into());
    });
    let mut h = with_canvas_hovered(app);
    assert_eq!(&pixel(h.state(), 193, 143)[..3], &[0.0, 0.0, 0.0]);
    tap(&mut h, Key::F9, Modifiers::SHIFT);

    assert!(fill_dialog(h.state()).is_none());
    assert!(pixels(h.state()) == pixels(&expected), "the shortcut clears exactly the same pixels as the menu");
    assert_eq!(h.state().session.active().unwrap().history.entries(), expected.session.active().unwrap().history.entries());
}

#[test]
fn delete_on_an_ordinary_pixel_layer_clears_the_selection_to_transparency() {
    let mut app = background();
    app.run("layer.new.layer", json!({"name": "Paint"})).unwrap();
    mark_pixel_selection(&mut app);
    let mut h = with_canvas_hovered(app);
    for key in [Key::Delete, Key::Backspace] {
        h.state_mut().run("edit.fill", json!({"contents": "black"})).unwrap();
        assert_eq!(pixel(h.state(), 193, 143)[3], 1.0);
        tap(&mut h, key, Modifiers::NONE);
        assert!(fill_dialog(h.state()).is_none());
        assert_eq!(pixel(h.state(), 193, 143)[3], 0.0);
        assert_eq!(h.state().session.active().unwrap().history.entries().last().map(String::as_str), Some("Clear"));
    }
}

#[test]
fn background_without_selection_or_with_a_channel_target_keeps_its_existing_key_command() {
    let mut app = background();
    assert_eq!(super::delete_key_command(&app, "edit.clear".into()), "layer.delete");
    mark_pixel_selection(&mut app);
    app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    assert_eq!(super::delete_key_command(&app, "edit.clear".into()), "edit.clear");
    app.run("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    app.run("channel.new", json!({"name": "Alpha", "fill": "selection"})).unwrap();
    assert!(matches!(app.session.active().unwrap().channel_view.target, photocraft_engine::channel_cmds::ChannelTarget::Alpha(_)));
    assert_eq!(super::delete_key_command(&app, "edit.clear".into()), "edit.clear");
}

#[test]
fn a_background_selection_with_a_saved_path_selected_keeps_the_path_tool_clear_fallback() {
    let mut app = background();
    mark_pixel_selection(&mut app);
    app.run(
        "path.set",
        json!({"name": "Saved", "path": {"subpaths": [{"closed": true, "knots": [
            {"anchor": [180.0, 130.0]}, {"anchor": [220.0, 130.0]}, {"anchor": [220.0, 170.0]}, {"anchor": [180.0, 170.0]}
        ]}]}}),
    )
    .unwrap();
    app.ui.tool = crate::state::Tool::Pen;
    app.ui.selected_path = Some("Saved".into());
    assert_eq!(super::delete_key_command(&app, "edit.clear".into()), "edit.clear");

    app.ui.selected_path = Some("Missing".into());
    assert_eq!(super::delete_key_command(&app, "edit.clear".into()), crate::fill_ui::COMMAND);

    app.ui.selected_path = Some("Saved".into());
    app.ui.tool = crate::state::Tool::Move;
    assert_eq!(super::delete_key_command(&app, "edit.clear".into()), crate::fill_ui::COMMAND);
}
