//! #2672: a tapped tool letter switches for good, a held one (or one used on the canvas) springs back on release.
//! The rules run on the app without a window, then real keys and the canvas in the whole app.

use craft::ui::runtime::commands::{CommandRef, FirePhase, FireSource, Fired};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use serde_json::json;

use super::*;

/// Frames are 1/60 s apart, so a hold is a count of frames.
const DT: f32 = 1.0 / 60.0;
const LONG_HOLD_SECS: f64 = 0.4;

/// The whole app with a 400×300 document at 100 %: the runtime takes the keys of a frame and reports the fired
/// commands to the app in the next one, so every key event runs two frames (`key_event`).
fn harness(tool: Tool) -> Harness<'static, Box<PhotocraftApp>> {
    harness_sized(tool, 400, 300)
}

fn harness_sized(tool: Tool, width: u32, height: u32) -> Harness<'static, Box<PhotocraftApp>> {
    harness_scaled(tool, width, height, 1.0)
}

fn harness_scaled(tool: Tool, width: u32, height: u32, pixels_per_point: f32) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h =
        Harness::builder().with_size(vec2(1000.0, 700.0)).with_pixels_per_point(pixels_per_point).with_step_dt(DT).with_max_steps(64).build_eframe(move |cc| {
            PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
            let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
            app.run("file.new", json!({"width": width, "height": height})).unwrap();
            app.sync_views();
            app.ui.extras.rulers = false;
            app.ui.tool = tool;
            app
        });
    h.run_steps(6);
    let v = &mut h.state_mut().ui.views[0];
    v.zoom = 1.0;
    v.center = [width as f32 / 2.0, height as f32 / 2.0];
    v.clear_pending();
    h.run_steps(2);
    h
}

/// The screen point of the document point (`x`, `y`) through the view the canvas shows.
fn screen(h: &mut Harness<'static, Box<PhotocraftApp>>, x: f32, y: f32) -> Pos2 {
    crate::canvas::testing::to_screen(h.state_mut(), [f64::from(x), f64::from(y)])
}

/// One key event with its modifiers, then two frames: the pass that takes the key and the one that runs its command.
fn key_event(h: &mut Harness<'static, Box<PhotocraftApp>>, k: Key, pressed: bool, repeat: bool, m: Modifiers) {
    h.event(Event::ModifiersChanged(m));
    h.event(Event::Key { key: k, physical_key: None, pressed, repeat, modifiers: m });
    h.run_steps(2);
}

fn down(h: &mut Harness<'static, Box<PhotocraftApp>>, k: Key) {
    key_event(h, k, true, false, Modifiers::NONE);
}

fn up(h: &mut Harness<'static, Box<PhotocraftApp>>, k: Key) {
    key_event(h, k, false, false, Modifiers::NONE);
    h.run_steps(2);
}

/// Wait `secs` of input time.
fn wait(h: &mut Harness<'static, Box<PhotocraftApp>>, secs: f64) {
    h.run_steps((secs / f64::from(DT)).ceil() as usize);
}

fn button(h: &mut Harness<'static, Box<PhotocraftApp>>, p: Pos2, pressed: bool, m: Modifiers) {
    h.event(Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: m });
    h.run_steps(1);
}

fn move_to(h: &mut Harness<'static, Box<PhotocraftApp>>, x: f32, y: f32) {
    let p = screen(h, x, y);
    h.event(Event::PointerMoved(p));
    h.run_steps(1);
}

fn click(h: &mut Harness<'static, Box<PhotocraftApp>>, x: f32, y: f32, m: Modifiers) {
    move_to(h, x, y);
    let p = screen(h, x, y);
    button(h, p, true, m);
    button(h, p, false, m);
}

/// The app alone, for the rules: no window, no frame, and the input times are the test's own.
fn app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    app.ui.tool = tool;
    app
}

/// What a frame does with the command `id` its input fired at `at`, `spring_tools::tick` included.
fn fire(app: &mut PhotocraftApp, id: String, phase: FirePhase, at: f64) {
    app.framework.fired.push(Fired::new(CommandRef::new(id), FireSource::Key, phase, at));
    frame(app);
}

/// A frame without input.
fn frame(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::shortcuts::handle(app, &ctx);
}

/// The letter of `tool` goes down at `at`.
fn letter_down(app: &mut PhotocraftApp, tool: Tool, at: f64) {
    fire(app, crate::tool_shortcuts::id(tool), FirePhase::Press, at);
}

fn letter_up(app: &mut PhotocraftApp, tool: Tool, at: f64) {
    fire(app, crate::tool_shortcuts::id(tool), FirePhase::Release, at);
}

/// The pen's eraser end (or its tip) comes in.
fn pen_end(app: &mut PhotocraftApp, eraser: bool) {
    app.stylus.feed.set(Some(crate::stylus::PenSample { eraser, ..Default::default() }));
    crate::stylus::Stylus::sync_eraser_tool(app);
    frame(app);
}

/// Back to the Brush with a tool preset highlighted.
fn brush_with_preset(app: &mut PhotocraftApp) {
    crate::tool_memory::select(app, Tool::Brush);
    app.ui.presets_ui.selected.insert("toolPresets".into(), "Spring highlight Brush".into());
}

fn highlighted(app: &PhotocraftApp) -> bool {
    app.ui.presets_ui.selected.contains_key("toolPresets")
}

fn app_with_preset() -> Box<PhotocraftApp> {
    let mut app = app(Tool::Brush);
    app.run("tool.presets.new", json!({"name": "Spring highlight Brush", "tool": "brush", "options": {}})).unwrap();
    brush_with_preset(&mut app);
    app
}

/// Timing Sensitivity splits a tap, which stands and ends the highlight of the old tool's preset, from a hold, which
/// gives the tool back and keeps the highlight.
#[test]
fn a_release_at_the_timing_springs_back_and_an_earlier_one_stands() {
    let mut app = app_with_preset();
    app.run("prefs.set", json!({"path": "tools.springLoadedTimingMs", "value": 500})).unwrap();
    letter_down(&mut app, Tool::Eraser, 3.0);
    assert_eq!(app.ui.tool, Tool::Eraser, "the tool switches on key-down");
    letter_up(&mut app, Tool::Eraser, 3.45);
    assert_eq!(app.ui.tool, Tool::Eraser);
    assert_eq!(app.ui.spring, None);
    assert!(!highlighted(&app));

    brush_with_preset(&mut app);
    letter_down(&mut app, Tool::Eraser, 10.0);
    assert!(highlighted(&app), "the switch may still be temporary");
    // #17669: a stroke made with the held tool is not the Shift-click anchor of the tool it springs back to.
    app.last_stroke_end = Some((app.session.active().unwrap().doc.id, [20.0, 15.0, 1.0]));
    letter_up(&mut app, Tool::Eraser, 10.5);
    assert_eq!(app.ui.tool, Tool::Brush, "a release exactly at the timing restores the previous tool");
    assert_eq!(app.ui.spring, None);
    assert!(highlighted(&app));
    assert_eq!(app.last_stroke_end, None);
}

/// #27037: a held letter and the pen's eraser end are two temporary tools at once.
#[test]
fn a_letter_held_with_the_pens_eraser_end_gives_back_the_right_tool() {
    let mut app = app_with_preset();
    // The letter lies inside the eraser end: it gives back the Eraser, and the tip then the Brush.
    pen_end(&mut app, true);
    assert_eq!(app.ui.tool, Tool::Eraser);
    letter_down(&mut app, Tool::Gradient, 1.0);
    assert_eq!(app.ui.tool, Tool::Gradient);
    assert!(highlighted(&app), "held over the eraser end");
    letter_up(&mut app, Tool::Gradient, 2.0);
    assert_eq!(app.ui.tool, Tool::Eraser);
    pen_end(&mut app, false);
    assert_eq!(app.ui.tool, Tool::Brush);
    assert!(highlighted(&app), "back on the Brush");

    // The tip comes back before the letter is released: the letter gives back the Brush, not the Eraser.
    pen_end(&mut app, true);
    letter_down(&mut app, Tool::Gradient, 11.0);
    pen_end(&mut app, false);
    assert_eq!(app.ui.tool, Tool::Gradient, "the letter is still held");
    letter_up(&mut app, Tool::Gradient, 12.0);
    assert_eq!(app.ui.tool, Tool::Brush);
    assert!(highlighted(&app));

    // Flipping the pen within the hold ends it: the letter's tool stays and the preset is no longer the chosen one.
    letter_down(&mut app, Tool::Gradient, 21.0);
    pen_end(&mut app, true);
    pen_end(&mut app, false);
    letter_up(&mut app, Tool::Gradient, 22.0);
    assert_eq!(app.ui.tool, Tool::Gradient);
    assert!(!highlighted(&app));
}

#[test]
fn the_newest_letter_wins_and_release_restores_the_original() {
    let mut app = app(Tool::Brush);
    letter_down(&mut app, Tool::Eraser, 1.0);
    letter_down(&mut app, Tool::SelectionBrush, 1.01);
    assert_eq!(app.ui.tool, Tool::SelectionBrush);
    letter_up(&mut app, Tool::Eraser, 1.02);
    assert_eq!(app.ui.tool, Tool::SelectionBrush, "the second letter is still held");
    letter_up(&mut app, Tool::SelectionBrush, 1.03);
    assert_eq!(app.ui.tool, Tool::Brush, "two letters at once count as a hold");
}

/// A tool picked another way while a letter is held stands, and so does the letter's tool once the preference is off.
#[test]
fn a_hold_that_ended_early_takes_nothing_back() {
    let mut app = app(Tool::Brush);
    letter_down(&mut app, Tool::Eraser, 1.0);
    app.ui.tool = Tool::Lasso;
    letter_up(&mut app, Tool::Eraser, 2.0);
    assert_eq!(app.ui.tool, Tool::Lasso);
    assert_eq!(app.ui.spring, None);

    crate::tool_memory::select(&mut app, Tool::Brush);
    letter_down(&mut app, Tool::Eraser, 11.0);
    assert!(app.ui.spring.is_some());
    app.run("prefs.set", json!({"path": "tools.springLoadedToolShortcuts", "value": false})).unwrap();
    frame(&mut app);
    assert_eq!(app.ui.spring, None, "switched off during the hold");
    letter_up(&mut app, Tool::Eraser, 12.0);
    assert_eq!(app.ui.tool, Tool::Eraser);

    crate::tool_memory::select(&mut app, Tool::Brush);
    letter_down(&mut app, Tool::Eraser, 21.0);
    assert_eq!(app.ui.spring, None, "no hold starts while the preference is off");
    letter_up(&mut app, Tool::Eraser, 22.0);
    assert_eq!(app.ui.tool, Tool::Eraser, "the switch stands: the preference was off before the press");
    assert_eq!(app.ui.spring, None);
}

/// Which documents show Normal for a stored Clear or Behind is `fill_bucket_clear_background_tests`' matter.
#[test]
fn releasing_a_held_bucket_key_commits_the_shown_background_mode() {
    let mut app = app(Tool::Brush);
    app.ui.remember_group_tool(Tool::PaintBucket);
    app.ui.tool_options.bucket_clear = true;
    app.ui.tool_options.bucket_behind = true;
    app.ui.tool_options.bucket_blend_mode = photocraft_doc::BlendMode::Multiply;
    letter_down(&mut app, Tool::PaintBucket, 1.0);
    assert_eq!(app.ui.tool, Tool::PaintBucket);
    assert!(app.ui.tool_options.bucket_clear, "nothing is committed while the key is held");
    assert!(app.ui.tool_options.bucket_behind, "nothing is committed while the key is held");
    assert_eq!(app.ui.tool_options.bucket_blend_mode, photocraft_doc::BlendMode::Multiply, "nothing is committed while the key is held");
    letter_up(&mut app, Tool::PaintBucket, 2.0);
    assert_eq!(app.ui.tool, Tool::Brush);
    assert!(!app.ui.tool_options.bucket_clear);
    assert!(!app.ui.tool_options.bucket_behind);
    assert_eq!(app.ui.tool_options.bucket_blend_mode, photocraft_doc::BlendMode::Normal);
}

/// #20043: a letter that stands ends the Adjustment Brush's "Choose an object", as a toolbar switch does; a held one
/// that springs back to the brush keeps it.
#[test]
fn choose_an_object_ends_with_a_switch_that_stands() {
    let mut app = app(Tool::AdjustmentBrush);
    let start = |app: &mut PhotocraftApp| {
        app.ui.tool = Tool::AdjustmentBrush;
        app.ui.tool_options.adjustment_brush_choose_object = true;
    };
    start(&mut app);
    letter_down(&mut app, Tool::Eraser, 1.0);
    letter_up(&mut app, Tool::Eraser, 1.05);
    assert_eq!(app.ui.tool, Tool::Eraser);
    assert!(!app.ui.tool_options.adjustment_brush_choose_object, "a tap");

    start(&mut app);
    letter_down(&mut app, Tool::Eraser, 11.0);
    letter_up(&mut app, Tool::Eraser, 12.0);
    assert_eq!(app.ui.tool, Tool::AdjustmentBrush);
    assert!(app.ui.tool_options.adjustment_brush_choose_object, "a hold is no tool change");

    letter_down(&mut app, Tool::Eraser, 21.0);
    crate::tool_memory::select(&mut app, Tool::Eraser);
    letter_up(&mut app, Tool::Eraser, 22.0);
    assert_eq!(app.ui.tool, Tool::Eraser, "the held tool chosen explicitly stands");
    assert!(!app.ui.tool_options.adjustment_brush_choose_object, "the held tool chosen explicitly");

    // Shift+letter never springs, however long it is held.
    start(&mut app);
    fire(&mut app, crate::shortcut_dispatch::next_in_group_id('E'), FirePhase::Press, 31.0);
    fire(&mut app, crate::shortcut_dispatch::next_in_group_id('E'), FirePhase::Release, 32.0);
    assert_ne!(app.ui.tool, Tool::AdjustmentBrush);
    assert_eq!(app.ui.spring, None);
    assert!(!app.ui.tool_options.adjustment_brush_choose_object, "a letter with Shift");
}

/// The keys' own times reach the rule above: about 0.07 s is a tap and 0.4 s a hold at the default timing.
#[test]
fn a_held_letter_gives_the_previous_tool_back() {
    let mut h = harness(Tool::Brush);
    down(&mut h, Key::E);
    up(&mut h, Key::E);
    assert_eq!(h.state().ui.tool, Tool::Eraser, "a tap switches for good");
    h.state_mut().ui.tool = Tool::Brush;
    down(&mut h, Key::E);
    wait(&mut h, LONG_HOLD_SECS);
    assert_eq!(h.state().ui.tool, Tool::Eraser, "the temporary tool is the tool shown meanwhile");
    up(&mut h, Key::E);
    assert_eq!(h.state().ui.tool, Tool::Brush);
    assert_eq!(h.state().ui.spring, None);

    // Shift+E is a permanent switch, also where Shift is not needed to change tools.
    h.state_mut().session.edit_prefs(|p| p.tools.use_shift_key_for_tool_switch = false);
    key_event(&mut h, Key::E, true, false, Modifiers::SHIFT);
    wait(&mut h, LONG_HOLD_SECS);
    key_event(&mut h, Key::E, false, false, Modifiers::SHIFT);
    h.run_steps(2);
    assert_eq!(h.state().ui.tool, Tool::Eraser);
    assert_eq!(h.state().ui.spring, None);
}

#[test]
fn a_spring_return_restores_the_stroke_before_the_next_frame() {
    let mut h = harness(Tool::Pen);
    h.state_mut().ui.tool_options.stroke_width = 4.0;
    down(&mut h, Key::E);
    assert_eq!(h.state().ui.tool, Tool::Eraser);
    assert_eq!(h.state().ui.tool_options.stroke_width, 1.0, "the held tool does not use the Pen's stroke");
    let released_at = h.state().ui.spring.as_ref().unwrap().since + LONG_HOLD_SECS;
    let ctx = h.state().ctx().clone();
    released(h.state_mut(), 'E', released_at);
    tick(h.state_mut(), &ctx);
    assert_eq!(h.state().ui.tool, Tool::Pen);
    assert_eq!(h.state().ui.tool_options.stroke_width, 4.0, "the restored tool can draw immediately with its own width");
}

#[test]
fn starting_a_type_edit_while_the_letter_is_held_clears_the_brush_preset() {
    let mut h = harness(Tool::Brush);
    let name = "Type edit highlight Brush";
    h.state_mut().run("tool.presets.new", json!({"name": name, "tool": "brush", "options": {}})).unwrap();
    h.state_mut().ui.presets_ui.selected.insert("toolPresets".into(), name.into());
    down(&mut h, Key::T);
    click(&mut h, 200.0, 150.0, Modifiers::NONE);
    h.run_steps(2);
    assert!(h.state().ui.text_edit.is_some());
    assert!(!h.state().ui.presets_ui.selected.contains_key("toolPresets"));
    up(&mut h, Key::T);
    assert_eq!(h.state().ui.tool, Tool::Type);
}

#[test]
fn hold_z_click_zooms_then_a_quick_release_restores() {
    let mut h = harness(Tool::Brush);
    let z0 = h.state().ui.views[0].zoom;
    down(&mut h, Key::Z);
    click(&mut h, 200.0, 150.0, Modifiers::NONE);
    up(&mut h, Key::Z);
    let z1 = h.state().ui.views[0].zoom;
    assert!(z1 > z0, "{z0} -> {z1}");
    assert_eq!(h.state().ui.tool, Tool::Brush, "a canvas click makes even a short hold temporary");
    assert!(!h.state().session.active().unwrap().history.can_undo(), "nothing was painted");
    // ⌥ with a held Z zooms out, as ⌥ does with the Zoom tool.
    down(&mut h, Key::Z);
    h.event(Event::ModifiersChanged(Modifiers::ALT));
    click(&mut h, 200.0, 150.0, Modifiers::ALT);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    up(&mut h, Key::Z);
    assert!(h.state().ui.views[0].zoom < z1);
    assert_eq!(h.state().ui.tool, Tool::Brush);
}

#[test]
fn a_drag_keeps_the_temporary_tool_until_the_button_is_up() {
    let mut h = harness(Tool::Brush);
    down(&mut h, Key::M);
    assert_eq!(h.state().ui.tool, Tool::RectMarquee);
    move_to(&mut h, 50.0, 50.0);
    let p = screen(&mut h, 50.0, 50.0);
    button(&mut h, p, true, Modifiers::NONE);
    move_to(&mut h, 100.0, 90.0);
    up(&mut h, Key::M);
    assert_eq!(h.state().ui.tool, Tool::RectMarquee, "the drag finishes with the temporary tool");
    move_to(&mut h, 150.0, 110.0);
    let p = screen(&mut h, 150.0, 110.0);
    button(&mut h, p, false, Modifiers::NONE);
    h.run_steps(2);
    assert_eq!(h.state().ui.tool, Tool::Brush);
    assert_eq!(h.state().ui.spring, None);
    let sel = h.state().session.active().unwrap().doc.selection.as_ref().map(|s| s.content_bounds());
    assert!(sel.is_some_and(|r| r.width() > 50 && r.height() > 30), "{sel:?}");
}

#[test]
fn birds_eye_h_hold_from_brush_keeps_old_display_zoom_and_restores_after_mouse() {
    let mut h = harness_sized(Tool::Brush, 3000, 2000);
    let original = h.state().ui.views[0].clone();
    let at = screen(&mut h, 1500.0, 1000.0);
    down(&mut h, Key::H);
    button(&mut h, at, true, Modifiers::NONE);
    h.run_steps(2);
    let overview = crate::canvas::tools::birds_eye_view(h.state(), 0).expect("H then mouse enters overview");
    assert!(h.state().ui.views[0].zoom < original.zoom);
    assert_eq!(crate::canvas::tools::display_zoom(h.state(), 0), Some(original.zoom));
    let title = crate::canvas::tabs::tab_title_at(h.state(), 0, h.state().ui.views[0].zoom * 100.0);
    assert!(title.contains("100%"), "captured zoom stays in title: {title}");
    let state = crate::control::inspect(h.state(), h.state().ctx());
    assert_eq!(state["birdsEyeView"]["active"], true);
    assert_eq!(state["birdsEyeView"]["frame"].as_array().unwrap().len(), 4);
    up(&mut h, Key::H);
    assert!(crate::canvas::tools::birds_eye_view(h.state(), 0).is_some());
    assert_eq!(h.state().ui.tool, Tool::Hand);
    button(&mut h, at, false, Modifiers::NONE);
    h.run_steps(3);
    assert!(crate::canvas::tools::birds_eye_view(h.state(), 0).is_none());
    assert_eq!(h.state().ui.views[0].zoom, original.zoom);
    assert_eq!(h.state().ui.tool, Tool::Brush);
    assert!(!h.state().session.active().unwrap().history.can_undo());
    assert!(overview.fitted().zoom < overview.original().zoom);
}

/// #18847: below the fit zoom the press shows the fit zoom without a frame, and the release returns to the old zoom
/// with the centre moved by the pointer's distance at the fit zoom.
#[test]
fn birds_eye_below_fit_shows_fit_without_a_frame_and_moves_by_the_fitted_distance() {
    const DRAG: f32 = 100.0;
    let mut h = harness_sized(Tool::Hand, 3000, 2000);
    // Without Overscroll the canvas keeps a document that is wholly in view centred.
    h.state_mut().session.prefs.edit(|prefs| prefs.tools.overscroll = true);
    h.state_mut().ui.views[0].zoom = 0.1;
    h.run_steps(2);
    let original = h.state().ui.views[0].clone();
    let at = screen(&mut h, 1500.0, 1000.0);
    down(&mut h, Key::H);
    assert!(h.state().ui.spring.is_some(), "H tracks a hold even with Hand selected");
    button(&mut h, at, true, Modifiers::NONE);
    h.run_steps(2);
    let fit = h.state().ui.views[0].zoom;
    assert!(fit > original.zoom, "the press shows the fit zoom, not {fit}");
    let title = crate::canvas::tabs::tab_title_at(h.state(), 0, fit * 100.0);
    assert!(title.contains("10%"), "captured zoom stays in title: {title}");
    let state = crate::control::inspect(h.state(), h.state().ctx());
    assert_eq!(state["birdsEyeView"]["active"], true);
    assert!(state["birdsEyeView"]["frame"].is_null(), "no frame is drawn, so none is reported");

    let to = at + vec2(DRAG, 0.0);
    h.event(Event::PointerMoved(to));
    h.run_steps(2);
    assert_eq!(h.state().ui.views[0].zoom, fit, "the fit zoom stays during the drag");
    button(&mut h, to, false, Modifiers::NONE);
    h.run_steps(3);
    up(&mut h, Key::H);
    assert_eq!(h.state().ui.tool, Tool::Hand);
    assert_eq!(h.state().ui.spring, None);
    let restored = &h.state().ui.views[0];
    assert_eq!(restored.zoom, original.zoom);
    let moved = restored.center[0] - original.center[0];
    assert!((moved - DRAG / fit).abs() < 1.0, "moved {moved} image px instead of {}", DRAG / fit);
    assert!((restored.center[1] - original.center[1]).abs() < 1.0);
    assert!(!h.state().session.active().unwrap().history.can_undo(), "a view change is no history state");
}

/// #18847: at exactly the fit zoom H and a drag still pan 1:1. The app keeps the zoom in `f32` device pixels, so the
/// fit zoom it reads back may be off by a rounding step on either side.
#[test]
fn birds_eye_at_the_fit_zoom_still_pans_with_the_pointer() {
    const DRAG: f32 = 30.0;
    // An odd size on a scaled screen: the zoom goes through a division by the scale. The rounding rule is craft-libs' own.
    let (width, height, pixels_per_point) = (2999, 1777, 1.5);
    let mut h = harness_scaled(Tool::Hand, width, height, pixels_per_point);
    assert_eq!(h.ctx.pixels_per_point(), pixels_per_point);
    h.state_mut().session.prefs.edit(|prefs| {
        prefs.tools.overscroll = true;
        prefs.tools.enable_flick_panning = false;
        prefs.general.animated_zoom = false;
    });
    h.run_steps(2);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "view.fitOnScreen", json!({})).unwrap();
    h.run_steps(4);
    let before = h.state().ui.views[0].clone();
    let at = screen(&mut h, width as f32 / 2.0, height as f32 / 2.0);
    down(&mut h, Key::H);
    button(&mut h, at, true, Modifiers::NONE);
    h.run_steps(1);
    assert!(crate::canvas::tools::birds_eye_view(h.state(), 0).is_none(), "no overview at the fit zoom");
    let to = at + vec2(DRAG, 0.0);
    h.event(Event::PointerMoved(to));
    h.run_steps(2);
    button(&mut h, to, false, Modifiers::NONE);
    h.run_steps(3);
    up(&mut h, Key::H);
    let after = &h.state().ui.views[0];
    assert_eq!(after.zoom, before.zoom);
    let moved = (before.center[0] - after.center[0]) * before.zoom / pixels_per_point;
    assert!((moved - DRAG).abs() <= 1.0, "panned {moved} points instead of {DRAG}");
}

#[test]
fn birds_eye_floating_status_keeps_raw_zoom_for_only_the_gesture_host() {
    use crate::canvas::{CanvasHost, tools::floating_status_zoom};
    use craft::ui::canvas::ToolHost;
    let mut h = Harness::builder().with_size(vec2(1400.0, 900.0)).with_pixels_per_point(1.25).with_step_dt(DT).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.session.prefs.edit(|prefs| {
            prefs.interface.language = "en".into();
            prefs.general.animated_zoom = false;
        });
        app.run("file.new", json!({"width":3000,"height":2000})).unwrap();
        app.run("file.new", json!({"width":600,"height":400})).unwrap();
        app.run("document.activate", json!({"document":0})).unwrap();
        app.sync_views();
        app.ui.extras.rulers = false;
        app.ui.tool = Tool::Brush;
        let key = crate::state::ViewKey::first(app.session.documents()[0].doc.id);
        app.ui.document_windows.float(&key, egui::Rect::from_min_size(egui::pos2(180.0, 140.0), vec2(650.0, 500.0))).unwrap();
        app
    });
    h.run_steps(6);
    // The floating view at 100 %, above its Fit, so the bird's eye view has a zoom out to show.
    h.state_mut().ui.views[0].zoom = 1.0;
    h.run_steps(3);
    let window = h.state().ui.document_windows.floating[0].0.id;
    let host = CanvasHost { idx: 0, window: Some(window), view: 0 };
    let view = |h: &Harness<'_, Box<PhotocraftApp>>| ToolHost::shown_space(&h.ctx, host.canvas_id()).unwrap().view;
    let status = |h: &Harness<'_, Box<PhotocraftApp>>| {
        use egui_kittest::kittest::{NodeT, Queryable};
        let rect = view(h).rect;
        h.query_all_by_role(egui::accesskit::Role::SpinButton)
            .find(|node| {
                node.accesskit_node().label().as_deref() == Some("Zoom")
                    && node.rect().center().y > rect.bottom()
                    && rect.x_range().contains(node.rect().center().x)
            })
            .expect("the floating status Zoom field")
            .accesskit_node()
            .value()
            .expect("the visible Zoom text")
    };
    let original = view(&h);
    let original_status = status(&h);
    let at = original.rect.center();
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    down(&mut h, Key::H);
    button(&mut h, at, true, Modifiers::NONE);
    h.run_steps(3);
    let fitted = view(&h).zoom;
    assert!(fitted < original.zoom, "the floating canvas shows Fit");
    assert_eq!(floating_status_zoom(h.state(), host, fitted), original.zoom);
    assert_eq!(status(&h), original_status, "the floating status field does not show Fit");
    assert_eq!(floating_status_zoom(h.state(), CanvasHost::main(0), 0.625), 0.625);
    assert_eq!(floating_status_zoom(h.state(), CanvasHost::main(1), 0.75), 0.75);
    up(&mut h, Key::H);
    button(&mut h, at, false, Modifiers::NONE);
    h.run_steps(3);
    assert_eq!(view(&h).zoom, original.zoom);
    assert_eq!(floating_status_zoom(h.state(), host, 0.875), 0.875, "after release the status follows the shown view");
    assert!(!h.state().session.active().unwrap().history.can_undo());
}

#[path = "../spring_timing_pref_tests.rs"]
mod spring_timing_pref_tests;

/// #33029: the held tool's key coming up does not drop Remove strokes that wait; the previous tool returns once they
/// are applied.
#[test]
fn a_held_remove_tool_keeps_its_waiting_strokes_when_its_letter_comes_up() {
    let mut h = harness(Tool::Brush);
    h.state_mut().ui.tool_options.remove_after_each_stroke = false;
    h.state_mut().ui.group_tools.insert(0, Tool::Remove);
    down(&mut h, Key::J);
    wait(&mut h, LONG_HOLD_SECS);
    assert_eq!(h.state().ui.tool, Tool::Remove, "J holds Remove");
    for (x, y) in [(40.0, 40.0), (40.0, 80.0)] {
        crate::canvas::tool_event(h.state_mut(), crate::canvas::ToolEvent::Down { x, y, pressure: 1.0 }, Modifiers::NONE);
        crate::canvas::tool_event(h.state_mut(), crate::canvas::ToolEvent::Up { x: x + 60.0, y }, Modifiers::NONE);
    }
    assert_eq!(h.state().remove_pending.len(), 2, "two strokes wait");
    up(&mut h, Key::J);
    h.run_steps(4);
    assert_eq!((h.state().ui.tool, h.state().remove_pending.len()), (Tool::Remove, 2), "the strokes still wait on the held tool");
    assert!(crate::retouch_ui::remove_pending_commit(h.state_mut()));
    h.run_steps(4);
    assert_eq!(h.state().ui.tool, Tool::Brush, "the previous tool comes back once nothing waits");
    assert_eq!(h.state().ui.spring, None);
}
