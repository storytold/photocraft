//! View › Compare with Original (#28252): the opened image left of a line across the canvas and the current one right
//! of it, a line the pointer, the keyboard, assistive technology and automation move, and a mode nothing edits in.

use std::sync::Arc;

use egui::accesskit::{Action, ActionData, ActionRequest, Role, TreeId};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::actions_cmds::{self, ActionStep, ActionsExt};
use serde_json::{Value, json};

use crate::canvas::compare_split::{COMMAND, on};
use crate::canvas::testing;
use crate::{PhotocraftApp, Tool};

type H = Harness<'static, Box<PhotocraftApp>>;

/// A white document whose current image is red, with the Brush as the tool.
fn harness() -> H {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
        app.ui.tool = Tool::Brush;
        app
    });
    h.run_steps(8);
    h
}

fn invoke(h: &mut H, id: &str, params: Value) -> Result<Value, String> {
    let ctx = h.ctx.clone();
    let answer = crate::menus::invoke(h.state_mut(), &ctx, id, params);
    h.run_steps(4);
    answer
}

fn compared() -> H {
    let mut h = harness();
    invoke(&mut h, COMMAND, json!({})).unwrap();
    assert!(on(h.state()));
    h
}

/// The line's place as a share of the canvas's width, as `ui.inspect` reports it.
fn position(h: &H) -> f64 {
    crate::canvas::compare_split::report(h.state())["position"].as_f64().expect("the line has a place")
}

fn canvas(h: &H) -> egui::Rect {
    testing::view(h.state()).expect("the canvas shows a view").rect
}

fn line_x(h: &H) -> f32 {
    canvas(h).left() + canvas(h).width() * position(h) as f32
}

fn image_x(h: &H, at: f64) -> f32 {
    testing::to_screen(h.state(), [at, 150.0]).x
}

fn pointer(h: &mut H, at: Pos2) {
    h.event(Event::PointerMoved(at));
    h.run_steps(2);
}

fn button(h: &mut H, at: Pos2, pressed: bool) {
    h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.run_steps(2);
}

fn drag(h: &mut H, from: Pos2, to: Pos2) {
    pointer(h, from);
    button(h, from, true);
    pointer(h, from + (to - from) * 0.5);
    pointer(h, to);
    button(h, to, false);
}

fn press(h: &mut H, key: Key) {
    h.key_press(key);
    h.run_steps(4);
}

fn click(h: &mut H, at: Pos2) {
    pointer(h, at);
    button(h, at, true);
    button(h, at, false);
}

fn enabled(h: &H, id: &str) -> bool {
    crate::menus::is_enabled(h.state(), id)
}

#[test]
fn the_entry_stands_before_screen_mode_and_needs_a_document_without_artboards() {
    let mut h = harness();
    let rows = crate::menus::menu_rows(h.state());
    let at = rows.iter().position(|row| row.command.id == COMMAND).expect("the View menu's row");
    assert_eq!(rows[at].path, ["View"]);
    assert_eq!(rows[at + 1].path, ["View", "Screen Mode"]);
    assert!(enabled(&h, COMMAND));

    h.state_mut().run("layer.new.artboard", json!({})).unwrap();
    h.run_steps(2);
    assert!(!enabled(&h, COMMAND), "greyed with artboards");
    assert!(invoke(&mut h, COMMAND, json!({})).is_err() && !on(h.state()));

    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    assert!(!crate::menus::is_enabled(&app, COMMAND), "greyed without a document");
    assert!(crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).is_err());
}

#[test]
fn the_line_starts_at_the_images_centre_and_stays_on_screen_while_the_view_moves() {
    let mut h = harness();
    // The view stands still as soon as a drag or a zoom is over.
    h.state_mut().session.prefs.edit(|prefs| {
        prefs.tools.enable_flick_panning = false;
        prefs.general.animated_zoom = false;
    });
    h.state_mut().ui.views[0].center[0] += 90.0;
    h.run_steps(4);
    invoke(&mut h, COMMAND, json!({})).unwrap();
    assert!((line_x(&h) - image_x(&h, 200.0)).abs() < 1.0, "the centre of the panned image");

    // Far below the handle, and a few pixels beside the line.
    let before = line_x(&h);
    let from = Pos2::new(before + 5.0, canvas(&h).bottom() - 60.0);
    pointer(&mut h, from);
    assert_eq!(h.output().platform_output.cursor_icon, egui::CursorIcon::ResizeHorizontal);
    drag(&mut h, from, from - vec2(120.0, 0.0));
    let moved = line_x(&h);
    assert!(moved < before - 60.0, "dragged from {before} to {moved}");

    let image = image_x(&h, 200.0);
    let from = Pos2::new(moved + 60.0, canvas(&h).center().y);
    pointer(&mut h, from);
    assert_ne!(h.output().platform_output.cursor_icon, egui::CursorIcon::ResizeHorizontal);
    drag(&mut h, from, from + vec2(40.0, 0.0));
    assert!((image_x(&h, 200.0) - image).abs() > 20.0, "the Hand pans beside the line");
    assert!((line_x(&h) - moved).abs() < 1.0, "the line keeps its place");
    invoke(&mut h, "view.zoomIn", json!({})).unwrap();
    assert!((line_x(&h) - moved).abs() < 1.0);

    invoke(&mut h, COMMAND, json!({})).unwrap();
    invoke(&mut h, COMMAND, json!({})).unwrap();
    assert!((line_x(&h) - image_x(&h, 200.0)).abs() < 1.0, "starting again puts it back at the centre");
}

#[test]
fn the_line_is_a_named_splitter_the_keyboard_and_assistive_technology_move() {
    let mut h = compared();
    let splitter = |h: &H| {
        let node = h.query_all_by_role(Role::Splitter).find(|n| n.accesskit_node().label().as_deref() == Some("Comparison Line"));
        let node = node.expect("the line's node");
        (node.accesskit_node().numeric_value().expect("its value"), node.accesskit_node().locate().0)
    };
    let (value, id) = splitter(&h);
    assert!((value - position(&h)).abs() < 1e-6);
    h.event(Event::AccessKitActionRequest(ActionRequest { action: Action::Focus, target_tree: TreeId::ROOT, target_node: id, data: None }));
    h.run_steps(3);
    press(&mut h, Key::ArrowRight);
    let right = position(&h);
    assert!(right > value);
    h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowLeft);
    h.run_steps(3);
    assert!(position(&h) < value, "a Shift arrow steps further");
    let set = ActionRequest { action: Action::SetValue, target_tree: TreeId::ROOT, target_node: id, data: Some(ActionData::NumericValue(0.25)) };
    h.event(Event::AccessKitActionRequest(set));
    h.run_steps(3);
    assert_eq!((position(&h), splitter(&h).0), (0.25, 0.25));
}

#[test]
fn every_way_out_gives_the_earlier_tool_back_and_another_tool_stands() {
    let mut h = compared();
    assert_eq!(h.state().ui.tool, Tool::Hand);
    press(&mut h, Key::Z);
    assert_eq!((h.state().ui.tool, on(h.state())), (Tool::Zoom, true), "Z switches to the mode's Zoom");
    press(&mut h, Key::H);
    assert_eq!((h.state().ui.tool, on(h.state())), (Tool::Hand, true));

    let left = |h: &H, how: &str| assert_eq!((on(h.state()), h.state().ui.tool), (false, Tool::Brush), "{how}");
    invoke(&mut h, COMMAND, json!({})).unwrap();
    left(&h, "the menu entry");
    for key in [Key::Escape, Key::Enter] {
        invoke(&mut h, COMMAND, json!({})).unwrap();
        press(&mut h, key);
        left(&h, "a key");
    }
    invoke(&mut h, COMMAND, json!({})).unwrap();
    let at = h.get_by_label("Close Comparison").rect().center();
    click(&mut h, at);
    left(&h, "the options bar's button");

    invoke(&mut h, COMMAND, json!({})).unwrap();
    press(&mut h, Key::E);
    assert!(!on(h.state()) && h.state().ui.tool == Tool::Eraser, "a tool letter leaves with that tool");
    invoke(&mut h, COMMAND, json!({})).unwrap();
    let _ = invoke(&mut h, "file.close", json!({}));
    assert!(!on(h.state()), "Close ends the comparison first");
}

#[test]
fn enter_belongs_to_a_focused_button_and_leaves_from_the_canvas_and_the_line() {
    let mut h = compared();
    let zoom = h.get_all_by_label("Zoom Tool").map(|n| (n.rect().top(), n.accesskit_node().locate().0)).min_by(|a, b| a.0.total_cmp(&b.0)).unwrap().1;
    let focus = |h: &mut H, node| {
        h.event(Event::AccessKitActionRequest(ActionRequest { action: Action::Focus, target_tree: TreeId::ROOT, target_node: node, data: None }));
        h.run_steps(3);
    };
    focus(&mut h, zoom);
    press(&mut h, Key::Enter);
    assert_eq!((on(h.state()), h.state().ui.tool), (true, Tool::Zoom), "the options bar's button takes Enter");

    for beside in [0.0, 60.0] {
        invoke(&mut h, COMMAND, json!({"on": true})).unwrap();
        let at = Pos2::new(line_x(&h) + beside, canvas(&h).bottom() - 60.0);
        click(&mut h, at);
        press(&mut h, Key::Enter);
        assert!(!on(h.state()), "Enter leaves after a press {beside} beside the line");
    }
}

#[test]
fn the_pens_eraser_end_gives_the_earlier_tool_back() {
    let mut h = compared();
    h.state_mut().stylus.tool_before_eraser = Some(Tool::Hand);
    h.state_mut().ui.tool = Tool::Eraser;
    h.run_steps(2);
    assert_eq!((on(h.state()), h.state().stylus.tool_before_eraser), (false, Some(Tool::Brush)));
}

/// Starting takes the tool away, which would lose what waits for Enter or Esc.
#[test]
fn it_waits_for_an_open_edit() {
    let mut h = harness();
    h.state_mut().ui.tool = Tool::PerspectiveCrop;
    h.run_steps(2);
    let corner = Pos2::new(image_x(&h, 40.0), canvas(&h).center().y);
    click(&mut h, corner);
    assert!(crate::perspective_crop_ui::pending(h.state()) && crate::perspective_crop_ui::quad(h.state()).is_none(), "one corner is set");
    assert!(enabled(&h, COMMAND), "clicked corners leave the menus alone");
    let corners = [(100.0, 50.0), (300.0, 60.0), (310.0, 250.0), (90.0, 240.0)].map(|(x, y)| craft::behavior::kurbo::Point::new(x, y));
    h.state_mut().canvas_tools.perspective.tool.set(Some(corners));
    assert!(!enabled(&h, COMMAND), "a complete Perspective Crop quad");
    crate::perspective_crop_ui::cancel(h.state_mut());
    h.run_steps(2);
    assert!(enabled(&h, COMMAND));

    h.state_mut().run("select.rect", json!({"x": 10, "y": 10, "width": 30, "height": 30})).unwrap();
    assert!(crate::cam_transform::begin(h.state_mut(), [40, 0]));
    assert!(!enabled(&h, COMMAND), "a Content-Aware Move box");
    crate::cam_transform::cancel(h.state_mut());
    h.state_mut().run("select.deselect", json!({})).unwrap();

    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    h.state_mut().run("edit.fill", json!({"contents": "color", "color": "#0000ff"})).unwrap();
    invoke(&mut h, "edit.perspectiveWarp", json!({})).unwrap();
    assert!(h.state().distort.perspective.is_some());
    assert!(invoke(&mut h, COMMAND, json!({"on": true})).is_err());
    assert!(!on(h.state()) && h.state().distort.perspective.is_some(), "the warp stays open");
    let planes = json!([{"src": [[0, 0], [400, 0], [400, 300], [0, 300]], "dst": [[60, 0], [400, 0], [400, 300], [0, 300]]}]);
    crate::perspective_ui::control(h.state_mut(), &json!({"planes": planes})).unwrap();
    let past = |h: &H| h.state().session.active().unwrap().history.past_len();
    let steps = past(&h);
    crate::perspective_ui::commit(h.state_mut());
    assert!(past(&h) > steps, "and can still be committed: {}", h.state().ui.status);
}

/// The side that shows the current image shows the document, not a value a panel drag proposes: the drag's edit is
/// refused.
#[test]
fn a_gradient_stop_dragged_in_properties_is_not_previewed() {
    let mut h = harness();
    h.state_mut().run(photocraft_engine::gradient_fill_cmds::CREATE, json!({"from": [0, 150], "to": [400, 150]})).unwrap();
    h.run_steps(8);
    for comparing in [false, true] {
        if comparing {
            h.state_mut().run("edit.undo", json!({})).unwrap();
            invoke(&mut h, COMMAND, json!({})).unwrap();
        }
        let committed = h.state().session.active().unwrap().doc.clone();
        let stop = h
            .get_all_by_role(Role::GraphicsObject)
            .find(|n| n.accesskit_node().label().is_some_and(|l| l.contains("Color stop 1 of 2")))
            .expect("the first stop in Properties")
            .rect()
            .center();
        pointer(&mut h, stop);
        button(&mut h, stop, true);
        pointer(&mut h, stop + vec2(20.0, 0.0));
        pointer(&mut h, stop + vec2(40.0, 0.0));
        assert!(crate::gradient_ui::canvas_key(h.state()).is_some(), "the drag proposes a value, comparing: {comparing}");
        let (shown, _) = crate::canvas::display_doc(h.state_mut(), 0);
        assert_eq!(Arc::ptr_eq(&shown, &committed), comparing, "comparing: {comparing}");
        button(&mut h, stop + vec2(40.0, 0.0), false);
        h.run_steps(4);
    }
    assert!(on(h.state()));
}

/// A job started before could change the compared document once it ends.
#[test]
fn it_waits_for_a_background_job_on_the_document() {
    let mut h = harness();
    let (finish, wait) = std::sync::mpsc::channel::<()>();
    let work = move |_: &photocraft_engine::jobs::JobCtx| {
        let _ = wait.recv();
        Ok(())
    };
    let started = h.state_mut().session.start_job("test.slow", json!({}), "Slow Filter", true, work, |_, ()| Ok(json!(null))).unwrap();
    let photocraft_engine::jobs::Started::Job(job) = started else { panic!("ran inline") };
    assert!(!enabled(&h, COMMAND));
    assert!(invoke(&mut h, COMMAND, json!({"on": true})).is_err() && !on(h.state()));
    drop(finish);
    h.state_mut().session.wait_job(job).unwrap();
    assert!(enabled(&h, COMMAND));
}

#[test]
fn a_selected_tool_preset_keeps_its_highlight() {
    let mut h = harness();
    h.state_mut().run("tool.presets.new", json!({"name": "Mine", "tool": Tool::Brush.id(), "options": {}})).unwrap();
    crate::preset_panels::select_tool_preset(h.state_mut(), "Mine");
    let key = crate::panels::preset_browser::TOOL_PRESETS.id;
    h.state_mut().ui.presets_ui.selected.insert(key.to_owned(), "Mine".to_owned());
    for _ in 0..2 {
        invoke(&mut h, COMMAND, json!({})).unwrap();
        assert!(h.state().ui.presets_ui.selected.contains_key(key), "comparing: {}", on(h.state()));
    }
    assert!(!on(h.state()));

    // A letter held for a moment gives the tool from before the mode back, so the preset stays that tool's.
    invoke(&mut h, COMMAND, json!({})).unwrap();
    let hold = |pressed| Event::Key { key: Key::E, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    h.event(hold(true));
    h.run_steps(40);
    assert_eq!((on(h.state()), h.state().ui.tool), (false, Tool::Eraser));
    h.event(hold(false));
    h.run_steps(4);
    assert_eq!(h.state().ui.tool, Tool::Brush, "the letter was held, not tapped");
    assert!(h.state().ui.presets_ui.selected.contains_key(key), "after the held letter");
}

#[test]
fn the_line_at_the_right_edge_stays_clear_of_the_scroll_bar_and_can_be_dragged_back() {
    let mut h = harness();
    invoke(&mut h, COMMAND, json!({"position": 1.0})).unwrap();
    let canvas = canvas(&h);
    let bar = h
        .query_all_by_role(Role::ScrollBar)
        .map(|node| node.rect())
        .filter(|rect| rect.height() > rect.width() && rect.right() >= canvas.right() - 1.0)
        .map(|rect| rect.left())
        .fold(canvas.right(), f32::min);
    assert!(bar < canvas.right() - 1.0, "the vertical scroll bar lies inside the canvas's right edge");
    // The line's band ends where the bar begins, so a press there is the line's and not the bar's.
    let from = Pos2::new(bar - 4.0, canvas.bottom() - 80.0);
    pointer(&mut h, from);
    assert_eq!(h.output().platform_output.cursor_icon, egui::CursorIcon::ResizeHorizontal, "the line is there to grab");
    drag(&mut h, from, from - vec2(200.0, 0.0));
    assert!(position(&h) < 1.0 - 100.0 / f64::from(canvas.width()), "dragged back from the right edge: {}", position(&h));
}

#[test]
fn the_opened_image_of_a_duotone_document_is_drawn_through_its_inks_as_the_current_one_is() {
    let mut h = harness();
    let app = h.state_mut();
    app.run("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#808080"})).unwrap();
    app.run("image.mode.grayscale", json!({})).unwrap();
    let ink = json!({"name": "Red", "color": "#ff0000", "curve": [[0, 0], [100, 100]]});
    app.run("image.mode.duotone", json!({"type": "monotone", "inks": [ink]})).unwrap();
    let duotone = Arc::new(photocraft_doc::Document::clone(&app.session.active().unwrap().doc));
    let [red, green, ..] = photocraft_compose::flatten(&duotone).px[0];
    assert!((red - green).abs() < 0.01, "stored, the document is plain grey");

    let ctx = h.ctx.clone();
    let shown = crate::canvas::compare_split::displayed(&ctx, duotone.clone());
    let [red, green, ..] = photocraft_compose::flatten(&shown).px[0];
    assert!(red > green + 0.1, "drawn through the red ink, as the canvas draws the current image: {red} {green}");
    assert!(Arc::ptr_eq(&shown, &crate::canvas::compare_split::displayed(&ctx, duotone)), "kept for the next pass");

    let plain = Arc::new(photocraft_doc::Document::clone(&h.state().session.documents()[0].doc));
    assert!(Arc::ptr_eq(&plain, &crate::canvas::compare_split::displayed(&ctx, plain.clone())), "another mode is drawn as it is");
}

#[test]
fn ending_the_mode_lets_go_of_the_duotone_copy_of_the_opened_image() {
    let mut h = harness();
    let app = h.state_mut();
    app.run("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    app.run("image.mode.grayscale", json!({})).unwrap();
    let ink = json!({"name": "Red", "color": "#ff0000", "curve": [[0, 0], [100, 100]]});
    app.run("image.mode.duotone", json!({"type": "monotone", "inks": [ink]})).unwrap();
    // The opened image of this document is not Duotone: a Duotone one stands in for it.
    let duotone = Arc::new(photocraft_doc::Document::clone(&h.state().session.active().unwrap().doc));
    invoke(&mut h, COMMAND, json!({"on": true})).unwrap();

    let ctx = h.ctx.clone();
    crate::canvas::compare_split::displayed(&ctx, duotone.clone());
    assert_eq!(Arc::strong_count(&duotone), 2, "kept for the next pass, with the copy made from it");

    invoke(&mut h, COMMAND, json!({"on": false})).unwrap();
    assert_eq!(Arc::strong_count(&duotone), 1, "let go of when the mode ends");
}

#[test]
fn picking_hand_again_does_not_bring_it_back() {
    let mut h = compared();
    for tool in [Tool::Eraser, Tool::Hand] {
        crate::tool_memory::select(h.state_mut(), tool);
    }
    assert_eq!((on(h.state()), h.state().ui.tool), (false, Tool::Hand));

    // Two tool letters in one frame.
    invoke(&mut h, COMMAND, json!({"on": true})).unwrap();
    for key in [Key::E, Key::H] {
        h.input_mut().events.extend([true, false].map(|pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }));
    }
    h.run_steps(4);
    assert_eq!((on(h.state()), h.state().ui.tool), (false, Tool::Hand), "E ended it and H, pressed last, stands");
}

#[test]
fn only_a_close_of_its_own_document_that_is_allowed_ends_it() {
    let mut h = harness();
    // The other document closed is unchanged: one with unsaved work is shown for its question, which ends the mode.
    for _ in 0..2 {
        h.state_mut().run("file.new", json!({"width": 50, "height": 50})).unwrap();
    }
    h.run_steps(4);
    invoke(&mut h, COMMAND, json!({})).unwrap();

    h.state_mut().services.automation_command = Some(Box::new(|_, _| Err(photocraft_engine::EngineError::Other("refused".into()))));
    h.state_mut().automation_input = true;
    let ctx = h.ctx.clone();
    assert!(crate::menus::invoke(h.state_mut(), &ctx, "file.close", json!({})).is_err());
    assert!(on(h.state()), "a refused Close");
    h.state_mut().automation_input = false;

    assert!(invoke(&mut h, "file.close", json!({"save": true})).is_err());
    assert!(on(h.state()), "a Close with a `save` it does not take");

    assert!(invoke(&mut h, "file.close", json!({"zzTypo": 1})).is_err());
    assert!(on(h.state()), "a Close with a parameter it does not document");

    invoke(&mut h, "file.close", json!({"document": 1})).unwrap();
    assert_eq!(h.state().session.documents().len(), 2);
    assert!(on(h.state()), "another document's Close");
}

#[test]
fn a_save_script_cannot_edit_the_document_while_it_is_shown() {
    let mut h = harness();
    let (doc, revision) = {
        let st = h.state().session.active().unwrap();
        (st.doc.id, st.revision)
    };
    let path = std::env::temp_dir().join("photocraft-compare-save-script.pcraft").to_string_lossy().into_owned();
    invoke(&mut h, COMMAND, json!({})).unwrap();
    // No script is bound: the save leaves the comparison alone.
    h.state_mut().saved(doc, revision, &path, &[], false);
    assert!(on(h.state()), "a save without a script");

    let script = json!({"enabled": true, "add": {"event": "saveDocument", "steps": [["layer.new.layer", {}]]}});
    h.state_mut().session.execute("file.scripts.scriptEventsManager", script).unwrap();
    h.state_mut().saved(doc, revision, &path, &[], false);
    assert!(!on(h.state()), "a save with a script that edits ends it first");
}

/// Saves and closes that end later run their scripts while another document than the compared one may be active.
#[test]
fn a_script_of_another_document_ends_it_first() {
    let mut h = harness();
    let (other, revision) = {
        let st = h.state().session.active().unwrap();
        (st.doc.id, st.revision)
    };
    h.state_mut().run("file.new", json!({"width": 50, "height": 50})).unwrap();
    h.run_steps(4);
    for event in ["saveDocument", "closeDocument"] {
        let script = json!({"enabled": true, "removeAll": true, "add": {"event": event, "steps": [["layer.new.layer", {}]]}});
        h.state_mut().session.execute("file.scripts.scriptEventsManager", script).unwrap();
        invoke(&mut h, COMMAND, json!({"on": true})).unwrap();
        if event == "saveDocument" {
            let path = std::env::temp_dir().join("photocraft-compare-background-save.pcraft").to_string_lossy().into_owned();
            h.state_mut().saved(other, revision, &path, &[], false);
        } else {
            let missing = json!({"document": 99});
            assert!(invoke(&mut h, "file.close", missing.clone()).is_err() && h.state_mut().run("file.close", missing).is_err());
            assert!(on(h.state()), "a Close of a document that is not open");
            // As a Close held until a save ended runs: past the menus.
            h.state_mut().run("file.close", json!({"document": 0})).unwrap();
        }
        assert!(!on(h.state()), "{event}");
    }
}

/// A custom event is an event of its command: its script runs past the mode, as a built-in event's does, so the mode
/// ends first for a command of another document's Close and for a command the mode lets through.
#[test]
fn a_script_of_a_custom_event_ends_it_first() {
    const MANAGER: &str = "file.scripts.scriptEventsManager";
    let mut h = harness();
    for _ in 0..3 {
        h.state_mut().run("file.new", json!({"width": 50, "height": 50})).unwrap();
    }
    h.run_steps(4);
    for command in ["file.close", "swatches.add"] {
        // A Close of a document that is not the shown one.
        let params = if command == "file.close" { json!({"document": 1}) } else { json!({}) };
        h.state_mut().session.execute(MANAGER, json!({"enabled": true, "removeAll": true})).unwrap();
        h.state_mut().session.execute(MANAGER, json!({"addEvent": {"name": command, "label": command}})).unwrap();
        // A custom event with no script bound leaves the comparison alone.
        invoke(&mut h, COMMAND, json!({})).unwrap();
        assert!(on(h.state()), "{command}");
        invoke(&mut h, command, params.clone()).unwrap();
        assert!(on(h.state()), "{command}: no script is bound");

        let script = json!({"add": {"event": command, "steps": [["layer.new.layer", {}]]}});
        h.state_mut().session.execute(MANAGER, script).unwrap();
        invoke(&mut h, command, params).unwrap();
        assert!(!on(h.state()), "{command}: a script that edits ends it first");
        h.state_mut().session.execute(MANAGER, json!({"removeAll": true})).unwrap();
    }
}

/// A print does not lock its document, and its script runs when it ends.
#[test]
fn it_waits_for_a_print() {
    let mut h = harness();
    let (finish, wait) = std::sync::mpsc::channel::<()>();
    let work = move |_: &photocraft_engine::jobs::JobCtx| {
        let _ = wait.recv();
        Ok(())
    };
    let started = h.state_mut().session.start_job("file.print", json!({}), "Print", false, work, |_, ()| Ok(json!(null))).unwrap();
    let photocraft_engine::jobs::Started::Job(job) = started else { panic!("ran inline") };
    assert!(!enabled(&h, COMMAND));
    assert!(invoke(&mut h, COMMAND, json!({"on": true})).is_err() && !on(h.state()));
    drop(finish);
    h.state_mut().session.wait_job(job).unwrap();
    assert!(enabled(&h, COMMAND));
}

#[test]
fn saving_into_a_smart_object_is_not_held_back() {
    let h = compared();
    assert!(!crate::canvas::compare_split::blocks(h.state(), photocraft_engine::actions_cmds::SAVE_CONTENTS));
}

#[test]
fn another_document_ends_it_and_does_not_show_it() {
    let mut h = harness();
    h.state_mut().run("file.new", json!({"width": 50, "height": 50})).unwrap();
    h.run_steps(4);
    invoke(&mut h, COMMAND, json!({})).unwrap();
    h.state_mut().session.set_active(0);
    assert!(!on(h.state()));
    h.run_steps(4);
    h.state_mut().session.set_active(1);
    h.run_steps(4);
    assert!(!on(h.state()) && h.state().ui.tool == Tool::Brush);

    // There and back between two frames ends it too.
    invoke(&mut h, COMMAND, json!({})).unwrap();
    for document in [0, 1] {
        h.state_mut().run("document.activate", json!({"document": document})).unwrap();
    }
    assert!(!on(h.state()));
    invoke(&mut h, COMMAND, json!({})).unwrap();
    let ctx = h.ctx.clone();
    for item in ["window.document.0", "window.document.1"] {
        crate::menus::invoke(h.state_mut(), &ctx, item, json!({})).unwrap();
    }
    assert!(!on(h.state()), "the Window menu's documents");
}

/// A font that arrives after its layer was deleted changes only the opened image, which the canvas must draw again.
#[test]
fn a_late_font_for_the_opened_image_alone_redraws_the_canvas() {
    let mut h = harness();
    let layer = h.state_mut().run("type.create", json!({"text": "Hello", "size": 24})).unwrap()["layer"].as_u64().unwrap();
    let doc = (*h.state().session.active().unwrap().doc).clone();
    h.state_mut().session.add_document(doc, None);
    h.state_mut().sync_views();
    h.state_mut().run("layer.delete", json!({"layer": layer})).unwrap();
    h.run_steps(4);
    invoke(&mut h, COMMAND, json!({})).unwrap();
    let key = |h: &H| (crate::panels::region_versions::canvas(h.state()), h.state().session.active().unwrap().revision);
    let before = key(&h);
    let doc = h.state().session.active().unwrap().doc.id;
    let late = photocraft_engine::TypeLayerRef { doc, layer: photocraft_doc::LayerId(layer), first_snapshot: true };
    h.state_mut().session.refresh_type_layers(&[late]);
    let after = key(&h);
    assert_ne!(after.0, before.0);
    assert_eq!(after.1, before.1, "the current document has not changed");
}

/// The steps a paused playback still has to run would be held back.
#[test]
fn it_does_not_start_while_an_action_waits() {
    let mut h = harness();
    h.state_mut().run("actions.setPlayback", json!({"performance": "pause", "seconds": 60, "singleState": false})).unwrap();
    let layers = ["A", "B"].map(|name| ActionStep::new("layer.new.layer", json!({"name": name}))).to_vec();
    h.state_mut().session.actions_mut().list.push(actions_cmds::Action::new("Two", layers)).unwrap();
    assert!(enabled(&h, COMMAND));
    h.state_mut().run("actions.play", json!({"action": "Two"})).unwrap();
    assert!(crate::actions::playback::pending(h.state()), "the second step waits");
    assert!(invoke(&mut h, COMMAND, json!({})).is_err() && !on(h.state()));
}

/// The Edit Toolbar row follows Edit › Toolbar…, which waits: Done would lose the new layout.
#[test]
fn the_toolbars_edit_row_opens_no_dialog_while_it_is_on() {
    let mut h = compared();
    h.get_by_role_and_label(Role::Button, "Edit Toolbar…").click_secondary();
    h.run_steps(6);
    let row = [Role::MenuItem, Role::MenuItemCheckBox].into_iter().find_map(|role| h.query_by_role_and_label(role, "Edit Toolbar…"));
    row.expect("the flyout's row").click();
    h.run_steps(6);
    let app = h.state();
    assert!(!app.framework.dialogs.is_open::<crate::prefs_ui::CustomizeToolbarDialog>());
    assert!(app.ui.status_error && on(app), "it says why: {}", app.ui.status);
}

/// Save a Copy over the document's own file from the desktop, then Revert: the opened image turns with the file. An edit
/// made while the file is chosen (`later`) is not in the copy.
#[test]
fn a_copy_over_the_own_file_keeps_the_images_aligned_after_revert() {
    for later in [false, true] {
        copy_over_the_own_file(later);
    }
}

fn copy_over_the_own_file(later: bool) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("own.pcraft").to_string_lossy().into_owned();
    let bytes = |doc: &photocraft_doc::Document| photocraft_format::save_to_bytes(doc, &Default::default()).map_err(|e| e.to_string());
    let services = crate::Services {
        export: Some(Box::new(move |doc, _, _| Ok((bytes(doc)?, Vec::new())))),
        write: Some(Box::new(|path: &str, bytes: &[u8]| std::fs::write(path, bytes).map_err(|e| e.to_string()))),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 40, "height": 20, "background": "white"})).unwrap();
    session.execute("select.rect", json!({"x": 0, "y": 0, "width": 10, "height": 20})).unwrap();
    session.execute("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    session.execute("select.deselect", json!({})).unwrap();
    let file = bytes(&session.active().unwrap().doc).unwrap();
    std::fs::write(&path, &file).unwrap();
    photocraft_engine::file_cmds::open_bytes_as(&mut app.session, "own.pcraft", &file, None, Some(path.clone())).unwrap();
    let opened = app.session.active().unwrap().doc.clone();
    app.run("image.imageRotation.180", json!({})).unwrap();
    let doc = if later { opened } else { app.session.active().unwrap().doc.clone() };
    crate::view_cmds::write_copy(&mut app, &doc, &path, crate::FormatChoices::default()).unwrap();
    app.session.execute("file.revert", json!({})).unwrap();
    let mut at = |id: &str| [5, 35].map(|x| app.session.execute(id, json!({"x": x, "y": 10})).unwrap());
    let [left, right] = at("document.pixel");
    assert_ne!(left, right, "the file has a red side");
    assert_eq!(at("document.before").map(|before| before["pixel"].clone()), [left, right], "later: {later}");
}

#[test]
fn a_press_in_the_layers_panel_only_ends_it() {
    let mut h = harness();
    h.state_mut().run("layer.new.layer", json!({"name": "Top"})).unwrap();
    h.run_steps(4);
    invoke(&mut h, COMMAND, json!({})).unwrap();
    let active = |h: &H| h.state().session.active().unwrap().active_layer;
    let before = active(&h);
    let at = h.get_all_by_label_contains("Background").last().expect("the Background's row").rect().center();
    click(&mut h, at);
    assert_eq!((on(h.state()), active(&h)), (false, before), "the press only ends the comparison");
    click(&mut h, at);
    assert_ne!(active(&h), before, "the next click selects");
}

#[test]
fn no_command_edits_while_it_is_on_and_it_leaves_no_trace() {
    let mut h = harness();
    let saved = |h: &H| {
        let st = h.state().session.active().unwrap();
        (st.history.past_len(), st.revision, st.is_dirty(), Arc::as_ptr(&st.doc))
    };
    let before = saved(&h);
    invoke(&mut h, COMMAND, json!({})).unwrap();
    for (path, _, _, id) in crate::menu_catalog::CATALOG {
        if ["Image", "Layer", "Type", "Select", "Filter"].contains(&path[0]) && *id != "---" {
            assert!(!enabled(&h, id), "{id} is greyed");
        }
    }
    assert!(!enabled(&h, "edit.undo") && !enabled(&h, "edit.redo"));
    for id in ["view.zoomIn", "view.flipHorizontal", "view.rulers", "view.extras", "file.close", COMMAND] {
        assert!(enabled(&h, id), "{id} stays live");
    }
    for id in ["file.save", "file.saveAs", "file.saveACopy"] {
        // This window has no export service, so only the mode's own rule is asked.
        assert!(!crate::canvas::compare_split::blocks(h.state(), id), "{id} is not held back");
    }
    assert!(!enabled(&h, "ui.symmetryTransform"));
    // Whatever reaches the engine, from a panel or automation, edits nothing.
    let ids: Vec<&str> = photocraft_engine::commands::command_specs().iter().map(|command| command.id).collect();
    let edits = |h: &mut H, id: &&str| {
        let from = (saved(h), h.state().session.documents().len());
        // Guides are no part of the image, and their commands stay live as in the View menu.
        if id.starts_with("test.") || id.starts_with("file.") || id.to_lowercase().contains("guide") {
            return false;
        }
        let _ = h.state_mut().run(id, json!({}));
        (saved(h), h.state().session.documents().len()) != from
    };
    let editing: Vec<&str> = ids.into_iter().filter(|id| edits(&mut h, id)).collect();
    assert!(editing.is_empty(), "commands that edit in the mode: {editing:?}");
    assert!(on(h.state()));
    assert!(h.state_mut().run("edit.fill", json!({"contents": "white"})).unwrap_err().contains("compare"), "the refusal says why");
    invoke(&mut h, COMMAND, json!({})).unwrap();
    assert_eq!(saved(&h), before, "leaving adds nothing either");
    assert!(enabled(&h, "edit.undo"));
}

#[test]
fn a_command_that_reads_does_not_drop_a_floating_selection() {
    let mut h = harness();
    h.state_mut().run("select.rect", json!({"x": 10, "y": 10, "width": 40, "height": 40})).unwrap();
    h.state_mut().run("select.float", json!({"dx": 15, "dy": 0})).unwrap();
    invoke(&mut h, COMMAND, json!({})).unwrap();
    let state = |h: &H| h.state().session.active().map(|st| (st.floating.is_some(), st.history.past_len()));
    let before = state(&h);
    assert!(before.is_some_and(|(floating, _)| floating), "starting leaves it afloat");
    for id in ["document.pixel", "document.inspect", "command.list"] {
        assert!(h.state_mut().run(id, json!({"x": 1, "y": 1})).unwrap_err().contains("compare"), "{id}");
    }
    assert_eq!(state(&h), before);
    h.state_mut().run("document.before", json!({})).unwrap();
}

#[test]
fn automation_switches_it_and_sets_and_reads_the_line() {
    let mut h = harness();
    let answer = invoke(&mut h, COMMAND, json!({"on": true, "position": 0.3})).unwrap();
    assert_eq!(answer, json!({"on": true, "position": 0.3, "view": "leftRight"}));
    assert_eq!(position(&h), 0.3);
    assert_eq!(invoke(&mut h, COMMAND, json!({"on": true})).unwrap(), answer, "already on: nothing moves");
    for bad in [json!({"position": 1.5}), json!({"position": "left"}), json!({"on": 1})] {
        assert!(invoke(&mut h, COMMAND, bad).is_err());
    }
    assert_eq!(position(&h), 0.3);
    assert_eq!(invoke(&mut h, COMMAND, json!({"on": false})).unwrap(), json!({"on": false, "position": null, "view": "leftRight"}));
    assert_eq!(h.state().ui.tool, Tool::Brush);
}

/// What the canvas draws, on a device of its own.
mod gpu_tests {
    use super::*;

    /// Whether the screen shows the opened image (white) or the current one (red) at `at`.
    fn shows_opened(h: &mut H, at: Pos2) -> bool {
        let image = h.render().expect("the window renders");
        let ppp = h.ctx.pixels_per_point();
        let px = image.get_pixel((at.x * ppp) as u32, (at.y * ppp) as u32).0;
        assert!(px[0] > 200, "a pixel of the image at {at:?}: {px:?}");
        px[1] > 200
    }

    #[test]
    fn the_opened_image_is_left_of_the_line_and_the_current_one_right() {
        let _gpu = photocraft_testkit::gpu_lock();
        let mut h = compared();
        let looks = |h: &mut H, case: &str| {
            // Away from the handle, and inside the image on both sides of the line.
            let (x, y) = (line_x(h), testing::to_screen(h.state(), [200.0, 150.0]).y + 40.0);
            assert!(shows_opened(h, Pos2::new(x - 20.0, y)), "{case}: opened left of the line");
            assert!(!shows_opened(h, Pos2::new(x + 20.0, y)), "{case}: current right of the line");
        };
        looks(&mut h, "as started");
        h.state_mut().ui.views[0].zoom *= 0.6;
        h.run_steps(4);
        looks(&mut h, "zoomed out");
        h.state_mut().ui.views[0].rotation = 30.0;
        h.run_steps(4);
        looks(&mut h, "turned");
        h.state_mut().ui.views[0].flip_horizontal = true;
        h.run_steps(4);
        looks(&mut h, "flipped");
        let (right, y) = (canvas(&h).right(), canvas(&h).center().y + 40.0);
        invoke(&mut h, COMMAND, json!({"position": 1.0})).unwrap();
        let middle = Pos2::new(image_x(&h, 200.0), y);
        assert!(line_x(&h) >= right - 1.0 && shows_opened(&mut h, middle), "a line past the image shows one version");
    }

    /// Above 500 % the pixel grid takes its colours from what it lies over, so an edit does not show in its lines over
    /// the opened image.
    #[test]
    fn the_pixel_grid_over_the_opened_image_does_not_follow_the_current_one() {
        let _gpu = photocraft_testkit::gpu_lock();
        let mut h = harness();
        let app = h.state_mut();
        app.run("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
        app.run("select.rect", json!({"x": 20, "y": 0, "width": 20, "height": 30})).unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": "#000000"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        app.ui.view.show.pixel_grid = true;
        h.run_steps(4);
        h.state_mut().ui.views.last_mut().unwrap().zoom = 8.0;
        h.run_steps(4);
        invoke(&mut h, COMMAND, json!({"position": 1.0})).unwrap();
        // The darkest of the screen pixels across the grid line left of the document's pixel column `x`.
        let line = |h: &mut H, x: f64| {
            let at = testing::to_screen(h.state(), [x, 10.5]);
            let ppp = h.ctx.pixels_per_point();
            let image = h.render().expect("the window renders");
            let (x, y) = ((at.x * ppp) as u32, (at.y * ppp) as u32);
            (x - 2..=x + 2).map(|x| image.get_pixel(x, y).0[0]).min().unwrap()
        };
        let (unedited, edited) = (line(&mut h, 10.0), line(&mut h, 30.0));
        assert!(unedited < 250, "a line shows over white: {unedited}");
        assert!(edited.abs_diff(unedited) <= 2, "the same line where the current image was painted: {edited}, {unedited}");
    }

    #[test]
    fn both_images_stay_aligned_in_a_turned_and_flipped_view() {
        let _gpu = photocraft_testkit::gpu_lock();
        let mut h = harness();
        // Black stands at the same place in both images, so both sides show it there.
        h.state_mut().run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
        h.state_mut().run("select.rect", json!({"x": 300, "y": 0, "width": 100, "height": 300})).unwrap();
        h.state_mut().run("edit.fill", json!({"contents": "color", "color": "#000000"})).unwrap();
        h.state_mut().run("select.deselect", json!({})).unwrap();
        h.state_mut().run("image.imageRotation.90cw", json!({})).unwrap();
        h.run_steps(6);
        h.state_mut().ui.views.last_mut().unwrap().flip_horizontal = true;
        h.state_mut().ui.views.last_mut().unwrap().rotation = 20.0;
        h.run_steps(4);
        let ink = |h: &mut H, at: [f64; 2]| {
            let at = testing::to_screen(h.state(), at);
            let ppp = h.ctx.pixels_per_point();
            h.render().unwrap().get_pixel((at.x * ppp) as u32, (at.y * ppp) as u32).0[0] < 100
        };
        // The filled part lies at the bottom after the quarter turn.
        assert!(ink(&mut h, [40.0, 350.0]) && !ink(&mut h, [40.0, 100.0]));
        invoke(&mut h, COMMAND, json!({"position": 1.0})).unwrap();
        assert!(!ink(&mut h, [40.0, 350.0]) && !ink(&mut h, [40.0, 100.0]), "the opened image is white, over exactly the image's place");
        for corner in [[3.0, 3.0], [297.0, 3.0], [297.0, 397.0], [3.0, 397.0]] {
            assert!(!ink(&mut h, corner), "the opened image reaches the corner {corner:?}");
        }
    }
}
