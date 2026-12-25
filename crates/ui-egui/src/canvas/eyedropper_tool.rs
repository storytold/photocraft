//! The Eyedropper tool and the Alt stand-in that samples with a painting tool: PhotoCraft's two
//! uses of the framework's `EyedropperTool`.
//!
//! As the Eyedropper tool, a press and each drag sample the foreground (Alt: the background), and a
//! Shift press places a colour sampler instead, or grabs the one it is on, and the drag moves it
//! (Shift+Alt on a sampler deletes it, #11748). As
//! the Alt stand-in, every sample goes to the foreground, because Alt is the key that called the
//! stand-in, and Shift+Alt adds a colour sampler at the clicked pixel instead (#11890), or deletes
//! the one under it with the Color Sampler tool's scissors cursor (#17570). As the
//! Triangle or Custom Shape stand-in, a sample also becomes the tool's solid Fill, and Shift+Alt
//! samples as Alt does (#13364, #15856). As the Eyedropper tool, a Ctrl press on a colour sampler
//! carries it as the Color Sampler tool does, and off one leaves the press, hover and cursor to the
//! Move stand-in (#11749).

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use craft::behavior::{CancelReason, Cursor, IconId, PaintedCursor, PointerButton};
use craft::color_ui::ui::{ColorSamplerPass, EyedropperOptions, EyedropperRing, EyedropperTool, SampleSize, SampleSource};
use craft::keymap::Mods;
use craft::theme::Srgba;
use craft::ui::canvas::{CanvasSpace, CanvasTool, ToolAction, ToolContext, ToolHost, ToolHostResponse, ToolPath, ToolPointer};
use craft::ui::primitives::Draw;
use craft::ui::runtime::windows::{ScreenshotSlot, WindowHost};
use serde_json::json;

use super::cursor_policy::shape_alt_sets_fill;
use super::document_display::CanvasHost;
use super::sampling;
use super::tools::{FamilyTool, ToolScope};
use crate::PhotocraftApp;

#[cfg(test)]
#[path = "../eyedropper_cmyk_tests.rs"]
mod cmyk_tests;

#[cfg(test)]
#[path = "../eyedropper_32bit_tests.rs"]
mod eyedropper_32bit_tests;

#[cfg(test)]
#[path = "other_precise_cursor_tests.rs"]
mod other_precise_cursor_tests;

#[cfg(test)]
#[path = "eyedropper_caps_lock_precise_tests.rs"]
mod eyedropper_caps_lock_precise_tests;

#[cfg(test)]
#[path = "eyedropper_drag_autoscroll_tests.rs"]
mod eyedropper_drag_autoscroll_tests;

#[cfg(test)]
#[path = "eyedropper_ring_drawn_tests.rs"]
mod ring_drawn_tests;

#[cfg(test)]
#[path = "eyedropper_ring_no_sample_tests.rs"]
mod ring_no_sample_tests;

#[cfg(test)]
#[path = "eyedropper_ring_look_tests.rs"]
mod ring_look_tests;

#[cfg(test)]
#[path = "eyedropper_ring_previous_colour_tests.rs"]
mod ring_previous_colour_tests;

#[cfg(test)]
#[path = "eyedropper_ring_clip_tests.rs"]
mod ring_clip_tests;

#[cfg(test)]
#[path = "../eyedropper_ctrl_sampler_tests.rs"]
mod eyedropper_ctrl_sampler_tests;

/// The centre of the Color Sampler tool's icon in its 24-unit icon box. The icon is a crosshair in every icon set,
/// so the point it samples is its centre, not a pipette's tip (#22807). The reference application's Shift cursor is
/// another image, a pipette with a small target, whose hotspot is the pipette's tip at 5,18 of that image. Ours is
/// different on purpose: each cursor's hotspot is the point its own picture aims with (#14734).
const SAMPLER_HOTSPOT: [f32; 2] = [12.0, 12.0];

/// The most one grab of the window's frame may hold, for the Eyedropper's samples outside the image area.
const FRAME_BYTES: usize = 256 * 1024 * 1024;

/// The gesture's flags, kept in `CanvasTools::eyedropper`.
#[derive(Debug, Default)]
pub(crate) struct EyedropperState {
    /// The running press added (or, with the Eyedropper, deleted) a colour sampler, so its drags
    /// sample nothing.
    sampler_added: bool,
    /// The running press on (or placing) a colour sampler, which the Color Sampler tool's pass carries.
    carry: Option<Carry>,
    /// The sampling ring the held button shows, with the canvas it shows on. The tool is built anew each pass, so
    /// the next pass's tool takes it back and a pass with no pointer input still paints it (#17931).
    ring: Option<(egui::Id, EyedropperRing)>,
    /// The swatches as they were before the running sampling press, with the canvas of the press: the one it picks is the
    /// ring's lower half until the button is up, while the picks change the swatch (#27098).
    previous: Option<(egui::Id, Previous)>,
    /// The window's frame grab on its way, while a drag runs outside the image area (#11755).
    frame_slot: Option<ScreenshotSlot>,
    /// The window's last grabbed frame, which a drag outside the image area samples.
    pub(crate) frame: Option<Arc<egui::ColorImage>>,
}

impl EyedropperState {
    /// Drops the gesture's frame grab.
    fn end_frame(&mut self) {
        self.frame_slot = None;
        self.frame = None;
    }

    /// Forgets a ring whose canvas runs no gesture: its press ended without reaching the tool. Every canvas pass calls
    /// it first, whatever tool is selected, so the ring is gone before another tool's gesture (a pan, say) can begin
    /// on that canvas and be taken for the press the ring outlived.
    pub(crate) fn forget_ended(&mut self, ctx: &egui::Context) {
        self.ring = self.ring.filter(|(canvas, _)| ToolHost::in_gesture(ctx, *canvas));
    }

    /// The canvas on which a held press samples the foreground or background colour, `None` between presses and while
    /// the press moves a colour sampler. A press that ended without reaching the tool leaves its ring behind.
    pub(crate) fn sampling_on(&self, ctx: &egui::Context) -> Option<egui::Id> {
        self.ring.map(|(canvas, _)| canvas).filter(|canvas| ToolHost::in_gesture(ctx, *canvas))
    }

    /// Whether a Shift drag of a colour sampler is running (for the Info panel's hint, #17728).
    pub(crate) fn dragging_sampler(&self) -> bool {
        self.carry.is_some_and(|carry| carry.shift)
    }

    /// Whether a Ctrl press is carrying a colour sampler (for the Info panel's hint, #11749).
    pub(crate) fn carrying_sampler(&self) -> bool {
        self.carry.is_some_and(|carry| !carry.shift)
    }
}

/// A press that carries a colour sampler: the document's points change once, at the release, so the gesture is one
/// history step (#14734).
#[derive(Debug, Clone, Copy)]
struct Carry {
    /// A Shift press (#11748), which also places a new sampler off the others; else a Ctrl press on one (#11749).
    shift: bool,
    /// The press landed on an existing sampler. A click on one leaves it on its pixel.
    grabbed: bool,
    /// Where the press was on screen, until the pointer leaves it: a release with this still set is a click.
    from: Option<egui::Pos2>,
    /// The last point inside the document, in document units: where a Shift drag that left the document ends.
    inside: [f64; 2],
    /// The document's revision at the press. The gesture itself edits nothing before its release, so once it differs
    /// another command ran and the carried index may name another sampler: the gesture lets go.
    revision: u64,
}

/// The Eyedropper over PhotoCraft's sampling, options and colours. A pick applies only in the
/// `press` or `drag` call that took it, so a second pass in a frame, which gets no new pointer
/// input, picks nothing again.
pub(crate) struct PcEyedropper<'a> {
    scope: &'a ToolScope<'a>,
    state: &'a mut EyedropperState,
    inner: EyedropperTool<'a>,
    native: std::rc::Rc<std::cell::Cell<Option<[f32; 4]>>>,
    /// Runs as the Alt stand-in of a painting tool.
    stand_in: bool,
    /// Runs as a shape tool's Alt stand-in: a pick also sets the tool's Fill.
    shape_fill: bool,
    /// The named Eyedropper uses a target under the canvas's precise cursor; the Alt stand-in does so only where the
    /// Precise preference asks for it, and keeps the crosshair Caps Lock gives under Standard (#28263).
    precise_target: bool,
    /// Other Cursors is Precise. The canvas's precise cursor is this preference inverted by Caps Lock, but the named
    /// Eyedropper keeps its target under Precise with Caps Lock on (#28262).
    precise_preference: bool,
    /// The canvas the tool runs on, which keeps the sampling ring.
    canvas: egui::Id,
    /// Where the pointer is on the canvas, when the sample being taken may read the pasteboard's colour there off the
    /// image ([`Self::arm_pasteboard`]).
    on_pasteboard: Rc<Cell<Option<(CanvasSpace, egui::Pos2)>>>,
    /// The window's colour under the pointer, which the sample being taken returns ([`Self::sample_window`]).
    window_color: Rc<Cell<Option<Srgba>>>,
    /// The Color Sampler tool over the document's points, which a Ctrl press on one carries (#11749). The Eyedropper
    /// tool's only; `None` with no document.
    samplers: Option<ColorSamplerPass<'a>>,
}

/// The Eyedropper tool, for `Tool::Eyedropper`, with the Color Sampler tool's pass over the document's points
/// (`analysis::canvas::sampler_pass`), which its Ctrl press on a point drives.
pub(crate) fn tool<'a>(scope: &'a ToolScope<'a>, state: &'a mut EyedropperState, host: CanvasHost, samplers: Option<ColorSamplerPass<'a>>) -> FamilyTool<'a> {
    Box::new(PcEyedropper { samplers, ..PcEyedropper::new(scope, state, host, false) })
}

/// The Alt stand-in of the tools where `cursor_policy::alt_eyedropper` holds, registered as
/// `stand_in(StandInKey::Alt, ..)`.
pub(crate) fn stand_in_tool<'a>(scope: &'a ToolScope<'a>, state: &'a mut EyedropperState, host: CanvasHost) -> FamilyTool<'a> {
    Box::new(PcEyedropper::new(scope, state, host, true))
}

/// Nothing to drain: `press`, `release` and `cancel` clear the gesture's flags themselves. Kept for
/// the family shape of `CanvasTools`.
pub(crate) fn drain(_app: &mut PhotocraftApp, _state: &mut EyedropperState, _response: &ToolHostResponse) {}

/// The swatches from before a sampling press.
#[derive(Debug, Clone, Copy)]
struct Previous {
    foreground: Srgba,
    background: Srgba,
    /// Whether the newest sample replaces the background.
    on_background: bool,
}

impl Previous {
    /// The colour the newest sample replaces, for the lower half of the ring.
    fn shown(self) -> Srgba {
        if self.on_background { self.background } else { self.foreground }
    }
}

impl<'a> PcEyedropper<'a> {
    fn new(scope: &'a ToolScope<'a>, state: &'a mut EyedropperState, host: CanvasHost, stand_in: bool) -> Self {
        let (options, foreground, shape_fill, precise_preference) = scope.with_app(|app| {
            let [r, g, b, _] = app.session.tools.foreground;
            let precise = app.session.prefs().cursors.other == photocraft_engine::prefs::OtherCursor::Precise;
            (app.ui.tool_options.eyedropper, Srgba::rgb(r, g, b), shape_alt_sets_fill(app.ui.tool), precise)
        });
        // The document window's scroll bars show in Standard Screen Mode (`document_display`); they lie outside the
        // image area, so a drag over them scrolls.
        let bars = scope.with_app(|app| app.ui.view.shows_scrollbars());
        // The sampling ring is the colour preview while held, separate from the pointer: the Other Cursors preference
        // changes only the pointer (#22062).
        let native = std::rc::Rc::new(std::cell::Cell::new(None));
        let sampled_native = native.clone();
        let on_pasteboard = Rc::new(Cell::new(None::<(CanvasSpace, egui::Pos2)>));
        let pasteboard = Rc::clone(&on_pasteboard);
        let window_color = Rc::new(Cell::new(None));
        let window = Rc::clone(&window_color);
        let sample = move |at: [f64; 2], size: SampleSize, source: SampleSource| {
            // Off the image outside the image area, the window as drawn (#11755), so the ring shows it too. `at` is
            // the point after the drag's auto-scroll step, which decides whether the pointer is off the image.
            if let Some(c) = window.take()
                && scope.with_app(|app| measures_window(app, at, source))
            {
                sampled_native.set(None);
                return Some(c);
            }
            scope
                .with_app(|app| {
                    // Off the image, the Eyedropper takes the pasteboard as drawn, whatever the Sample mode (#11755).
                    // A pick from a targeted layer mask is not measured there and keeps picking nothing; nor is a
                    // drag off an inactive document's image (#17719), which reads that document only.
                    if let Some((space, pos)) = pasteboard.get()
                        && !sampling::has_inactive_source(app)
                        && sampling::off_image(app, at)
                        && !sampling::samples_mask(app, source)
                    {
                        sampled_native.set(None);
                        let drawn = space.surround_color_at(scope.ctx(), pos).map(|c| [c.r(), c.g(), c.b()].map(|v| f32::from(v) / 255.0));
                        return Some(drawn.unwrap_or_else(|| sampling::pasteboard_rgb(app)));
                    }
                    let picked = sampling::eyedropper_pick(app, at, size, source);
                    sampled_native.set(picked.and_then(|(_, inks)| inks));
                    picked.map(|(rgb, _)| rgb)
                })
                .map(|c| Srgba::rgb(c[0], c[1], c[2]))
        };
        // Only this canvas's running gesture keeps the ring and its previous colour: one that ended without reaching
        // the tool leaves none, and the ring is forgotten here so that a later gesture of the canvas (a Space drag of
        // the Hand) cannot take it up again.
        state.forget_ended(scope.ctx());
        let canvas = host.canvas_id();
        let held = ToolHost::in_gesture(scope.ctx(), canvas);
        let ring = state.ring.filter(|(on, _)| held && *on == canvas).map(|(_, ring)| ring);
        let previous = state.previous.filter(|(on, _)| held && *on == canvas).map_or(foreground, |(_, previous)| previous.shown());
        PcEyedropper {
            scope,
            state,
            inner: EyedropperTool::new(options, sample).foreground(previous).held(ring).scroll_bars(bars),
            native,
            stand_in,
            shape_fill: stand_in && shape_fill,
            precise_target: !stand_in,
            precise_preference,
            canvas,
            on_pasteboard,
            window_color,
            samplers: None,
        }
    }

    /// Whether a press with `mods` is the Eyedropper tool's Ctrl press, which carries a colour sampler it lands on
    /// (#11749). Ctrl with Alt or Shift is not measured and stays the Move stand-in's.
    fn sampler_press(&self, mods: Mods) -> bool {
        !self.stand_in && mods == Mods::CMD
    }

    /// The colour sampler under the pointer of `cx`, within the Color Sampler tool's reach.
    fn sampler_under(&self, cx: &ToolContext<'_>) -> Option<usize> {
        let pointer = cx.pointer.as_ref()?;
        self.samplers.as_ref()?.hit(cx, pointer.pos)
    }

    /// Whether `pos` is on a colour sampler, within the Color Sampler tool's reach.
    fn sampler_at(&self, cx: &ToolContext<'_>, pos: egui::Pos2) -> bool {
        self.samplers.as_ref().is_some_and(|s| s.hit(cx, pos).is_some())
    }

    /// Where a sample at `pointer` off the image reads, for the Eyedropper tool itself without Alt (#11755): inside
    /// the image area the pasteboard's colour as drawn under the pointer, a dot of its pattern, the page's shadow or its
    /// border line included (#27102; armed here for the sample function), outside it (the scroll bars, the
    /// rulers, another panel) the window as drawn, which the caller samples: returns whether it may. Alt's background
    /// pick and the painting tools' Alt stand-in outside the image are not measured, so they keep picking nothing there.
    fn arm_pasteboard(&self, pointer: &ToolPointer, cx: &ToolContext<'_>) -> bool {
        let eyedropper = !self.stand_in && !pointer.mods.alt;
        let inside = self.inner.image_area(cx).is_some_and(|area| area.contains(pointer.pos));
        self.on_pasteboard.set(cx.space().filter(|_| eyedropper && inside).map(|space| (space, pointer.pos)));
        eyedropper && !inside
    }

    /// The colour the window shows at `pointer` while it is off the image and outside the image area (#11755), through
    /// the view as it is now ([`measures_window`]).
    fn sample_window(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> Option<Srgba> {
        let at = cx.space()?.view.to_doc(pointer.pos);
        if !self.scope.with_app(|app| measures_window(app, [at.x, at.y], app.ui.tool_options.eyedropper.source)) {
            return None;
        }
        self.window_pixel(pointer, cx)
    }

    /// The colour the window shows at `pointer`: the last grabbed frame's pixel there. Each call asks for a newer
    /// frame, which arrives in a later pass, so the first call of a gesture finds none, and the sample follows the
    /// window as it changes.
    fn window_pixel(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> Option<Srgba> {
        let windows = WindowHost::of(self.scope.ctx());
        let viewport = windows.current();
        let facts = windows.screenshot_facts(viewport)?;
        match self.state.frame_slot.as_ref().and_then(ScreenshotSlot::take) {
            Some(Ok(frame)) => {
                self.state.frame = Some(frame);
                self.state.frame_slot = None;
            }
            Some(Err(_)) => self.state.frame_slot = None,
            None => {}
        }
        if self.state.frame_slot.is_none() {
            self.state.frame_slot = Some(windows.screenshot(viewport, FRAME_BYTES));
        }
        cx.request_repaint();
        frame_pixel(self.state.frame.as_deref()?, facts.pixels_per_point, pointer.pos)
    }

    /// Keeps the ring the inner tool holds after a pointer call, for the next pass's tool.
    fn keep_ring(&mut self) {
        self.state.ring = self.inner.ring().map(|ring| (self.canvas, ring));
    }

    /// Keeps the colours from before a sampling press with `mods` for the lower half of the ring (#27098).
    fn keep_previous(&mut self, mods: Mods) {
        let (foreground, background) = self.scope.with_app(|app| (app.session.tools.foreground, app.session.tools.background));
        let rgb = |[r, g, b, _]: [f32; 4]| Srgba::rgb(r, g, b);
        self.state.previous = Some((self.canvas, Previous { foreground: rgb(foreground), background: rgb(background), on_background: false }));
        self.show_previous(mods);
    }

    /// Shows the kept colour of the swatch a sample with `mods` replaces: the foreground, or the background for the
    /// Eyedropper tool with Alt. Each sample picks its own swatch, so Alt can change it during a drag.
    fn show_previous(&mut self, mods: Mods) {
        let Some((_, previous)) = self.state.previous.as_mut() else { return };
        previous.on_background = !self.stand_in && mods.alt;
        let shown = previous.shown();
        // The tool was built before the pointer call told which swatch it replaces.
        let unset = EyedropperTool::new(EyedropperOptions::default(), |_, _, _| None);
        self.inner = std::mem::replace(&mut self.inner, unset).foreground(shown);
    }

    /// Writes the newest pick to its swatch; as a shape tool's stand-in, also makes the tool's Fill
    /// solid, so it follows the foreground (`vector_ui::shapes::tool_paint`).
    fn apply(&mut self) {
        let Some(pick) = self.inner.take() else { return };
        let inks = self.native.get();
        self.set_color(pick.color, !self.stand_in && pick.background, inks);
    }

    /// Writes `c` to the background or the foreground swatch, with the document's own ink values when it has them.
    fn set_color(&mut self, c: Srgba, background: bool, inks: Option<[f32; 4]>) {
        let key = if background { "background" } else { "foreground" };
        let shape_fill = self.shape_fill;
        self.scope.with_app(|app| {
            let mut params = json!({ key: [c.r, c.g, c.b, 1.0] });
            if let Some(inks) = inks {
                params[format!("{key}Cmyk")] = json!(inks);
            }
            if app.run("tools.setColors", params).is_ok() && shape_fill {
                app.ui.tool_options.shape_fill = true;
                app.ui.tool_options.shape_fill_gradient = None;
                // The tool keeps its own Fill colour (#6695): the pick is that colour too.
                app.ui.tool_options.shape_fill_color = [c.r, c.g, c.b, 1.0];
                app.ui.tool_options.shape_fill_cmyk = inks;
            }
        });
    }

    /// The painting tools' Shift+Alt stand-in adds a colour sampler.
    fn shift_adds_samplers(&self) -> bool {
        self.stand_in && !self.shape_fill
    }

    /// The Eyedropper tool's Shift press places or deletes a colour sampler (#11748).
    fn shift_edits_samplers(&self) -> bool {
        !self.stand_in
    }

    /// Hands a press to the Color Sampler tool's pass, which carries the sampler it lands on or places one.
    fn carry_press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>, shift: bool) -> ToolAction {
        let Some(samplers) = self.samplers.as_mut() else { return ToolAction::Ignored };
        let hit = samplers.hit(cx, pointer.pos);
        let action = samplers.press(pointer, cx);
        // The drags of a press on a sampler sample nothing, also once the carry is dropped.
        self.state.sampler_added |= action == ToolAction::Claimed;
        // A press just off the document can grab a sampler at its edge: the last point inside is then the sampler's own.
        let own = hit.and_then(|index| self.scope.with_app(|app| app.session.active()?.color_samplers.get(index).copied()));
        let at = own.or_else(|| cx.space().map(|space| space.view.to_doc(pointer.pos)).map(|p| [p.x, p.y]));
        let revision = self.scope.with_app(|app| app.session.active().map(|d| d.revision));
        self.state.carry = at.zip(revision).filter(|_| action == ToolAction::Claimed).map(|(at, revision)| Carry {
            shift,
            grabbed: hit.is_some(),
            from: Some(pointer.pos),
            inside: at,
            revision,
        });
        action
    }

    /// Whether no command has edited the document since the press of `carry`.
    fn carry_holds(&self, carry: Carry) -> bool {
        self.scope.with_app(|app| app.session.active().is_some_and(|d| d.revision == carry.revision))
    }

    /// The document point under the pointer, when it is on the active document.
    fn on_document(&self, pointer: &ToolPointer, cx: &ToolContext<'_>) -> Option<[f64; 2]> {
        let p = cx.space()?.view.to_doc(pointer.pos);
        let size = self.scope.with_app(|app| app.session.active().map(|d| d.doc.size))?;
        let inside = (0.0..f64::from(size.width)).contains(&p.x) && (0.0..f64::from(size.height)).contains(&p.y);
        inside.then_some([p.x, p.y])
    }

    /// Moves the carried sampler with the pointer. A Shift drag off the document leaves it on its last pixel inside.
    fn carry_drag(&mut self, mut carry: Carry, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        if !self.carry_holds(carry) {
            self.drop_carry(CancelReason::Unchanged, cx);
            return;
        }
        if carry.from == Some(pointer.pos) {
            return;
        }
        carry.from = None;
        let inside = self.on_document(pointer, cx);
        carry.inside = inside.unwrap_or(carry.inside);
        self.state.carry = Some(carry);
        if (inside.is_some() || !carry.shift)
            && let Some(samplers) = self.samplers.as_mut()
        {
            samplers.drag(pointer, cx);
        }
    }

    /// Places the carried sampler where the button was released: the gesture's one edit.
    fn carry_release(&mut self, carry: Carry, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        // A click on a sampler moves nothing: the Color Sampler tool's pass would move the point to a pixel next to it.
        if (carry.grabbed && carry.from.is_some()) || !self.carry_holds(carry) {
            self.drop_carry(CancelReason::Unchanged, cx);
            return;
        }
        let mut pointer = *pointer;
        if carry.shift
            && self.on_document(&pointer, cx).is_none()
            && let Some(space) = cx.space()
        {
            // The middle of the pixel, so the screen round trip cannot land in the one beside it.
            pointer.pos = space.view.to_screen(craft::behavior::kurbo::Point::new(carry.inside[0].floor() + 0.5, carry.inside[1].floor() + 0.5));
        }
        self.state.carry = None;
        if let Some(samplers) = self.samplers.as_mut() {
            samplers.release(&pointer, cx);
        }
    }

    /// Ends a carry without an edit.
    fn drop_carry(&mut self, reason: CancelReason, cx: &mut ToolContext<'_>) {
        if self.state.carry.take().is_some()
            && let Some(samplers) = self.samplers.as_mut()
        {
            samplers.cancel(reason, cx);
        }
    }

    /// Shift+Alt: adds a colour sampler at the clicked pixel, as the Color Sampler tool places one;
    /// on an existing sampler it deletes that one, as the Color Sampler tool's Alt+click does
    /// (#17570). Returns whether the press did either, so it samples and paints nothing.
    fn add_sampler(&mut self, pointer: &ToolPointer, cx: &ToolContext<'_>) -> bool {
        let Some(space) = cx.space() else { return false };
        let p = space.view.to_doc(pointer.pos);
        let (x, y) = (p.x, p.y);
        self.scope.with_app(|app| {
            if let Some(index) = crate::analysis::sampler_at(app, [x, y]) {
                if let Err(e) = app.run("view.colorSamplers.delete", json!({"index": index})) {
                    app.ui.status = e;
                    app.ui.status_error = true;
                }
                return true;
            }
            let size = app.session.active().map(|d| d.doc.size);
            let inside = size.is_some_and(|s| (0.0..f64::from(s.width)).contains(&x) && (0.0..f64::from(s.height)).contains(&y));
            // The Color Sampler tool places no point off the canvas and says nothing.
            if inside {
                match app.run("view.colorSamplers.add", json!({"x": x, "y": y})) {
                    // As the Color Sampler tool's click: a new point with no marker or Info row
                    // would look like nothing happened (#24864).
                    Ok(_) => app.ui.analysis.hide_color_samplers = false,
                    Err(e) => {
                        // Only the limit is a plain report; any other refusal (a failed Pen draft left in
                        // another document) stays an error, also when the document is full.
                        let limit = e == photocraft_engine::sampler_cmds::limit_message();
                        app.ui.status = e;
                        app.ui.status_error = !limit;
                    }
                }
            }
            true
        })
    }
}

/// Whether a sample at document point `at` outside the image area takes the window's colour (#11755): off the image
/// only, and not for a pick from a targeted layer mask nor a drag off an inactive document's image (#17719), which
/// both keep picking nothing, as the sample function does inside the image area.
fn measures_window(app: &PhotocraftApp, at: [f64; 2], source: SampleSource) -> bool {
    sampling::off_image(app, at) && !sampling::has_inactive_source(app) && !sampling::samples_mask(app, source)
}

/// The colour of `frame` (the window's pixels at `pixels_per_point`) under the window point `at`.
fn frame_pixel(frame: &egui::ColorImage, pixels_per_point: f32, at: egui::Pos2) -> Option<Srgba> {
    let [w, h] = frame.size;
    let (x, y) = (at.x * pixels_per_point, at.y * pixels_per_point);
    if !(x >= 0.0 && y >= 0.0 && x < w as f32 && y < h as f32) {
        return None;
    }
    let c = frame.pixels.get(y as usize * w + x as usize)?;
    Some(Srgba::rgb(f32::from(c.r()) / 255.0, f32::from(c.g()) / 255.0, f32::from(c.b()) / 255.0))
}

/// Whether the pointer is on a colour sampler, by the Color Sampler tool's hit test.
fn over_sampler(scope: &ToolScope<'_>, cx: &ToolContext<'_>) -> bool {
    let (Some(space), Some(pointer)) = (cx.space(), cx.pointer.as_ref()) else { return false };
    let p = space.view.to_doc(pointer.pos);
    scope.with_app(|app| crate::analysis::sampler_at(app, [p.x, p.y]).is_some())
}

impl CanvasTool for PcEyedropper<'_> {
    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        self.state.sampler_added = false;
        self.state.ring = None;
        self.state.previous = None;
        self.state.end_frame();
        self.state.carry = None;
        // Ctrl on a colour sampler carries it; off one the Move stand-in takes the press (#11749).
        if self.sampler_press(pointer.mods) {
            return if self.sampler_at(cx, pointer.pos) { self.carry_press(pointer, cx, false) } else { ToolAction::Ignored };
        }
        // Shift places a colour sampler or grabs the one it is on, and Shift+Alt deletes that one (#11748). Off the
        // document it does nothing. None of them samples, nor do the drags that follow.
        if self.shift_edits_samplers() && pointer.mods.shift {
            self.state.sampler_added = true;
            if self.sampler_at(cx, pointer.pos) || self.on_document(pointer, cx).is_some() {
                let _ = self.carry_press(pointer, cx, true);
            }
            return ToolAction::Claimed;
        }
        if self.shift_adds_samplers() && pointer.mods.shift && self.add_sampler(pointer, cx) {
            self.state.sampler_added = true;
            return ToolAction::Claimed;
        }
        self.keep_previous(pointer.mods);
        let _ = self.arm_pasteboard(pointer, cx);
        let action = self.inner.press(pointer, cx);
        self.keep_ring();
        self.apply();
        action
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        if let Some(carry) = self.state.carry {
            self.carry_drag(carry, pointer, cx);
            return;
        }
        // The moves of a press that added a sampler sample nothing, Shift held or not; Shift
        // pressed in the middle of a sampling drag keeps the Eyedropper sampling. While Shift+Alt
        // stay held, the painting tools' stand-in samples nothing either.
        if self.state.sampler_added || (self.shift_adds_samplers() && pointer.mods.shift) {
            return;
        }
        let window = self.arm_pasteboard(pointer, cx);
        self.native.set(None);
        // The sample function decides whether it is taken: the drag scrolls a step first, which can move the pointer
        // off the image.
        let shown = if window { self.window_pixel(pointer, cx) } else { None };
        self.window_color.set(shown);
        self.show_previous(pointer.mods);
        self.inner.drag(pointer, cx);
        self.window_color.set(None);
        self.keep_ring();
        self.apply();
    }

    /// A release past the edge of the image area scrolls a last step and samples there; off the image outside the
    /// image area the window's colour at the release point wins (#11755).
    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        if let Some(carry) = self.state.carry {
            self.state.sampler_added = false;
            self.carry_release(carry, pointer, cx);
            return;
        }
        if !std::mem::take(&mut self.state.sampler_added) {
            let window = self.arm_pasteboard(pointer, cx);
            self.native.set(None);
            self.inner.release(pointer, cx);
            self.apply();
            if window && let Some(c) = self.sample_window(pointer, cx) {
                self.set_color(c, false, None);
            }
        }
        self.keep_ring();
        self.state.previous = None;
        self.state.end_frame();
    }

    fn cancel(&mut self, reason: CancelReason, cx: &mut ToolContext<'_>) {
        // The document keeps its samplers as they were before the press.
        self.drop_carry(reason, cx);
        self.state.end_frame();
        self.state.sampler_added = false;
        self.state.previous = None;
        self.inner.cancel(reason, cx);
        self.keep_ring();
    }

    fn paint(&self, draw: &Draw<'_>, cx: &ToolContext<'_>) {
        self.inner.paint(draw, cx);
    }

    fn cursor(&self, cx: &ToolContext<'_>) -> Cursor {
        // Carrying a colour sampler, or Ctrl over one: the Color Sampler tool's arrow with the target (#11749).
        if let Some(samplers) = &self.samplers
            && (self.state.carrying_sampler() || (self.sampler_press(cx.mods) && self.sampler_under(cx).is_some()))
        {
            return samplers.cursor(cx);
        }
        if self.precise_target && (cx.precise() || self.precise_preference) {
            return super::cursor_policy::sample_target();
        }
        // With Shift held a click places a colour sampler, so the cursor is the Color Sampler
        // tool's eyedropper with the target (#11748).
        if self.shift_edits_samplers() && (cx.mods.shift || self.state.dragging_sampler()) && !cx.precise() {
            return PaintedCursor::tool(IconId::new("sampler"), egui::Vec2::from(SAMPLER_HOTSPOT), None).into();
        }
        // Shift+Alt over a sampler: a click deletes it, so the Color Sampler tool's scissors (#17570).
        if self.shift_adds_samplers() && cx.mods.shift && cx.mods.alt && over_sampler(self.scope, cx) {
            return super::cursor_policy::sampler_delete();
        }
        // The Alt stand-in shows the Eyedropper tool's Precise target (#28263). Caps Lock with it is not measured, so
        // it still swaps: the pipette under Precise, the crosshair under Standard.
        if self.stand_in && self.precise_preference && cx.precise() {
            return super::cursor_policy::sample_target();
        }
        self.inner.cursor(cx)
    }

    fn takes(&self, button: PointerButton, mods: Mods) -> bool {
        // ⌘ is the Move stand-in's, here as with the painting tools, but for the Eyedropper tool's plain ⌘ press,
        // which carries a colour sampler it lands on and hands any other to the stand-in (`Ignored`, #11749).
        button == PointerButton::Primary && (self.stand_in || !mods.cmd || self.sampler_press(mods))
    }

    /// Off a colour sampler a ⌘ press is the Move stand-in's, so hover and cursor are too (#11749).
    fn lends(&self, cx: &ToolContext<'_>) -> bool {
        self.sampler_press(cx.mods) && self.sampler_under(cx).is_none()
    }

    fn autoscrolls(&self) -> bool {
        !self.state.carrying_sampler() && self.inner.autoscrolls()
    }

    /// Each pointer move is a drag call: past the edge of the image area each one scrolls a step (#17713).
    fn takes_every_move(&self) -> bool {
        self.inner.takes_every_move()
    }

    fn command_form(&self) -> ToolPath {
        self.inner.command_form()
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "../brush_shift_alt_sampler_tests.rs"]
mod brush_shift_alt_sampler_tests;

#[cfg(test)]
#[path = "brush_alt_precise_cursor_tests.rs"]
mod brush_alt_precise_cursor_tests;

#[cfg(test)]
#[path = "../eyedropper_outside_document_tests.rs"]
mod eyedropper_outside_document_tests;

#[cfg(test)]
#[path = "../pasteboard_sample_as_drawn_tests.rs"]
mod pasteboard_sample_as_drawn_tests;

#[cfg(test)]
#[path = "../brush_shift_alt_delete_sampler_tests.rs"]
mod brush_shift_alt_delete_sampler_tests;
