//! The dialog family: the canvas tool that runs while a hosted dialog arms a pick on the canvas (an eyedropper,
//! a Curves point, a shadow, gradient or Pattern Overlay drag, the filter locator, the Pattern Fill phase drag).
//!
//! Which pick applies, and what each does, is `dialogs::canvas_input`'s; this file only maps the host's pointer
//! calls onto those functions in document units.

use craft::behavior::PointerButton;
use craft::behavior::cursor::{Cursor, PaintedCursor};
use craft::behavior::value::CancelReason;
use craft::keymap::Mods;
use craft::ui::canvas::{CanvasTool, ToolAction, ToolContext, ToolPath, ToolPointer};
use craft::ui::primitives::Draw;
use craft::ui::runtime::sampler::{self, CanvasGesture};

use super::{FamilyTool, ToolScope};
use crate::canvas::document_display::CanvasHost;
use crate::dialogs::canvas_input::{self, DialogPick};
use crate::dialogs::match_font_ui;
use crate::pattern_fill_ui::{self, PhaseDrag};
use crate::state::Tool;

/// The gesture in progress under an armed pick. Nothing else is kept between passes: the pick itself is read
/// from `canvas_input::armed` each pass.
#[derive(Default)]
pub(crate) struct DialogTools {
    /// The press point in document units.
    press: Option<[f64; 2]>,
    /// The pick the press began under.
    pick: Option<DialogPick>,
    /// The modifiers held at the press.
    mods: Mods,
    /// The pointer moved past the click distance since the press: the gesture is a drag, not a click.
    dragged: bool,
    /// The Pattern Fill drag, from its press to its release.
    phase: Option<PhaseDrag>,
}

/// The pointer's document point: the one mapping from screen points to document units for the canvas tools of
/// this area.
// PLAN: assumed `CanvasView::to_doc(Pos2) -> kurbo::Point` as listed in the framework definitions.
pub(super) fn doc_point(pointer: &ToolPointer, cx: &ToolContext<'_>) -> [f64; 2] {
    cx.space().map_or([0.0, 0.0], |space| {
        let p = space.view.to_doc(pointer.pos);
        [p.x, p.y]
    })
}

/// The dialog tool for the canvas `host`, when a hosted dialog arms a pick and `host` shows the active document
/// (the dialog edits the active document). `None` leaves the selected tool in charge.
pub(crate) fn dialog_tool<'a>(scope: &'a ToolScope<'a>, state: &'a mut DialogTools, host: CanvasHost) -> Option<FamilyTool<'a>> {
    let pick = scope.with_app(|app| (app.session.active_index() == Some(host.idx)).then(|| canvas_input::armed(app)).flatten())?;
    // Neither Fill nor Stroke has a control that takes the press, so the host lets it through the dialog's modal layer, which
    // keeps this canvas's view open (`params::open_with` gives every parameter dialog the canvas).
    if pick == DialogPick::FillForeground {
        let ctx = scope.with_app(|app| app.ctx().clone());
        sampler::pass_tool_gesture(&ctx, host.canvas_id(), CanvasGesture::PRIMARY);
    }
    // The document's own canvas samples its pasteboard, in the main area or a floating window; a New Window for
    // Document view does not.
    let sample_pasteboard = pick == DialogPick::Color && scope.with_app(|app| host.is_primary(app));
    Some(Box::new(DialogTool { scope, state, pick, sample_pasteboard }))
}

/// Ends the gesture of a dialog's pick when a pass of its press runs without that pick: a dialog opened above the one
/// that armed it, or the pick disarmed or changed. Nothing of the gesture resumes when the pick comes back; what it
/// applied stays (production stops the Pattern Fill drag on a nested dialog).
pub(crate) fn end_if_disarmed(app: &crate::PhotocraftApp, state: &mut DialogTools, host: CanvasHost) {
    let armed = (app.session.active_index() == Some(host.idx)).then(|| canvas_input::armed(app)).flatten();
    if state.pick.is_some() && armed != state.pick {
        *state = DialogTools::default();
    }
}

/// Whether the pick samples a colour from the image, so the precise cursor (Caps Lock) shows a crosshair.
fn samples(pick: DialogPick) -> bool {
    matches!(
        pick,
        DialogPick::TonePicker(_)
            | DialogPick::WhiteBalance
            | DialogPick::Color
            | DialogPick::ParamDropper
            | DialogPick::FillForeground
            | DialogPick::ColorRange
    )
}

struct DialogTool<'a> {
    scope: &'a ToolScope<'a>,
    state: &'a mut DialogTools,
    pick: DialogPick,
    sample_pasteboard: bool,
}

impl DialogTool<'_> {
    /// Hands the Color Picker the colour the canvas shows at `pointer` when that is on the pasteboard. Returns whether
    /// it did.
    fn pick_pasteboard(&self, at: [f64; 2], pointer: &ToolPointer, cx: &ToolContext<'_>) -> bool {
        if !self.sample_pasteboard || !cx.rect.contains(pointer.pos) {
            return false;
        }
        let Some(space) = cx.space() else { return false };
        let drawn = || space.surround_color_at(self.scope.ctx(), pointer.pos);
        self.scope.with_app(|app| canvas_input::pick_pasteboard(app, at, space.pasteboard(), drawn))
    }
}

impl CanvasTool for DialogTool<'_> {
    fn takes(&self, button: PointerButton, _mods: Mods) -> bool {
        button == PointerButton::Primary || (button == PointerButton::Secondary && self.sample_pasteboard)
    }

    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        let at = doc_point(pointer, cx);
        let sampled_pasteboard = self.pick_pasteboard(at, pointer, cx);
        if pointer.button == PointerButton::Secondary {
            // The secondary press on the image is let through to the canvas menu only under the foreground or
            // background picker's Eyedropper, whose menu holds the sampling options (#19715). Under any other tool it
            // would open that tool's menu behind the modal picker; a dialog's picker (Fill) keeps it blocked.
            let eyedropper = self.scope.with_app(|app| app.ui.tool == Tool::Eyedropper && canvas_input::tool_color_picker(app));
            return if sampled_pasteboard || !eyedropper { ToolAction::Done } else { ToolAction::Ignored };
        }
        let (pick, mods) = (self.pick, pointer.mods);
        let state = &mut *self.state;
        // `(took the press, the press is the whole gesture)`
        let (took, click) = self.scope.with_app(|app| {
            let follows = canvas_input::follows_drag(app, pick);
            match pick {
                DialogPick::TonePicker(_) => (canvas_input::pick_tone(app, at), !follows),
                // One click, one Temperature and Tint edit (#18838).
                DialogPick::WhiteBalance => (crate::layer_picker::sample_at(app, at[0], at[1]), true),
                DialogPick::CurvesPoint => {
                    // A cancelled gesture can leave a preview point selected; never let the next
                    // press move that stale point if this sample is rejected.
                    canvas_input::release(app, pick);
                    (canvas_input::add_curve_point(app, at, mods.shift), !follows)
                }
                DialogPick::Color => (sampled_pasteboard || canvas_input::pick_color(app, at), !follows),
                DialogPick::ParamDropper => (canvas_input::pick_dropper(app, at, mods), !follows),
                // Stroke Path and Stroke Subpath pick on the release of a click: a drag that starts on the picture keeps
                // today's behaviour, so the press only claims the gesture, and only when no modifier is held.
                DialogPick::FillForeground if canvas_input::picks_on_release(app) => (mods.is_none(), false),
                // A drag after the press was not measured, so the press is the whole gesture.
                DialogPick::FillForeground if !mods.alt && crate::stroke_ui::pick_on_canvas(app, at) => (true, true),
                DialogPick::FillForeground => (canvas_input::pick_fill_foreground(app, at, mods), true),
                DialogPick::ColorRange => (canvas_input::pick_color_range(app, at, mods), !follows),
                // A drag after the locator's press does nothing (#9648).
                DialogPick::Locator => (canvas_input::locate(app, at), true),
                DialogPick::ShadowDrag => (canvas_input::drag_shadow(app, at, [0.0, 0.0]), false),
                DialogPick::GradientDrag => (canvas_input::drag_gradient(app, at, [0.0, 0.0]), false),
                DialogPick::SatinDrag => (canvas_input::drag_satin(app, true, [0.0, 0.0]), false),
                DialogPick::PatternOverlayDrag => (canvas_input::drag_pattern(app, true, [0.0, 0.0]), false),
                DialogPick::PatternPhase => {
                    state.phase = pattern_fill_ui::press(app, at);
                    (state.phase.is_some(), false)
                }
                // Every press is the box's while Match Font is open: the window is modal.
                DialogPick::MatchFontBox => (match_font_ui::press(app, at, match_font_ui::reach(cx, pointer.pos)), false),
            }
        });
        if !took {
            self.state.press = None;
            self.state.pick = None;
            return ToolAction::Ignored;
        }
        if click {
            self.scope.with_app(|app| canvas_input::release(app, pick));
            self.state.press = None;
            self.state.pick = None;
            return ToolAction::Done;
        }
        self.state.press = Some(at);
        self.state.pick = Some(pick);
        self.state.mods = mods;
        self.state.dragged = false;
        ToolAction::Claimed
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        let Some(start) = self.state.press else { return };
        self.state.dragged = true;
        let at = doc_point(pointer, cx);
        if self.pick_pasteboard(at, pointer, cx) {
            return;
        }
        let total = [at[0] - start[0], at[1] - start[1]];
        let (pick, mods) = (self.pick, self.state.mods);
        let state = &mut *self.state;
        self.scope.with_app(|app| match pick {
            DialogPick::ShadowDrag => {
                canvas_input::drag_shadow(app, start, total);
            }
            DialogPick::GradientDrag => {
                canvas_input::drag_gradient(app, start, total);
            }
            DialogPick::CurvesPoint => {
                canvas_input::drag_curve_point(app, total);
            }
            DialogPick::SatinDrag => {
                canvas_input::drag_satin(app, false, total);
            }
            DialogPick::MatchFontBox => match_font_ui::drag(app, at),
            DialogPick::PatternOverlayDrag => {
                canvas_input::drag_pattern(app, false, total);
            }
            DialogPick::PatternPhase => {
                // `false`: a pick change, an unlink or an outside phase change ended the gesture.
                if let Some(mut drag) = state.phase.take()
                    && pattern_fill_ui::drag(app, &mut drag, at)
                {
                    state.phase = Some(drag);
                }
            }
            // The pipettes keep sampling while the button is held.
            _ => canvas_input::resample(app, pick, at, mods),
        });
    }

    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        let at = doc_point(pointer, cx);
        let pick = self.pick;
        let press = self.state.press;
        // A click of Stroke Path's or Stroke Subpath's pick: the press never left its place, so it picks now.
        let click = (!self.state.dragged && self.state.pick == Some(pick)).then_some(press).flatten().filter(|_| pick == DialogPick::FillForeground);
        let mods = self.state.mods;
        let state = &mut *self.state;
        // The release's own position counts, so a drag ending past the last move still lands there.
        self.scope.with_app(|app| {
            if let Some(start) = click
                && canvas_input::picks_on_release(app)
            {
                canvas_input::pick_fill_foreground(app, start, mods);
            }
            if pick == DialogPick::SatinDrag
                && let Some(start) = press
            {
                canvas_input::drag_satin(app, false, [at[0] - start[0], at[1] - start[1]]);
            }
            if pick == DialogPick::PatternOverlayDrag
                && let Some(start) = press
            {
                canvas_input::drag_pattern(app, false, [at[0] - start[0], at[1] - start[1]]);
            }
            if let Some(drag) = state.phase.take() {
                pattern_fill_ui::release(app, drag, at);
            }
            if let (DialogPick::CurvesPoint, Some(start)) = (pick, press) {
                canvas_input::drag_curve_point(app, [at[0] - start[0], at[1] - start[1]]);
            }
            if pick == DialogPick::MatchFontBox {
                match_font_ui::release(app, at);
            }
            canvas_input::release(app, pick);
        });
        self.state.press = None;
        self.state.pick = None;
    }

    fn cancel(&mut self, _reason: CancelReason, _cx: &mut ToolContext<'_>) {
        if self.pick == DialogPick::MatchFontBox {
            self.scope.with_app(match_font_ui::cancel_drag);
        }
        if self.state.pick == Some(DialogPick::CurvesPoint) {
            self.scope.with_app(|app| canvas_input::release(app, DialogPick::CurvesPoint));
        }
        *self.state = DialogTools::default();
    }

    fn view_only(&self) -> bool {
        false
    }

    /// The drags that move content (a Pattern Fill's or Pattern Overlay's phase, a shadow's or Satin's offset, a
    /// gradient's offset) follow every move from the press, so a move of a pixel or two moves it, as production's dialog
    /// drags; none of them reads a click.
    fn takes_every_move(&self) -> bool {
        self.state.press.is_some()
            && matches!(
                self.pick,
                DialogPick::PatternPhase
                    | DialogPick::ShadowDrag
                    | DialogPick::SatinDrag
                    | DialogPick::GradientDrag
                    | DialogPick::CurvesPoint
                    | DialogPick::MatchFontBox
                    | DialogPick::PatternOverlayDrag
            )
    }

    /// Match Font's box and the veil around it.
    fn paint(&self, draw: &Draw<'_>, cx: &ToolContext<'_>) {
        if self.pick == DialogPick::MatchFontBox {
            self.scope.with_app(|app| match_font_ui::paint(app, draw, cx));
        }
    }

    fn cursor(&self, cx: &ToolContext<'_>) -> Cursor {
        if cx.precise() && samples(self.pick) {
            return Cursor::Painted(PaintedCursor::Crosshair);
        }
        if self.pick == DialogPick::MatchFontBox {
            let at = cx.pointer.as_ref().map(|pointer| (doc_point(pointer, cx), match_font_ui::reach(cx, pointer.pos)));
            return self.scope.with_app(|app| match_font_ui::cursor(app, at.map(|(at, _)| at), at.map_or(0.0, |(_, reach)| reach)));
        }
        self.scope.with_app(|app| canvas_input::cursor(app, self.pick))
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Freehand("a dialog's pick on the canvas has the dialog's own fields")
    }
}
