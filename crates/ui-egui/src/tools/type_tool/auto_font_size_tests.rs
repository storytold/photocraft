//! #17394: automatic size is a read-only horizontal new-type default; explicit size choices belong to one open document.
use std::sync::Arc;

use craft::behavior::{CancelReason, EditEvent, GestureId, Mixed};
use craft::text::ui::character::CharacterChange;
use craft::text::ui::type_bar::TypeBarChange;
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp;
use crate::state::Tool;
use crate::tools::type_tool::{self, text_layer};

type H = Harness<'static, Box<PhotocraftApp>>;

fn app(zoom: f32, dpi: f32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.run("image.imageSize", json!({"resolution": dpi, "resample": "none"})).unwrap();
    app.ui.tool = Tool::Type;
    app.sync_views();
    app.ui.views[0].zoom = zoom;
    app
}

fn bar(app: Box<PhotocraftApp>) -> H {
    let _ = photocraft_text::shared();
    // Keep enough window height for the actual size-preset menu to be reachable.
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1600.0, 600.0)).build_app(
        |ui, app| {
            ui.horizontal(|ui| super::options_bar(app, ui));
        },
        app,
    );
    h.run_steps(4);
    h
}

/// One full app owns both the options bar and canvas, including the first fit and later zoom requests.
fn window(app: Box<PhotocraftApp>, zoom: f32) -> H {
    let _ = photocraft_text::shared();
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_context(ctx).with_size(egui::vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |_cc| app);
    h.run_steps(8);
    set_zoom(&mut h, zoom);
    h
}

fn set_zoom(h: &mut H, zoom: f32) {
    let ctx = h.ctx.clone();
    let (request, _reply) = crate::control::ControlRequest::new("ui.set", json!({"zoom": zoom}));
    assert!(matches!(crate::control::handle(h.state_mut(), &ctx, &request), crate::control::Reply::Done(_)));
    h.run_steps(32);
    assert!((h.state().current_zoom() - zoom).abs() < 0.0001, "the app shows the requested zoom");
}

fn canvas_click(h: &mut H) {
    let p = crate::canvas::testing::to_screen(h.state(), [120.0, 160.0]);
    h.hover_at(p);
    h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(2);
    h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(4);
}

fn field<'a>(h: &'a H) -> egui_kittest::Node<'a> {
    h.query_all_by_role(Role::SpinButton)
        .find(|node| node.accesskit_node().label().is_some_and(|label| label == "Set font size" || label == "Font size"))
        .expect("font size field")
}

fn shown(h: &H) -> f64 {
    field(h).accesskit_node().numeric_value().expect("numeric font size")
}

fn type_size(h: &mut H, size: &str) {
    field(h).click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text(size.into()));
    h.key_press(Key::Enter);
    h.run_steps(4);
}

#[test]
fn default_and_missing_saved_preference_enable_automatic_sizing() {
    use photocraft_engine::prefs::SavedPrefsExt;

    let mut app = app(0.5, 72.0);
    app.ui.tool_options.type_size = 77.0;
    assert_eq!(type_tool::TypeSnapshot::live(&app).options.type_size, 100.0, "a fresh session follows the zoom");
    app.run("prefs.set", json!({"path": "type.setDefaultFontSizeAutomatically", "value": false})).unwrap();
    assert_eq!(type_tool::TypeSnapshot::live(&app).options.type_size, 77.0, "turning it off uses the stored size");

    // A pre-feature file has Type settings but no automatic-size key. Loading it must replace the disabled choice.
    let invalid = app.session.load_prefs_json(r#"{"type":{"smartQuotes":false}}"#).unwrap();
    assert!(invalid.is_empty());
    assert!(!app.session.prefs().type_.smart_quotes);
    app.ui.views[0].zoom = 2.0;
    assert_eq!(type_tool::TypeSnapshot::live(&app).options.type_size, 25.0, "a migrated session follows the new zoom");
}

#[test]
fn all_measured_zoom_resolution_rows_round_to_whole_points() {
    for (zoom, dpi, expected) in [
        (1.0, 72.0, 50.0),
        (0.5, 72.0, 100.0),
        (2.0, 72.0, 25.0),
        (3.0, 72.0, 17.0),
        (0.6667, 72.0, 75.0),
        (0.3, 72.0, 167.0),
        (32.0, 72.0, 2.0),
        (1.0, 150.0, 24.0),
        (1.0, 300.0, 12.0),
        (0.25, 72.0, 200.0),
    ] {
        assert_eq!(super::automatic_size(zoom, dpi), expected, "zoom {zoom}, dpi {dpi}");
    }
    assert_eq!(super::automatic_size(f32::NAN, 0.0), 50.0);
    assert_eq!(super::automatic_size(f32::MIN_POSITIVE, 72.0), photocraft_engine::type_cmds::TYPE_SIZE_MAX_PT as f32);
    assert_eq!(super::automatic_size(32.0, 3000.0), 1.0);
}

#[test]
fn actual_bar_recomputes_before_click_without_mutating_document_or_stored_defaults() {
    let mut app = app(1.0, 72.0);
    app.ui.tool_options.type_size = 77.0;
    let source = Arc::clone(&app.session.active().unwrap().doc);
    let history = app.session.active().unwrap().history.past_len();
    let revision = app.session.active().unwrap().revision;
    let mut h = bar(app);
    for (zoom, expected) in [(1.0, 50.0), (0.5, 100.0), (3.0, 17.0)] {
        h.state_mut().ui.views[0].zoom = zoom;
        h.run_steps(4);
        assert_eq!(shown(&h), expected);
        assert_eq!(h.state().ui.tool_options.type_size, 77.0, "display does not replace the saved default");
        let st = h.state().session.active().unwrap();
        assert!(Arc::ptr_eq(&source, &st.doc));
        assert_eq!((st.revision, st.history.past_len()), (revision, history));
    }
    // Canvas size is absent from the formula, including a small document.
    h.state_mut().run("file.new", json!({"width": 200, "height": 200})).unwrap();
    h.run_steps(4);
    assert_eq!(shown(&h), 50.0);
}

#[test]
fn the_canvas_click_uses_the_size_shown_before_it() {
    let mut h = window(app(0.5, 300.0), 0.5);
    assert_eq!(shown(&h), 24.0);
    canvas_click(&mut h);
    let ed = h.state().ui.text_edit.as_ref().expect("new text edit");
    let t = text_layer(&h.state().session.active().unwrap().doc, LayerId(ed.layer)).unwrap();
    assert_eq!(t.char_runs()[0].style.size_pt, 24.0);
}

#[test]
fn a_view_command_zoom_refreshes_the_bar_and_character_panel_before_any_click() {
    let mut h = window(app(1.0, 72.0), 1.0);
    assert_eq!(shown(&h), 50.0);
    let character = crate::panels::region_versions::panel(h.state(), "character");
    let commands = h.state().commands_run;
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "view.zoomIn", json!({})).unwrap();
    h.run_steps(32);
    assert_eq!(h.state().commands_run, commands, "the zoom is not what refreshes the regions as a counted command");
    let expected = super::automatic_size(h.state().current_zoom(), 72.0);
    assert!(expected < 50.0, "the view zoomed in");
    assert_eq!(shown(&h), f64::from(expected), "the bar shows the size a click would create");
    assert_ne!(crate::panels::region_versions::panel(h.state(), "character"), character, "the Character panel runs again");
    assert!(h.state().ui.text_edit.is_none(), "nothing was clicked");
}

#[test]
fn typing_and_picking_sizes_override_only_their_document_until_close() {
    for preset in [false, true] {
        let mut h = window(app(1.0, 72.0), 1.0);
        let document = h.state().session.active_tracked().unwrap().source();
        let expected = if preset {
            field(&h).get_by_role_and_label(Role::Button, "Presets").click();
            h.run_steps(4);
            type_tool::canvas_tests::reveal(&mut h, "30 pt");
            h.get_by_label("30 pt").click();
            h.run_steps(4);
            30.0
        } else {
            type_size(&mut h, "30");
            30.0
        };
        assert_eq!(h.state().ui.type_size_overrides.get(&document), Some(&(expected as f32)));
        set_zoom(&mut h, 0.5);
        assert_eq!(shown(&h), expected);
        h.state_mut().run("file.new", json!({"width": 800, "height": 600})).unwrap();
        h.run_steps(8);
        set_zoom(&mut h, 1.0);
        assert_eq!(shown(&h), 50.0, "a new document computes independently");
        set_zoom(&mut h, 0.25);
        assert_eq!(shown(&h), 200.0);
        h.state_mut().run("document.activate", json!({"document": 0})).unwrap();
        h.run_steps(4);
        assert_eq!(shown(&h), expected, "returning restores this document's explicit size");
        canvas_click(&mut h);
        let ed = h.state().ui.text_edit.as_ref().expect("new explicit-size text");
        let text = text_layer(&h.state().session.active().unwrap().doc, LayerId(ed.layer)).unwrap();
        assert_eq!(text.char_runs()[0].style.size_pt, expected as f32, "the click uses the per-document choice");
        type_tool::commit(h.state_mut());
        h.state_mut().run("file.close", json!({"save": false})).unwrap();
        assert!(!h.state().ui.type_size_overrides.contains_key(&document));
        h.run_steps(4);
        assert_eq!(shown(&h), 200.0);
    }
}

#[test]
fn actual_character_size_choice_is_authoritative_without_turning_other_edits_into_size_choices() {
    let app = app(1.0, 72.0);
    let _ = photocraft_text::shared();
    let ctx = app.ctx().clone();
    let mut h = Harness::builder()
        .with_context(ctx)
        .with_size(egui::vec2(760.0, 800.0))
        .with_max_steps(64)
        .build_app(|ui, app| type_tool::character_panel(app, ui, false), app);
    h.run_steps(4);
    let document = h.state().session.active_tracked().unwrap().source();
    h.get_by_role_and_label(Role::SpinButton, "Tracking").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text("80".into()));
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert!(!h.state().ui.type_size_overrides.contains_key(&document), "a tracking edit is not a size choice");
    type_size(&mut h, "30");
    assert_eq!(h.state().ui.type_size_overrides.get(&document), Some(&30.0));
    h.state_mut().ui.views[0].zoom = 0.5;
    h.run_steps(4);
    assert_eq!(super::new_type_size(h.state()), Some(30.0));
    assert_eq!(type_tool::create_params(h.state(), false, &type_tool::TypeSnapshot::live(h.state()))["size"], 30.0);
    h.state_mut().run("file.new", json!({"width": 800, "height": 600})).unwrap();
    h.run_steps(4);
    assert_eq!(super::new_type_size(h.state()), Some(50.0), "global default writeback does not override the new document");
    h.state_mut().run("document.activate", json!({"document": 0})).unwrap();
    assert_eq!(super::new_type_size(h.state()), Some(30.0));
}

#[test]
fn an_explicit_tool_preset_size_wins_but_font_only_presets_leave_the_document_automatic() {
    let mut app = app(0.5, 72.0);
    app.run("tool.presets.new", json!({"name": "Font only", "tool": "type", "options": {"toolOptions": {"type_font": "Inter"}}})).unwrap();
    crate::panels::preset_panels::select_tool_preset(&mut app, "Font only");
    assert_eq!(super::new_type_size(&app), Some(100.0));
    assert!(app.ui.type_size_overrides.is_empty());
    app.run("tool.presets.new", json!({"name": "Explicit size", "tool": "type", "options": {"toolOptions": {"type_size": 30.0}}})).unwrap();
    crate::panels::preset_panels::select_tool_preset(&mut app, "Explicit size");
    assert_eq!(super::new_type_size(&app), Some(30.0));
    app.ui.views[0].zoom = 2.0;
    assert_eq!(super::new_type_size(&app), Some(30.0));
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    assert_eq!(super::new_type_size(&app), Some(50.0));
    app.run("document.activate", json!({"document": 0})).unwrap();
    assert_eq!(super::new_type_size(&app), Some(30.0));
}

#[test]
fn disabled_preference_reset_and_unmeasured_tools_keep_stored_defaults() {
    let mut app = app(0.5, 300.0);
    app.ui.tool_options.type_size = 30.0;
    for tool in [Tool::VerticalType, Tool::HorizontalTypeMask, Tool::VerticalTypeMask] {
        app.ui.tool = tool;
        assert_eq!(super::new_type_size(&app), None);
        assert_eq!(type_tool::create_params(&app, false, &type_tool::TypeSnapshot::live(&app))["size"], 30.0);
    }
    app.ui.tool = Tool::Type;
    app.run("prefs.set", json!({"path": "type.setDefaultFontSizeAutomatically", "value": false})).unwrap();
    assert_eq!(super::new_type_size(&app), None);
    let mut h = bar(app);
    assert_eq!(shown(&h), 30.0);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "tool.reset", json!({})).unwrap();
    h.run_steps(4);
    assert_eq!(shown(&h), 50.0);
    assert_eq!(type_tool::create_params(h.state(), false, &type_tool::TypeSnapshot::live(h.state()))["size"], 50.0);
}

#[test]
fn active_layer_inheritance_and_existing_text_edits_keep_their_size() {
    let mut app = app(0.5, 300.0);
    let made = app.run("type.create", json!({"text": "Existing", "size": 60, "x": 50, "y": 100})).unwrap();
    let id = LayerId(made["layer"].as_u64().unwrap());
    assert_eq!(super::new_type_size(&app), None);
    assert_eq!(type_tool::create_params(&app, false, &type_tool::TypeSnapshot::live(&app))["size"], 60.0, "#17913 active-layer style wins");
    type_tool::commit_tests::edit_active(&mut app);
    assert_eq!(super::new_type_size(&app), None);
    let h = bar(app);
    assert_eq!(shown(&h), 60.0);
    assert_eq!(text_layer(&h.state().session.active().unwrap().doc, id).unwrap().char_runs()[0].style.size_pt, 60.0);
}

#[test]
fn cancelling_a_size_gesture_restores_automatic_behavior() {
    let mut app = app(1.0, 72.0);
    app.ui.tool_options.type_size = 77.0;
    let change = |size| TypeBarChange::Character(CharacterChange::Size(size));
    let id = GestureId::new(1);
    type_tool::values::apply_bar_events(
        &mut app,
        &[EditEvent::begin(id, Mixed::Same(change(50.0)), "Font size".into(), None), EditEvent::update(id, change(30.0))],
    );
    assert_eq!(super::new_type_size(&app), Some(30.0));
    type_tool::values::apply_bar_events(&mut app, &[EditEvent::cancel(id, CancelReason::Escape, Some(Mixed::Same(change(50.0))))]);
    assert_eq!(app.ui.tool_options.type_size, 77.0, "the computed Begin value is not the stored default");
    app.ui.views[0].zoom = 0.5;
    assert_eq!(super::new_type_size(&app), Some(100.0));
}

#[test]
fn the_type_preference_checkbox_has_its_tooltip_and_only_applies_on_ok() {
    let mut app = app(1.0, 72.0);
    crate::prefs_ui::open_preferences(&mut app, "type");
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1280.0, 800.0))
        .with_step_dt(1.0 / 60.0)
        .build_app(|ui, app| crate::dialogs::run(app, ui), app);
    h.run_steps(6);
    let checkbox = h.get_by_role_and_label(Role::CheckBox, "Set default font size automatically");
    let at = checkbox.rect().center();
    h.hover_at(at);
    h.run_steps(90);
    assert!(h.query_all_by_role(Role::Tooltip).any(|node| {
        node.accesskit_node().label().is_some_and(|text| text.contains("New type starts at a size that suits the document's resolution and the zoom."))
    }));
    h.get_by_role_and_label(Role::CheckBox, "Set default font size automatically").click();
    h.run_steps(4);
    assert!(h.state().session.prefs().type_.set_default_font_size_automatically, "the checkbox edits only the draft");
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);
    assert!(!h.state().session.prefs().type_.set_default_font_size_automatically);
}

#[test]
fn an_override_follows_the_open_instance_not_a_reopened_saved_id() {
    let mut app = app(0.5, 300.0);
    let document = app.session.active().unwrap().doc.id;
    let source = app.session.active_tracked().unwrap().source();
    type_tool::defaults::apply_defaults(&mut app, &json!({"size": 30.0}));
    app.run("layer.new.layer", json!({"name": "ordinary edit"})).unwrap();
    assert_eq!(app.session.active_tracked().unwrap().source(), source);
    assert_eq!(super::new_type_size(&app), Some(30.0), "an ordinary edit preserves the choice");
    let reopened = (**app.session.active().unwrap().doc()).clone();
    app.session.close(0).unwrap();
    app.session.add_document(reopened, None);
    assert_eq!(app.session.active().unwrap().doc.id, document, "the native document keeps its saved ID");
    assert_ne!(app.session.active_tracked().unwrap().source(), source);
    assert_eq!(super::new_type_size(&app), Some(24.0), "the replacement cannot read the closed instance's choice, even before sync");
    app.sync_views();
    assert!(!app.ui.type_size_overrides.contains_key(&source));
    assert_eq!(super::new_type_size(&app), Some(24.0));
}

#[test]
fn a_paragraph_creation_resolves_automatic_size_without_changing_existing_text_display_or_point_inheritance() {
    for explicit in [None, Some(30.0)] {
        let mut app = app(0.5, 300.0);
        app.ui.tool_options.type_size = 77.0;
        app.run("type.create", json!({"text": "Existing", "size": 60, "x": 50, "y": 100})).unwrap();
        if let Some(size) = explicit {
            type_tool::defaults::apply_defaults(&mut app, &json!({"size": size}));
        }
        let expected = explicit.unwrap_or(24.0);
        assert_eq!(super::new_type_size(&app), None, "the bar still displays existing text");
        let snapshot = type_tool::TypeSnapshot::live(&app);
        assert_eq!(type_tool::create_params(&app, false, &snapshot)["size"], 60.0, "point clicks still inherit active text");
        let mut params = type_tool::create_params(&app, true, &snapshot);
        assert_eq!(params["size"], expected, "a new paragraph uses zoom/resolution instead of the unrelated stored 77 pt");
        params["box"] = json!([200, 200, 200, 100]);
        let id = type_tool::create_layer(&mut app, params, None, &snapshot).unwrap();
        assert_eq!(text_layer(&app.session.active().unwrap().doc, LayerId(id)).unwrap().char_runs()[0].style.size_pt, expected);
    }
}

#[test]
fn a_size_chosen_while_automatic_sizing_is_off_remains_authoritative_when_it_is_reenabled() {
    let mut app = app(0.5, 300.0);
    type_tool::defaults::apply_defaults(&mut app, &json!({"size": 30.0}));
    app.run("prefs.set", json!({"path": "type.setDefaultFontSizeAutomatically", "value": false})).unwrap();
    type_tool::defaults::apply_defaults(&mut app, &json!({"size": 42.0}));
    assert_eq!(super::new_type_size(&app), None);
    assert_eq!(type_tool::TypeSnapshot::live(&app).options.type_size, 42.0, "preference-off creation keeps the stored size");
    app.run("prefs.set", json!({"path": "type.setDefaultFontSizeAutomatically", "value": true})).unwrap();
    assert_eq!(super::new_type_size(&app), Some(42.0), "the latest explicit choice replaces the earlier 30 pt");
}

#[test]
fn cancelling_an_off_preference_size_gesture_does_not_turn_automatic_state_into_an_override() {
    let mut app = app(0.5, 300.0);
    app.ui.tool_options.type_size = 77.0;
    app.run("prefs.set", json!({"path": "type.setDefaultFontSizeAutomatically", "value": false})).unwrap();
    let change = |size| TypeBarChange::Character(CharacterChange::Size(size));
    let id = GestureId::new(2);
    type_tool::values::apply_bar_events(
        &mut app,
        &[EditEvent::begin(id, Mixed::Same(change(77.0)), "Font size".into(), None), EditEvent::update(id, change(55.0))],
    );
    type_tool::values::apply_bar_events(&mut app, &[EditEvent::cancel(id, CancelReason::Escape, Some(Mixed::Same(change(77.0))))]);
    assert_eq!(app.ui.tool_options.type_size, 77.0);
    assert!(app.ui.type_size_overrides.is_empty(), "the cancelled choice restores automatic state even while the preference is off");
    app.run("prefs.set", json!({"path": "type.setDefaultFontSizeAutomatically", "value": true})).unwrap();
    assert_eq!(super::new_type_size(&app), Some(24.0));
}

#[test]
fn resetting_type_restores_automatic_creation_and_reset_all_clears_other_document_choices() {
    let mut app = app(0.5, 72.0);
    type_tool::defaults::apply_defaults(&mut app, &json!({"size": 30.0}));
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "tool.reset", json!({})).unwrap();
    assert_eq!(super::new_type_size(&app), Some(100.0));
    assert_eq!(type_tool::TypeSnapshot::live(&app).options.type_size, 100.0);
    type_tool::defaults::apply_defaults(&mut app, &json!({"size": 30.0}));
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    type_tool::defaults::apply_defaults(&mut app, &json!({"size": 42.0}));
    crate::menus::invoke(&mut app, &ctx, "tool.resetAll", json!({"confirmed": true})).unwrap();
    assert!(app.ui.type_size_overrides.is_empty());
    assert_eq!(super::new_type_size(&app), Some(50.0));
    app.run("document.activate", json!({"document": 0})).unwrap();
    assert_eq!(super::new_type_size(&app), Some(100.0));
}

#[test]
fn task_bar_style_changes_establish_a_choice_and_character_defaults_match_the_bar() {
    let mut app = app(0.5, 72.0);
    app.ui.tool_options.type_size = 77.0;
    assert_eq!(type_tool::values::character_values(&app).size, super::new_type_size(&app));
    let id = app.run("type.create", json!({"text": "Existing", "size": 60, "x": 50, "y": 100})).unwrap()["layer"].as_u64().unwrap();
    // The floating task bar uses apply with a target, without remember_defaults.
    type_tool::defaults::apply(&mut app, json!({"size": 42.0, "metricsAsShown": true}), None);
    assert_eq!(text_layer(&app.session.active().unwrap().doc, LayerId(id)).unwrap().char_runs()[0].style.size_pt, 42.0);
    app.run("layer.new.layer", json!({})).unwrap();
    assert_eq!(super::new_type_size(&app), Some(42.0));
    assert_eq!(type_tool::values::character_values(&app).size, Some(42.0));
}

#[test]
fn size_gestures_cannot_apply_their_terminal_value_to_another_document() {
    for cancel in [false, true] {
        let mut app = app(0.5, 72.0);
        app.ui.tool_options.type_size = 77.0;
        let change = |size| TypeBarChange::Character(CharacterChange::Size(size));
        let id = GestureId::new(19);
        type_tool::values::apply_bar_events(
            &mut app,
            &[EditEvent::begin(id, Mixed::Same(change(100.0)), "Size".into(), None), EditEvent::update(id, change(30.0))],
        );
        app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
        type_tool::defaults::apply_defaults(&mut app, &json!({"size": 42.0}));
        let terminal = if cancel {
            EditEvent::cancel(id, CancelReason::Escape, Some(Mixed::Same(change(100.0))))
        } else {
            EditEvent::commit(id, Mixed::Same(change(100.0)), change(30.0))
        };
        type_tool::values::apply_bar_events(&mut app, std::slice::from_ref(&terminal));
        assert_eq!(super::new_type_size(&app), Some(42.0));
        assert_eq!(app.ui.tool_options.type_size, 42.0);
        assert!(super::gesture_matches_document(&app, &terminal), "the terminal event removed its snapshot");
        app.run("document.activate", json!({"document": 0})).unwrap();
        assert_eq!(super::new_type_size(&app), Some(if cancel { 100.0 } else { 30.0 }));
    }
}

#[test]
fn new_window_creation_uses_its_device_pixel_zoom_and_keeps_explicit_choices() {
    let mut app = app(1.0, 72.0);
    app.ui.tool_options.type_size = 77.0;
    let document = app.session.active().unwrap().doc.id;
    let key = app.ui.extra_views.mint(document);
    app.ui.document_windows.new_window_for(&key, egui::Rect::from_min_size(egui::pos2(100.0, 80.0), egui::vec2(500.0, 400.0)));
    let mut view = app.ui.views[0].clone();
    view.zoom = 2.0;
    app.ui.extra_views.insert(key, view);
    let zoom = app.ui.extra_views.get(key).unwrap().zoom;
    assert_eq!(super::new_type_size(&app), Some(50.0), "the main view is unchanged");
    assert_eq!(type_tool::TypeSnapshot::at_zoom(&app, zoom).options.type_size, 25.0);
    type_tool::defaults::apply_defaults(&mut app, &json!({"size": 30.0}));
    assert_eq!(type_tool::TypeSnapshot::at_zoom(&app, zoom).options.type_size, 30.0);
    app.run("prefs.set", json!({"path": "type.setDefaultFontSizeAutomatically", "value": false})).unwrap();
    app.ui.tool_options.type_size = 77.0;
    assert_eq!(type_tool::TypeSnapshot::at_zoom(&app, zoom).options.type_size, 77.0);
}

#[test]
fn a_real_new_window_canvas_creates_type_at_its_own_zoom() {
    let mut app = app(1.0, 72.0);
    app.background_jobs = false;
    app.ui.panels.context_task_bar = false;
    app.ui.views[0].pending.clear();
    let document = app.session.active().unwrap().doc.id;
    let rect = egui::Rect::from_min_size(egui::pos2(100.0, 80.0), egui::vec2(500.0, 400.0));
    let key = app.ui.extra_views.mint(document);
    let window = app.ui.document_windows.new_window_for(&key, rect);
    let mut view = app.ui.views[0].clone();
    view.zoom = 2.0;
    view.center = [400.0, 300.0];
    view.pending.clear();
    app.ui.extra_views.insert(key, view);
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(900.0, 700.0)).build_ui_state(
        |ui, (app, ready): &mut (Box<PhotocraftApp>, bool)| {
            if *ready {
                // The main canvas also runs on every pass: it must not clear a
                // pending press owned by the document's independent window.
                egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| crate::canvas::testing::document_area(app, ui));
                crate::canvas::document_windows::extra_windows(app, ui);
            }
        },
        (app, false),
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.state_mut().1 = true;
    h.run_steps(8);
    let host = crate::canvas::CanvasHost { idx: 0, window: Some(window), view: key.view };
    let shown = craft::ui::canvas::ToolHost::shown_space(&h.ctx, host.canvas_id()).expect("the secondary canvas is shown");
    let start = shown.view.rect.center();
    let end = start + egui::vec2(60.0, 40.0);
    assert!(shown.view.rect.contains(end), "the complete drag stays on its canvas");
    h.event(egui::Event::PointerMoved(start));
    h.run_steps(2);
    h.event(egui::Event::PointerButton { pos: start, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    assert!(craft::ui::canvas::ToolHost::in_gesture(&h.ctx, host.canvas_id()), "the window canvas owns the press");
    assert!(!craft::ui::canvas::ToolHost::in_gesture(&h.ctx, crate::canvas::CanvasHost::main(0).canvas_id()), "the main canvas does not own it");
    h.event(egui::Event::PointerMoved(end));
    h.run_steps(2);
    h.event(egui::Event::PointerButton { pos: end, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(4);
    let state = h.state().0.session.active().unwrap();
    let edit = h.state().0.ui.text_edit.as_ref().expect("the window gesture created an editable text layer");
    let text = text_layer(&state.doc, LayerId(edit.layer)).unwrap();
    assert_eq!(text.char_runs()[0].style.size_pt, 25.0);
    // Working in the window made its view the document's front one, so `views[0]` holds that view now; the main view
    // is kept under its own key.
    let main = crate::canvas::document_windows::view_of(&h.state().0, crate::state::ViewKey::first(document)).expect("the main view");
    assert_eq!(main.zoom, 1.0, "creation did not borrow or rewrite the main view");
}

#[test]
fn cancelling_in_another_document_restores_only_the_still_owned_shared_default() {
    for automatic in [false, true] {
        for later in ["untouched", "same-size", "different-size", "font", "reset", "reset-vertical", "reset-mask", "reset-vertical-mask"] {
            let mut app = app(1.0, 72.0);
            app.ui.tool_options.type_size = 77.0;
            app.run("prefs.set", json!({"path": "type.setDefaultFontSizeAutomatically", "value": automatic})).unwrap();
            let change = |size| TypeBarChange::Character(CharacterChange::Size(size));
            let id = GestureId::new(27);
            let before = if automatic { 50.0 } else { 77.0 };
            let proposed = if later.starts_with("reset") { 50.0 } else { 30.0 };
            type_tool::values::apply_bar_events(
                &mut app,
                &[EditEvent::begin(id, Mixed::Same(change(before)), "Size".into(), None), EditEvent::update(id, change(proposed))],
            );
            app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
            let expected = match later {
                "same-size" => {
                    type_tool::defaults::apply_defaults(&mut app, &json!({"size": 30.0}));
                    30.0
                }
                "different-size" => {
                    type_tool::defaults::apply_defaults(&mut app, &json!({"size": 42.0}));
                    42.0
                }
                "font" => {
                    type_tool::defaults::apply_defaults(&mut app, &json!({"font": "Example Family"}));
                    77.0
                }
                "reset" | "reset-vertical" | "reset-mask" | "reset-vertical-mask" => {
                    app.ui.tool = match later {
                        "reset-vertical" => Tool::VerticalType,
                        "reset-mask" => Tool::HorizontalTypeMask,
                        "reset-vertical-mask" => Tool::VerticalTypeMask,
                        _ => Tool::Type,
                    };
                    let ctx = app.ctx().clone();
                    crate::menus::invoke(&mut app, &ctx, "tool.reset", json!({})).unwrap();
                    50.0
                }
                _ => 77.0,
            };
            let cancel = EditEvent::cancel(id, CancelReason::Escape, Some(Mixed::Same(change(before))));
            type_tool::values::apply_bar_events(&mut app, std::slice::from_ref(&cancel));
            assert_eq!(app.ui.tool_options.type_size, expected, "automatic={automatic}, later={later}");
            if later == "font" {
                assert_eq!(app.ui.tool_options.type_font, "Example Family");
            }
            app.run("prefs.set", json!({"path": "type.setDefaultFontSizeAutomatically", "value": false})).unwrap();
            assert_eq!(type_tool::TypeSnapshot::live(&app).options.type_size, expected, "preference-off creation uses the uncancelled shared default");
            assert!(super::gesture_matches_document(&app, &cancel), "the foreign cancellation also removes its saved gesture");
        }
    }
}
