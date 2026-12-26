use craft::color_ui::ui::{ColorPickerDialog, PickedColor};
use craft::theme::Srgba;
use craft::ui::style::{StyleCx, SurroundLook};
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::*;

/// The colour picker `id` shows, as `"#rrggbb"`.
fn dialog_color(app: &PhotocraftApp, id: DialogId) -> String {
    rgb_hex(testing::current(app, id).expect("the picker is open").color)
}

/// A harness running the app's dialog pass on the app's own context, so a key or a click reaches the hosted picker.
pub(super) fn harness(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(760.0, 480.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app)
}

/// The one place a picker's result reaches the app is `take` → `commit`: OK and Enter set only the colour the picker
/// was opened for, Cancel and Escape change neither. While it is open the Eyedropper is the active tool, and closing it
/// gives back the previous one with its settings, with no history step (#16746).
#[test]
fn closing_the_picker_sets_only_its_own_colour_and_gives_back_the_tool() {
    use crate::state::Tool;

    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 40, "height": 20})).unwrap();
    crate::tool_memory::select(&mut app, Tool::Brush);
    app.session.tools.brush.size = 37.0;
    app.session.tools.brush.opacity = 0.4;
    let steps = |app: &PhotocraftApp| app.session.active().unwrap().history.past_len();
    let options = |app: &PhotocraftApp| serde_json::to_value(&app.ui.tool_options).unwrap();
    let (past, tool_options) = (steps(&app), options(&app));
    let mut h = harness(app);
    // Reopen with a new choice each time so a cancelled pick would visibly change the tool colour.
    for (target, action, color) in
        [("foreground", "OK", "#336699"), ("background", "Enter", "#558833"), ("foreground", "Escape", "#883355"), ("background", "Cancel", "#995533")]
    {
        let (mut foreground, mut background) = (h.state().session.tools.foreground, h.state().session.tools.background);
        let id = open(h.state_mut(), target);
        testing::set_color(h.state_mut(), id, color);
        h.run_steps(4);
        assert_eq!(h.state().ui.tool, Tool::Eyedropper, "{target}, {action}: the Eyedropper is active while the picker is open");
        match action {
            "Enter" => h.key_press(egui::Key::Enter),
            "Escape" => h.key_press(egui::Key::Escape),
            _ => h.get_by_label(action).click(),
        }
        h.run_steps(3);
        let app = h.state();
        assert!(app.framework.dialogs.get_by_id::<ColorPickerDialog>(id).is_none(), "{target}: {action} closes the picker");
        if matches!(action, "OK" | "Enter") {
            let [r, g, b] = parse_hex(color).unwrap();
            *(if target == "foreground" { &mut foreground } else { &mut background }) = [r, g, b, 1.0];
        }
        assert_eq!((app.session.tools.foreground, app.session.tools.background), (foreground, background), "{target}: {action}");
        assert_eq!(app.ui.tool, Tool::Brush, "{target}, {action}: the previous tool comes back");
        assert_eq!((app.session.tools.brush.size, app.session.tools.brush.opacity), (37.0, 0.4), "the Brush keeps its size and opacity");
        assert_eq!(steps(app), past, "{target}, {action}: the tool switch is no history step");
    }
    assert_eq!(options(h.state()), tool_options, "no tool option changed");
}

#[test]
fn hdr_tool_picker_preserves_exact_channels_on_ok_and_leaves_them_unchanged_on_cancel() {
    let rgb = [1.25f32, -0.25, 0.33334];
    for target in ["foreground", "background"] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 32, "height": 32, "depth": 32, "background": "transparent"})).unwrap();
        let ctx = app.ctx().clone();
        let original = (app.session.tools.foreground, app.session.tools.background);

        let id = open(&mut app, target);
        app.framework.dialogs.set_json_field(&ctx, id, "color", json!(rgb)).unwrap();
        assert_eq!(testing::current(&app, id).unwrap().color.to_rgb_array(), rgb);
        crate::dialogs::testing::cancel(&mut app, id).unwrap();
        assert_eq!((app.session.tools.foreground, app.session.tools.background), original);

        let id = open(&mut app, target);
        app.framework.dialogs.set_json_field(&ctx, id, "color", json!(rgb)).unwrap();
        crate::dialogs::testing::confirm(&mut app, id).unwrap();
        let (foreground, background) = (app.session.tools.foreground, app.session.tools.background);
        if target == "foreground" {
            assert_eq!(foreground[..3], rgb);
            assert_eq!(background, original.1);
        } else {
            assert_eq!(foreground, original.0);
            assert_eq!(background[..3], rgb);
        }
    }
}

#[test]
fn a_32_bit_foreground_picker_keeps_exact_typed_rgb_after_ok_and_reopen() {
    use egui::{Event, Key, Modifiers, accesskit::Role};

    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 32, "height": 32, "depth": 32, "background": "transparent"})).unwrap();
    let ctx = app.ctx().clone();
    let original = app.session.tools.foreground;
    let id = open(&mut app, "foreground");
    let mut h = harness(app);
    h.run_steps(4);
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "model", json!("rgb")).unwrap();
    h.run_steps(4);

    for (label, text) in [("Red", "2.5"), ("Green", "0.1234567")] {
        h.get_by_role_and_label(Role::SpinButton, label).click();
        h.run_steps(2);
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.event(Event::Text(text.into()));
        h.run_steps(2);
        h.key_press(Key::Tab);
        h.run_steps(3);
    }

    let expected = [2.5f32, 0.1234567, original[2]];
    assert_eq!(testing::current(h.state(), id).unwrap().color.to_rgb_array(), expected);
    assert_eq!(h.state().session.tools.foreground, original);
    h.get_by_label("OK").click();
    h.run_steps(4);
    let committed = h.state().session.tools.foreground;
    assert_eq!(committed[..3], expected);
    assert_eq!(committed[3], original[3]);

    let id = open(h.state_mut(), "foreground");
    h.run_steps(4);
    assert_eq!(testing::current(h.state(), id).unwrap().color.to_rgb_array(), expected);
}

/// Hex parsing refuses text whose bytes split a character instead of panicking.
#[test]
fn parse_hex_rejects_multibyte_text() {
    // Six bytes, three characters: the byte range 0..2 splits "é", which used to panic.
    assert_eq!(parse_hex("aé€"), None);
    assert_eq!(parse_hex("#ff880"), None);
}

/// `from_str_radix` accepts a leading `+`, which a hex colour must refuse.
#[test]
fn parse_hex_rejects_signs() {
    assert_eq!(parse_hex("#+f+f+f"), None);
    assert_eq!(parse_hex("+1+2+3"), None);
    assert!(parse_hex("#0f0f0f").is_some());
}

/// #4196: CMYK values typed into the picker survive OK, so the colour fills a CMYK document with those inks and
/// reopening the picker shows them again.
#[test]
fn cmyk_values_survive_ok_and_a_reopen() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let cyan = [1.0, 0.0, 0.0, 0.0];
    let id = open(&mut app, "foreground");
    let rgb = Srgba::from_rgb_array(photocraft_color::convert::cmyk_to_rgb(cyan).map(|c| c.clamp(0.0, 1.0)));
    // The picker's CMYK fields are percent.
    app.framework.dialogs.get_mut_by_id::<ColorPickerDialog>(id).expect("the picker is open").set_color(PickedColor::cmyk(rgb, cyan.map(|v| v * 100.0)));
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    let fg = app.session.tools.foreground;
    assert_eq!(app.session.tools.picked_cmyk([fg[0], fg[1], fg[2]]), Some(cyan));
    let id = open(&mut app, "foreground");
    let again = testing::current(&app, id).expect("the reopened picker shows a colour");
    assert_eq!(inks_of(&again), Some(cyan), "the reopened picker is seeded with the inks");
}

/// A frame of the canvas and the dialogs, as the app runs them, so queued pointer input is delivered.
fn frames(app: &mut PhotocraftApp) {
    for _ in 0..3 {
        crate::canvas::testing::frame(app);
    }
}

/// A press on the canvas at document point `(x, y). The dialog opens centred over the canvas and takes the presses
/// that land on it, so the view first shows a point the press can reach.
fn sample_at(app: &mut PhotocraftApp, x: f64, y: f64) {
    if x.abs() < 1e6 && y.abs() < 1e6 {
        crate::canvas::testing::clear_of_dialogs(app, [x, y]);
    }
    crate::canvas::testing::click(app, [x, y], egui::Modifiers::NONE);
}

/// The top picker samples the image and its visible pasteboard. Transparent pixels and points outside the view
/// do not sample. `ui.pointer` samples instead of driving the Brush, and a dialog opened over the picker takes the input.
#[test]
fn the_top_picker_samples_the_image() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    // No shadow over the pasteboard: a sample in it takes the darker colour drawn there.
    app.run("prefs.set", json!({"values": {"interface.canvasBorder": "none"}})).unwrap();
    app.run("file.new", json!({"width": 40, "height": 20, "background": "transparent"})).unwrap();
    app.run("shape.create", json!({"kind": "rect", "rect": [0, 0, 20, 20], "fill": "#ff0000"})).unwrap();
    app.run("shape.create", json!({"kind": "rect", "rect": [20, 0, 10, 20], "fill": "#00ff00"})).unwrap();
    let id = open(&mut app, "foreground");
    assert_eq!(top(&app), Some(id));
    sample_at(&mut app, 25.5, 5.5);
    assert_eq!(dialog_color(&app, id), "#00ff00");
    let opening = app.framework.dialogs.get_by_id::<ColorPickerDialog>(id).and_then(|d| d.opening()).expect("the picker remembers its opening colour");
    assert_eq!(rgb_hex(opening.color), "#000000", "the current colour stays");
    // Transparent pixels, remote points and nonfinite points leave the current sample alone.
    for (x, y) in [(35.0, 5.0), (1e12, -1e12), (f64::NAN, f64::INFINITY)] {
        sample_at(&mut app, x, y);
        assert_eq!(dialog_color(&app, id), "#00ff00", "({x}, {y})");
    }
    let fill = StyleCx::with_root(app.ctx(), |style| SurroundLook::of(style.tokens).fill);
    let pasteboard = format!("#{:02x}{:02x}{:02x}", fill.r(), fill.g(), fill.b());
    sample_at(&mut app, 5.0, 21.0);
    assert_eq!(dialog_color(&app, id), pasteboard, "below the image");

    // Agents: `ui.pointer` samples into the picker instead of driving the tool. The events queue and are delivered on
    // the next pass, so frames run before the colour is read.
    app.ui.tool = crate::state::Tool::Brush;
    let rev = app.session.active().unwrap().revision;
    let ctx = app.ctx().clone();
    crate::canvas::testing::clear_of_dialogs(&mut app, [5.0, 5.0]);
    let events = json!([{"kind": "down", "x": 5, "y": 5}, {"kind": "up", "x": 5, "y": 5}]);
    let (req, _rx) = crate::control::ControlRequest::new("ui.pointer", json!({"events": events}));
    let _ = crate::control::handle(&mut app, &ctx, &req);
    frames(&mut app);
    assert_eq!(dialog_color(&app, id), "#ff0000");
    assert_eq!(app.session.active().unwrap().revision, rev, "the Brush must not paint");
    assert_eq!(app.session.tools.foreground, [0.0, 0.0, 0.0, 1.0], "only OK sets the foreground");

    // A dialog opened over the picker takes the input.
    let over = crate::dialogs::open_command_dialog(&mut app, "edit.fill", "Fill").expect("Fill opens over the picker");
    assert_eq!(top(&app), None);
    sample_at(&mut app, 25.0, 5.0);
    assert_eq!(dialog_color(&app, id), "#ff0000");
    crate::dialogs::testing::cancel(&mut app, over).unwrap();
    assert_eq!(top(&app), Some(id), "the picker is on top again");
    sample_at(&mut app, 25.0, 5.0);
    assert_eq!(dialog_color(&app, id), "#00ff00");
}
