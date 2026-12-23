//! #11748: with the Eyedropper, ⇧-click adds a colour sampler on the clicked pixel (the foreground
//! stays), ⇧⌥-click on a sampler deletes it and off one adds one, ⌥-click without ⇧ still sets
//! the background, and at the 10-sampler limit the reference's alert opens and nothing is added.

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::ToolEvent;
use crate::state::Tool;

const SHIFT: Modifiers = Modifiers::SHIFT;
const SHIFT_ALT: Modifiers = Modifiers { alt: true, shift: true, ctrl: false, mac_cmd: false, command: false };

/// 800 × 600, white, with a blue (30,30,220) rectangle at 600,350–700,450; the Eyedropper.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.run("select.rect", json!({"x": 600, "y": 350, "width": 100, "height": 100})).unwrap();
    app.run("edit.fill", json!({"color": "#1e1edc"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.ui.tool = Tool::Eyedropper;
    app.sync_views();
    app
}

/// The messages of the open alerts.
fn alerts(app: &PhotocraftApp) -> Vec<String> {
    app.framework
        .dialogs
        .open_dialogs()
        .into_iter()
        .filter(|d| d.key.as_deref() == Some("alert"))
        .filter_map(|d| Some(d.fields.as_ref()?["message"].as_str()?.to_string()))
        .collect()
}

fn click(app: &mut PhotocraftApp, x: f64, y: f64, m: Modifiers) {
    crate::canvas::tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, m);
    crate::canvas::tool_event(app, ToolEvent::Up { x, y }, m);
}

fn samplers(app: &PhotocraftApp) -> Vec<[f64; 2]> {
    app.session.active().unwrap().color_samplers.clone()
}

/// The samplers as the canvas draws them: a drag shows the one it carries before the release places it.
fn live(app: &PhotocraftApp) -> Vec<[f64; 2]> {
    crate::analysis::canvas::live_samplers(app)
}

/// The History list, oldest first, and the undo label.
fn steps(app: &PhotocraftApp) -> (usize, Option<String>) {
    let history = &app.session.active().unwrap().history;
    (history.past_len(), history.undo_label().map(str::to_string))
}

fn foreground(app: &PhotocraftApp) -> [u8; 3] {
    let c = app.session.tools.foreground;
    [0, 1, 2].map(|i| (c[i] * 255.0).round() as u8)
}

#[test]
fn shift_click_adds_a_sampler_and_keeps_the_foreground() {
    let mut app = app();
    let fg = foreground(&app);
    // Inside the pixel, not on its edge, where the screen-to-document round trip may land on
    // either neighbour.
    click(&mut app, 650.3, 400.3, SHIFT);
    assert_eq!(samplers(&app), vec![[650.5, 400.5]], "on the clicked pixel's centre");
    assert_eq!(foreground(&app), fg, "the foreground doesn't change");
}

#[test]
fn shift_alt_click_deletes_a_sampler_and_adds_one_off_a_sampler() {
    let mut app = app();
    click(&mut app, 650.3, 400.3, SHIFT);
    click(&mut app, 650.3, 400.3, SHIFT_ALT);
    assert!(samplers(&app).is_empty(), "⇧⌥ on the sampler deletes it");
    click(&mut app, 200.3, 100.3, SHIFT_ALT);
    assert_eq!(samplers(&app), vec![[200.5, 100.5]], "⇧⌥ away from any sampler adds one");
}

#[test]
fn alt_click_on_a_sampler_still_sets_the_background() {
    let mut app = app();
    click(&mut app, 650.0, 400.0, SHIFT);
    click(&mut app, 650.0, 400.0, Modifiers::ALT);
    assert_eq!(samplers(&app).len(), 1, "the sampler stays");
    let bg = app.session.tools.background;
    assert_eq!([0, 1, 2].map(|i| (bg[i] * 255.0).round() as u8), [30, 30, 220]);
}

#[test]
fn the_eleventh_shift_click_shows_the_alert_and_adds_nothing() {
    let mut app = app();
    for k in 0..10 {
        click(&mut app, 20.0 + 30.0 * f64::from(k), 50.0, SHIFT);
    }
    assert_eq!(samplers(&app).len(), 10);
    click(&mut app, 500.0, 500.0, SHIFT);
    assert_eq!(samplers(&app).len(), 10, "no 11th sampler");
    assert_eq!(alerts(&app), ["Could not create a new sampler because the maximum number of samplers is 10."]);
}

#[test]
fn plain_click_and_drag_still_sample_the_foreground() {
    let mut app = app();
    click(&mut app, 650.0, 400.0, Modifiers::NONE);
    assert_eq!(foreground(&app), [30, 30, 220]);
    assert!(samplers(&app).is_empty());
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 650.0, y: 400.0, pressure: 1.0 }, Modifiers::NONE);
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 100.0, y: 100.0, pressure: 1.0 }, Modifiers::NONE);
    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 100.0, y: 100.0 }, Modifiers::NONE);
    assert_eq!(foreground(&app), [255, 255, 255], "a drag samples where it goes");
}

#[test]
fn a_shift_click_off_the_canvas_adds_nothing() {
    let mut app = app();
    click(&mut app, -20.0, 50.0, SHIFT);
    assert!(samplers(&app).is_empty());
    assert!(alerts(&app).is_empty());
}

/// CodeRabbit on #14693: pressing ⇧ in the middle of a sampling drag doesn't stop the sampling
/// (drag sampling is unchanged), and a drag that started with ⇧ (it placed a sampler) samples
/// nothing, even if ⇧ is let go meanwhile.
#[test]
fn shift_pressed_mid_drag_keeps_sampling_and_a_shift_press_never_samples() {
    let mut app = app();
    let blue = [30, 30, 220];
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 650.0, y: 400.0, pressure: 1.0 }, Modifiers::NONE);
    assert_eq!(foreground(&app), blue);
    // ⇧ goes down and the pointer moves onto the white: it samples the white.
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 200.0, y: 100.0, pressure: 1.0 }, SHIFT);
    assert_eq!(foreground(&app), [255, 255, 255], "the drag keeps sampling with ⇧ held");
    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 200.0, y: 100.0 }, SHIFT);
    assert!(samplers(&app).is_empty(), "no sampler from a drag that began without ⇧");

    // A press with ⇧ places a sampler; the moves that follow sample nothing, ⇧ held or not.
    let fg = foreground(&app);
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 650.0, y: 400.0, pressure: 1.0 }, SHIFT);
    for m in [SHIFT, Modifiers::NONE] {
        crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 660.0, y: 410.0, pressure: 1.0 }, m);
    }
    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 660.0, y: 410.0 }, Modifiers::NONE);
    assert_eq!(samplers(&app).len(), 1, "one sampler");
    assert_eq!(foreground(&app), fg, "the drag after a ⇧ press samples nothing");
}

/// CodeRabbit on #14693: a release that another tool receives still ends a ⇧ press, so the next
/// plain Eyedropper press samples as before.
#[test]
fn a_release_taken_by_another_tool_ends_the_shift_press() {
    let mut app = app();
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 650.0, y: 400.0, pressure: 1.0 }, SHIFT);
    app.ui.tool = Tool::Hand;
    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 650.0, y: 400.0 }, Modifiers::NONE);
    app.ui.tool = Tool::Eyedropper;
    click(&mut app, 200.0, 100.0, Modifiers::NONE);
    assert_eq!(foreground(&app), [255, 255, 255], "the press samples: the ⇧ press is over");
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], via: &[([f64; 2], Modifiers)], to: [f64; 2], press: Modifiers) {
    crate::canvas::tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, press);
    for (at, m) in via {
        crate::canvas::tool_event(app, ToolEvent::Move { x: at[0], y: at[1], pressure: 1.0 }, *m);
    }
    crate::canvas::tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, press);
}

/// davidmann4's measurement on #11748: a Shift-started drag places one sampler that follows the
/// pointer and lands on the centre of the release pixel; the foreground never changes, and
/// letting go of Shift during the drag changes nothing.
#[test]
fn a_shift_drag_lands_the_new_sampler_on_the_release_pixel() {
    let mut app = app();
    let fg = foreground(&app);
    drag(&mut app, [50.3, 50.3], &[([120.2, 90.2], SHIFT), ([300.4, 200.4], Modifiers::NONE)], [300.4, 200.4], SHIFT);
    assert_eq!(samplers(&app), vec![[300.5, 200.5]], "one sampler, on the release pixel's centre");
    assert_eq!(foreground(&app), fg, "the foreground doesn't change");
}

/// The sampler follows the pointer during the drag, not only at its end.
#[test]
fn the_sampler_follows_the_pointer_during_a_shift_drag() {
    let mut app = app();
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 50.3, y: 50.3, pressure: 1.0 }, SHIFT);
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 120.2, y: 90.2, pressure: 1.0 }, SHIFT);
    assert_eq!(live(&app), vec![[120.5, 90.5]]);
    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 120.2, y: 90.2 }, SHIFT);
    assert_eq!(samplers(&app), vec![[120.5, 90.5]]);
}

/// A Shift press on a sampler grabs it: the drag moves that one, and no second one appears.
#[test]
fn a_shift_press_on_a_sampler_moves_it_and_adds_no_second_one() {
    let mut app = app();
    click(&mut app, 50.3, 50.3, SHIFT);
    assert_eq!(samplers(&app), vec![[50.5, 50.5]]);
    drag(&mut app, [50.5, 50.5], &[([200.2, 120.2], SHIFT)], [300.4, 200.4], SHIFT);
    assert_eq!(samplers(&app), vec![[300.5, 200.5]], "the same sampler, moved to the release pixel");
}

/// Shift+click (no move) on a sampler leaves it where it is and adds nothing.
#[test]
fn a_shift_click_on_a_sampler_adds_no_duplicate() {
    let mut app = app();
    click(&mut app, 50.3, 50.3, SHIFT);
    click(&mut app, 50.3, 50.3, SHIFT);
    assert_eq!(samplers(&app), vec![[50.5, 50.5]]);
}

/// Without Shift at the press, a drag from a sampler samples as before and leaves the sampler.
#[test]
fn a_plain_drag_from_a_sampler_samples_and_leaves_it() {
    let mut app = app();
    click(&mut app, 650.3, 400.3, SHIFT);
    drag(&mut app, [650.5, 400.5], &[([100.0, 100.0], Modifiers::NONE)], [100.0, 100.0], Modifiers::NONE);
    assert_eq!(samplers(&app), vec![[650.5, 400.5]], "the sampler stays put");
    assert_eq!(foreground(&app), [255, 255, 255], "the drag sampled where it went");
}

/// A drag that leaves the canvas keeps the sampler on the last pixel inside.
#[test]
fn a_shift_drag_off_the_canvas_keeps_the_sampler_inside() {
    let mut app = app();
    drag(&mut app, [50.3, 50.3], &[([120.2, 90.2], SHIFT), ([-30.0, 90.2], SHIFT)], [-30.0, 90.2], SHIFT);
    assert_eq!(samplers(&app), vec![[120.5, 90.5]]);
    // CodeRabbit on #17994: leaving the canvas, and releasing there, is a supported gesture; it reports no error.
    assert!(!app.ui.status_error, "no error status after the drag left the canvas: {:?}", app.ui.status);
}

/// #17994 review (autocraft-bot): Escape in the middle of a Shift drag puts a grabbed sampler back
/// where it was and removes the one the press added, as the Color Sampler tool's Escape does.
#[test]
fn escape_during_a_shift_drag_puts_a_grabbed_sampler_back() {
    let mut app = app();
    click(&mut app, 50.3, 50.3, SHIFT);
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 50.5, y: 50.5, pressure: 1.0 }, SHIFT);
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 200.2, y: 120.2, pressure: 1.0 }, SHIFT);
    assert_eq!(live(&app), vec![[200.5, 120.5]], "the drag moved it");
    crate::canvas::testing::key(&mut app, egui::Key::Escape, Modifiers::NONE);
    assert_eq!(samplers(&app), vec![[50.5, 50.5]], "Escape puts it back");
    assert_eq!(live(&app), samplers(&app));
    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 200.2, y: 120.2 }, SHIFT);
    assert_eq!(samplers(&app), vec![[50.5, 50.5]], "and the release moves nothing");
}

#[test]
fn escape_during_a_shift_drag_removes_the_sampler_the_press_added() {
    let mut app = app();
    click(&mut app, 50.3, 50.3, SHIFT);
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 300.3, y: 300.3, pressure: 1.0 }, SHIFT);
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 320.2, y: 330.2, pressure: 1.0 }, SHIFT);
    assert_eq!(live(&app).len(), 2, "the press added one that follows the pointer");
    crate::canvas::testing::key(&mut app, egui::Key::Escape, Modifiers::NONE);
    assert_eq!(samplers(&app), vec![[50.5, 50.5]], "Escape drops the new one and keeps the old");
    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 320.2, y: 330.2 }, SHIFT);
    assert_eq!(samplers(&app), vec![[50.5, 50.5]]);
}

/// CodeRabbit on #17994: a release that comes with a last move in the same frame still lands the
/// sampler on the release pixel, not on the pixel of the frame before.
#[test]
fn the_release_pixel_wins_over_the_last_drag_frame() {
    let mut app = app();
    click(&mut app, 50.3, 50.3, SHIFT);
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 50.5, y: 50.5, pressure: 1.0 }, SHIFT);
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 200.2, y: 120.2, pressure: 1.0 }, SHIFT);
    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 300.4, y: 200.4 }, SHIFT);
    assert_eq!(samplers(&app), vec![[300.5, 200.5]]);
}

/// A Shift click on a sampler (no drag) still leaves it exactly where it was.
#[test]
fn a_stationary_shift_click_does_not_move_the_sampler() {
    let mut app = app();
    click(&mut app, 50.3, 50.3, SHIFT);
    // Within the reach of the point but on another pixel: a click only grabs it.
    click(&mut app, 52.3, 50.3, SHIFT);
    assert_eq!(samplers(&app), vec![[50.5, 50.5]]);
}

/// CodeRabbit on #17994: Escape restores by the sampler it grabbed, not by an index another command
/// may have shifted meanwhile.
#[test]
fn escape_after_another_command_changed_the_list_touches_nothing() {
    let mut app = app();
    for x in [50.3, 100.3, 150.3] {
        click(&mut app, x, 50.3, SHIFT);
    }
    assert_eq!(samplers(&app).len(), 3);
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 100.5, y: 50.5, pressure: 1.0 }, SHIFT);
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 200.2, y: 120.2, pressure: 1.0 }, SHIFT);
    app.run("view.colorSamplers.delete", json!({"index": 0})).unwrap();
    let before = samplers(&app);
    crate::canvas::testing::key(&mut app, egui::Key::Escape, Modifiers::NONE);
    assert_eq!(samplers(&app), before, "the sampler list changed under the drag, so Escape replays nothing");
}

/// CodeRabbit on #17994 (second round): the stale-index guard must not be fooled by a sampler that
/// happens to sit where the drag left the grabbed one.
#[test]
fn escape_after_the_list_changed_ignores_a_sampler_at_the_same_place() {
    let mut app = app();
    for x in [50.3, 100.3, 150.3] {
        click(&mut app, x, 50.3, SHIFT);
    }
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 100.5, y: 50.5, pressure: 1.0 }, SHIFT);
    // The drag leaves the grabbed sampler exactly on the third one.
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 150.2, y: 50.2, pressure: 1.0 }, SHIFT);
    app.run("view.colorSamplers.delete", json!({"index": 0})).unwrap();
    let before = samplers(&app);
    crate::canvas::testing::key(&mut app, egui::Key::Escape, Modifiers::NONE);
    assert_eq!(samplers(&app), before, "the sampler now at the grabbed index is another one; Escape leaves it");
}

/// CodeRabbit on #17994 (second round): once another command changed the list, a further move of
/// the pointer no longer drags whatever sampler now sits at the grabbed index.
#[test]
fn a_drag_after_the_list_changed_moves_no_other_sampler() {
    let mut app = app();
    for x in [50.3, 100.3, 150.3] {
        click(&mut app, x, 50.3, SHIFT);
    }
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 100.5, y: 50.5, pressure: 1.0 }, SHIFT);
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 200.2, y: 120.2, pressure: 1.0 }, SHIFT);
    app.run("view.colorSamplers.delete", json!({"index": 0})).unwrap();
    let before = samplers(&app);
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 250.2, y: 150.2, pressure: 1.0 }, SHIFT);
    assert_eq!(samplers(&app), before, "the list changed under the drag, so the drag moves nothing");
    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 250.2, y: 150.2 }, SHIFT);
    assert_eq!(samplers(&app), before, "and the release moves nothing");
    crate::canvas::testing::key(&mut app, egui::Key::Escape, Modifiers::NONE);
    assert_eq!(samplers(&app), before);
}

/// CodeRabbit on #17994 (third round): deleting the grabbed sampler and adding one on the pixel the
/// list would otherwise show again must still count as a change, since samplers may share a pixel.
#[test]
fn escape_after_a_delete_and_an_add_that_restore_the_positions_touches_nothing() {
    let mut app = app();
    for x in [50.3, 100.3, 150.3] {
        click(&mut app, x, 50.3, SHIFT);
    }
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 100.5, y: 50.5, pressure: 1.0 }, SHIFT);
    // The drag leaves the grabbed sampler on the third one: [A, C, C].
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 150.2, y: 50.2, pressure: 1.0 }, SHIFT);
    // Delete it and add a sampler where it sits: the positions read [A, C, C] again.
    app.run("view.colorSamplers.delete", json!({"index": 1})).unwrap();
    app.run("view.colorSamplers.add", json!({"x": 150.2, "y": 50.2})).unwrap();
    let before = samplers(&app);
    assert_eq!(before, vec![[50.5, 50.5], [150.5, 50.5], [150.5, 50.5]]);
    crate::canvas::testing::key(&mut app, egui::Key::Escape, Modifiers::NONE);
    assert_eq!(samplers(&app), before, "another command changed the list, so Escape replays nothing");
}

/// #19025: a Shift+click that adds a sampler while Color Samplers are hidden shows them again, as the Color Sampler
/// tool does.
#[test]
fn shift_click_while_samplers_are_hidden_shows_them_again() {
    let mut app = app();
    app.ui.analysis.hide_color_samplers = true;
    click(&mut app, 650.3, 400.3, SHIFT);
    assert_eq!(samplers(&app).len(), 1, "the Shift+click added a sampler");
    assert!(!app.ui.analysis.hide_color_samplers, "a successful add shows Color Samplers again");
}

/// #14734: a Shift+drag is one New Color Sampler step, recorded at the release, and Undo takes the sampler away.
#[test]
fn a_shift_drag_is_one_new_color_sampler_step() {
    let mut app = app();
    let before = steps(&app);
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 50.3, y: 50.3, pressure: 1.0 }, SHIFT);
    for x in [120.2, 200.2, 650.2] {
        crate::canvas::tool_event(&mut app, ToolEvent::Move { x, y: 400.2, pressure: 1.0 }, SHIFT);
    }
    assert_eq!(steps(&app), before, "nothing in History while the button is down");
    let rows = crate::panels::info::sampler_readouts(&mut app);
    assert_eq!(rows.len(), 1, "the Info panel lists the carried sampler");
    assert_eq!(rows[0]["rgb"], json!([30, 30, 220]), "with the colour under it");
    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 650.2, y: 400.2 }, SHIFT);
    assert_eq!(steps(&app), (before.0 + 1, Some("New Color Sampler".into())));
    app.run("edit.undo", json!({})).unwrap();
    assert!(samplers(&app).is_empty());
    app.run("edit.redo", json!({})).unwrap();
    assert_eq!(samplers(&app), vec![[650.5, 400.5]]);
}

/// #14734: a Shift+drag from a sampler is one Drag Color Sampler step, and Shift+Alt+click on it one Delete Color
/// Sampler step.
#[test]
fn moving_and_deleting_a_sampler_are_one_step_each() {
    let mut app = app();
    click(&mut app, 50.3, 50.3, SHIFT);
    let placed = steps(&app).0;
    drag(&mut app, [50.5, 50.5], &[([120.2, 90.2], SHIFT), ([200.2, 120.2], SHIFT)], [300.4, 200.4], SHIFT);
    assert_eq!(steps(&app), (placed + 1, Some("Drag Color Sampler".into())));
    click(&mut app, 300.4, 200.4, SHIFT_ALT);
    assert_eq!(steps(&app), (placed + 2, Some("Delete Color Sampler".into())));
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(samplers(&app), vec![[300.5, 200.5]]);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(samplers(&app), vec![[50.5, 50.5]]);
}

/// Gestures that change no sampler leave History alone: an Escape, a refused 11th sampler, a press off the document.
#[test]
fn a_shift_gesture_that_changes_nothing_makes_no_step() {
    let mut app = app();
    for k in 0..9 {
        click(&mut app, 20.0 + 30.0 * f64::from(k), 50.0, SHIFT);
    }
    let before = steps(&app);
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 500.3, y: 300.3, pressure: 1.0 }, SHIFT);
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 520.2, y: 330.2, pressure: 1.0 }, SHIFT);
    crate::canvas::testing::key(&mut app, egui::Key::Escape, Modifiers::NONE);
    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 520.2, y: 330.2 }, SHIFT);
    click(&mut app, -20.0, 50.0, SHIFT);
    assert_eq!(steps(&app), before);
    click(&mut app, 500.0, 500.0, SHIFT);
    let full = steps(&app);
    click(&mut app, 600.0, 500.0, SHIFT);
    assert_eq!(steps(&app), full, "the refused 11th");
}

/// An edge sampler grabbed from just off the canvas stays where it is when the drag never comes inside.
#[test]
fn a_shift_drag_that_stays_off_the_canvas_keeps_the_edge_sampler() {
    let mut app = app();
    click(&mut app, 0.3, 50.3, SHIFT);
    let before = steps(&app);
    drag(&mut app, [-1.5, 50.3], &[([-20.0, 60.0], SHIFT)], [-40.0, 70.0], SHIFT);
    assert_eq!(samplers(&app), vec![[0.5, 50.5]]);
    assert_eq!(steps(&app), before, "nothing changed, so no step");
    drag(&mut app, [-1.5, 50.3], &[([30.3, 60.3], SHIFT)], [30.3, 60.3], SHIFT);
    assert_eq!(samplers(&app), vec![[30.5, 60.5]], "the press did grab it");
}
