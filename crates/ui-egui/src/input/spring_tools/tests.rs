//! #2672 through the real key handling and canvas: a tapped tool letter switches for good, a held
//! one (or one used on the canvas) springs back on release.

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

#[test]
fn a_tap_switches_tools_for_good() {
    let mut h = harness(Tool::Brush);
    down(&mut h, Key::E);
    assert_eq!(h.state().ui.tool, Tool::Eraser);
    assert!(h.state().ui.spring.is_some(), "the press is pending: tap or hold");
    up(&mut h, Key::E);
    assert_eq!(h.state().ui.tool, Tool::Eraser);
    assert_eq!(h.state().ui.spring, None);
}

/// #17669: a stroke made with a held tool is not the Shift-click anchor of the tool it springs back to.
#[test]
fn springing_back_forgets_the_held_tools_stroke_end() {
    let mut h = harness(Tool::Eraser);
    down(&mut h, Key::B);
    assert_eq!(h.state().ui.tool, Tool::Brush);
    click(&mut h, 200.0, 150.0, Modifiers::NONE);
    assert!(h.state().last_stroke_end.is_some(), "the Brush stroke ended");
    up(&mut h, Key::B);
    assert_eq!(h.state().ui.tool, Tool::Eraser);
    assert!(h.state().last_stroke_end.is_none(), "the Eraser does not Shift-click from the Brush's stroke");
}

#[test]
fn a_held_letter_gives_the_previous_tool_back() {
    let mut h = harness(Tool::Brush);
    down(&mut h, Key::E);
    wait(&mut h, LONG_HOLD_SECS);
    assert_eq!(h.state().ui.tool, Tool::Eraser, "the temporary tool is the tool shown meanwhile");
    up(&mut h, Key::E);
    assert_eq!(h.state().ui.tool, Tool::Brush);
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
fn a_brush_preset_survives_a_held_letter_but_not_a_tap() {
    let mut h = harness(Tool::Brush);
    let name = "Spring highlight Brush";
    h.state_mut().run("tool.presets.new", json!({"name": name, "tool": "brush", "options": {}})).unwrap();
    h.state_mut().ui.presets_ui.selected.insert("toolPresets".into(), name.into());
    down(&mut h, Key::E);
    wait(&mut h, LONG_HOLD_SECS);
    assert_eq!(h.state().ui.presets_ui.selected.get("toolPresets").map(String::as_str), Some(name));
    up(&mut h, Key::E);
    assert_eq!(h.state().ui.tool, Tool::Brush);
    assert_eq!(h.state().ui.presets_ui.selected.get("toolPresets").map(String::as_str), Some(name));
    down(&mut h, Key::E);
    up(&mut h, Key::E);
    assert_eq!(h.state().ui.tool, Tool::Eraser);
    assert!(!h.state().ui.presets_ui.selected.contains_key("toolPresets"));
}

/// Puts the pen's eraser end (or its tip) in and lets the canvas take it.
fn pen_end(h: &mut Harness<'static, Box<PhotocraftApp>>, eraser: bool) {
    h.state_mut().stylus.feed.set(Some(crate::stylus::PenSample { eraser, ..Default::default() }));
    h.run_steps(2);
}

/// #27037: two temporary tools at once. The held letter gives back the Eraser, and the pen tip then the Brush.
#[test]
fn a_brush_preset_survives_a_letter_held_with_the_pen_eraser_end() {
    let mut h = harness(Tool::Brush);
    let name = "Pen highlight Brush";
    h.state_mut().run("tool.presets.new", json!({"name": name, "tool": "brush", "options": {}})).unwrap();
    h.state_mut().ui.presets_ui.selected.insert("toolPresets".into(), name.into());
    pen_end(&mut h, true);
    assert_eq!(h.state().ui.tool, Tool::Eraser);
    down(&mut h, Key::G);
    wait(&mut h, LONG_HOLD_SECS);
    assert_eq!(h.state().ui.tool, Tool::Gradient);
    assert!(h.state().ui.presets_ui.selected.contains_key("toolPresets"), "held over the eraser end");
    up(&mut h, Key::G);
    assert_eq!(h.state().ui.tool, Tool::Eraser);
    pen_end(&mut h, false);
    assert_eq!(h.state().ui.tool, Tool::Brush);
    assert!(h.state().ui.presets_ui.selected.contains_key("toolPresets"), "back on the Brush");
}

/// The pen tip comes back before the letter is released: the letter gives back the Brush, not the Eraser.
#[test]
fn a_letter_held_over_the_pen_eraser_end_gives_the_brush_back_after_the_tip_returns() {
    let mut h = harness(Tool::Brush);
    let name = "Pen tip Brush";
    h.state_mut().run("tool.presets.new", json!({"name": name, "tool": "brush", "options": {}})).unwrap();
    h.state_mut().ui.presets_ui.selected.insert("toolPresets".into(), name.into());
    pen_end(&mut h, true);
    down(&mut h, Key::G);
    wait(&mut h, LONG_HOLD_SECS);
    pen_end(&mut h, false);
    assert_eq!(h.state().ui.tool, Tool::Gradient, "the letter is still held");
    up(&mut h, Key::G);
    assert_eq!(h.state().ui.tool, Tool::Brush);
    assert!(h.state().ui.presets_ui.selected.contains_key("toolPresets"));
}

/// Flipping the pen ends the letter's hold, so the letter's tool stays and the Brush preset is no longer the chosen one.
#[test]
fn flipping_the_pen_while_a_letter_is_held_keeps_its_tool_and_clears_the_brush_preset() {
    let mut h = harness(Tool::Brush);
    let name = "Pen flip Brush";
    h.state_mut().run("tool.presets.new", json!({"name": name, "tool": "brush", "options": {}})).unwrap();
    h.state_mut().ui.presets_ui.selected.insert("toolPresets".into(), name.into());
    down(&mut h, Key::G);
    pen_end(&mut h, true);
    pen_end(&mut h, false);
    up(&mut h, Key::G);
    assert_eq!(h.state().ui.tool, Tool::Gradient);
    assert!(!h.state().ui.presets_ui.selected.contains_key("toolPresets"));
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
fn shift_letter_cycles_and_never_springs() {
    let mut h = harness(Tool::Brush);
    h.state_mut().session.edit_prefs(|p| p.tools.use_shift_key_for_tool_switch = true);
    key_event(&mut h, Key::B, true, false, Modifiers::SHIFT);
    assert_eq!(h.state().ui.tool, Tool::Pencil);
    assert_eq!(h.state().ui.spring, None);
    wait(&mut h, LONG_HOLD_SECS);
    key_event(&mut h, Key::B, false, false, Modifiers::SHIFT);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(2);
    assert_eq!(h.state().ui.tool, Tool::Pencil);

    // Without the preference ⇧E is still a permanent switch, however long it is held.
    let mut h = harness(Tool::Brush);
    h.state_mut().session.edit_prefs(|p| p.tools.use_shift_key_for_tool_switch = false);
    key_event(&mut h, Key::E, true, false, Modifiers::SHIFT);
    wait(&mut h, LONG_HOLD_SECS);
    key_event(&mut h, Key::E, false, false, Modifiers::SHIFT);
    h.run_steps(2);
    assert_eq!(h.state().ui.tool, Tool::Eraser);
    assert_eq!(h.state().ui.spring, None);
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
fn the_newest_letter_wins_and_release_restores_the_original() {
    let mut h = harness(Tool::Brush);
    down(&mut h, Key::E);
    down(&mut h, Key::L);
    // L picks the lasso slot's first tool, the Selection Brush (#20339).
    assert_eq!(h.state().ui.tool, Tool::SelectionBrush);
    up(&mut h, Key::E);
    assert_eq!(h.state().ui.tool, Tool::SelectionBrush, "L is still held");
    up(&mut h, Key::L);
    assert_eq!(h.state().ui.tool, Tool::Brush);
}

/// A tool picked another way while a letter is held (here, as the toolbar would) stands: the release
/// doesn't take it back.
#[test]
fn a_tool_picked_while_a_letter_is_held_stands() {
    let mut h = harness(Tool::Brush);
    down(&mut h, Key::E);
    wait(&mut h, LONG_HOLD_SECS);
    h.state_mut().ui.tool = Tool::Lasso;
    up(&mut h, Key::E);
    assert_eq!(h.state().ui.tool, Tool::Lasso);
    assert_eq!(h.state().ui.spring, None);
}

#[test]
fn birds_eye_h_hold_from_brush_or_hand_keeps_old_display_zoom_and_restores_after_mouse() {
    for tool in [Tool::Brush, Tool::Hand] {
        let mut h = harness_sized(tool, 3000, 2000);
        let original = h.state().ui.views[0].clone();
        let at = screen(&mut h, 1500.0, 1000.0);
        down(&mut h, Key::H);
        assert!(h.state().ui.spring.is_some(), "H tracks a hold even with Hand selected");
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
        assert_eq!(h.state().ui.tool, tool);
        assert!(!h.state().session.active().unwrap().history.can_undo());
        assert!(overview.fitted().zoom < overview.original().zoom);
    }
}

/// #18847: below the fit zoom the press shows the fit zoom without a frame, and the release returns to the old zoom
/// with the centre moved by the pointer's distance at the fit zoom.
#[test]
fn birds_eye_below_fit_shows_fit_without_a_frame_and_moves_by_the_fitted_distance() {
    const DRAG: f32 = 100.0;
    for tool in [Tool::Brush, Tool::Hand] {
        let mut h = harness_sized(tool, 3000, 2000);
        // Without Overscroll the canvas keeps a document that is wholly in view centred.
        h.state_mut().session.prefs.edit(|prefs| prefs.tools.overscroll = true);
        h.state_mut().ui.views[0].zoom = 0.1;
        h.run_steps(2);
        let original = h.state().ui.views[0].clone();
        let at = screen(&mut h, 1500.0, 1000.0);
        down(&mut h, Key::H);
        button(&mut h, at, true, Modifiers::NONE);
        h.run_steps(2);
        let fit = h.state().ui.views[0].zoom;
        assert!(fit > original.zoom, "{tool:?}: the press shows the fit zoom, not {fit}");
        let title = crate::canvas::tabs::tab_title_at(h.state(), 0, fit * 100.0);
        assert!(title.contains("10%"), "captured zoom stays in title: {title}");
        let state = crate::control::inspect(h.state(), h.state().ctx());
        assert_eq!(state["birdsEyeView"]["active"], true);
        assert!(state["birdsEyeView"]["frame"].is_null(), "no frame is drawn, so none is reported");

        let to = at + vec2(DRAG, 0.0);
        h.event(Event::PointerMoved(to));
        h.run_steps(2);
        assert_eq!(h.state().ui.views[0].zoom, fit, "{tool:?}: the fit zoom stays during the drag");
        button(&mut h, to, false, Modifiers::NONE);
        h.run_steps(3);
        up(&mut h, Key::H);
        let restored = &h.state().ui.views[0];
        assert_eq!(restored.zoom, original.zoom);
        let moved = restored.center[0] - original.center[0];
        assert!((moved - DRAG / fit).abs() < 1.0, "{tool:?}: moved {moved} image px instead of {}", DRAG / fit);
        assert!((restored.center[1] - original.center[1]).abs() < 1.0);
        assert!(!h.state().session.active().unwrap().history.can_undo(), "a view change is no history state");
    }
}

/// #18847: at exactly the fit zoom H and a drag still pan 1:1. The app keeps the zoom in `f32` device pixels, so the
/// fit zoom it reads back may be off by a rounding step on either side.
#[test]
fn birds_eye_at_the_fit_zoom_still_pans_with_the_pointer() {
    const DRAG: f32 = 30.0;
    for (width, height) in [(3000, 2000), (2999, 1777), (1237, 2111)] {
        for pixels_per_point in [1.0, 1.25, 1.5] {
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
            assert!(crate::canvas::tools::birds_eye_view(h.state(), 0).is_none(), "{width}x{height} at {pixels_per_point}: no overview at the fit zoom");
            let to = at + vec2(DRAG, 0.0);
            h.event(Event::PointerMoved(to));
            h.run_steps(2);
            button(&mut h, to, false, Modifiers::NONE);
            h.run_steps(3);
            up(&mut h, Key::H);
            let after = &h.state().ui.views[0];
            assert_eq!(after.zoom, before.zoom);
            let moved = (before.center[0] - after.center[0]) * before.zoom / pixels_per_point;
            assert!((moved - DRAG).abs() <= 1.0, "{width}x{height} at {pixels_per_point}: panned {moved} points instead of {DRAG}");
        }
    }
}

#[test]
fn releasing_a_held_bucket_key_commits_the_shown_background_mode_without_a_drag() {
    for behind in [false, true] {
        for background in [false, true] {
            let mut h = harness(Tool::Brush);
            h.state_mut().run("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
            if !background {
                h.state_mut().run("layer.new.layer", json!({"name": "Pixels"})).unwrap();
            }
            h.state_mut().ui.remember_group_tool(Tool::PaintBucket);
            h.state_mut().ui.tool_options.bucket_clear = !behind;
            h.state_mut().ui.tool_options.bucket_behind = behind;
            h.run_steps(3);
            down(&mut h, Key::G);
            wait(&mut h, LONG_HOLD_SECS + 0.1);
            assert_eq!(h.state().ui.tool, Tool::PaintBucket);
            assert_eq!(h.state().ui.tool_options.bucket_clear, !behind);
            assert_eq!(h.state().ui.tool_options.bucket_behind, behind);
            up(&mut h, Key::G);
            assert_eq!(h.state().ui.tool, Tool::Brush);
            assert!(h.state().ui.spring.is_none());
            assert_eq!(h.state().ui.tool_options.bucket_clear, !background && !behind);
            assert_eq!(h.state().ui.tool_options.bucket_behind, !background && behind);
            if background {
                assert_eq!(h.state().ui.tool_options.bucket_blend_mode, photocraft_doc::BlendMode::Normal);
            }
        }
    }
}

// #20043: a tool letter that stands ends the Adjustment Brush's "Choose an object", as a toolbar
// switch does; a held letter that springs back to the brush keeps it.

#[test]
fn a_tapped_letter_away_from_the_adjustment_brush_turns_choose_an_object_off() {
    let mut h = harness(Tool::AdjustmentBrush);
    h.state_mut().ui.tool_options.adjustment_brush_choose_object = true;
    down(&mut h, Key::E);
    up(&mut h, Key::E);
    assert_eq!(h.state().ui.tool, Tool::Eraser, "the tap switched for good");
    assert!(!h.state().ui.tool_options.adjustment_brush_choose_object, "a standing switch away ends the button");
}

#[test]
fn a_shift_letter_away_from_the_adjustment_brush_turns_choose_an_object_off() {
    let mut h = harness(Tool::AdjustmentBrush);
    h.state_mut().ui.tool_options.adjustment_brush_choose_object = true;
    key_event(&mut h, Key::E, true, false, Modifiers::SHIFT);
    key_event(&mut h, Key::E, false, false, Modifiers::SHIFT);
    assert_ne!(h.state().ui.tool, Tool::AdjustmentBrush, "the shifted letter switched for good");
    assert!(!h.state().ui.tool_options.adjustment_brush_choose_object, "and ended the button");
}

#[test]
fn a_held_letter_that_springs_back_keeps_choose_an_object_on() {
    let mut h = harness(Tool::AdjustmentBrush);
    h.state_mut().ui.tool_options.adjustment_brush_choose_object = true;
    down(&mut h, Key::E);
    wait(&mut h, LONG_HOLD_SECS + 0.1);
    up(&mut h, Key::E);
    assert_eq!(h.state().ui.tool, Tool::AdjustmentBrush, "the hold gave the brush back");
    assert!(h.state().ui.tool_options.adjustment_brush_choose_object, "a temporary switch is no tool change");
}

#[test]
fn choosing_the_held_letters_tool_turns_choose_an_object_off() {
    let mut h = harness(Tool::AdjustmentBrush);
    h.state_mut().ui.tool_options.adjustment_brush_choose_object = true;
    down(&mut h, Key::E);
    wait(&mut h, LONG_HOLD_SECS + 0.1);
    let held = h.state().ui.tool;
    assert_ne!(held, Tool::AdjustmentBrush, "the hold stands in another tool");
    crate::tool_memory::select(h.state_mut(), held);
    up(&mut h, Key::E);
    assert_eq!(h.state().ui.tool, held, "the explicit choice stands");
    assert!(!h.state().ui.tool_options.adjustment_brush_choose_object, "so Choose an object ends");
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
