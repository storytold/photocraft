use crate::{PhotocraftApp, canvas::ToolEvent, state::Tool};
use serde_json::json;

#[test]
fn clicking_the_selected_note_restores_tool_defaults_without_an_edit() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.ui.tool = Tool::Note;
    app.ui.analysis.note_default_author = "Editor".into();
    app.ui.analysis.note_default_color = [0.25, 0.5, 1.0];
    app.run("notes.add", json!({"x": 20, "y": 20, "author": "Reviewer"})).unwrap();
    let click = |app: &mut PhotocraftApp, x, end| {
        crate::canvas::tool_event(app, ToolEvent::Down { x, y: 22.0, pressure: 1.0 }, egui::Modifiers::NONE);
        crate::canvas::tool_event(app, ToolEvent::Up { x: end, y: 22.0 }, egui::Modifiers::NONE);
    };
    click(&mut app, 22.0, 22.0);
    assert_eq!(super::super::selected_note(&app), Some(0));
    click(&mut app, 22.0, 52.0);
    assert_eq!(super::super::selected_note(&app), Some(0));
    assert_eq!(app.session.active().unwrap().doc.notes[0].position, [50.0, 20.0]);
    let past = app.session.active().unwrap().history.past_len();
    crate::panel_docking::show_panel(&mut app, "notes", Some(false)).unwrap();
    assert!(!crate::panel_docking::is_front(&app, "notes"));
    click(&mut app, 52.0, 52.0);
    assert!(crate::panel_docking::is_front(&app, "notes"));
    assert_eq!(super::super::selected_note(&app), Some(0));

    for event in [
        ToolEvent::Down { x: 52.0, y: 22.0, pressure: 1.0 },
        ToolEvent::Move { x: 90.0, y: 22.0, pressure: 1.0 },
        ToolEvent::Move { x: 52.0, y: 22.0, pressure: 1.0 },
        ToolEvent::Up { x: 52.0, y: 22.0 },
    ] {
        crate::canvas::tool_event(&mut app, event, egui::Modifiers::NONE);
    }
    assert_eq!(super::super::selected_note(&app), Some(0));
    assert_eq!(app.session.active().unwrap().doc.notes[0].position, [50.0, 20.0]);
    click(&mut app, 52.0, 52.0);
    assert_eq!(super::super::selected_note(&app), None);
    assert_eq!(app.ui.analysis.note_author, "Editor");
    assert_eq!(app.ui.analysis.note_color, [0.25, 0.5, 1.0]);
    assert_eq!(app.session.active().unwrap().history.past_len(), past);
}

/// A press held still on the selected note for longer than egui's click time is still a click: the release clears the
/// selection, as the quick ones do.
#[test]
fn a_slow_click_on_the_selected_note_deselects_it() {
    use craft::ui::canvas::ToolHost;
    use egui::vec2;

    use crate::canvas::document_display::CanvasHost;

    let mut window = egui_kittest::Harness::builder().with_size(vec2(1500.0, 900.0)).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
        app.ui.tool = Tool::Note;
        app.run("notes.add", json!({"x": 20, "y": 20, "author": "Reviewer"})).unwrap();
        crate::panel_docking::show_panel(&mut app, "notes", Some(true)).unwrap();
        super::super::select_note(&mut app, Some(0));
        super::super::show_note_options(&mut app, 0);
        app
    });
    window.run_steps(6);
    let view = ToolHost::shown_space(&window.ctx, CanvasHost::main(0).canvas_id()).expect("the canvas is shown").view;
    let pos = view.to_screen(craft::behavior::kurbo::Point::new(20.0, 20.0)) + vec2(2.0, 2.0);
    window.hover_at(pos);
    window.run_steps(2);
    assert_eq!(super::super::selected_note(window.state()), Some(0));
    let time = window.ctx.input(|input| input.time);
    window.drag_at(pos);
    window.run_steps(8);
    let held = window.ctx.input(|input| input.time) - time;
    assert!(held > window.ctx.options(|options| options.input_options.max_click_duration), "the button is held longer than egui's click ({held} s)");
    assert_eq!(super::super::selected_note(window.state()), Some(0), "the held press changes nothing yet");
    window.drop_at(pos);
    window.run_steps(4);
    assert_eq!(super::super::selected_note(window.state()), None, "the slow click cleared the selection");
}

/// A press and release in one pass clear the selection with no command and no gesture left running: the options bar's
/// version still changes, so the memoized bar shows the defaults again.
#[test]
fn a_click_in_one_pass_refreshes_the_options_bar() {
    use craft::ui::canvas::ToolHost;
    use egui::{Event, Modifiers, PointerButton, vec2};

    use crate::canvas::document_display::CanvasHost;

    let mut window = egui_kittest::Harness::builder().with_size(vec2(1500.0, 900.0)).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
        app.ui.tool = Tool::Note;
        app.ui.analysis.note_default_author = "Editor".into();
        app.run("notes.add", json!({"x": 20, "y": 20, "author": "Reviewer"})).unwrap();
        crate::panel_docking::show_panel(&mut app, "notes", Some(true)).unwrap();
        super::super::select_note(&mut app, Some(0));
        super::super::show_note_options(&mut app, 0);
        app
    });
    window.run_steps(6);
    let view = ToolHost::shown_space(&window.ctx, CanvasHost::main(0).canvas_id()).expect("the canvas is shown").view;
    let pos = view.to_screen(craft::behavior::kurbo::Point::new(20.0, 20.0)) + vec2(2.0, 2.0);
    window.hover_at(pos);
    window.run_steps(2);
    assert_eq!(super::super::selected_note(window.state()), Some(0));
    assert_eq!(window.state().ui.analysis.note_author, "Reviewer");
    let before = crate::panels::region_versions::options_bar(window.state());
    let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    window.input_mut().events.extend([button(true), button(false)]);
    window.step();
    window.run_steps(3);
    assert_eq!(super::super::selected_note(window.state()), None, "the click cleared the selection");
    assert_ne!(crate::panels::region_versions::options_bar(window.state()), before, "the memoized bar runs again");
}

/// A drag past the click distance and back within one pass is no click, whether the release comes in that pass or in a
/// later one: the selected note stays selected.
#[test]
fn a_drag_out_and_back_in_one_pass_keeps_the_note_selected() {
    use craft::ui::canvas::ToolHost;
    use egui::{Event, Modifiers, PointerButton, vec2};

    use crate::canvas::document_display::CanvasHost;

    let mut window = egui_kittest::Harness::builder().with_size(vec2(1500.0, 900.0)).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
        app.ui.tool = Tool::Note;
        app.run("notes.add", json!({"x": 20, "y": 20, "author": "Reviewer"})).unwrap();
        crate::panel_docking::show_panel(&mut app, "notes", Some(true)).unwrap();
        super::super::select_note(&mut app, Some(0));
        super::super::show_note_options(&mut app, 0);
        app
    });
    window.run_steps(6);
    let view = ToolHost::shown_space(&window.ctx, CanvasHost::main(0).canvas_id()).expect("the canvas is shown").view;
    let pos = view.to_screen(craft::behavior::kurbo::Point::new(20.0, 20.0)) + vec2(2.0, 2.0);
    window.hover_at(pos);
    window.run_steps(2);
    let past = window.state().session.active().unwrap().history.past_len();
    let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    let out_and_back = [button(true), Event::PointerMoved(pos + vec2(40.0, 0.0)), Event::PointerMoved(pos)];
    for release_in_the_same_pass in [true, false] {
        window.input_mut().events.extend(out_and_back.clone());
        if !release_in_the_same_pass {
            window.step();
        }
        window.input_mut().events.push(button(false));
        window.step();
        window.run_steps(3);
        assert_eq!(super::super::selected_note(window.state()), Some(0), "released in the same pass: {release_in_the_same_pass}");
    }
    let doc = window.state().session.active().unwrap();
    assert_eq!(doc.doc.notes[0].position, [20.0, 20.0]);
    assert_eq!(doc.history.past_len(), past);
}
