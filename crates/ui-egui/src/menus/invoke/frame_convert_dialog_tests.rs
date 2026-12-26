//! #17323: Convert to Frame opens with the layer's name and current bounds.

use craft::ui::dialog::DialogId;
use egui::accesskit::Role;
use egui::{Key, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::new_layer_ui::testing::{fields, set, top};

const COMMAND: &str = "layer.frame.convert";
type H = Harness<'static, Box<PhotocraftApp>>;

fn dialog(text: bool) -> (H, DialogId, LayerId) {
    dialog_with(text, false)
}

/// `selected`: a selection smaller than the layer is active, which narrows its transform box.
fn dialog_with(text: bool, selected: bool) -> (H, DialogId, LayerId) {
    dialog_for(text, selected, [200, 60, 80, 60])
}

/// `rect`: the shape's rectangle, when the dialog is for a shape.
fn dialog_for(text: bool, selected: bool, rect: [i32; 4]) -> (H, DialogId, LayerId) {
    let mut h = Harness::builder().with_size(vec2(1400.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("file.new", json!({"width": 600, "height": 400})).unwrap();
        if text {
            app.run("type.create", json!({"x": 100, "y": 100, "text": "Text", "size": 28})).unwrap();
            app.run("layer.setProps", json!({"name": "Text"})).unwrap();
        } else {
            app.run("shape.create", json!({"kind": "rect", "rect": rect, "fill": "#e07020"})).unwrap();
            app.run("layer.setProps", json!({"name": "Rect"})).unwrap();
        }
        if selected {
            app.run("select.rect", json!({"x": 210, "y": 70, "width": 30, "height": 20})).unwrap();
        }
        app
    });
    h.run_steps(3);
    let layer = h.state().session.active().unwrap().active_layer.unwrap();
    let ctx = h.ctx.clone();
    let reply = crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).expect("the dialog opens without an unknown __preview field");
    let id = top(h.state());
    assert_eq!(reply["dialog"], id.value().to_string());
    h.run_steps(4);
    (h, id, layer)
}

fn frame(app: &PhotocraftApp, id: LayerId) -> &photocraft_doc::Layer {
    app.session.active().unwrap().doc.layer(id).unwrap()
}

fn history(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

#[test]
fn rect_dialog_opens_with_its_name_size_and_plain_fields() {
    let (h, id, _) = dialog(false);
    let frame_dialog = h.get_by_role_and_label(Role::Dialog, "Add Frame to Layer");
    assert_eq!(fields(h.state(), id).text("name"), Some("Rect"));
    assert_eq!(fields(h.state(), id).number("width"), Some(80.0));
    assert_eq!(fields(h.state(), id).number("height"), Some(60.0));
    frame_dialog.get_by_role_and_label(Role::SpinButton, "Width");
    frame_dialog.get_by_role_and_label(Role::SpinButton, "Height");
    assert!(frame_dialog.query_all_by_role(Role::Slider).next().is_none());
    assert!(frame_dialog.query_by_label("Preview").is_none());
    assert!(fields(h.state(), id).get("__preview").is_none());
}

#[test]
fn text_dialog_uses_the_outline_the_frame_is_sized_from() {
    let (h, id, layer) = dialog(true);
    let st = h.state().session.active().unwrap();
    let layer = st.doc.layer(layer).unwrap();
    // The frame is sized from the glyph outline, so the defaults are the outline's size, not the
    // text box Free Transform frames: OK with them leaves the outline as it is (#20036).
    let (w, h_) = photocraft_engine::frame_cmds::convert_size(&st.doc, layer).unwrap();
    let text_box = photocraft_engine::transform_cmds::transform_frame(&st.doc, layer);
    assert!(f64::from(text_box.height()) > h_, "the text box is taller than the outline");
    assert_eq!(fields(h.state(), id).text("name"), Some("Text"));
    assert_eq!(fields(h.state(), id).number("width"), Some(w.round().max(1.0)));
    assert_eq!(fields(h.state(), id).number("height"), Some(h_.round().max(1.0)));
}

/// #19453: OK with the opening Width and Height converts exactly as no size does, with a selection
/// narrowing the layer's transform box and for type, whose glyph outline is not whole pixels.
#[test]
fn ok_with_the_defaults_converts_as_no_size_does() {
    for (text, selected) in [(false, true), (true, false), (true, true)] {
        let (mut h, _, layer) = dialog_with(text, selected);
        h.get_by_role_and_label(Role::Button, "OK").click();
        h.run_steps(4);
        assert!(h.state().framework.dialogs.is_empty());
        let from_dialog = frame(h.state(), layer).frame.as_ref().expect("converted").transform.m;
        h.state_mut().session.undo();
        h.state_mut().run(COMMAND, json!({"layer": layer.0})).unwrap();
        let no_size = frame(h.state(), layer).frame.as_ref().unwrap().transform.m;
        assert_eq!(from_dialog, no_size, "text {text}, selection {selected}");
    }
}

/// #19453: an outline outside the range the fields take (their 4..32000 clamp) shows the clamped
/// size, and OK with it unchanged still converts as no size does: the frame is neither resized nor moved.
#[test]
fn ok_with_defaults_converts_as_no_size_does_for_outlines_outside_the_field_range() {
    for rect in [[200, 60, 2, 2], [0, 0, 40_000, 40_000]] {
        let (mut h, id, layer) = dialog_for(false, false, rect);
        let shown = fields(h.state(), id).number("width").unwrap();
        assert_ne!(shown, f64::from(rect[2]), "the field clamps the outline's size {rect:?}");
        h.get_by_role_and_label(Role::Button, "OK").click();
        h.run_steps(4);
        assert!(h.state().framework.dialogs.is_empty());
        let from_dialog = frame(h.state(), layer).frame.as_ref().expect("converted").transform.m;
        h.state_mut().session.undo();
        h.state_mut().run(COMMAND, json!({"layer": layer.0})).unwrap();
        let no_size = frame(h.state(), layer).frame.as_ref().unwrap().transform.m;
        assert_eq!(from_dialog, no_size, "rect {rect:?}");
    }
}

/// A dialog that opens on recorded params (an action step's dialog) sends its Width and Height as
/// they are, even when they are the outline's whole pixels: only the menu's own defaults drop.
#[test]
fn ok_on_recorded_sizes_sends_them_unchanged() {
    let (mut h, menu_dialog, layer) = dialog(true);
    let (width, height) = {
        let fields = fields(h.state(), menu_dialog);
        // Recorded sizes are whole numbers; the fields ignore a float seed.
        (fields.number("width").unwrap() as i64, fields.number("height").unwrap() as i64)
    };
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(4);
    assert!(h.state().framework.dialogs.is_empty());
    let recorded = json!({"layer": layer.0, "name": "Text", "width": width, "height": height});
    let fixed = recorded.as_object().unwrap().clone();
    crate::filter_dialog::open_with_spec(h.state_mut(), COMMAND, "Add Frame to Layer", r#"{"name":text,"width":1..300000=100,"height":1..300000=100}"#, fixed);
    h.run_steps(4);
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);
    assert!(h.state().framework.dialogs.is_empty());
    let from_dialog = frame(h.state(), layer).frame.as_ref().expect("converted").transform.m;
    h.state_mut().session.undo();
    h.state_mut().run(COMMAND, recorded).unwrap();
    let sized = frame(h.state(), layer).frame.as_ref().unwrap().transform.m;
    h.state_mut().session.undo();
    h.state_mut().run(COMMAND, json!({"layer": layer.0})).unwrap();
    let no_size = frame(h.state(), layer).frame.as_ref().unwrap().transform.m;
    assert_ne!(sized, no_size, "the type outline is not whole pixels, so the recorded size differs from none");
    assert_eq!(from_dialog, sized, "the recorded Width and Height reach the command");
}

/// A recorded step that kept no Width or Height (OK on the defaults drops them) opens on the layer's
/// size, not the generic fields' 100 × 100; a step that kept its size opens on it.
#[test]
fn recorded_step_without_a_size_opens_on_the_layers_size() {
    let (mut h, menu_dialog, layer) = dialog(false);
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(4);
    assert!(h.state().framework.dialogs.is_empty());
    let _ = menu_dialog;
    for (step, want) in
        [(json!({"layer": layer.0, "name": "Rect"}), (80.0, 60.0)), (json!({"layer": layer.0, "name": "Rect", "width": 50, "height": 40}), (50.0, 40.0))]
    {
        let id = crate::panels::actions::open_recorded_editor(h.state_mut(), COMMAND, &step).unwrap();
        h.run_steps(4);
        assert_eq!(fields(h.state(), id).number("width"), Some(want.0), "{step}");
        assert_eq!(fields(h.state(), id).number("height"), Some(want.1), "{step}");
    }
}

/// A step that names its layer opens on that layer's size, not the active layer's.
#[test]
fn recorded_step_naming_a_layer_opens_on_that_layers_size() {
    let (mut h, _, _) = dialog(false);
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(4);
    h.state_mut().run("layer.new.layer", json!({"name": "Other"})).unwrap();
    for layer in [json!("Rect"), json!({"name": "Rect"})] {
        let step = json!({"layer": layer, "name": "Framed"});
        let id = crate::panels::actions::open_recorded_editor(h.state_mut(), COMMAND, &step).unwrap();
        h.run_steps(4);
        let size = (fields(h.state(), id).number("width"), fields(h.state(), id).number("height"));
        assert_eq!(size, (Some(80.0), Some(60.0)), "{step}");
    }
}

/// #19453: the Width the step editor filled in itself is sent only once changed; the Height the step
/// recorded is always sent.
#[test]
fn recorded_step_editor_sends_a_filled_in_size_only_when_changed() {
    let (mut h, _, layer) = dialog(true);
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(4);
    let step = json!({"layer": layer.0, "name": "Text", "height": 40});
    let id = crate::panels::actions::open_recorded_editor(h.state_mut(), COMMAND, &step).unwrap();
    h.run_steps(4);
    let answer = |h: &H| {
        let mut params = crate::filter_dialog::command_params(COMMAND, fields(h.state(), id));
        crate::menus::drop_unchanged_frame_size(COMMAND, &crate::dialogs::params::captured(h.state(), COMMAND), &mut params);
        params
    };
    let unchanged = answer(&h);
    assert!(unchanged.get("width").is_none(), "{unchanged}");
    assert_eq!(unchanged["height"].as_f64(), Some(40.0), "{unchanged}");
    // The field takes whole numbers only.
    let width = fields(h.state(), id).number("width").unwrap() as i64 + 10;
    set(h.state_mut(), id, "width", json!(width)).unwrap();
    h.run_steps(2);
    let changed = answer(&h);
    assert_eq!(changed["width"].as_f64(), Some(width as f64), "{changed}");
}

#[test]
fn empty_name_ok_uses_the_layer_name_and_one_undo_step() {
    for text in [false, true] {
        let (mut h, id, layer) = dialog(text);
        set(h.state_mut(), id, "name", json!("")).unwrap();
        let before = history(h.state());
        h.get_by_role_and_label(Role::Button, "OK").click();
        h.run_steps(4);
        assert!(h.state().framework.dialogs.is_empty());
        assert!(frame(h.state(), layer).frame.is_some());
        assert_eq!(frame(h.state(), layer).name, if text { "Text" } else { "Rect" });
        assert_eq!(history(h.state()), before + 1);
        h.state_mut().session.undo();
        assert!(frame(h.state(), layer).frame.is_none());
    }
}

#[test]
fn enter_from_name_accepts_the_name_and_requested_size() {
    let (mut h, id, layer) = dialog(false);
    set(h.state_mut(), id, "name", json!("Hero")).unwrap();
    set(h.state_mut(), id, "width", json!(160)).unwrap();
    set(h.state_mut(), id, "height", json!(100)).unwrap();
    h.run_steps(2);
    h.get_by_role_and_label(Role::TextInput, "Name").click();
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert!(h.state().framework.dialogs.is_empty());
    let layer = frame(h.state(), layer);
    assert_eq!(layer.name, "Hero");
    assert_eq!(layer.frame.as_ref().unwrap().transform.m, [160.0, 0.0, 0.0, 100.0, 160.0, 40.0]);
}

#[test]
fn escape_and_cancel_leave_the_layer_and_history_unchanged() {
    for escape in [false, true] {
        let (mut h, id, layer) = dialog(false);
        let before = history(h.state());
        set(h.state_mut(), id, "name", json!("Discarded")).unwrap();
        h.run_steps(2);
        if escape {
            h.get_by_role_and_label(Role::TextInput, "Name").click();
            h.key_press(Key::Escape);
        } else {
            h.get_by_role_and_label(Role::Button, "Cancel").click();
        }
        h.run_steps(4);
        assert!(h.state().framework.dialogs.is_empty());
        assert_eq!(frame(h.state(), layer).name, "Rect");
        assert!(frame(h.state(), layer).frame.is_none());
        assert_eq!(history(h.state()), before);
    }
}

#[test]
fn the_blank_name_fallback_is_scoped_to_convert_to_frame() {
    let values = craft::ui::patterns::form_dialogs::DialogFields::from_pairs([("name", "")]);
    let converted = crate::filter_dialog::command_params(COMMAND, &values);
    assert!(converted.get("name").is_none());
    let new_frame = crate::filter_dialog::command_params("layer.new.frame", &values);
    assert_eq!(new_frame["name"], "");
}

#[test]
fn frame_from_layers_menu_and_named_row_requests_open_before_a_single_confirmed_edit() {
    use craft::window::policy::{CaptionFamily, Captions, Decision, Desktop, DesktopKind, Frame};

    const FROM_LAYERS: &str = "layer.new.frameFromLayers";
    let ctx = egui::Context::default();
    let chrome = Frame::Integrated(Captions { family: CaptionFamily::Windows, layout: craft::window::Layout::default() });
    let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
    PhotocraftApp::setup_window(&ctx, Default::default(), Decision { frame: chrome, overridden: None, desktop }, None);
    let mut app = PhotocraftApp::with_context(ctx, photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width":600,"height":400})).unwrap();
    app.run("shape.create", json!({"kind":"rect","rect":[200,60,80,60],"fill":"#e07020"})).unwrap();
    app.run("layer.setProps", json!({"name":"Rect"})).unwrap();
    // Single shape layers take Convert to Frame; this menu exercise needs eligible pixel layers.
    app.run("layer.rasterize.shape", json!({})).unwrap();
    app.run("shape.create", json!({"kind":"rect","rect":[300,200,120,60],"fill":"#2040e0"})).unwrap();
    app.run("layer.rasterize.shape", json!({})).unwrap();
    let selected = app.session.active().unwrap().active_layer.unwrap();
    let before = history(&app);
    let menu_label = crate::menus::menu_rows(&app).into_iter().find(|row| row.command.id == FROM_LAYERS).unwrap().label;
    let mut h = crate::shortcut_dispatch::tests::app_harness(app);

    h.get_by_role_and_label(Role::MenuItem, "Layer").click();
    h.run_steps(4);
    h.get_by_role_and_label(Role::MenuItem, "New").click();
    h.run_steps(4);
    h.get_by_role_and_label(Role::MenuItem, &menu_label).click();
    h.run_steps(4);
    let id = top(h.state());
    assert_eq!(fields(h.state(), id).text("name"), Some("Frame 1"));
    assert_eq!(fields(h.state(), id).number("width"), Some(120.0));
    assert_eq!(fields(h.state(), id).number("height"), Some(60.0));
    assert_eq!(history(h.state()), before);
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(4);
    assert_eq!(h.state().session.active().unwrap().selected_layers(), &[selected]);
    assert_eq!(history(h.state()), before);

    for apply in [false, true] {
        let ctx = h.ctx.clone();
        // The actual row dispatcher also receives explicit named-layer requests. They must
        // open the dialog even while a different layer is selected, without selecting it first.
        crate::panels::layers_events::run_actions(h.state_mut(), &ctx, vec![(FROM_LAYERS.into(), json!({"layer":{"name":"Rect"}}))]);
        h.run_steps(4);
        let id = top(h.state());
        assert_eq!(fields(h.state(), id).text("name"), Some("Frame 1"));
        assert_eq!(fields(h.state(), id).number("width"), Some(80.0));
        assert_eq!(fields(h.state(), id).number("height"), Some(60.0));
        let dialog = h.get_by_role_and_label(Role::Dialog, "Add Frame to Layer");
        dialog.get_by_role_and_label(Role::SpinButton, "Width");
        dialog.get_by_role_and_label(Role::SpinButton, "Height");
        assert!(dialog.query_all_by_role(Role::Slider).next().is_none());
        assert!(dialog.query_by_label("Preview").is_none());
        assert_eq!(h.state().session.active().unwrap().selected_layers(), &[selected]);
        assert_eq!(history(h.state()), before);
        if !apply {
            h.get_by_role_and_label(Role::TextInput, "Name").click();
            h.key_press(Key::Escape);
            h.run_steps(4);
            assert!(h.state().framework.dialogs.is_empty());
            assert_eq!(h.state().session.active().unwrap().selected_layers(), &[selected]);
            assert_eq!(history(h.state()), before);
            continue;
        }
        set(h.state_mut(), id, "name", json!("Hero")).unwrap();
        set(h.state_mut(), id, "width", json!(160)).unwrap();
        set(h.state_mut(), id, "height", json!(40)).unwrap();
        h.get_by_role_and_label(Role::Button, "OK").click();
        h.run_steps(4);
        assert!(h.state().framework.dialogs.is_empty());
        let st = h.state().session.active().unwrap();
        let frame = st.doc.layer(st.active_layer.unwrap()).unwrap();
        assert_eq!(frame.name, "Hero");
        assert_eq!(frame.frame.as_ref().unwrap().transform.m, [160.0, 0.0, 0.0, 40.0, 160.0, 70.0]);
        assert_eq!(frame.children().unwrap().first().unwrap().name, "Rect");
        assert!(st.doc.layer(selected).is_some(), "the other selected layer was not framed");
        assert_eq!(history(h.state()), before + 1);
    }
}

#[test]
fn frame_from_layers_checks_the_target_before_opening_the_dialog() {
    const FROM_LAYERS: &str = "layer.new.frameFromLayers";
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    PhotocraftApp::setup_context(&ctx, Default::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.run("layer.new.layer", json!({"name": "Pixel layer"})).unwrap();
    let pixels = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.new.group", json!({"name": "Group"})).unwrap();
    let group = app.session.active().unwrap().active_layer.unwrap();
    let frame = app.run("layer.new.frame", json!({"x": 4, "y": 4, "width": 20, "height": 20})).unwrap()["layer"].as_u64().unwrap();
    let before = history(&app);

    app.session.set_active_layer(Some(pixels));
    for (target, expected) in [(group.0, "a group can't be framed"), (frame, "the layer is already a frame")] {
        let err = crate::menus::invoke(&mut app, &ctx, FROM_LAYERS, json!({"layer": target})).unwrap_err();
        assert!(err.contains(expected), "{err}");
        assert!(app.framework.dialogs.is_empty());
        assert_eq!(app.session.active().unwrap().selected_layers(), &[pixels]);
        assert_eq!(history(&app), before);
    }

    app.session.set_active_layer(Some(group));
    let err = crate::menus::invoke(&mut app, &ctx, FROM_LAYERS, json!({})).unwrap_err();
    assert!(err.contains("a group can't be framed"), "{err}");
    assert!(app.framework.dialogs.is_empty());

    let reply = crate::menus::invoke(&mut app, &ctx, FROM_LAYERS, json!({"layer": pixels.0})).unwrap();
    assert_eq!(reply["dialog"], top(&app).value().to_string());
    assert_eq!(app.session.active().unwrap().selected_layers(), &[group]);
    assert_eq!(history(&app), before);
}

#[test]
fn frame_dialog_refuses_another_document_and_accepts_the_original_again() {
    for command in [COMMAND, "layer.new.frameFromLayers"] {
        for pointer in [false, true] {
            let (mut h, mut id, layer) = dialog(false);
            if command != COMMAND {
                let ctx = h.ctx.clone();
                crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
                h.state_mut().run("layer.rasterize.shape", json!({})).unwrap();
                crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
                h.run_steps(3);
                id = top(h.state());
            }
            let opening = h.state().session.active().unwrap().doc.id;
            let before = history(h.state());
            h.state_mut().run("file.new", json!({"width":20,"height":20,"name":"Other"})).unwrap();
            let other_before = history(h.state());
            if pointer {
                h.get_by_role_and_label(Role::Button, "OK").click();
                h.run_steps(4);
            } else {
                let ctx = h.ctx.clone();
                assert!(crate::dialogs::confirm(h.state_mut(), &ctx, id).is_err());
            }
            assert!(!h.state().framework.dialogs.is_empty());
            assert_eq!(history(h.state()), other_before, "the other document is untouched");
            assert!(h.state().session.active().unwrap().doc.walk().iter().all(|(_, _, layer)| layer.frame.is_none()));
            h.state_mut().session.set_active(0);
            assert_eq!(h.state().session.active().unwrap().doc.id, opening);
            assert_eq!(history(h.state()), before, "the opening document is untouched on refusal");
            assert!(frame(h.state(), layer).frame.is_none());
            let ctx = h.ctx.clone();
            crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
            h.run_steps(4);
            assert!(h.state().framework.dialogs.is_empty());
            assert_eq!(history(h.state()), before + 1, "returning to the original document can still confirm once");
        }
    }
}

/// #21724: Frame from Layers confirmed at the size it opened with records no size, so the step
/// fits the layers it plays on and saves to .atn; a size the user typed is still recorded.
#[test]
fn frame_from_layers_records_its_size_only_when_changed() {
    use photocraft_engine::actions_cmds::ActionsExt;

    const FROM_LAYERS: &str = "layer.new.frameFromLayers";
    for changed in [false, true] {
        let (mut h, id, _) = dialog(false);
        let ctx = h.ctx.clone();
        crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
        h.state_mut().run("layer.rasterize.shape", json!({})).unwrap();
        h.state_mut().run("actions.record", json!({})).unwrap();
        let (_, action) = h.state().session.recording.target.unwrap();
        crate::menus::invoke(h.state_mut(), &ctx, FROM_LAYERS, json!({})).unwrap();
        h.run_steps(3);
        if changed {
            let id = top(h.state());
            set(h.state_mut(), id, "width", json!(160)).unwrap();
        }
        h.get_by_role_and_label(Role::Button, "OK").click();
        h.run_steps(4);
        h.state_mut().run("actions.stop", json!({})).unwrap();
        let action = h.state().session.actions().list.action(action).unwrap();
        let step = action.steps.iter().find(|step| step.command == FROM_LAYERS).unwrap();
        if changed {
            assert_eq!(step.params["width"].as_f64(), Some(160.0), "{}", step.params);
            continue;
        }
        assert!(step.params.get("width").is_none() && step.params.get("height").is_none(), "{}", step.params);
        photocraft_engine::atn_cmds::export("Set", &[action], &[], false).expect("the step saves to .atn");
    }
}
