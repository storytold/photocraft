//! Real canvas Alt input edits a selected live colour stop, never its location or the foreground.
use crate::canvas::testing::{frame, key, move_to, press, release};
use crate::{PhotocraftApp, state::Tool};
use egui::Modifiers;
use photocraft_doc::{Fill, LayerId};
use photocraft_engine::gradient_fill_cmds as cmds;
use serde_json::{Value, json};

const ALT: Modifiers = Modifiers { alt: true, ..Modifiers::NONE };
const STOP: [f64; 2] = [250.0, 300.0];
const PICK: [f64; 2] = [400.0, 300.0];

fn setup(select: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width":800,"height":600,"background":"white"})).unwrap();
    app.run(cmds::CREATE, json!({"from":[100,300],"to":[700,300],"dither":false,"stops":[[0,"#000000"],[0.25,"#00ff00"],[1,"#ffffff"]]})).unwrap();
    app.ui.tool = Tool::Gradient;
    frame(&mut app);
    if select {
        press(&mut app, STOP, Modifiers::NONE);
        release(&mut app, STOP, Modifiers::NONE);
        for _ in 0..60 {
            frame(&mut app);
        }
    }
    app
}
fn past(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}
fn get(app: &mut PhotocraftApp) -> Value {
    app.run(cmds::GET, json!({})).unwrap()
}
fn stop_rgb(app: &PhotocraftApp) -> [f32; 3] {
    let state = app.session.active().unwrap();
    let layer = state.doc.layer(state.active_layer.unwrap()).unwrap();
    let Fill::Gradient { stops, .. } = cmds::source_view(crate::gradient_ui::fill_of(layer).unwrap()) else { panic!("gradient") };
    stops[1].1.to_rgb()
}
fn expected(app: &mut PhotocraftApp, at: [f64; 2]) -> [f32; 3] {
    crate::canvas::sampling::composite_color(app, at[0], at[1]).unwrap()
}
fn same_rgb(a: [f32; 3], b: [f32; 3]) {
    for (a, b) in a.into_iter().zip(b) {
        assert!((a - b).abs() < 1e-5, "selected stop must take the release composite: {a} != {b}");
    }
}
fn geometry(value: &Value) -> Value {
    json!({"from":value["from"],"to":value["to"],"locations": value["stops"].as_array().unwrap().iter().map(|stop| stop[0].clone()).collect::<Vec<_>>()})
}

#[test]
fn selected_stop_alt_click_commits_composite_once_and_undo_redo_preserve_foreground() {
    let mut app = setup(true);
    let (before, old, fg) = (past(&app), get(&mut app), app.session.tools.foreground);
    let rgb = expected(&mut app, PICK);
    let original = stop_rgb(&app);
    assert_ne!(rgb, original);
    press(&mut app, PICK, ALT);
    assert_eq!(past(&app), before);
    assert_eq!(app.session.tools.foreground, fg);
    release(&mut app, PICK, ALT);
    same_rgb(stop_rgb(&app), rgb);
    assert_eq!(geometry(&get(&mut app)), geometry(&old));
    assert_eq!(past(&app), before + 1);
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Change color stop color"));
    assert_eq!(app.session.tools.foreground, fg);
    app.run("edit.undo", json!({})).unwrap();
    same_rgb(stop_rgb(&app), original);
    app.run("edit.redo", json!({})).unwrap();
    same_rgb(stop_rgb(&app), rgb);
    assert_eq!(app.session.tools.foreground, fg);
}

#[test]
fn a_raw_alt_click_and_modifier_release_batch_keeps_the_selected_stop_route() {
    use crate::canvas::testing::{raw_frame, to_screen};
    use egui::{Event, PointerButton};
    for alt_up_before_button_up in [false, true] {
        let mut app = setup(true);
        let (before, old, fg) = (past(&app), get(&mut app), app.session.tools.foreground);
        let rgb = expected(&mut app, PICK);
        assert_ne!(stop_rgb(&app), rgb, "the sampled composite changes the selected stop");
        assert!(super::sample_target(&app).is_some(), "the raw press starts with a selected stop");
        let route = |app: &PhotocraftApp| {
            (
                super::sample_target(app).is_some(),
                app.canvas_tools.last_response.as_ref().and_then(|response| response.gesture),
                app.session.tools.foreground,
                stop_rgb(app),
                app.session.journal.last().cloned(),
            )
        };
        let mut trace = vec![route(&app)];
        let at = to_screen(&app, PICK);
        let mut events = vec![
            Event::ModifiersChanged(ALT),
            Event::PointerMoved(at),
            Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: ALT },
        ];
        if alt_up_before_button_up {
            events.push(Event::ModifiersChanged(Modifiers::NONE));
        }
        events.push(Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: if alt_up_before_button_up { Modifiers::NONE } else { ALT },
        });
        events.push(Event::ModifiersChanged(Modifiers::NONE));
        raw_frame(&mut app, events);
        trace.push(route(&app));
        for _ in 0..4 {
            frame(&mut app);
            trace.push(route(&app));
        }
        assert_eq!(
            past(&app),
            before + 1,
            "raw sample history, Alt up before button up={alt_up_before_button_up}; (selected target, host gesture, foreground, stop, last command): {trace:?}"
        );
        eprintln!(
            "raw sample color, Alt up before button up={alt_up_before_button_up}, expected={rgb:?}; (selected target, host gesture, foreground, stop, last command): {trace:?}"
        );
        same_rgb(stop_rgb(&app), rgb);
        assert_eq!(app.session.tools.foreground, fg, "the raw batch must not choose the foreground eyedropper");
        assert_eq!(geometry(&get(&mut app)), geometry(&old));
        assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Change color stop color"));
    }
}

#[test]
fn alt_sample_at_the_history_limit_labels_the_new_row_and_undoes_only_the_stop_edit() {
    let mut app = setup(true);
    let limit = app.session.active().unwrap().history.max_states;
    for i in 0..limit {
        app.run("layer.renameLayer", json!({"name": format!("Gradient {i}")})).unwrap();
    }
    frame(&mut app);
    let before = app.session.active().unwrap().history.clone();
    assert_eq!(past(&app), limit - 1, "the actual commands filled History to its limit");
    let (old, fg, original) = (get(&mut app), app.session.tools.foreground, stop_rgb(&app));
    let rgb = expected(&mut app, PICK);
    assert_ne!(rgb, original);
    press(&mut app, PICK, ALT);
    release(&mut app, PICK, ALT);
    let history = &app.session.active().unwrap().history;
    assert_eq!(history.past_len(), limit - 1, "the new row evicts an older row");
    assert_ne!(history.row_id(limit - 1), before.row_id(limit - 1), "a new state has its own identity");
    assert_eq!(history.undo_label(), Some("Change color stop color"));
    same_rgb(stop_rgb(&app), rgb);
    assert_eq!(geometry(&get(&mut app)), geometry(&old));
    assert_eq!(app.session.tools.foreground, fg);
    app.run("edit.undo", json!({})).unwrap();
    same_rgb(stop_rgb(&app), original);
    assert_eq!(get(&mut app), old, "Undo changes only the sampled stop");
    assert_eq!(app.session.active().unwrap().history.undo_label(), before.undo_label());
    app.run("edit.redo", json!({})).unwrap();
    same_rgb(stop_rgb(&app), rgb);
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Change color stop color"));
    assert_eq!(app.session.tools.foreground, fg);
}

#[test]
fn sampling_the_same_color_keeps_the_previous_history_row_and_label() {
    let mut app = setup(false);
    app.run(cmds::STOP, json!({"action": "color", "index": 1, "color": "#000000"})).unwrap();
    frame(&mut app);
    press(&mut app, STOP, Modifiers::NONE);
    release(&mut app, STOP, Modifiers::NONE);
    for _ in 0..60 {
        frame(&mut app);
    }
    app.run("layer.renameLayer", json!({"name": "Before no-op sample"})).unwrap();
    let (before, old, fg) = (app.session.active().unwrap().history.clone(), get(&mut app), app.session.tools.foreground);
    let at = [50.0, 200.0]; // Before the gradient's start: the selected stop and the composite are both black.
    assert_eq!(expected(&mut app, at), stop_rgb(&app));
    assert!(super::sample_target(&app).is_some(), "the selected stop takes the sampler route");
    press(&mut app, at, ALT);
    release(&mut app, at, ALT);
    assert!(!app.ui.status_error, "the no-op command succeeds: {}", app.ui.status);
    let history = &app.session.active().unwrap().history;
    assert_eq!(history.past_len(), before.past_len());
    assert_eq!(history.row_id(history.past_len()), before.row_id(before.past_len()));
    assert_eq!(history.undo_label(), before.undo_label(), "a successful no-op must not rename the preceding edit");
    assert_eq!(get(&mut app), old);
    assert_eq!(app.session.tools.foreground, fg);
}

#[test]
fn alt_drag_from_the_selected_stop_samples_release_without_moving_the_stop() {
    let mut app = setup(true);
    let (before, old, fg) = (past(&app), get(&mut app), app.session.tools.foreground);
    let rgb = expected(&mut app, PICK);
    press(&mut app, STOP, ALT);
    move_to(&mut app, [325.0, 300.0], ALT);
    move_to(&mut app, PICK, ALT);
    assert_eq!(get(&mut app), old);
    assert_eq!(past(&app), before);
    release(&mut app, PICK, ALT);
    same_rgb(stop_rgb(&app), rgb);
    assert_eq!(geometry(&get(&mut app)), geometry(&old));
    assert_eq!(past(&app), before + 1);
    assert_eq!(app.session.tools.foreground, fg);
}

#[test]
fn cancelling_a_stop_sample_keeps_fill_foreground_and_previous_history_label() {
    let mut app = setup(true);
    let (before, old, fg) = (past(&app), get(&mut app), app.session.tools.foreground);
    let label = app.session.active().unwrap().history.undo_label().map(str::to_owned);
    press(&mut app, STOP, ALT);
    move_to(&mut app, PICK, ALT);
    key(&mut app, egui::Key::Escape, ALT);
    release(&mut app, PICK, ALT);
    assert_eq!(get(&mut app), old);
    assert_eq!(app.session.tools.foreground, fg);
    assert_eq!(past(&app), before);
    assert_eq!(app.session.active().unwrap().history.undo_label(), label.as_deref());
}

#[test]
fn no_selected_stop_keeps_the_foreground_eyedropper() {
    let mut app = setup(false);
    let (before, old) = (past(&app), get(&mut app));
    let rgb = expected(&mut app, [400.0, 200.0]);
    press(&mut app, [400.0, 200.0], ALT);
    release(&mut app, [400.0, 200.0], ALT);
    same_rgb(app.session.tools.foreground[..3].try_into().unwrap(), rgb);
    assert_eq!(get(&mut app), old);
    assert_eq!(past(&app), before);
}

#[test]
fn a_selected_midpoint_keeps_the_foreground_eyedropper() {
    let mut app = setup(false);
    // Midpoint of the 25%–100% segment, not a colour stop.
    press(&mut app, [475.0, 300.0], Modifiers::NONE);
    release(&mut app, [475.0, 300.0], Modifiers::NONE);
    let old = get(&mut app);
    let rgb = expected(&mut app, [400.0, 200.0]);
    press(&mut app, [400.0, 200.0], ALT);
    release(&mut app, [400.0, 200.0], ALT);
    same_rgb(app.session.tools.foreground[..3].try_into().unwrap(), rgb);
    assert_eq!(get(&mut app), old);
}

#[test]
fn an_external_ramp_edit_invalidates_the_selected_index() {
    let mut app = setup(true);
    app.run(cmds::STOP, json!({"action":"delete","index":1})).unwrap();
    frame(&mut app);
    let old = get(&mut app);
    let rgb = expected(&mut app, [400.0, 200.0]);
    press(&mut app, [400.0, 200.0], ALT);
    release(&mut app, [400.0, 200.0], ALT);
    same_rgb(app.session.tools.foreground[..3].try_into().unwrap(), rgb);
    assert_eq!(get(&mut app), old);
}

#[test]
fn switching_document_during_sampling_cannot_edit_either_fill() {
    let mut app = setup(true);
    let first = app.session.active().unwrap().doc.id;
    let old = get(&mut app);
    let fg = app.session.tools.foreground;
    press(&mut app, STOP, ALT);
    app.run("file.new", json!({"width":800,"height":600,"background":"white"})).unwrap();
    frame(&mut app);
    release(&mut app, PICK, ALT);
    assert_eq!(app.session.tools.foreground, fg);
    let source = app.session.documents().iter().find(|state| state.doc.id == first).unwrap();
    let layer: LayerId = source.active_layer.unwrap();
    let fill = crate::gradient_ui::fill_of(source.doc.layer(layer).unwrap()).unwrap();
    assert_eq!(cmds::describe_fill(fill, photocraft_compose::fill_frame(source.doc.layer(layer).unwrap(), source.doc.bounds()))["stops"], old["stops"]);
}

#[test]
fn switching_away_and_back_during_sampling_cancels_without_a_history_edit() {
    let mut app = setup(true);
    let gradient = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let other = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.select", json!({"layer": gradient.0})).unwrap();
    frame(&mut app);
    let (before, old, fg) = (past(&app), get(&mut app), app.session.tools.foreground);
    let label = app.session.active().unwrap().history.undo_label().map(str::to_owned);
    assert_ne!(stop_rgb(&app), expected(&mut app, PICK), "a sample would change the stop");
    press(&mut app, STOP, ALT);
    let changes = app.session.active_layer_changes();
    app.run("layer.select", json!({"layer": other.0})).unwrap();
    app.run("layer.select", json!({"layer": gradient.0})).unwrap();
    assert_ne!(app.session.active_layer_changes(), changes, "the real selection commands record a round trip");
    release(&mut app, PICK, ALT);
    assert_eq!(get(&mut app), old);
    assert_eq!(past(&app), before);
    assert_eq!(app.session.active().unwrap().history.undo_label(), label.as_deref());
    assert_eq!(app.session.tools.foreground, fg);
}

#[test]
fn no_fill_layer_keeps_the_foreground_eyedropper() {
    for classic in [false, true] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width":800,"height":600,"background":"white"})).unwrap();
        app.ui.tool = Tool::Gradient;
        app.ui.tool_options.gradient_classic = classic;
        frame(&mut app);
        let before = past(&app);
        let rgb = expected(&mut app, PICK);
        press(&mut app, PICK, ALT);
        release(&mut app, PICK, ALT);
        same_rgb(app.session.tools.foreground[..3].try_into().unwrap(), rgb);
        assert_eq!(past(&app), before);
    }
}

#[test]
fn a_ramp_change_during_sampling_cannot_reinterpret_the_held_index_or_rename_its_history() {
    let mut app = setup(true);
    let fg = app.session.tools.foreground;
    press(&mut app, STOP, ALT);
    app.run(cmds::STOP, json!({"action":"delete","index":1})).unwrap();
    let (old, before) = (get(&mut app), past(&app));
    let label = app.session.active().unwrap().history.undo_label().map(str::to_owned);
    release(&mut app, PICK, ALT);
    assert_eq!(get(&mut app), old);
    assert_eq!(past(&app), before);
    assert_eq!(app.session.active().unwrap().history.undo_label(), label.as_deref());
    assert_eq!(app.session.tools.foreground, fg);
}

#[test]
fn selected_stop_alt_hover_is_a_pipette_and_shift_alt_retains_the_sampler_route() {
    use craft::behavior::{Cursor, IconId, PaintedCursor};
    let mut app = setup(true);
    let (before, old, fg) = (past(&app), get(&mut app), app.session.tools.foreground);
    move_to(&mut app, STOP, Modifiers::NONE);
    let normal = craft::ui::runtime::cursor::current(app.ctx());
    move_to(&mut app, STOP, ALT);
    assert!(
        matches!(craft::ui::runtime::cursor::current(app.ctx()), Some(Cursor::Painted(PaintedCursor::Tool { icon, .. })) if icon == IconId::new("eyedropper"))
    );
    move_to(&mut app, STOP, Modifiers::NONE);
    // The injected event used the last pass's tool-region parts; let the restored overlay publish its hover.
    frame(&mut app);
    assert_eq!(craft::ui::runtime::cursor::current(app.ctx()), normal);
    // An off-image pointer keeps the pre-existing foreground sampler's cursor routing.
    let mut baseline = setup(false);
    move_to(&mut baseline, [400.0, -20.0], ALT);
    move_to(&mut app, [400.0, -20.0], ALT);
    assert_eq!(craft::ui::runtime::cursor::current(app.ctx()), craft::ui::runtime::cursor::current(baseline.ctx()));
    assert_eq!(past(&app), before);
    assert_eq!(get(&mut app), old);
    assert_eq!(app.session.tools.foreground, fg);
    let samplers = app.session.active().unwrap().color_samplers.len();
    let mods = Modifiers::ALT | Modifiers::SHIFT;
    press(&mut app, [400.0, 200.0], mods);
    release(&mut app, [400.0, 200.0], mods);
    assert_eq!(app.session.active().unwrap().color_samplers.len(), samplers + 1);
    assert_eq!(get(&mut app), old);
    assert_eq!(app.session.tools.foreground, fg);
}

#[test]
fn releasing_alt_during_the_drag_keeps_the_original_stop_sampling_gesture() {
    let mut app = setup(true);
    let (before, old, fg) = (past(&app), get(&mut app), app.session.tools.foreground);
    let rgb = expected(&mut app, PICK);
    press(&mut app, STOP, ALT);
    move_to(&mut app, PICK, Modifiers::NONE);
    release(&mut app, PICK, Modifiers::NONE);
    same_rgb(stop_rgb(&app), rgb);
    assert_eq!(geometry(&get(&mut app)), geometry(&old));
    assert_eq!(past(&app), before + 1);
    assert_eq!(app.session.tools.foreground, fg);
}

#[test]
fn release_outside_the_image_keeps_the_old_stop_and_history_label() {
    let mut app = setup(true);
    let (before, old, fg) = (past(&app), get(&mut app), app.session.tools.foreground);
    let label = app.session.active().unwrap().history.undo_label().map(str::to_owned);
    press(&mut app, STOP, ALT);
    release(&mut app, [810.0, 300.0], ALT);
    assert_eq!(get(&mut app), old);
    assert_eq!(past(&app), before);
    assert_eq!(app.session.tools.foreground, fg);
    assert_eq!(app.session.active().unwrap().history.undo_label(), label.as_deref());
}
