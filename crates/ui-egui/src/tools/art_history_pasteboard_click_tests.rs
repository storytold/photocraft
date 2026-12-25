//! #27170: a click on the pasteboard with the Art History Brush adds its History state, except the click that commits a
//! valid value typed in the options bar, which only commits.

use egui::accesskit::Role;
use egui::{Key, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 8.0, "angle": 0.0}})).unwrap();
    app.ui.tool = Tool::ArtHistoryBrush;
    app.ui.tool_options.art_history_area = 0.0;
    app_harness(app)
}

fn click(h: &mut H, at: Pos2) {
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(4);
}

fn click_doc(h: &mut H, at: [f64; 2]) {
    let at = crate::canvas::testing::to_screen(h.state(), at);
    click(h, at);
}

const PASTEBOARD: [f64; 2] = [-30.0, 24.0];

/// Types `text` in the options bar's `field`, without committing it.
fn draft(h: &mut H, field: &str, text: &str) {
    let named = |label: String| label.trim_end_matches(':') == field;
    let at = h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(named)).expect(field).rect().center();
    click(h, at);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(3);
}

/// The image and the source are nearly the same dark colour, so Tolerance 100 holds every stroke back: near white it
/// would start them (#28459).
fn held_back_by_tolerance(app: &mut PhotocraftApp) {
    app.ui.tool_options.art_history_tolerance = 100.0;
    app.run("edit.fill", json!({"color": "#101010"})).unwrap();
    app.run("history.setSource", json!({"state": 1})).unwrap();
    app.run("edit.fill", json!({"color": "#202020"})).unwrap();
}

fn steps(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn background_pixel(h: &H, x: i32, y: i32) -> [f32; 4] {
    h.state().session.active().unwrap().doc.background().and_then(|l| l.surface()).unwrap().rgba(x, y)
}

fn alerts(h: &H) -> usize {
    h.state().framework.dialogs.open_dialogs().len()
}

#[test]
fn a_click_on_the_pasteboard_adds_a_state() {
    let mut h = harness();
    let n = steps(&h);
    click_doc(&mut h, PASTEBOARD);
    assert_eq!(steps(&h), n + 1);
    assert_eq!(h.state().session.active().unwrap().history.undo_label(), Some("Art History Brush"));
}

#[test]
fn a_pasteboard_click_that_commits_a_valid_value_only_commits() {
    for field in ["Angle", "Area", "Tolerance", "Opacity"] {
        let mut h = harness();
        let n = steps(&h);
        draft(&mut h, field, "30");
        click_doc(&mut h, PASTEBOARD);
        let o = &h.state().ui.tool_options;
        let value = match field {
            "Angle" => h.state().session.tools.brush.angle,
            "Area" => o.art_history_area,
            "Opacity" => (h.state().session.tools.brush.opacity * 100.0).round(),
            _ => o.art_history_tolerance,
        };
        assert_eq!((value, steps(&h), alerts(&h)), (30.0, n, 0), "{field}");
        click_doc(&mut h, PASTEBOARD);
        assert_eq!(steps(&h), n + 1, "{field}: the next click is a stroke");
    }
}

/// A state added by that click would discard the steps undone before it.
#[test]
fn a_pasteboard_click_that_commits_a_value_keeps_the_undone_steps() {
    let mut h = harness();
    h.state_mut().run("edit.fill", json!({"color": "#2030c0"})).unwrap();
    assert!(h.state_mut().session.undo());
    draft(&mut h, "Opacity", "30");
    click_doc(&mut h, PASTEBOARD);
    assert!(h.state_mut().session.redo());
}

/// The press and the release reach the app in one pass.
#[test]
fn a_fast_pasteboard_click_that_commits_a_value_only_commits() {
    let mut h = harness();
    let n = steps(&h);
    draft(&mut h, "Angle", "30");
    let pos = crate::canvas::testing::to_screen(h.state(), PASTEBOARD);
    h.hover_at(pos);
    h.run_steps(1);
    for pressed in [true, false] {
        h.input_mut().events.push(egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    }
    h.run_steps(4);
    assert_eq!((h.state().session.tools.brush.angle, steps(&h)), (30.0, n));
}

/// Sends primary clicks at `pos` in one input batch, each with its modifiers, after `typed` text and `key`.
fn clicks_in_one_batch(h: &mut H, pos: Pos2, typed: Option<&str>, key: Option<Key>, clicks: &[Modifiers]) {
    h.hover_at(pos);
    h.run_steps(1);
    let events = &mut h.input_mut().events;
    events.extend(typed.map(|text| egui::Event::Text(text.into())));
    for pressed in [true, false] {
        events.extend(key.map(|key| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }));
    }
    for &modifiers in clicks {
        for pressed in [true, false] {
            events.push(egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers });
        }
    }
    h.run_steps(10);
}

/// Only the press that ended the edit commits: a later one in the same batch is a stroke, also when the paint tool
/// refused the first (a Command-click), and so is a click after Enter, Escape or Tab. The UI runtime holds a Tab that
/// follows typing, and the click after it, for the next frame.
#[test]
fn a_later_click_in_the_same_batch_is_a_stroke() {
    let command = Modifiers::COMMAND;
    for (case, typed, key, clicks) in [
        ("two clicks", None, None, &[Modifiers::NONE, Modifiers::NONE][..]),
        ("a Command-click first", None, None, &[command, Modifiers::NONE][..]),
        ("Enter first", None, Some(Key::Enter), &[Modifiers::NONE][..]),
        ("Escape first", None, Some(Key::Escape), &[Modifiers::NONE][..]),
        ("Tab first", None, Some(Key::Tab), &[Modifiers::NONE][..]),
        ("typing and Tab first", Some("0"), Some(Key::Tab), &[Modifiers::NONE][..]),
    ] {
        let mut h = harness();
        // Else the Command-click deselects the layer the next stroke paints on.
        h.state_mut().ui.tool_options.move_auto_select = false;
        let n = steps(&h);
        // The batch's own typing ends the value.
        draft(&mut h, "Angle", if typed.is_some() { "3" } else { "30" });
        let pos = crate::canvas::testing::to_screen(h.state(), PASTEBOARD);
        clicks_in_one_batch(&mut h, pos, typed, key, clicks);
        // Escape gives the typing up.
        let angle = if key == Some(Key::Escape) { 0.0 } else { 30.0 };
        assert_eq!((h.state().session.tools.brush.angle, steps(&h)), (angle, n + 1), "{case}");
    }
}

/// A fast drag across the image can have no sample on it. The tolerance holds its paint back, which adds a state.
#[test]
fn a_drag_across_the_image_without_a_sample_on_it_still_adds_a_state() {
    let mut h = harness();
    held_back_by_tolerance(h.state_mut());
    let n = steps(&h);
    let before = background_pixel(&h, 32, 24);
    draft(&mut h, "Angle", "30");
    let [from, to] = [PASTEBOARD, [94.0, 24.0]].map(|at| crate::canvas::testing::to_screen(h.state(), at));
    h.hover_at(from);
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(egui::Event::PointerMoved(to));
    h.event(egui::Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(4);
    assert_eq!((h.state().session.tools.brush.angle, steps(&h)), (30.0, n + 1));
    assert_eq!(background_pixel(&h, 32, 24), before);
}

/// A held press starts new strokes around the pointer, here some on the image, where the tolerance holds them back.
#[test]
fn a_held_press_beside_the_image_that_commits_a_value_keeps_the_undone_steps() {
    let mut h = harness();
    let app = h.state_mut();
    app.ui.tool_options.art_history_area = 50.0;
    held_back_by_tolerance(app);
    app.run("edit.fill", json!({"color": "#303030"})).unwrap();
    assert!(app.session.undo());
    let n = steps(&h);
    draft(&mut h, "Opacity", "30");
    let pos = crate::canvas::testing::to_screen(h.state(), [-2.0, 24.0]);
    h.hover_at(pos);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(40);
    }
    assert_eq!(steps(&h), n);
    assert!(h.state_mut().session.redo());
}

#[test]
fn a_drag_from_the_pasteboard_that_commits_a_value_still_paints_the_image() {
    let mut h = harness();
    let n = steps(&h);
    draft(&mut h, "Angle", "30");
    let at = |h: &H, x: f64| crate::canvas::testing::to_screen(h.state(), [x, 24.0]);
    let (from, to) = (at(&h, PASTEBOARD[0]), at(&h, 32.0));
    h.hover_at(from);
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(egui::Event::PointerMoved(to));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(4);
    assert_eq!((h.state().session.tools.brush.angle, steps(&h)), (30.0, n + 1));
}

#[test]
fn an_out_of_range_angle_alerts_and_the_click_still_adds_a_state() {
    let mut h = harness();
    let n = steps(&h);
    draft(&mut h, "Angle", "400");
    click_doc(&mut h, PASTEBOARD);
    assert_eq!(alerts(&h), 1);
    let ok = h.query_all_by_label("OK").next().expect("the alert's OK").rect().center();
    click(&mut h, ok);
    assert_eq!((h.state().session.tools.brush.angle, steps(&h), alerts(&h)), (180.0, n + 1, 0));
}

/// Not measured on the image: the click that commits the value paints there, as before.
#[test]
fn a_click_on_the_image_that_commits_a_value_still_paints() {
    let mut h = harness();
    h.state_mut().run("edit.fill", json!({"color": "#2030c0"})).unwrap();
    h.state_mut().run("history.setSource", json!({"state": 0})).unwrap();
    let n = steps(&h);
    draft(&mut h, "Angle", "30");
    let before = background_pixel(&h, 32, 24);
    click_doc(&mut h, [32.0, 24.0]);
    assert_eq!((h.state().session.tools.brush.angle, steps(&h)), (30.0, n + 1));
    assert_ne!(background_pixel(&h, 32, 24), before);
}

/// The strokes of a click just beside the image reach over its edge.
#[test]
fn a_click_near_the_edge_that_commits_a_value_still_paints_what_reaches_the_image() {
    let mut h = harness();
    h.state_mut().run("edit.fill", json!({"color": "#2030c0"})).unwrap();
    h.state_mut().run("history.setSource", json!({"state": 0})).unwrap();
    let n = steps(&h);
    draft(&mut h, "Opacity", "30");
    let before = background_pixel(&h, 0, 24);
    click_doc(&mut h, [-2.0, 24.0]);
    assert_eq!(steps(&h), n + 1);
    assert_ne!(background_pixel(&h, 0, 24), before);
}

/// The box around this path overlaps the image; the path itself does not.
#[test]
fn a_drag_around_a_corner_that_commits_a_value_only_commits() {
    let mut h = harness();
    h.state_mut().run("tools.setBrush", json!({"brush": {"size": 1.0}})).unwrap();
    let n = steps(&h);
    draft(&mut h, "Angle", "30");
    let path = [[-30.0, 24.0], [-30.0, -30.0], [32.0, -30.0]].map(|at| crate::canvas::testing::to_screen(h.state(), at));
    h.hover_at(path[0]);
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: path[0], button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for pos in &path[1..] {
        h.event(egui::Event::PointerMoved(*pos));
        h.run_steps(1);
    }
    h.event(egui::Event::PointerButton { pos: path[2], button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(4);
    assert_eq!((h.state().session.tools.brush.angle, steps(&h)), (30.0, n));
}

/// Enter closes the alert while the button is still down.
#[test]
fn an_alert_closed_before_the_release_still_counts_the_click_as_a_stroke() {
    let mut h = harness();
    let n = steps(&h);
    draft(&mut h, "Angle", "400");
    let pos = crate::canvas::testing::to_screen(h.state(), PASTEBOARD);
    h.hover_at(pos);
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(3);
    assert_eq!(alerts(&h), 1);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(alerts(&h), 0);
    h.event(egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(4);
    assert_eq!((h.state().session.tools.brush.angle, steps(&h)), (180.0, n + 1));
}
