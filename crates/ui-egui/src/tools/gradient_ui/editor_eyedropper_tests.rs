//! #28959: while a colour stop is selected in the Gradient tool's Gradient Editor, the toolbar and the options bar show
//! the Eyedropper and a click on the image gives the stop the colour there, with the Eyedropper's Sample Size. The stop
//! bar shows it at once and the stop stays selected; Cancel and Escape drop it, OK stores it. However the dialog closes
//! the Gradient tool shows again. Sampling adds no history state and leaves the foreground colour, and without a
//! selected colour stop a click changes no stop.

use craft::color_ui::ui::{SampleSize, SampleSource};
use egui::accesskit::{Role, Toggled};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::presets::PresetsExt as _;
use photocraft_engine::presets::gradients::StopColor;
use serde_json::json;

use crate::PhotocraftApp;
use crate::dialogs::canvas_input::shown_tool;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The whole app over a 400 x 300 white document whose columns 0 to 19 are red, the Gradient tool in Classic gradient,
/// the foreground green.
fn app() -> H {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut session = photocraft_engine::Session::new();
        session.prefs.edit(|prefs| {
            prefs.tools.enable_flick_panning = false;
            prefs.general.animated_zoom = false;
        });
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), session, crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
        app.run("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 300})).unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        app.run("tools.setColors", json!({"foreground": "#00ff00"})).unwrap();
        app.ui.tool = Tool::Gradient;
        app.ui.tool_options.gradient_classic = true;
        app
    });
    h.run_steps(8);
    h
}

fn editor(h: &H) -> Option<&crate::dialogs::layer_style::gradient_field::GradientEditorDialog> {
    super::open_dialog(h.state())
}

fn is_open(h: &H) -> bool {
    editor(h).is_some()
}

/// A pointer click at `at`: a move, a press and a release, each in a frame of its own.
fn click_at(h: &mut H, at: Pos2) {
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(4);
}

/// Opens the editor with a click on the options bar's gradient preview.
fn open(h: &mut H) {
    let at = h.get_by_label("Gradient picker").rect().center();
    click_at(h, at);
    assert!(is_open(h), "the preview opened the Gradient Editor");
}

/// Opens the editor and selects its first colour stop: the editor opens with no stop selected (#28953).
fn open_on_first_stop(h: &mut H) {
    open(h);
    let count = editor(h).unwrap().current().stops.color.len();
    click_marker(h, &format!("Color stop 1 of {count}"));
}

fn window(h: &H) -> Rect {
    h.get_by_role_and_label(Role::Dialog, "Gradient Editor").rect()
}

/// A click on the image at document point `at`, which must be clear of the dialog.
fn click_image(h: &mut H, at: [f64; 2]) {
    let pos = crate::canvas::testing::to_screen(h.state(), at);
    assert!(!window(h).contains(pos), "the click at {pos:?} is clear of the dialog");
    click_at(h, pos);
}

/// Clicks the stop bar's marker named `name` ("Color stop 2 of 2").
fn click_marker(h: &mut H, name: &str) {
    let at = h.get_by_role_and_label(Role::GraphicsObject, name).rect().center();
    click_at(h, at);
}

fn marker_value(h: &H, name: &str) -> String {
    h.get_by_role_and_label(Role::GraphicsObject, name).accesskit_node().value().unwrap_or_default()
}

fn history(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn foreground(h: &H) -> [f32; 3] {
    let [r, g, b, _] = h.state().session.tools.foreground;
    [r, g, b]
}

fn tool_stops(h: &H) -> Vec<(f32, StopColor)> {
    h.state().session.presets().gradient.stops.clone()
}

/// The colour of the editor's colour stop `i` as edited.
fn stop_color(h: &H, i: usize) -> [f32; 3] {
    let c = editor(h).unwrap().current().stops.color[i].color;
    [c.r, c.g, c.b]
}

fn near(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1.5 / 255.0)
}

/// Whether the toolbar shows the tool named `name` ("Gradient Tool") as current.
fn toolbar_current(h: &H, name: &str) -> bool {
    h.query_all_by(|n| n.role() == Role::Button && n.toggled() == Some(Toggled::True)).any(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with(name)))
}

fn close_with(h: &mut H, action: &str) {
    match action {
        "Escape" => h.key_press(Key::Escape),
        "close box" => h.get_by_label("Close").click(),
        _ => h.get_by_role_and_label(Role::Button, action).click(),
    }
    h.run_steps(4);
}

#[test]
fn a_selected_colour_stop_shows_the_eyedropper_until_the_dialog_closes_in_any_way() {
    for action in ["OK", "Cancel", "Escape", "close box"] {
        let mut h = app();
        let steps = history(&h);
        assert_eq!(shown_tool(h.state()), Tool::Gradient, "{action}: the Gradient tool before the editor opens");
        open_on_first_stop(&mut h);
        assert_eq!(shown_tool(h.state()), Tool::Eyedropper, "{action}: the Eyedropper shows while a colour stop is selected");
        assert!(h.query_by_label("Show Sampling Ring").is_some(), "{action}: the options bar is the Eyedropper's");
        assert!(toolbar_current(&h, "Eyedropper Tool"), "{action}: the toolbar shows the Eyedropper as current");
        assert_eq!(h.state().ui.tool, Tool::Gradient, "{action}: the Gradient tool stays selected underneath");
        close_with(&mut h, action);
        assert!(!is_open(&h), "{action} closed the editor");
        assert_eq!(shown_tool(h.state()), Tool::Gradient, "{action}: the Gradient tool shows again");
        assert!(h.query_by_label("Show Sampling Ring").is_none(), "{action}: the options bar is the Gradient tool's again");
        assert!(toolbar_current(&h, "Gradient Tool") && !toolbar_current(&h, "Eyedropper Tool"), "{action}: the toolbar shows the Gradient tool again");
        assert_eq!(history(&h), steps, "{action}: the tool switch is no history state");
    }
}

#[test]
fn a_click_on_the_image_sets_the_selected_stop_and_cancel_drops_it() {
    let mut h = app();
    let steps = history(&h);
    let before = tool_stops(&h);
    let green = foreground(&h);
    let doc = h.state().session.active().unwrap().doc.clone();

    open(&mut h);
    let count = editor(&h).unwrap().current().stops.color.len();
    let last = format!("Color stop {count} of {count}");
    click_marker(&mut h, &last);
    let first = stop_color(&h, 0);

    click_image(&mut h, [10.5, 150.5]);
    assert!(is_open(&h), "the editor stays open");
    assert!(near(stop_color(&h, count - 1), [1.0, 0.0, 0.0]), "the stop took the red: {:?}", stop_color(&h, count - 1));
    assert_eq!(stop_color(&h, 0), first, "the other stop keeps its colour");
    let shown = marker_value(&h, &last);
    assert!(shown.to_ascii_lowercase().contains("ff0000"), "the stop bar shows the red at once: {shown}");
    assert!(near(foreground(&h), green), "the foreground stays green: {:?}", foreground(&h));
    assert_eq!(history(&h), steps, "sampling adds no history state");
    assert_eq!(h.state().session.active().unwrap().doc, doc, "the click drew nothing");
    assert_eq!(tool_stops(&h), before, "nothing reaches the tool before OK");
    // The stop stays selected: the next click, on white, recolours the same stop.
    click_image(&mut h, [40.5, 150.5]);
    assert!(near(stop_color(&h, count - 1), [1.0, 1.0, 1.0]), "the same stop took the white: {:?}", stop_color(&h, count - 1));
    assert_eq!(stop_color(&h, 0), first, "the other stop still keeps its colour");

    close_with(&mut h, "Cancel");
    assert_eq!(tool_stops(&h), before, "Cancel drops the sampled colour");

    open_on_first_stop(&mut h);
    click_image(&mut h, [10.5, 150.5]);
    close_with(&mut h, "Escape");
    assert_eq!(tool_stops(&h), before, "Escape drops the sampled colour");

    open_on_first_stop(&mut h);
    click_image(&mut h, [10.5, 150.5]);
    close_with(&mut h, "OK");
    let stored = tool_stops(&h);
    assert!(matches!(stored.first(), Some((_, StopColor::Rgb(rgb))) if near(*rgb, [1.0, 0.0, 0.0])), "OK stored the sampled red in the first stop: {stored:?}");
    assert_eq!(history(&h), steps, "no history state");
    assert!(near(foreground(&h), green), "the foreground stays green");
}

#[test]
fn the_click_samples_with_the_eyedroppers_sample_size() {
    // Column 19 is red, 20 on white: a point sample at column 20 is white, a 3 by 3 one mixes in the red, and the stop
    // takes what the Eyedropper itself picks there.
    let at = [20.5, 150.5];
    let mut taken = Vec::new();
    for size in [SampleSize::Point, SampleSize::Avg3] {
        let mut h = app();
        h.state_mut().ui.tool_options.eyedropper.size = size;
        let source = h.state().ui.tool_options.eyedropper.source;
        let picked = crate::canvas::sampling::pick(h.state_mut(), at, size, source).unwrap();
        open_on_first_stop(&mut h);
        click_image(&mut h, at);
        assert!(near(stop_color(&h, 0), picked), "{size:?}: the stop took the Eyedropper's {picked:?}, got {:?}", stop_color(&h, 0));
        taken.push(stop_color(&h, 0));
    }
    assert!(near(taken[0], [1.0, 1.0, 1.0]), "the point sample is white: {:?}", taken[0]);
    assert!(taken[1][1] < 0.9 && taken[1][0] > 0.99, "the 3 by 3 sample mixes in the red: {:?}", taken[1]);
}

#[test]
fn without_a_selected_colour_stop_a_click_on_the_image_changes_no_stop() {
    let mut h = app();
    let steps = history(&h);
    open(&mut h);
    let ctx = h.ctx.clone();
    let id = super::dialog();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "opacityStops", json!([[0, 100], [1, 40]])).unwrap();
    h.run_steps(3);
    click_marker(&mut h, "Opacity stop 2 of 2");
    assert_eq!(shown_tool(h.state()), Tool::Gradient, "no Eyedropper without a selected colour stop");
    let stops = editor(&h).unwrap().current().stops.clone();

    let pos = crate::canvas::testing::to_screen(h.state(), [10.5, 150.5]);
    click_at(&mut h, pos);
    assert_eq!(editor(&h).unwrap().current().stops, stops, "the click changed no stop");
    assert_eq!(history(&h), steps, "nothing was drawn");
    // The modal dialog still keeps the Gradient tool's drag off the image.
    let doc = h.state().session.active().unwrap().doc.clone();
    let end = crate::canvas::testing::to_screen(h.state(), [300.5, 150.5]);
    h.event(Event::PointerMoved(pos));
    h.run_steps(1);
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for step in 1..=6_u8 {
        h.event(Event::PointerMoved(pos + (end - pos) * (f32::from(step) / 6.0)));
        h.run_steps(1);
    }
    h.event(Event::PointerButton { pos: end, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(4);
    assert_eq!(history(&h), steps, "the drag drew no gradient");
    assert_eq!(h.state().session.active().unwrap().doc, doc, "the document is unchanged");
}

#[test]
fn the_click_samples_with_the_eyedroppers_sample_setting() {
    // An empty layer over the background: at column 30 All Layers sees the white background, Current Layer nothing.
    for (source, white) in [(SampleSource::All, true), (SampleSource::Current, false)] {
        let mut h = app();
        h.state_mut().run("layer.new.layer", json!({})).unwrap();
        h.state_mut().ui.tool_options.eyedropper.source = source;
        h.run_steps(2);
        open(&mut h);
        click_marker(&mut h, "Color stop 1 of 2");
        click_image(&mut h, [30.5, 150.5]);
        assert_eq!(near(stop_color(&h, 0), [1.0, 1.0, 1.0]), white, "{source:?}: the stop is white only from All Layers: {:?}", stop_color(&h, 0));
    }
}

#[test]
fn with_no_document_open_the_editor_shows_no_eyedropper() {
    let mut h = app();
    h.state_mut().run("file.close", json!({"save": false})).unwrap();
    h.run_steps(4);
    super::open(h.state_mut());
    h.run_steps(4);
    click_marker(&mut h, "Color stop 1 of 2");
    assert!(editor(&h).and_then(|editor| editor.selected_color_stop()).is_some(), "a colour stop is selected");
    assert_eq!(shown_tool(h.state()), Tool::Gradient, "nothing to sample: the Gradient tool shows");
}

#[test]
fn escape_gives_the_focus_back_to_the_gradient_picker() {
    let mut h = app();
    h.get_by_label("Gradient picker").focus();
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert!(is_open(&h), "Enter on the preview opened the editor");
    h.key_press(Key::Escape);
    h.run_steps(6);
    assert!(!is_open(&h), "Escape closed the editor");
    assert!(h.get_by_label("Gradient picker").is_focused(), "the focus is back on the preview");
}

#[test]
fn escape_gives_the_focus_back_to_the_picker_with_an_opacity_stop_selected() {
    let mut h = app();
    h.get_by_label("Gradient picker").focus();
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(4);
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, super::dialog(), "opacityStops", json!([[0, 100], [1, 40]])).unwrap();
    h.run_steps(3);
    click_marker(&mut h, "Opacity stop 2 of 2");
    assert_eq!(shown_tool(h.state()), Tool::Gradient, "the Gradient tool's bar stays while the editor is open");
    h.key_press(Key::Escape);
    h.run_steps(6);
    assert!(!is_open(&h), "Escape closed the editor");
    assert!(h.get_by_label("Gradient picker").is_focused(), "the focus is back on the preview");
}

fn armed(h: &H) -> Option<crate::dialogs::canvas_input::DialogPick> {
    crate::dialogs::canvas_input::armed(h.state())
}

#[test]
fn the_pick_follows_the_document_it_opened_on_when_an_earlier_one_closes() {
    let mut h = app();
    h.state_mut().run("file.new", json!({"width": 100, "height": 100, "background": "white"})).unwrap();
    h.run_steps(4);
    open(&mut h);
    click_marker(&mut h, "Color stop 1 of 2");
    assert_eq!(armed(&h), Some(crate::dialogs::canvas_input::DialogPick::GradientStop), "armed on the second document");
    h.state_mut().run("file.close", json!({"document": 0})).unwrap();
    h.run_steps(6);
    assert!(is_open(&h), "the editor is still open");
    assert_eq!(armed(&h), Some(crate::dialogs::canvas_input::DialogPick::GradientStop), "the document moved to index 0 and is still sampled");
}

#[test]
fn the_pick_is_armed_only_while_the_document_it_opened_on_is_active() {
    let mut h = app();
    open(&mut h);
    click_marker(&mut h, "Color stop 1 of 2");
    assert!(armed(&h).is_some());
    h.state_mut().run("file.new", json!({"width": 100, "height": 100, "background": "white"})).unwrap();
    h.run_steps(6);
    assert_eq!(armed(&h), None, "another document is active");
    h.state_mut().run("document.activate", json!({"document": 0})).unwrap();
    h.run_steps(6);
    assert!(armed(&h).is_some(), "armed again on its own document");
}

#[test]
fn a_sample_of_the_colour_a_live_stop_shows_keeps_its_link_and_another_colour_drops_it() {
    let mut h = app();
    h.state_mut().run("tools.setColors", json!({"foreground": "#ff0000"})).unwrap();
    open(&mut h);
    click_marker(&mut h, "Color stop 1 of 2");
    let tag = |h: &H| editor(h).unwrap().current().stops.color[0].tag;
    assert_eq!(tag(&h), crate::gradient_ui::stops::FOREGROUND, "the first stop follows the foreground");
    click_image(&mut h, [10.5, 150.5]);
    assert_eq!(tag(&h), crate::gradient_ui::stops::FOREGROUND, "red sampled over a red foreground keeps the link");
    click_image(&mut h, [40.5, 150.5]);
    assert_eq!(tag(&h), 0, "white sampled over it drops the link");
}
