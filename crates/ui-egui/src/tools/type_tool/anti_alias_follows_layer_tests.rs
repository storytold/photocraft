//! #28616: the Type tool's stored anti-aliasing method follows the active text layer, and new text starts with it.

use craft::text::ui::type_options::TextAntiAlias;
use eframe::App as _;
use egui::Modifiers;
use photocraft_doc::LayerId;
use photocraft_doc::text::AntiAlias;
use serde_json::json;

use super::mask_replace_selection_tests::click;
use super::{cancel, commit, text_layer, values};
use crate::PhotocraftApp;
use crate::state::Tool;

/// One pass of the app's frame logic, which draws nothing.
fn frame(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    let mut frame = eframe::Frame::_new_kittest();
    let input = egui::RawInput { viewport_id: egui::ViewportId::ROOT, ..Default::default() };
    let _ = ctx.run_logic(&input, |ctx| app.logic(ctx, &mut frame));
}

fn run(app: &mut PhotocraftApp, id: &str, params: serde_json::Value) {
    app.run(id, params).unwrap();
    frame(app);
}

/// The method of new text clicked at `y`; the edit stays open.
fn new_text(app: &mut PhotocraftApp, y: f64) -> AntiAlias {
    click(app, 400.0, y, Modifiers::NONE);
    let id = app.ui.text_edit.as_ref().expect("the click starts new text").layer;
    text_layer(&app.session.active().unwrap().doc, LayerId(id)).unwrap().antialias
}

#[test]
fn new_text_starts_with_the_method_of_the_last_active_text_layer() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "depth": 32})).unwrap();
    let background = app.session.active().unwrap().active_layer.unwrap().0;
    let [none, crisp] = [("none", 100), ("crisp", 200)].map(|(method, y)| {
        let id = app.run("type.create", json!({"text": "Abc", "size": 24, "x": 40, "y": y})).unwrap()["layer"].as_u64().unwrap();
        app.run("type.edit", json!({"layer": id, "antialias": method})).unwrap();
        id
    });
    app.ui.tool = Tool::Type;
    run(&mut app, "layer.select", json!({"layer": background}));

    // The tool's own method, Sharp, reaches new text although the engine makes Smooth text (#9938).
    assert_eq!(new_text(&mut app, 80.0), AntiAlias::Sharp);
    super::host::type_text(&mut app, "Word");
    let (step, params) = app.session.journal.last().unwrap();
    assert_eq!((step.as_str(), &params["text"], &params["antialias"]), ("type.create", &json!("Word"), &json!("sharp")), "one recorded step");
    commit(&mut app);

    // Activated with the Move tool, then left for the Background: the method stays, with no history state.
    let states = |app: &PhotocraftApp| app.session.active().unwrap().history.entries().len();
    let before = states(&app);
    app.ui.tool = Tool::Move;
    run(&mut app, "layer.select", json!({"layer": none}));
    run(&mut app, "layer.select", json!({"layer": background}));
    app.ui.tool = Tool::Type;
    assert_eq!(values::anti_alias(&app), Some(TextAntiAlias::None), "the panel keeps the last text layer's method");
    assert_eq!(states(&app), before);
    assert_eq!(new_text(&mut app, 180.0), AntiAlias::None);

    // A method given to the text being edited, as Type > Anti-Alias and the canvas menu do.
    let id = app.ui.text_edit.as_ref().unwrap().layer;
    run(&mut app, "type.antiAlias.strong", json!({"layer": id}));
    commit(&mut app);
    run(&mut app, "layer.select", json!({"layer": background}));
    assert_eq!(new_text(&mut app, 280.0), AntiAlias::Strong);
    commit(&mut app);

    // Several selected layers are not measured: the stored method stays.
    app.run("layer.select", json!({"layer": none})).unwrap();
    run(&mut app, "layer.select", json!({"layer": crisp, "mode": "add"}));
    assert_eq!(app.ui.tool_options.type_aa, "strong");

    // A choice of the tool's own holds while the same layer stays active.
    run(&mut app, "layer.select", json!({"layer": crisp}));
    assert_eq!(app.ui.tool_options.type_aa, "crisp");
    app.ui.tool_options.type_aa = "sharp".into();
    frame(&mut app);
    assert_eq!(app.ui.tool_options.type_aa, "sharp");
    // Cancelled new text makes that layer active again, which is no choice of the user's (#31404).
    assert_eq!(new_text(&mut app, 540.0), AntiAlias::Sharp);
    frame(&mut app);
    cancel(&mut app);
    frame(&mut app);
    assert_eq!(app.session.active().unwrap().active_layer, Some(LayerId(crisp)));
    assert_eq!(app.ui.tool_options.type_aa, "sharp");
    // Empty new text left for another text layer leaves no layer either, but that layer is the user's choice.
    new_text(&mut app, 540.0);
    let id = app.ui.text_edit.as_ref().unwrap().layer;
    run(&mut app, "type.edit", json!({"layer": id, "text": ""}));
    run(&mut app, "layer.select", json!({"layer": none}));
    assert!(app.ui.text_edit.is_none());
    assert_eq!(app.ui.tool_options.type_aa, "none");
    run(&mut app, "layer.select", json!({"layer": crisp}));

    // Both Windows methods reach new text too; the stored name must not fall back to Smooth.
    for (command, name, method, y) in
        [("type.antiAlias.windowsLcd", "windowsLcd", AntiAlias::WindowsLcd, 380.0), ("type.antiAlias.windows", "windows", AntiAlias::Windows, 480.0)]
    {
        run(&mut app, command, json!({"layer": crisp}));
        assert_eq!(app.ui.tool_options.type_aa, name);
        run(&mut app, "layer.select", json!({"layer": background}));
        assert_eq!(app.ui.tool_options.type_aa, name);
        assert_eq!(new_text(&mut app, y), method);
        frame(&mut app);
        assert_eq!(app.ui.tool_options.type_aa, name, "the new layer keeps the followed method");
        commit(&mut app);
        run(&mut app, "layer.select", json!({"layer": crisp}));
    }
}

/// Chooses a type preset of the user's with the method None. A built-in one that names no method sets the default (#31884).
fn choose_preset_with_no_anti_alias(app: &mut PhotocraftApp) {
    let options = json!({"toolOptions": {"type_size": 12.0, "type_aa": "none"}});
    run(app, "tool.presets.new", json!({"name": "No Anti-Alias 12 pt", "tool": "type", "options": options}));
    assert!(crate::panels::preset_panels::tool_presets::select(app, "No Anti-Alias 12 pt"));
}

/// New text that leaves no layer makes the layer before it active again, which keeps a chosen preset (#31404): that
/// return must not give the tool the layer's method.
#[test]
fn cancelled_text_under_a_chosen_preset_keeps_the_tools_method() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    run(&mut app, "file.new", json!({"width": 800, "height": 600}));
    run(&mut app, "type.create", json!({"text": "Abc", "size": 24, "x": 40, "y": 100}));
    app.ui.tool = Tool::Type;
    choose_preset_with_no_anti_alias(&mut app);
    frame(&mut app);

    assert_eq!(new_text(&mut app, 280.0), AntiAlias::None);
    frame(&mut app);
    cancel(&mut app);
    frame(&mut app);
    assert_eq!(app.ui.tool_options.type_aa, "none");
    assert!(crate::type_tool::chosen_preset::in_force(&app));
}

/// Clearing new text and choosing the layer that was active before by its Layers row: the row click is a choice of the
/// user's, so that layer's method is the tool's, although the layer was active again already.
#[test]
fn a_layers_row_click_after_empty_new_text_takes_that_layers_method() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "depth": 32})).unwrap();
    let crisp = app.run("type.create", json!({"text": "Abc", "size": 24, "x": 40, "y": 200})).unwrap()["layer"].as_u64().unwrap();
    app.run("type.edit", json!({"layer": crisp, "antialias": "crisp"})).unwrap();
    app.ui.tool = Tool::Type;
    run(&mut app, "layer.select", json!({"layer": crisp}));
    assert_eq!(app.ui.tool_options.type_aa, "crisp");
    app.ui.tool_options.type_aa = "sharp".into();
    frame(&mut app);
    new_text(&mut app, 540.0);
    let id = app.ui.text_edit.as_ref().unwrap().layer;
    run(&mut app, "type.edit", json!({"layer": id, "text": ""}));

    crate::type_tool::commit_before_selecting(&mut app, &[crisp], false);
    run(&mut app, "layer.select", json!({"layer": crisp}));
    assert!(app.ui.text_edit.is_none());
    assert_eq!(app.ui.tool_options.type_aa, "crisp");
}

/// Cancel that keeps the new layer (another step of its own comes after the session's creation): the method the undo
/// restores on that layer is followed, not kept as the tool's.
#[test]
fn cancel_that_keeps_the_new_layer_follows_its_restored_method() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "depth": 32})).unwrap();
    app.ui.tool = Tool::Type;
    frame(&mut app);
    assert_eq!(new_text(&mut app, 80.0), AntiAlias::Sharp);
    super::host::type_text(&mut app, "Word");
    let ed = app.ui.text_edit.as_ref().unwrap();
    let (id, session) = (ed.layer, ed.session.clone());
    run(&mut app, "layer.setProps", json!({"layer": id, "opacity": 0.5}));
    run(&mut app, "type.edit", json!({"layer": id, "antialias": "none", "coalesce": session}));
    assert_eq!(app.ui.tool_options.type_aa, "none");
    cancel(&mut app);
    frame(&mut app);
    let layer = text_layer(&app.session.active().unwrap().doc, LayerId(id)).expect("the layer is kept");
    assert_eq!(layer.antialias, AntiAlias::Sharp);
    assert_eq!(app.ui.tool_options.type_aa, "sharp");
}

/// One pass of the frame logic in which Undo's key has fired: the runtime's fired commands reach `shortcuts::handle`
/// in that pass, after the Type tool's check of its edit.
fn undo_by_key_in_the_frame_logic(app: &mut PhotocraftApp) {
    use craft::ui::runtime::commands::{CommandRef, EditCommands, FirePhase, FireSource, Fired};
    app.framework.fired.push(Fired::new(CommandRef::from(EditCommands::Undo), FireSource::Key, FirePhase::Press, 0.0));
    frame(app);
}

/// New text undone by key while it is being typed: the frame's shortcuts take its layer away and the earlier text layer
/// is active again, which leaves the tool's method alone. A layer chosen after that is followed.
#[test]
fn new_text_undone_by_key_keeps_the_tools_method_and_a_later_choice_is_followed() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "depth": 32})).unwrap();
    let [none, crisp] = [("none", 100), ("crisp", 200)].map(|(method, y)| {
        let id = app.run("type.create", json!({"text": "Abc", "size": 24, "x": 40, "y": y})).unwrap()["layer"].as_u64().unwrap();
        app.run("type.edit", json!({"layer": id, "antialias": method})).unwrap();
        id
    });
    app.ui.tool = Tool::Type;
    run(&mut app, "layer.select", json!({"layer": crisp}));
    app.ui.tool_options.type_aa = "sharp".into();
    frame(&mut app);

    for choose_after in [false, true] {
        assert_eq!(new_text(&mut app, 540.0), AntiAlias::Sharp);
        frame(&mut app);
        let id = app.ui.text_edit.as_ref().unwrap().layer;
        undo_by_key_in_the_frame_logic(&mut app);
        assert!(text_layer(&app.session.active().unwrap().doc, LayerId(id)).is_none(), "the key undid the new text");
        assert_eq!(app.session.active().unwrap().active_layer, Some(LayerId(crisp)));
        if choose_after {
            run(&mut app, "layer.select", json!({"layer": none}));
            assert_eq!(app.ui.tool_options.type_aa, "none");
        } else {
            frame(&mut app);
            assert_eq!(app.ui.tool_options.type_aa, "sharp");
        }
        assert!(app.ui.text_edit.is_none());
        run(&mut app, "layer.select", json!({"layer": crisp}));
        app.ui.tool_options.type_aa = "sharp".into();
        frame(&mut app);
    }
}

/// New text undone by key while it is being typed leaves a type preset chosen before in force, as a cancel does (#31404).
#[test]
fn new_text_undone_by_key_keeps_the_chosen_preset() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    run(&mut app, "file.new", json!({"width": 800, "height": 600}));
    run(&mut app, "type.create", json!({"text": "Big", "x": 40, "y": 100, "font": "Inter", "fontStyle": "Bold", "size": 50}));
    app.ui.tool = Tool::Type;
    choose_preset_with_no_anti_alias(&mut app);
    frame(&mut app);
    assert!(crate::type_tool::chosen_preset::in_force(&app));

    new_text(&mut app, 280.0);
    frame(&mut app);
    let id = app.ui.text_edit.as_ref().unwrap().layer;
    undo_by_key_in_the_frame_logic(&mut app);
    assert!(text_layer(&app.session.active().unwrap().doc, LayerId(id)).is_none(), "the key undid the new text");
    frame(&mut app);
    assert!(app.ui.text_edit.is_none());
    assert_eq!(app.ui.tool_options.type_aa, "none");
    assert!(crate::type_tool::chosen_preset::in_force(&app), "the preset stays in force");
}

/// New text that becomes a glyph selection leaves no layer (Indexed Color): the text layer below the working layer is
/// active again, which is no choice of the user's, so the tool stays at the None that commit sets (#28617).
#[test]
fn new_text_projected_into_a_selection_does_not_follow_the_layer_below() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 400, "height": 240, "background": "white"})).unwrap();
    app.run("image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "forced": "none"})).unwrap();
    // A text layer in this mode, as a refused commit leaves one: made the way the tool makes its working layer.
    app.session.type_tool_working_layer = true;
    let made = app.run("type.create", json!({"text": "Abc", "size": 24, "x": 40, "y": 200}));
    app.session.type_tool_working_layer = false;
    let crisp = made.unwrap()["layer"].as_u64().unwrap();
    app.run("type.edit", json!({"layer": crisp, "antialias": "crisp"})).unwrap();
    app.run("select.rect", json!({"x": 270, "y": 150, "width": 40, "height": 30})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Type;
    run(&mut app, "layer.select", json!({"layer": crisp}));
    assert_eq!(app.ui.tool_options.type_aa, "crisp");
    app.ui.tool_options.type_aa = "sharp".into();
    frame(&mut app);

    click(&mut app, 80.0, 60.0, Modifiers::NONE);
    frame(&mut app);
    let working = app.ui.text_edit.as_ref().expect("the click starts new text").layer;
    assert_ne!(working, crisp);
    super::host::type_text(&mut app, "Hi");
    commit(&mut app);
    frame(&mut app);
    assert!(app.ui.text_edit.is_none());
    assert!(app.session.active().unwrap().doc.layer(LayerId(working)).is_none(), "the commit removed the working layer");
    assert_eq!(app.session.active().unwrap().active_layer, Some(LayerId(crisp)), "the layer below is active again");
    assert_eq!(app.ui.tool_options.type_aa, "none");
}
