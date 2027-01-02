//! #27610: with the Clone Stamp, Aligned on, a source set and one stroke painted, ⌥⇧-arrows move the clone result one
//! pixel and ⌥⇧> turns the source a quarter degree. The whole window, real key and pointer events.

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::presets::PresetsExt;
use photocraft_engine::presets::clone_source::CloneSource;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, screen};
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const ALT_SHIFT: Modifiers = Modifiers { alt: true, shift: true, ctrl: false, mac_cmd: false, command: false };

/// The 400 x 300 document of the window with a red dot at (16, 16) and a blue one at (24, 16), an empty layer on top,
/// the Clone Stamp with a hard 4 px tip and the source at the red dot.
fn window() -> H {
    let mut h = harness(Tool::CloneStamp);
    let app = h.state_mut();
    app.run("paint.pencil", json!({"points": [[16,16]], "size": 2, "color": "#ff0000"})).unwrap();
    app.run("paint.pencil", json!({"points": [[24,16]], "size": 2, "color": "#0000ff"})).unwrap();
    crate::paint_mouse::sync_tool_brush(app);
    app.run("tools.setBrush", json!({"size": 4, "hardness": 1, "opacity": 1, "flow": 1})).unwrap();
    crate::retouch_ui::set_source(app, 16.0, 16.0);
    app.run("layer.new.layer", json!({})).unwrap();
    h.run_steps(2);
    h
}

/// A click of the tool at the document point `at`.
fn stamp(h: &mut H, at: [f32; 2]) {
    let p = screen(h, at[0], at[1]);
    h.event(egui::Event::PointerMoved(p));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(3);
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
}

/// `window()` with one stroke painted at (40, 40), so the source is paired: offset (-24, -24). The stroke clones only
/// the red dot.
fn paired() -> H {
    let mut h = window();
    stamp(&mut h, [40.0, 40.0]);
    assert_eq!(offset(&h), Some([-24.0, -24.0]));
    assert!(blue(&h).is_empty(), "the pairing stroke cloned no blue");
    h
}

/// A key pressed and released as the platform sends it (the physical key too), then the frames that run it.
fn key(h: &mut H, key: Key, mods: Modifiers) {
    h.event(egui::Event::ModifiersChanged(mods));
    h.event(egui::Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers: mods });
    h.event(egui::Event::Key { key, physical_key: Some(key), pressed: false, repeat: false, modifiers: mods });
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(3);
}

/// One Alt+Shift+Right press as raw input, handed to the Clone Stamp's key hook alone; the events it leaves.
fn hook_leaves(h: &mut H) -> usize {
    let mut raw = egui::RawInput::default();
    raw.events.push(egui::Event::Key { key: Key::ArrowRight, physical_key: Some(Key::ArrowRight), pressed: true, repeat: false, modifiers: ALT_SHIFT });
    let ctx = h.ctx.clone();
    crate::move_mods::clone_source_keys(h.state_mut(), &ctx, &mut raw);
    raw.events.len()
}

/// The listed offset of the current slot (source minus destination).
fn offset(h: &H) -> Option<[f64; 2]> {
    h.state().session.presets().clone.active().offset()
}

fn slot(h: &H) -> CloneSource {
    h.state().session.presets().clone.active().clone()
}

fn view_rotation(h: &H) -> f64 {
    crate::canvas::testing::view(h.state()).expect("the canvas shows the document").rotation
}

/// The blue pixels of the painted layer.
fn blue(h: &H) -> Vec<(i32, i32)> {
    let st = h.state().session.active().unwrap();
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    let mut pixels: Vec<_> = (0..80)
        .flat_map(|y| (0..80).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            let [r, _, b, a] = surface.rgba(x, y);
            b > 0.5 && r < 0.5 && a > 0.5
        })
        .collect();
    pixels.sort_by_key(|&(x, y)| (y, x));
    pixels
}

/// The blue a 10 px stroke at (48, 40) clones after the key `arrow` (none: no key).
fn cloned_blue(arrow: Option<Key>) -> Vec<(i32, i32)> {
    let mut h = paired();
    if let Some(arrow) = arrow {
        key(&mut h, arrow, ALT_SHIFT);
    }
    h.state_mut().run("tools.setBrush", json!({"size": 10})).unwrap();
    stamp(&mut h, [48.0, 40.0]);
    blue(&h)
}

/// The blue a 10 px stroke at (32, 40) clones with Flip Horizontal on, after the key `arrow`. Mirrored about the
/// pairing at (40, 40), that stroke samples around (24, 16): the blue dot.
fn flipped_cloned_blue(arrow: Option<Key>) -> Vec<(i32, i32)> {
    let mut h = paired();
    h.state_mut().run("cloneSource.set", json!({"flipH": true})).unwrap();
    if let Some(arrow) = arrow {
        key(&mut h, arrow, ALT_SHIFT);
    }
    h.state_mut().run("tools.setBrush", json!({"size": 10})).unwrap();
    stamp(&mut h, [32.0, 40.0]);
    blue(&h)
}

#[test]
fn alt_shift_right_lowers_the_listed_x_offset_by_one() {
    let mut h = paired();
    for (arrow, want) in [
        (Key::ArrowRight, [-25.0, -24.0]),
        (Key::ArrowDown, [-25.0, -25.0]),
        (Key::ArrowLeft, [-24.0, -25.0]),
        (Key::ArrowUp, [-24.0, -24.0]),
        (Key::ArrowUp, [-24.0, -23.0]),
    ] {
        key(&mut h, arrow, ALT_SHIFT);
        assert_eq!(offset(&h), Some(want), "{arrow:?}");
    }
    let listed = h.state_mut().run("cloneSource.list", json!({})).unwrap();
    assert_eq!(listed["sources"][0]["offset"], json!([-24.0, -23.0]));
}

#[test]
fn alt_shift_arrows_move_the_next_stroke_by_one_pixel() {
    // The stroke at (48, 40) samples around (24, 16): the blue dot. After a nudge the same dot lands one pixel over.
    let plain = cloned_blue(None);
    assert!(!plain.is_empty(), "the stroke clones the blue dot");
    for (arrow, (dx, dy)) in [(Key::ArrowRight, (1, 0)), (Key::ArrowLeft, (-1, 0)), (Key::ArrowDown, (0, 1)), (Key::ArrowUp, (0, -1))] {
        let mut want: Vec<_> = plain.iter().map(|&(x, y)| (x + dx, y + dy)).collect();
        want.sort_by_key(|&(x, y)| (y, x));
        assert_eq!(cloned_blue(Some(arrow)), want, "{arrow:?}");
    }
}

#[test]
fn a_nudge_moves_a_flipped_result_the_arrows_way_too() {
    let plain = flipped_cloned_blue(None);
    assert!(!plain.is_empty(), "the flipped stroke clones the blue dot");
    for (arrow, dx) in [(Key::ArrowRight, 1), (Key::ArrowLeft, -1)] {
        let mut want: Vec<_> = plain.iter().map(|&(x, y)| (x + dx, y)).collect();
        want.sort_by_key(|&(x, y)| (y, x));
        assert_eq!(flipped_cloned_blue(Some(arrow)), want, "{arrow:?}");
    }
}

#[test]
fn alt_shift_greater_turns_the_source_a_quarter_degree() {
    for gt in [Key::IntlBackslash, Key::Period] {
        let mut h = paired();
        key(&mut h, gt, ALT_SHIFT);
        assert_eq!(slot(&h).rotation, 0.25, "{gt:?}");
        for _ in 0..3 {
            key(&mut h, gt, ALT_SHIFT);
        }
        assert_eq!(slot(&h).rotation, 1.0, "{gt:?}: four presses are exactly one degree");
        assert_eq!(h.state_mut().run("cloneSource.list", json!({})).unwrap()["sources"][0]["rotation"], json!(1.0));
    }
    // Alt with the < > key, without Shift, does nothing.
    let mut h = paired();
    key(&mut h, Key::IntlBackslash, Modifiers::ALT);
    assert_eq!(slot(&h).rotation, 0.0);
}

#[test]
fn the_rotate_key_belongs_to_the_clone_stamp_only() {
    let mut h = paired();
    key(&mut h, Key::Period, ALT_SHIFT);
    assert_eq!((slot(&h).rotation, view_rotation(&h)), (0.25, 0.0), "Clone Stamp: the source turns, the view does not");
    key(&mut h, Key::Comma, ALT_SHIFT);
    assert_eq!((slot(&h).rotation, view_rotation(&h)), (0.25, -15.0), "Alt+Shift+, stays Rotate View Left");
    for tool in [Tool::Brush, Tool::Healing] {
        h.state_mut().ui.tool = tool;
        h.run_steps(2);
        let before = view_rotation(&h);
        key(&mut h, Key::Period, ALT_SHIFT);
        assert_eq!(view_rotation(&h), before + 15.0, "{tool:?}: Rotate View Right");
        assert_eq!(slot(&h).rotation, 0.25, "{tool:?}: the source stays");
    }
}

#[test]
fn nudges_change_only_the_current_slot_and_add_no_history() {
    let mut h = paired();
    h.state_mut().run("cloneSource.set", json!({"index": 3, "source": [5, 5], "select": false})).unwrap();
    let other = h.state().session.presets().clone.slots[3].clone();
    let past = h.state().session.active().unwrap().history.past_len();
    let revision = h.state().session.active().unwrap().revision;
    key(&mut h, Key::ArrowRight, ALT_SHIFT);
    key(&mut h, Key::IntlBackslash, ALT_SHIFT);
    assert_eq!(offset(&h), Some([-25.0, -24.0]));
    assert_eq!(slot(&h).rotation, 0.25);
    assert_eq!(h.state().session.presets().clone.slots[3], other, "the other slot is untouched");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), past, "no History state");
    assert_eq!(h.state().session.active().unwrap().revision, revision, "the document is unchanged");
}

#[test]
fn plain_arrows_still_turn_the_brush_tip() {
    let mut h = paired();
    h.state_mut().run("tools.setBrush", json!({"brush": {"angle": 0}})).unwrap();
    key(&mut h, Key::ArrowLeft, Modifiers::NONE);
    assert_eq!(h.state().session.tools.brush.angle, 1.0);
    key(&mut h, Key::ArrowRight, Modifiers::SHIFT);
    assert_eq!(h.state().session.tools.brush.angle, -14.0);
    assert_eq!(offset(&h), Some([-24.0, -24.0]), "the source stays");
}

#[test]
fn alt_shift_arrows_are_left_to_the_move_tool() {
    // The hook takes the keys for the Clone Stamp only: with the Move tool they go on to its arrow handling
    // (`move_mods::tests::arrow_key_modifiers_reach_the_move_tool` covers what it does with them).
    let mut h = paired();
    h.state_mut().ui.tool = Tool::Move;
    h.run_steps(2);
    assert_eq!(hook_leaves(&mut h), 1, "the key is left for the Move tool");
    assert_eq!(offset(&h), Some([-24.0, -24.0]), "the source stays");
}

#[test]
fn nudge_keys_go_to_a_focused_field() {
    let mut h = paired();
    key(&mut h, Key::ArrowRight, ALT_SHIFT);
    assert_eq!(offset(&h), Some([-25.0, -24.0]), "the keys work with nothing focused");

    // With a field of the options bar typing, the keys are the field's.
    let field = h
        .query_all_by_role(egui::accesskit::Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Opacity"))
        .expect("the options bar's Opacity field");
    field.focus();
    h.run_steps(2);
    assert!(h.ctx.text_edit_focused(), "the field has the keyboard");
    key(&mut h, Key::ArrowRight, ALT_SHIFT);
    key(&mut h, Key::Period, ALT_SHIFT);
    assert_eq!(offset(&h), Some([-25.0, -24.0]));
    assert_eq!(slot(&h).rotation, 0.0);

    // And during a type edit.
    let mut h = paired();
    h.state_mut().ui.text_edit = Some(crate::state::TextEdit {
        layer: 0,
        document: None,
        caret: 0,
        anchor: 0,
        session: "type".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
    });
    let mods = craft::keymap::Mods { alt: true, shift: true, ..Default::default() };
    assert!(!crate::move_mods::arrow_key(h.state_mut(), egui::vec2(1.0, 0.0), mods, 0.0, false));
    assert_eq!(hook_leaves(&mut h), 1, "the key is left for the type edit");
    assert_eq!(offset(&h), Some([-24.0, -24.0]));
}

#[test]
fn without_a_pairing_or_with_healing_brush_the_keys_do_nothing_new() {
    // Before the first stroke with a new source.
    let mut h = window();
    let before = slot(&h);
    key(&mut h, Key::ArrowRight, ALT_SHIFT);
    assert_eq!(slot(&h), before, "before the first stroke");
    key(&mut h, Key::Period, ALT_SHIFT);
    assert_eq!((slot(&h).rotation, view_rotation(&h)), (0.0, 15.0), "before the first stroke: Rotate View Right, as before");

    // Aligned off.
    let mut h = paired();
    h.state_mut().ui.tool_options.clone_aligned = false;
    let before = slot(&h);
    key(&mut h, Key::ArrowRight, ALT_SHIFT);
    key(&mut h, Key::IntlBackslash, ALT_SHIFT);
    assert_eq!(slot(&h), before, "Aligned off");

    // The Healing Brush.
    let mut h = paired();
    h.state_mut().ui.tool = Tool::Healing;
    h.run_steps(2);
    let before = slot(&h);
    key(&mut h, Key::ArrowRight, ALT_SHIFT);
    key(&mut h, Key::IntlBackslash, ALT_SHIFT);
    assert_eq!(slot(&h), before, "Healing Brush");

    // With Ctrl or Command.
    let mut h = paired();
    let before = slot(&h);
    key(&mut h, Key::ArrowRight, ALT_SHIFT | Modifiers::COMMAND);
    key(&mut h, Key::ArrowRight, ALT_SHIFT | Modifiers::CTRL);
    assert_eq!(slot(&h), before, "with Command or Ctrl");

    // No source at all.
    let mut h = paired();
    h.state_mut().run("cloneSource.set", json!({"clear": true})).unwrap();
    let before = slot(&h);
    key(&mut h, Key::ArrowRight, ALT_SHIFT);
    assert_eq!(slot(&h), before, "no source");
    key(&mut h, Key::Period, ALT_SHIFT);
    assert_eq!((slot(&h).rotation, view_rotation(&h)), (0.0, 15.0), "no source: Rotate View Right, as before");
}

/// One `ui.key` request, as an agent sends it through the control channel, and the frames after it.
fn control_key(h: &mut H, params: serde_json::Value) -> crate::control::Reply {
    let ctx = h.ctx.clone();
    let (req, _rx) = crate::control::ControlRequest::new("ui.key", params);
    let reply = crate::control::handle(h.state_mut(), &ctx, &req);
    h.run_steps(4);
    reply
}

/// Opens the Clone Source panel through the control channel.
fn open_panel(h: &mut H) {
    let ctx = h.ctx.clone();
    let (req, _rx) = crate::control::ControlRequest::new("ui.menu.invoke", json!({"id": "window.panel.cloneSource"}));
    crate::control::handle(h.state_mut(), &ctx, &req);
    h.run_steps(4);
}

/// The Clone Source panel's X offset and angle fields, as they read.
fn shown(h: &H) -> Vec<Option<String>> {
    h.query_all_by_role(egui::accesskit::Role::SpinButton)
        .filter(|n| matches!(n.accesskit_node().label().as_deref(), Some("Clone Source X Offset" | "A")))
        .map(|n| n.value())
        .collect()
}

#[test]
fn a_nudge_after_an_unaligned_stroke_moves_the_listed_offset_by_one() {
    let mut h = paired();
    // An unaligned stroke elsewhere moves only `lastAnchor`; Aligned back on, the panel lists the aligned pairing (the
    // `anchor`), and a nudge edits that one as the panel's offset fields do: the listed X/Y moves one pixel, the source
    // point stays.
    h.state_mut().ui.tool_options.clone_aligned = false;
    h.run_steps(1);
    stamp(&mut h, [70.0, 60.0]);
    h.state_mut().ui.tool_options.clone_aligned = true;
    h.run_steps(1);
    let readout = |h: &H| crate::panels::preset_panels::clone_offsets::clone_offset_readout(h.state());
    let (before, listed) = (slot(&h), readout(&h).unwrap());
    assert_ne!(before.anchor, before.last_anchor, "the unaligned stroke left the two anchors apart");
    key(&mut h, Key::ArrowRight, ALT_SHIFT);
    let after = slot(&h);
    assert_eq!(after.source, before.source, "the source point stays");
    assert_eq!(readout(&h), Some([listed[0] - 1.0, listed[1]]), "the listed offset moves one pixel");
}

#[test]
fn a_nudge_with_no_aligned_pairing_moves_the_listed_preview_offset_by_one() {
    // The first stroke was unaligned, so no `anchor` is set: with Aligned on, the panel lists the reference under the
    // pointer, and a nudge moves that listed offset, not the unaligned stroke's.
    let mut h = window();
    h.state_mut().ui.tool_options.clone_aligned = false;
    h.run_steps(1);
    stamp(&mut h, [70.0, 60.0]);
    h.state_mut().ui.tool_options.clone_aligned = true;
    h.event(egui::Event::PointerMoved(screen(&h, 80.0, 60.0)));
    h.run_steps(2);
    let readout = |h: &H| crate::panels::preset_panels::clone_offsets::clone_offset_readout(h.state());
    let before = slot(&h);
    assert_eq!(before.anchor, None, "no aligned pairing yet");
    assert_eq!(readout(&h), Some([-64.0, -44.0]), "the panel lists the pointer's reference");
    key(&mut h, Key::ArrowRight, ALT_SHIFT);
    assert_eq!(slot(&h).source, before.source, "the source point stays");
    assert_eq!(readout(&h), Some([-65.0, -44.0]), "the listed offset moves one pixel");
}

#[test]
fn the_layers_row_route_bumps_the_panels_and_respects_a_brush_picker() {
    let mut h = paired();
    let mods = craft::keymap::Mods { alt: true, shift: true, ..Default::default() };
    let runs = h.state().commands_run;
    assert!(crate::move_mods::arrow_key(h.state_mut(), egui::vec2(1.0, 0.0), mods, 0.0, false));
    assert!(h.state().commands_run > runs, "an open Clone Source panel refreshes");
    assert_eq!(offset(&h), Some([-25.0, -24.0]));
    // A list open in the window keeps the keys, as for the raw-input route.
    crate::brush_picker::open(h.state_mut(), [200.0, 200.0]);
    assert!(!crate::move_mods::arrow_key(h.state_mut(), egui::vec2(1.0, 0.0), mods, 0.0, false), "the picker has the keys");
    assert_eq!(offset(&h), Some([-25.0, -24.0]));
}

#[test]
fn at_360_degrees_a_turn_is_refused_before_it_runs_and_says_so() {
    let mut h = paired();
    h.state_mut().run("cloneSource.set", json!({"rotation": 360})).unwrap();
    let runs = h.state().commands_run;
    key(&mut h, Key::Period, ALT_SHIFT);
    assert_eq!(slot(&h).rotation, 360.0);
    assert!(h.state().ui.status_error, "{}", h.state().ui.status);
    assert_eq!(h.state().commands_run, runs, "nothing ran");
    assert_eq!(view_rotation(&h), 0.0, "Rotate View Right does not take the key");
}

/// The shortcuts dialog's edit: `command` is on `text` and nowhere else, as after recording over it.
fn rebind_key(h: &mut H, command: &str, text: &str) {
    use craft::keymap::{Binding, CommandRef, Policy};
    let ctx = h.ctx.clone();
    crate::prefs_ui::open_shortcuts(h.state_mut(), 0);
    crate::prefs_ui::shortcuts::rebind(h.state_mut(), &CommandRef::new(command), Binding::parse(text).unwrap(), Policy::Steal).unwrap();
    crate::prefs_ui::shortcuts::press_ok(h.state_mut(), &ctx);
    h.run_steps(3);
}

#[test]
fn a_key_rotate_view_right_was_moved_to_stays_its_own() {
    let mut h = paired();
    assert!(crate::move_mods::rotate_view_right_on_default_key(&h.ctx), "by default the nudges take its key");
    rebind_key(&mut h, "view.rotateRight", "Alt+Shift+Left");
    assert!(!crate::move_mods::rotate_view_right_on_default_key(&h.ctx), "the macOS menu keeps the key it now shows");
    // The chord it moved to is its own, and the key it left goes to the nudge.
    let mods = craft::keymap::Mods { alt: true, shift: true, ..Default::default() };
    let ctx = h.ctx.clone();
    let takes = |h: &H, key| crate::move_mods::clone_source_takes(h.state(), &ctx, key, mods);
    assert!(!takes(&h, Key::ArrowLeft), "Alt+Shift+Left is Rotate View Right's now");
    assert!(takes(&h, Key::ArrowRight), "the other arrows are still the nudge's");
    let before = slot(&h);
    key(&mut h, Key::Period, ALT_SHIFT);
    assert_eq!(slot(&h).rotation, 0.25, "the key it left is the nudge's");
    assert_eq!(view_rotation(&h), 0.0, "and no longer turns the view");
    assert_ne!(slot(&h), before);
}

#[test]
fn a_nudge_is_announced_to_a_screen_reader() {
    let mut h = paired();
    let said = |h: &H| h.query_all_by_role(egui::accesskit::Role::Status).filter_map(|n| n.accesskit_node().label()).collect::<Vec<_>>().join(" ");
    let mut heard = String::new();
    h.event(egui::Event::ModifiersChanged(ALT_SHIFT));
    h.event(egui::Event::Key { key: Key::ArrowRight, physical_key: Some(Key::ArrowRight), pressed: true, repeat: false, modifiers: ALT_SHIFT });
    for _ in 0..4 {
        h.run_steps(1);
        heard.push_str(&said(&h));
    }
    assert!(heard.contains("Clone source offset"), "{heard:?}");
}

#[test]
fn a_nudge_sent_while_earlier_input_is_queued_is_refused() {
    let mut h = paired();
    let before = slot(&h);
    let ctx = h.ctx.clone();
    let (req, _rx) = crate::control::ControlRequest::new("ui.key", json!({"key": "B"}));
    crate::control::handle(h.state_mut(), &ctx, &req);
    let reply = control_key(&mut h, json!({"key": "Period", "alt": true, "shift": true}));
    assert!(matches!(&reply, crate::control::Reply::Done(v) if v["ok"] == false), "refused while B waits");
    assert_eq!(slot(&h), before);
}

#[test]
fn a_key_the_clone_stamp_does_not_take_is_queued_behind_earlier_input() {
    // With another tool the Alt+Shift keys are ordinary input: queued in order, never refused for earlier input.
    for tool in [Tool::Move, Tool::Brush] {
        let mut h = paired();
        h.state_mut().ui.tool = tool;
        h.run_steps(1);
        let ctx = h.ctx.clone();
        let (req, _rx) = crate::control::ControlRequest::new("ui.key", json!({"key": "B"}));
        crate::control::handle(h.state_mut(), &ctx, &req);
        for key in ["ArrowRight", "Period"] {
            let (req, _rx) = crate::control::ControlRequest::new("ui.key", json!({"key": key, "alt": true, "shift": true}));
            let reply = crate::control::handle(h.state_mut(), &ctx, &req);
            assert!(matches!(reply, crate::control::Reply::AfterInput), "{tool:?} {key} is queued behind the earlier key");
        }
    }
}

#[test]
fn a_held_control_key_is_refused_while_the_nudges_apply() {
    let mut h = paired();
    let before = slot(&h);
    let reply = control_key(&mut h, json!({"key": "Period", "alt": true, "shift": true, "hold": true}));
    assert!(matches!(&reply, crate::control::Reply::Done(v) if v["ok"] == false), "refused");
    assert_eq!((slot(&h), view_rotation(&h)), (before, 0.0), "neither the source nor the view turns");
}

#[test]
fn the_open_panel_shows_a_nudge_from_the_keyboard() {
    let mut h = paired();
    open_panel(&mut h);
    key(&mut h, Key::ArrowRight, ALT_SHIFT);
    assert_eq!(offset(&h), Some([-25.0, -24.0]));
    // The key press never reaches the window's key route, and the pointer rests on the canvas.
    let now = shown(&h);
    assert_eq!(now.first().cloned().flatten().as_deref(), Some("-25 px"), "{now:?}");
}

#[test]
fn the_control_channels_keys_move_and_turn_the_source_too() {
    let mut h = paired();
    open_panel(&mut h);
    let angle_before = shown(&h).get(1).cloned().flatten();
    control_key(&mut h, json!({"key": "ArrowRight", "alt": true, "shift": true}));
    control_key(&mut h, json!({"key": "ArrowDown", "modifiers": {"alt": true, "shift": true}}));
    assert_eq!(offset(&h), Some([-25.0, -25.0]));
    control_key(&mut h, json!({"key": "Period", "alt": true, "shift": true}));
    assert_eq!((slot(&h).rotation, view_rotation(&h)), (0.25, 0.0), "the source turns, the view does not");
    // The open panel shows both at once: no input reached the window to redraw it.
    let now = shown(&h);
    assert_eq!(now.first().cloned().flatten().as_deref(), Some("-25 px"), "{now:?}");
    let angle = now.get(1).cloned().flatten();
    assert!(angle.is_some() && angle != angle_before, "the angle field changed: {angle_before:?} -> {now:?}");
    // Without Shift the key is left to the window as before.
    control_key(&mut h, json!({"key": "ArrowRight", "alt": true}));
    assert_eq!(offset(&h), Some([-25.0, -25.0]));
    // With another tool ⌥⇧. is Rotate View Right again.
    h.state_mut().ui.tool = Tool::Brush;
    h.run_steps(2);
    let reply = control_key(&mut h, json!({"key": "Period", "alt": true, "shift": true}));
    assert!(matches!(reply, crate::control::Reply::AfterInput), "queued as input");
    assert_eq!(view_rotation(&h), 15.0);
    assert_eq!(slot(&h).rotation, 0.25);
}

#[test]
fn a_nudge_after_a_click_on_a_layers_row_takes_the_layers_row_route() {
    let mut h = paired();
    open_panel(&mut h);
    let row = crate::layers_panel_nodes::name_point(&h, "Layer 1");
    crate::layers_panel_nodes::click(&mut h, row, Modifiers::NONE);
    assert!(h.state().layers_rows_clicked, "the click left the rows with the keys");
    let runs = h.state().commands_run;
    // Alt+Shift with ← and → belong to commands of the Layers panel while its rows have the keys, so only ↑ and ↓ nudge.
    key(&mut h, Key::ArrowDown, ALT_SHIFT);
    // The rows hold an arrow a few frames before they hand it to the tool.
    h.run_steps(12);
    assert_eq!(offset(&h), Some([-24.0, -25.0]), "the rows' arrow is the nudge");
    assert!(h.state().commands_run > runs);
    key(&mut h, Key::ArrowRight, ALT_SHIFT);
    h.run_steps(12);
    assert_eq!(offset(&h), Some([-24.0, -25.0]), "a chord a Layers command holds stays its own");
}
