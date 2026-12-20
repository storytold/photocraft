//! ⌥/Alt + middle-click on the canvas, with any tool: select the topmost visible layer with pixels under the pointer
//! (`layer.pickAt`), without switching tools. A plain middle drag still pans.
//!
//! The canvas owns the middle button and pans with it ([`MiddlePress::Canvas`]), so the tools never see a middle
//! press. While the chord is held, [`owns_middle`] has the document canvas hand the middle button to the tool instead
//! ([`MiddlePress::Tool`]); the tool preflight then takes the press ([`takes`]), picks ([`press`]) and answers it
//! `ToolAction::Done`, so the active tool never sees it and its drag neither paints nor pans. A pick latches the
//! middle button to the tool for that press only (keyed by its start time), so letting Alt go mid-drag does not start
//! a pan, and a release no canvas saw cannot carry the latch over to the next press; a plain middle pan that is
//! already running keeps panning when Alt goes down.
//!
//! ⌘/Ctrl with Alt is not the gesture. A failed pick is shown as a status-bar error and never panics.
//!
//! [`MiddlePress::Canvas`]: craft::ui::canvas::MiddlePress::Canvas
//! [`MiddlePress::Tool`]: craft::ui::canvas::MiddlePress::Tool

use craft::behavior::PointerButton;
use craft::behavior::kurbo::Point;
use craft::keymap::Mods;
use craft::ui::canvas::ToolPointer;
use egui::{Context, Id};
use serde_json::json;

use crate::PhotocraftApp;

/// Alt held without ⌘ or Ctrl, as the window host reports the keys (off macOS Ctrl folds into `cmd`).
fn chord(mods: Mods) -> bool {
    mods.alt && !mods.cmd && !mods.ctrl
}

/// Alt held without ⌘ or Ctrl, from egui's modifiers.
pub fn is_gesture(mods: egui::Modifiers) -> bool {
    mods.alt && !mods.command && !mods.ctrl && !mods.mac_cmd
}

/// The latch of a middle press that picked: the start time of that press, so the button stays the tool's until it
/// comes up. A later press has another start time, so a latch whose release no canvas saw never outlives its press.
fn latch_id() -> Id {
    Id::unique("photocraft.alt-middle-pick")
}

/// The start time of the press now held, if any.
fn press_started(ctx: &Context) -> Option<f64> {
    ctx.input(|i| i.pointer.press_start_time())
}

/// Whether the document canvas gives the middle button to its tool this pass, instead of panning with it: the chord
/// is held and the middle button is up or goes down this pass, or a pick's press is still held. A middle pan already
/// under way keeps panning when Alt goes down.
pub(crate) fn owns_middle(app: &PhotocraftApp, ctx: &Context) -> bool {
    let (mods, down, pressed) = ctx.input(|i| (i.modifiers, i.pointer.middle_down(), i.pointer.button_pressed(egui::PointerButton::Middle)));
    let latched = down && !pressed && press_started(ctx).is_some_and(|t| ctx.data(|d| d.get_temp::<f64>(latch_id())) == Some(t));
    if latched {
        return true;
    }
    app.session.active().is_some() && is_gesture(mods) && (!down || pressed)
}

/// Whether a press with `mods` is a pick: the chord is held and a document is open. The tool preflight asks this
/// for a middle press before any tool or stand-in does.
pub fn takes(app: &PhotocraftApp, mods: Mods) -> bool {
    chord(mods) && app.session.active().is_some()
}

/// Picks the layer under `doc` for a middle press with the chord held, and latches the middle button to the tool
/// until it comes up; true when the press was a pick (the preflight then answers `ToolAction::Done`).
pub fn press(app: &mut PhotocraftApp, ctx: &Context, pointer: &ToolPointer, doc: Point) -> bool {
    if pointer.button != PointerButton::Middle || !takes(app, pointer.mods) {
        return false;
    }
    if let Some(t) = press_started(ctx) {
        ctx.data_mut(|d| d.insert_temp(latch_id(), t));
    }
    pick_at(app, doc.x, doc.y);
    true
}

/// Selects the topmost visible layer with pixels at document point (`x`, `y`); true when a layer was picked. A
/// failed pick leaves the layer and shows the error in the status bar.
pub fn pick_at(app: &mut PhotocraftApp, x: f64, y: f64) -> bool {
    if app.session.active().is_none() || !(x.is_finite() && y.is_finite()) {
        return false;
    }
    match app.run("layer.pickAt", json!({"x": x, "y": y, "target": "layer", "mode": "replace"})) {
        Ok(v) => !v["layer"].is_null(),
        Err(e) => {
            app.ui.status = e;
            app.ui.status_error = true;
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use egui::Modifiers;
    use photocraft_geom::Rect;
    use serde_json::json;

    use super::*;
    use crate::canvas::testing;
    use crate::state::Tool;

    /// A 64×64 document with A painted at (8..24)² and B at (40..56)²; B is active.
    fn app() -> (Box<PhotocraftApp>, photocraft_doc::LayerId, photocraft_doc::LayerId) {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
        app.sync_views();
        let mut layers = Vec::new();
        for at in [8, 40] {
            app.session.execute("layer.new.layer", json!({})).unwrap();
            app.session
                .edit("paint", |doc, a| {
                    doc.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(at, at, at + 16, at + 16), &[1.0, 0.0, 0.0, 1.0]);
                    Ok(())
                })
                .unwrap();
            layers.push(app.session.active().unwrap().active_layer.unwrap());
        }
        (app, layers[0], layers[1])
    }

    fn active(app: &PhotocraftApp) -> photocraft_doc::LayerId {
        app.session.active().unwrap().active_layer.unwrap()
    }

    fn center(app: &PhotocraftApp) -> [f32; 2] {
        let i = app.session.active_index().unwrap();
        app.ui.views[i].center
    }

    /// A middle press at `from`, dragged to `to` and released, with `mods` held throughout.
    fn middle_drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], mods: Modifiers) {
        testing::middle_press(app, from, mods);
        for k in 1..=4 {
            let t = f64::from(k) / 4.0;
            testing::move_to(app, [from[0] + (to[0] - from[0]) * t, from[1] + (to[1] - from[1]) * t], mods);
        }
        testing::middle_release(app, to, mods);
    }

    #[test]
    fn alt_middle_click_picks_the_layer_under_the_pointer_with_any_tool() {
        for tool in [Tool::Brush, Tool::RectMarquee, Tool::Move, Tool::Hand] {
            let (mut app, a, b) = app();
            app.ui.tool = tool;
            let before = app.session.active().unwrap().history.past_len();
            middle_drag(&mut app, [12.0, 12.0], [12.0, 12.0], Modifiers::ALT);
            assert_eq!(active(&app), a, "{tool:?}: A is under the pointer");
            assert_eq!(app.ui.tool, tool, "{tool:?}: the tool stays");
            assert_eq!(app.session.active().unwrap().history.past_len(), before, "{tool:?}: nothing was painted");
            middle_drag(&mut app, [48.0, 48.0], [48.0, 48.0], Modifiers::ALT);
            assert_eq!(active(&app), b, "{tool:?}: back to B");
        }
    }

    #[test]
    fn a_plain_middle_drag_still_pans_and_picks_nothing() {
        let (mut app, _, b) = app();
        app.ui.tool = Tool::Brush;
        testing::shown(&mut app);
        let before = center(&app);
        middle_drag(&mut app, [12.0, 12.0], [30.0, 24.0], Modifiers::NONE);
        assert_eq!(active(&app), b);
        assert_ne!(center(&app), before, "the middle button pans");
    }

    #[test]
    fn an_alt_middle_drag_picks_without_panning_or_painting() {
        let (mut app, a, _) = app();
        app.ui.tool = Tool::Brush;
        testing::shown(&mut app);
        let (before, steps) = (center(&app), app.session.active().unwrap().history.past_len());
        middle_drag(&mut app, [12.0, 12.0], [30.0, 24.0], Modifiers::ALT);
        assert_eq!(active(&app), a);
        assert_eq!(center(&app), before, "the pick's drag is swallowed");
        assert_eq!(app.session.active().unwrap().history.past_len(), steps, "no stroke");
        assert!(!testing::in_gesture(&app));
    }

    #[test]
    fn letting_alt_go_mid_drag_does_not_start_a_pan() {
        let (mut app, a, _) = app();
        app.ui.tool = Tool::Brush;
        testing::shown(&mut app);
        let before = center(&app);
        testing::middle_press(&mut app, [12.0, 12.0], Modifiers::ALT);
        testing::move_to(&mut app, [20.0, 20.0], Modifiers::NONE);
        testing::move_to(&mut app, [30.0, 24.0], Modifiers::NONE);
        testing::middle_release(&mut app, [30.0, 24.0], Modifiers::NONE);
        assert_eq!(active(&app), a);
        assert_eq!(center(&app), before, "the latched press stays the pick's");
        // The latch belongs to that press: a plain middle drag pans again.
        middle_drag(&mut app, [12.0, 12.0], [30.0, 24.0], Modifiers::NONE);
        assert_ne!(center(&app), before);
    }

    #[test]
    fn command_or_ctrl_with_alt_is_not_the_gesture() {
        assert!(is_gesture(Modifiers::ALT));
        assert!(is_gesture(Modifiers { shift: true, ..Modifiers::ALT }));
        assert!(!is_gesture(Modifiers::NONE));
        assert!(!is_gesture(Modifiers { command: true, ctrl: true, ..Modifiers::ALT }));
        assert!(!is_gesture(Modifiers { command: true, mac_cmd: true, ..Modifiers::ALT }));
        assert!(!is_gesture(Modifiers { ctrl: true, ..Modifiers::ALT }));
        assert!(chord(Mods { alt: true, ..Mods::NONE }));
        assert!(!chord(Mods { alt: true, cmd: true, ..Mods::NONE }));
        assert!(!chord(Mods { alt: true, ctrl: true, ..Mods::NONE }));
    }

    #[test]
    fn a_pick_with_nothing_there_or_no_document_is_handled() {
        let (mut app, _, b) = app();
        for (x, y) in [(f64::NAN, 1.0), (1.0, f64::INFINITY), (1e300, -1e300), (-5.0, 10.0), (500.0, 500.0)] {
            assert!(!pick_at(&mut app, x, y), "({x}, {y})");
            assert_eq!(active(&app), b);
        }
        let mut none = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        assert!(!pick_at(&mut none, 1.0, 1.0), "no document");
    }
}
