//! #18703: a right press while a Gradient drag runs ends the drag there, as in the reference application. The gradient
//! (classic pixels, or a new Gradient Fill layer) is made at once from the press to the right press, as one History
//! step and with no menu; moving on and releasing the left button afterwards changes nothing. A drag still too short
//! makes nothing, and with a modifier held (not measured) the right press keeps today's behaviour.

use craft::host::target::Os;
use craft::keymap::{Key, Mods};
use craft::ui::canvas::ContextSource;
use craft::ui::runtime::windows::WindowHost;
use egui::{Modifiers, ViewportId};
use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::{Document, Layer, LayerId, Size};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{frame, move_to, press, press_both, release, secondary_click, secondary_press, secondary_release};
use crate::state::Tool;

const A: [f64; 2] = [40.0, 60.0];
const B: [f64; 2] = [160.0, 100.0];
/// Where the left button goes after the right press, away from B.
const C: [f64; 2] = [180.0, 30.0];

/// A 200×150 document with the Gradient tool in classic or Gradient (fill layer) mode.
fn app(classic: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 200, "height": 150})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Gradient;
    app.ui.tool_options.gradient_classic = classic;
    app.ui.extras.snap = false;
    app
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn newest(app: &PhotocraftApp) -> Option<String> {
    app.session.active().unwrap().history.entries().pop()
}

/// The document's layers, top to bottom, with their ids left out: ids are numbered across the process, so two
/// documents made the same way get different ones.
fn layers(app: &PhotocraftApp) -> Vec<Layer> {
    let mut layers: Vec<Layer> = app.session.active().unwrap().doc.layers.iter().cloned().collect();
    for layer in &mut layers {
        layer.id = LayerId(0);
    }
    layers
}

/// Whether a right click opened something: a canvas menu, or the preset picker, which it opens over a pixel layer.
fn menu_open(app: &PhotocraftApp) -> bool {
    app.ui.canvas_tool_menu.is_some() || app.ui.gradient_picker.is_some()
}

/// The left button down at A and dragged to B, still held.
fn drag_to_b(app: &mut PhotocraftApp) {
    press(app, A, Modifiers::NONE);
    move_to(app, [100.0, 80.0], Modifiers::NONE);
    move_to(app, B, Modifiers::NONE);
}

/// The layers and newest step of a plain drag from A through B, released at `end`, which is undone again.
fn released_at(app: &mut PhotocraftApp, end: [f64; 2]) -> (Vec<Layer>, Option<String>) {
    let before = layers(app);
    drag_to_b(app);
    release(app, end, Modifiers::NONE);
    let made = (layers(app), newest(app));
    app.run("edit.undo", json!({})).unwrap();
    assert!(layers(app) == before, "the undo takes the gradient away");
    made
}

#[test]
fn a_right_press_makes_the_gradient_there_and_the_rest_of_both_buttons_adds_nothing() {
    for classic in [true, false] {
        let mut app = app(classic);
        let before = steps(&app);
        let (reference, step) = released_at(&mut app, B);
        let made = |app: &PhotocraftApp, when: &str| {
            assert_eq!(steps(app), before + 1, "{when}: one step (classic: {classic})");
            assert_eq!(newest(app), step, "{when}: the step a release at B makes (classic: {classic})");
            assert!(layers(app) == reference, "{when}: the gradient a release at B makes (classic: {classic})");
            assert!(!menu_open(app), "{when}: no menu opens (classic: {classic})");
        };

        // The right button pressed and released while the left one stays down.
        drag_to_b(&mut app);
        secondary_click(&mut app, B, Modifiers::NONE);
        made(&app, "right click");
        move_to(&mut app, C, Modifiers::NONE);
        release(&mut app, C, Modifiers::NONE);
        made(&app, "left release after a right click");
        app.run("edit.undo", json!({})).unwrap();

        // Both buttons go down in one frame, so the press that starts the drag comes in the pass that ends it.
        press_both(&mut app, A, B);
        made(&app, "both presses in one frame");
        move_to(&mut app, C, Modifiers::NONE);
        release(&mut app, C, Modifiers::NONE);
        secondary_release(&mut app, C);
        made(&app, "both released");
        app.run("edit.undo", json!({})).unwrap();

        // The right button held while the left one comes up first.
        press(&mut app, A, Modifiers::NONE);
        move_to(&mut app, [100.0, 80.0], Modifiers::NONE);
        secondary_press(&mut app, B);
        made(&app, "right press, both held");
        move_to(&mut app, C, Modifiers::NONE);
        release(&mut app, C, Modifiers::NONE);
        secondary_release(&mut app, C);
        made(&app, "left release before the right one");
        // The consumed press is forgotten once the right button is up: a held Space lends the Hand, whose right click
        // opens a menu again.
        assert!(!app.canvas_tools.gradient.consumed_secondary, "the consumed press is forgotten (classic: {classic})");
        WindowHost::of(app.ctx()).inject_key(ViewportId::ROOT, Key::Space, Mods::NONE, true);
        frame(&mut app);
        secondary_click(&mut app, A, Modifiers::NONE);
        assert!(app.ui.canvas_tool_menu.is_some(), "the next right click opens its menu (classic: {classic})");
    }
}

/// One mode per kind of target: the engine's `create_mode_refusal` decides which modes are refused and with which text.
#[test]
fn either_drag_ending_refuses_new_and_existing_fills_in_unsupported_modes() {
    let mut app = app(false);
    // A fill like one stored before the creation guard was introduced.
    let made = app.session.execute("gradient.fill.create", json!({"from": [140, 32], "to": [170, 32]})).unwrap();
    let id = LayerId(made["layer"].as_u64().unwrap());
    let old_fill = app.session.active().unwrap().doc.layer(id).unwrap().clone();
    for (mode, redraw) in [(ColorMode::Indexed, false), (ColorMode::Bitmap, true)] {
        let message = super::cmds::create_mode_refusal(mode).unwrap();
        let mut doc = Document::with_background("Unsupported mode", Size::new(200, 150), mode, SampleType::U8, Color::WHITE);
        if redraw {
            doc.layers.push(old_fill.clone());
        }
        app.session.add_document(doc, None);
        if redraw {
            app.session.select_layer(id).unwrap();
        }
        app.sync_views();
        // A selected Gradient Fill forces live editing even when Classic was selected earlier.
        app.ui.tool_options.gradient_classic = redraw;
        assert_eq!(super::active_gradient(&app).is_some(), redraw);
        assert!(super::live_mode(&app), "{mode:?}: edits a Gradient Fill");
        let (history, before) = (steps(&app), layers(&app));
        for right_press in [false, true] {
            let case = format!("{mode:?}, redraw={redraw}, right press={right_press}");
            drag_to_b(&mut app);
            assert!(app.canvas_tools.gradient.from.is_some(), "{case}: the press reaches the live Gradient tool");
            assert_eq!(app.canvas_tools.gradient.redraw.is_some(), redraw, "{case}: the drag keeps its captured fill target");
            if right_press {
                secondary_click(&mut app, B, Modifiers::NONE);
                assert!(app.canvas_tools.gradient.from.is_none(), "{case}: the right press ends the drag before left release");
            } else {
                release(&mut app, B, Modifiers::NONE);
            }
            let dialogs = app.framework.dialogs.open_dialogs();
            assert_eq!(dialogs.len(), 1, "{case}: one alert");
            let text = dialogs[0].fields.as_ref().and_then(|fields| fields.get("message")).and_then(|value| value.as_str());
            assert_eq!(text, Some(message), "{case}: the mode alert");
            let alert = dialogs[0].id;
            crate::dialogs::testing::confirm(&mut app, alert).unwrap();
            if right_press {
                release(&mut app, C, Modifiers::NONE);
            }
            assert!(app.framework.dialogs.open_dialogs().is_empty(), "{case}: OK closes the alert and no new one opens");
            assert!(!menu_open(&app), "{case}: no context menu");
            assert_eq!(steps(&app), history, "{case}: no History entry");
            assert!(layers(&app) == before, "{case}: layers and fill geometry unchanged");
        }
    }
}

#[test]
fn a_right_press_too_early_or_with_a_modifier_and_the_menu_key_make_no_gradient() {
    let mut app = app(true);
    craft::ui::testing::windows::set_os(app.ctx(), Os::Windows);
    let (before, original) = (steps(&app), layers(&app));
    let (reference, step) = released_at(&mut app, C);

    // Before the drag is long enough the right press ends it with nothing made.
    press(&mut app, A, Modifiers::NONE);
    secondary_click(&mut app, A.map(|v| v + 0.5), Modifiers::NONE);
    move_to(&mut app, B, Modifiers::NONE);
    release(&mut app, B, Modifiers::NONE);
    assert_eq!(steps(&app), before, "too short: no step");
    assert!(layers(&app) == original, "too short: the document is unchanged");
    assert!(!menu_open(&app), "too short: no menu opens");

    // The Menu key asks for a context menu without a press: the gradient is left to the release.
    drag_to_b(&mut app);
    WindowHost::of(app.ctx()).inject_key(ViewportId::ROOT, Key::Menu, Mods::NONE, false);
    frame(&mut app);
    let request = app.canvas_tools.last_response.as_ref().and_then(|response| response.context).expect("a canvas context request");
    assert_eq!(request.source, ContextSource::Key);
    assert!(request.mods.is_none() && request.momentary.is_none());
    assert_eq!(steps(&app), before, "Menu key: no history step");
    assert!(layers(&app) == original, "Menu key: no layer changes");
    release(&mut app, C, Modifiers::NONE);
    assert_eq!(steps(&app), before + 1, "Menu key: the left release adds one step");
    assert_eq!(newest(&app), step, "Menu key: the step a plain release at C makes");
    assert!(layers(&app) == reference, "Menu key: the gradient a plain release at C makes");
    app.run("edit.undo", json!({})).unwrap();

    // Not measured with a modifier held: the drag goes on and its release makes the gradient, as before.
    drag_to_b(&mut app);
    secondary_click(&mut app, B, Modifiers::SHIFT);
    assert_eq!(steps(&app), before, "modifier: the right press makes nothing yet");
    release(&mut app, B, Modifiers::NONE);
    assert_eq!(steps(&app), before + 1, "modifier: the release makes the gradient");
}

/// Two documents side by side: a right press during a drag in the second tile ends the drag where it is in that tile.
/// The first tile is drawn first and also runs a tool host, but the drag is not its own, so it must not read the press
/// through its own view.
#[test]
fn in_tiled_documents_the_right_press_ends_the_drag_in_its_own_tile() {
    use egui::{Event, PointerButton, vec2};
    let mut h = egui_kittest::Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default())
    });
    for name in ["Left", "Right"] {
        h.state_mut().run("file.new", json!({"width": 200, "height": 150, "name": name})).unwrap();
    }
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.twoUpVertical", json!({})).unwrap();
    h.state_mut().ui.tool = Tool::Gradient;
    h.state_mut().ui.tool_options.gradient_classic = true;
    h.state_mut().ui.extras.snap = false;
    h.run_steps(8);
    assert_eq!(h.state().session.active_index(), Some(1));

    let at = |h: &egui_kittest::Harness<'static, Box<PhotocraftApp>>, p: [f64; 2]| crate::canvas::testing::to_screen(h.state(), p);
    let button = |h: &mut egui_kittest::Harness<'static, Box<PhotocraftApp>>, pos, button, pressed| {
        h.event(Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    };
    let (a, mid, b) = (at(&h, A), at(&h, [100.0, 80.0]), at(&h, B));
    h.event(Event::PointerMoved(a));
    h.run_steps(1);
    button(&mut h, a, PointerButton::Primary, true);
    for pos in [mid, b] {
        h.event(Event::PointerMoved(pos));
        h.run_steps(1);
    }
    button(&mut h, b, PointerButton::Secondary, true);
    button(&mut h, b, PointerButton::Secondary, false);
    button(&mut h, b, PointerButton::Primary, false);
    h.run_steps(3);

    let (id, p) = h.state().session.journal.last().cloned().expect("a gradient was made");
    assert_eq!(id, "paint.gradient");
    let end = |key: &str| p[key].as_array().map(|v| [v[0].as_f64().unwrap(), v[1].as_f64().unwrap()]).unwrap();
    let (from, to) = (end("from"), end("to"));
    assert!((from[0] - A[0]).abs() < 1.5 && (from[1] - A[1]).abs() < 1.5, "starts at A: {p}");
    assert!((to[0] - B[0]).abs() < 1.5 && (to[1] - B[1]).abs() < 1.5, "ends at B in its own tile: {p}");
}
