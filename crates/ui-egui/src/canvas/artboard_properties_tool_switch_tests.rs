use crate::PhotocraftApp;
use egui_kittest::kittest::Queryable;
use serde_json::json;

#[test]
fn only_an_edit_in_properties_switches_the_move_tool() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width":400,"height":300})).unwrap();
    app.run("layer.new.artboard", json!({"rect":[0,0,180,160],"background":"black"})).unwrap();
    app.sync_views();
    crate::tool_memory::select(&mut app, crate::state::Tool::Move);
    let id = app.session.active().unwrap().active_layer.unwrap().0;
    app.run("layer.artboard.set", json!({"layer":id,"x":8})).unwrap();
    assert!(app.ui.tool == crate::state::Tool::Move);
    let mut h = egui_kittest::Harness::builder()
        .with_size(egui::vec2(410.0, 580.0))
        .with_context_setup(|ctx| PhotocraftApp::setup_context(ctx, Default::default()))
        .build_ui_state(
            |ui, app: &mut Box<PhotocraftApp>| {
                let st = app.session.active().unwrap();
                let layer = st.doc.layer(st.active_layer.unwrap()).unwrap().clone();
                super::properties(app, ui, &layer);
            },
            app,
        );
    h.run_steps(4);
    assert!(h.state().ui.tool == crate::state::Tool::Move);
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Background").click();
    h.run_steps(4);
    h.get_by_label("White").click();
    h.run_steps(4);
    assert!(h.state().ui.tool == crate::state::Tool::Artboard);
}

/// A Move tool spring-loaded over Brush is not the Move tool chosen: an edit in Properties keeps the spring, so
/// releasing the letter gives Brush back.
#[test]
fn a_spring_loaded_move_over_brush_keeps_the_spring_on_an_edit() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width":400,"height":300})).unwrap();
    app.run("layer.new.artboard", json!({"rect":[0,0,180,160],"background":"black"})).unwrap();
    app.sync_views();
    crate::tool_memory::select(&mut app, crate::state::Tool::Brush);
    app.ui.tool = crate::state::Tool::Move;
    app.ui.spring = Some(crate::spring_tools::Spring {
        previous: crate::state::Tool::Brush,
        tool: crate::state::Tool::Move,
        keys: vec!['v'],
        commands: Vec::new(),
        since: 0.0,
        up: None,
        used: true,
        released: false,
        commits_pencil_normal: false,
    });
    let mut h = egui_kittest::Harness::builder()
        .with_size(egui::vec2(410.0, 580.0))
        .with_context_setup(|ctx| PhotocraftApp::setup_context(ctx, Default::default()))
        .build_ui_state(
            |ui, app: &mut Box<PhotocraftApp>| {
                let st = app.session.active().unwrap();
                let layer = st.doc.layer(st.active_layer.unwrap()).unwrap().clone();
                super::properties(app, ui, &layer);
            },
            app,
        );
    h.run_steps(4);
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Background").click();
    h.run_steps(4);
    h.get_by_label("White").click();
    h.run_steps(4);
    assert!(h.state().ui.spring.is_some(), "the held spring survives the edit");
    assert!(crate::tool_memory::selected(h.state()) == crate::state::Tool::Brush, "releasing the letter returns to Brush");
    assert!(h.state().ui.tool == crate::state::Tool::Move);
}

#[test]
fn a_typed_value_that_leaves_the_board_as_it_was_keeps_the_move_tool() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width":400,"height":300})).unwrap();
    app.run("layer.new.artboard", json!({"rect":[0,0,180,160],"background":"black"})).unwrap();
    app.sync_views();
    crate::tool_memory::select(&mut app, crate::state::Tool::Move);
    let mut h = egui_kittest::Harness::builder()
        .with_size(egui::vec2(410.0, 580.0))
        .with_context_setup(|ctx| PhotocraftApp::setup_context(ctx, Default::default()))
        .build_ui_state(
            |ui, app: &mut Box<PhotocraftApp>| {
                let st = app.session.active().unwrap();
                let layer = st.doc.layer(st.active_layer.unwrap()).unwrap().clone();
                super::properties(app, ui, &layer);
            },
            app,
        );
    h.run_steps(4);
    let mut type_into = |name: &str, text: &str| {
        h.get_by_role_and_label(egui::accesskit::Role::SpinButton, name).click();
        h.run_steps(2);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.get_by_role_and_label(egui::accesskit::Role::SpinButton, name).type_text(text);
        h.run_steps(2);
        h.key_press(egui::Key::Tab);
        h.run_steps(4);
        h.state().ui.tool
    };
    assert!(type_into("Width", "180.1") == crate::state::Tool::Move, "180.1 rounds back to the board's width");
    // Past the left edge the document shifts, so the board is stored at x = 0 again: still a change.
    assert!(type_into("X", "-8") == crate::state::Tool::Artboard);
}

#[test]
fn a_custom_background_picked_from_properties_switches_the_move_tool() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width":400,"height":300})).unwrap();
    app.run("layer.new.artboard", json!({"rect":[0,0,180,160],"background":"black"})).unwrap();
    app.sync_views();
    crate::tool_memory::select(&mut app, crate::state::Tool::Move);
    let id = app.session.active().unwrap().active_layer.unwrap().0;
    // The picker Properties opens for Other…, confirmed on a new colour.
    let params = json!({"layer":id,"background":"custom"});
    let picker = crate::color_picker_ui::open_for_command(&mut app, "Artboard Background Color", [1.0; 3], "layer.artboard.set", params);
    crate::color_picker_ui::testing::set_color(&mut app, picker, "#336699");
    assert!(app.ui.tool == crate::state::Tool::Move);
    crate::dialogs::testing::confirm(&mut app, picker).unwrap();
    assert!(app.ui.tool == crate::state::Tool::Artboard);
}
