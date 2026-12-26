//! #26002: a double-click on the horizontal or the vertical ruler opens Preferences on Units & Rulers. The corner keeps
//! its own double-click, and a double-click while an edit waits for its commit keeps placing a guide.

use egui::{Event, Modifiers, PointerButton, Pos2};
use serde_json::json;

use super::tests::{AppHarness, canvas_at, drag, guides, harness_with_passes, ruler_at, steps};
use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

/// Clicks `times` in a row at `at`. The clock advances 10 ms a frame meanwhile, fast enough for a double-click.
fn click(h: &mut AppHarness, at: Pos2, times: usize) {
    let mut now = h.ctx.input(|i| i.time);
    let mut frame = |h: &mut AppHarness| {
        now += 0.01;
        h.input_mut().time = Some(now);
        h.run_steps(1);
    };
    h.event(Event::PointerMoved(at));
    frame(h);
    for _ in 0..times {
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            frame(h);
        }
    }
    h.input_mut().time = None;
    h.run_steps(2);
}

fn canvas(second_pass: bool) -> AppHarness {
    harness_with_passes([200, 100], Tool::Move, second_pass)
}

/// The Preferences page shown, `None` with no Preferences window open.
fn page(h: &AppHarness) -> Option<String> {
    let dialogs = h.state().framework.dialogs.open_dialogs();
    let shown = dialogs.into_iter().find(|dialog| dialog.key.as_deref() == Some("preferences"))?;
    shown.fields?["page"].as_str().map(str::to_owned)
}

#[test]
fn a_double_click_on_either_ruler_opens_units_and_rulers() {
    for top in [true, false] {
        for second_pass in [false, true] {
            let mut h = canvas(second_pass);
            let at = ruler_at(&h, top, 60.0, 40.0);
            click(&mut h, at, 1);
            assert_eq!(page(&h), None, "top {top}: a single click opens nothing");
            // Past the double-click time.
            h.run_steps(8);
            click(&mut h, at, 2);
            assert_eq!(page(&h).as_deref(), Some("unitsAndRulers"), "top {top}, second pass {second_pass}");
            assert_eq!(h.state().framework.dialogs.open_dialogs().len(), 1, "top {top}: one window");
            assert_eq!(guides(h.state()), (vec![], vec![]), "top {top}: no guide is placed");
        }
    }
}

#[test]
fn the_corner_and_a_guide_drag_open_nothing() {
    let mut h = canvas(false);
    h.state_mut().run("view.setRulerOrigin", json!({"x": 20, "y": 5})).unwrap();
    h.run_steps(2);
    let corner = testing::view(h.state()).expect("the canvas showed").rect.min - egui::vec2(4.0, 4.0);
    click(&mut h, corner, 2);
    assert_eq!(h.state().session.active().unwrap().doc.ruler_origin, [0.0, 0.0], "the corner resets the zero point");
    assert_eq!(page(&h), None, "and opens nothing");

    let (from, to) = (ruler_at(&h, true, 60.0, 40.0), canvas_at(&h, 60.0, 40.0));
    drag(&mut h, from, &steps(from, to), Modifiers::NONE, true);
    assert_eq!(guides(h.state()).1.len(), 1, "a drag out of the ruler places its guide");
    assert_eq!(page(&h), None);
}

#[test]
fn a_double_click_during_text_editing_or_a_transform_places_a_guide() {
    for command in ["type.editText", "edit.freeTransform"] {
        let mut h = canvas(false);
        h.state_mut().run("type.create", json!({"text": "Hello", "size": 14, "x": 4, "y": 22})).unwrap();
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
        h.run_steps(2);
        let running = |h: &AppHarness| if command == "type.editText" { h.state().ui.text_edit.is_some() } else { h.state().ui.transform.is_some() };
        assert!(running(&h), "{command} is running");
        let at = ruler_at(&h, true, 60.0, 40.0);
        click(&mut h, at, 2);
        assert_eq!(page(&h), None, "{command}");
        assert_eq!(guides(h.state()).1.len(), 1, "{command}: the guide is placed");
        assert!(running(&h), "{command} goes on");
    }
}

/// Two filtered Smart Objects, both selected: Free Transform composites their unfiltered pixels on a worker. The
/// harness polls no jobs, so the box stays in preparation.
fn prepare_a_transform(h: &mut AppHarness) {
    let app = h.state_mut();
    let mut first = None;
    for y in [22, 60] {
        app.run("type.create", json!({"text": "Hello", "size": 14, "x": 4, "y": y})).unwrap();
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        app.run("filter.blur.gaussianBlur", json!({"radius": 2.0})).unwrap();
        first = first.or(app.session.active().unwrap().active_layer);
    }
    app.run("layer.select", json!({"layer": first.unwrap().0, "mode": "add"})).unwrap();
    app.background_jobs = true;
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
}

fn draw_a_crop(h: &mut AppHarness, tool: Tool) {
    h.state_mut().ui.tool = tool;
    h.run_steps(2);
    let (from, to) = (canvas_at(h, 40.0, 20.0), canvas_at(h, 160.0, 80.0));
    drag(h, from, &steps(from, to), Modifiers::NONE, true);
    h.run_steps(2);
}

/// The Transform On Drop box of Content-Aware Move.
fn drop_a_patch(h: &mut AppHarness) {
    let app = h.state_mut();
    app.run("select.rect", json!({"x": 8, "y": 8, "width": 16, "height": 16})).unwrap();
    app.ui.tool = Tool::ContentAwareMove;
    assert!(crate::cam_transform::begin(app, [20, 8]), "the dropped patch gets a box");
}

/// An edit's name, how it opens, whether it still waits and whether it outlives a placed guide.
type Edit = (&'static str, fn(&mut AppHarness), fn(&PhotocraftApp) -> bool, bool);

#[test]
fn a_double_click_during_a_preparing_transform_a_crop_or_a_dropped_patch_places_a_guide() {
    let edits: [Edit; 4] = [
        // The guide changes the document, so what was made for the one before it is dropped, as with a dragged guide:
        // the box still being prepared (when it lands) and the patch's box.
        ("a transform being prepared", prepare_a_transform, |app| app.transform_preparing.is_some() && app.ui.transform.is_none(), false),
        ("a crop", |h| draw_a_crop(h, Tool::Crop), crate::crop_ui::pending, true),
        ("a perspective crop", |h| draw_a_crop(h, Tool::PerspectiveCrop), crate::perspective_crop_ui::pending, true),
        ("a dropped patch", drop_a_patch, crate::cam_transform::active, false),
    ];
    for (edit, open, waits, outlives_the_guide) in edits {
        let mut h = canvas(false);
        open(&mut h);
        h.run_steps(2);
        assert!(waits(h.state()), "{edit} waits");
        let at = ruler_at(&h, true, 60.0, 40.0);
        click(&mut h, at, 2);
        assert_eq!(page(&h), None, "{edit}");
        assert_eq!(guides(h.state()).1.len(), 1, "{edit}: the guide is placed");
        if outlives_the_guide {
            assert!(waits(h.state()), "{edit} goes on");
        }
    }
}

#[test]
fn a_double_click_while_remove_strokes_wait_places_a_guide_and_keeps_them() {
    let mut h = canvas(false);
    h.state_mut().ui.tool = Tool::Remove;
    h.state_mut().ui.tool_options.remove_after_each_stroke = false;
    crate::retouch_ui::remove_pending_add(h.state_mut(), &[[30.0, 30.0, 1.0], [60.0, 60.0, 1.0]]);
    h.run_steps(2);
    assert_eq!(h.state().remove_pending.len(), 1, "a stroke waits");
    let at = ruler_at(&h, true, 60.0, 40.0);
    click(&mut h, at, 2);
    assert_eq!(page(&h), None);
    assert_eq!(guides(h.state()).1.len(), 1, "the guide is placed");
    assert_eq!(h.state().remove_pending.len(), 1, "the stroke still waits");
}
