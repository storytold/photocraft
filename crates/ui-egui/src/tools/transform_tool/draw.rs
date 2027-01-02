//! The Free Transform canvas body: the moving pixels through the session's map, the layers over
//! them, the transformed path outline, and the box or warp controls on top. Show order is paint
//! order, so [`show_in_canvas`] shows the preview first and the controls last.

use craft::behavior::EditEvents;
use craft::behavior::geometry::SnapLine;
use craft::behavior::geometry::quad::{BoxPart, TransformMode};
use craft::behavior::kurbo::{CubicBez, ParamCurve, Point, Rect};
use craft::behavior::overlay::Side;
use craft::draw::ui::pen::{AnchorsShown, BezierOverlay, BezierTool, EditPath, EditSubpath, Knot, PathSelection};
use craft::draw::ui::transform::{
    ApplyBy, BoundsReach, ControlZones, Interpolation, TransformChoice, TransformEdit, TransformMenuWords, TransformOverlay, TransformPhase, TransformRequest,
};
use craft::imaging::ui::PreviewQuality;
use craft::imaging::ui::selection::PointMap;
use craft::imaging::ui::transform_preview::{
    PreviewDisplay, PreviewMap, PreviewTextures, StylePlan, StyledFrame, StyledPreview, StyledSource, TransformPreview,
};
use craft::imaging::ui::warp::{CylinderValues, CylinderWarp, WarpBend, WarpEdit, WarpGrid, WarpGuides, WarpGuidesShow, WarpMesh};
use craft::ui::canvas::{RasterDisplay, canvas_space};
use craft::ui::contract::{Bind, Entry, Props as _, Show as _};
use craft::ui::menu::Menu;
use craft::ui::primitives::PaintSlot;
use craft::ui::runtime::env::{Env, Word, WordRows, WordsOverride, with_env};
use craft::ui::style::DataColor;
use photocraft_doc::{DocId, LayerContent, LayerId};
use photocraft_geom::warp::{Warp, WarpStyle};

use super::in_place::InPlaceSource;
use super::options_bar::shows_smart_object_bar;
use super::preview::StackSource;
use super::{ClipSource, OpenPreview, begin, cancel, commit, warp};
use crate::PhotocraftApp;
use crate::canvas::MeasuredBands;
use crate::state::{FreeTransform, SessionWarp, WarpGuideOptions, WarpGuideShow};
use crate::transform_fx::LayerStyleSource;

/// The host key of the transformed path outline in its `EditPath`.
const OUTLINE_KEY: u64 = 1;
/// Points sampled along a curved or bent segment of the path outline.
const OUTLINE_STEPS: usize = 24;

/// What one pass of the controls reported, to apply once the session is no longer borrowed.
#[derive(Default)]
pub(super) struct Shown {
    edits: Vec<TransformEdit<SessionWarp>>,
    /// The box's snap lines, for the session's canvas tool to hand to the host.
    snapped: Vec<SnapLine>,
    /// The part of the box the open press holds.
    held: Option<BoxPart>,
    /// The part of the Content-Aware Scale box under the pointer or its press ([`FreeTransform::pointed`]).
    pointed: Option<BoxPart>,
    apply: Option<ApplyBy>,
    far_press: Option<Point>,
    /// The click outside the box that `apply` reports landed within the box's zone ([`near_click`]).
    near_click: bool,
    discard: bool,
    /// The warp grid's events and whether it placed a split this pass.
    mesh: Option<(EditEvents<WarpMesh>, bool)>,
    picked: Option<usize>,
    cylinder: Option<EditEvents<CylinderValues>>,
    /// A preset style's bend handle's events.
    bend: Option<EditEvents<f64>>,
    /// A warp control has the pointer button down on it.
    busy: bool,
    /// The preview's shapes, for the canvas's picture slot after the document ([`SessionShown::picture`]).
    picture: Vec<egui::Shape>,
    /// The command picked in Warp's right-click menu ([`warp_menu`]), run once the pass's edits are applied.
    menu_command: Option<&'static str>,
}

/// Shows the open Free Transform in the canvas body at `rect`, and applies what its controls
/// report: the preview (moving pixels, covering layers, path outline), then the box or warp
/// controls. The canvas calls it with its controls, before it prepares the document's picture, so
/// the preview's moving pixels come back in [`SessionShown::picture`] for the canvas to add to its
/// picture slot after the document: added here, the document (which hides the moving layer) would
/// paint over them (#15546).
///
/// Every control reads the frame's input once for its own pass, so a second pass of a frame
/// reports no edit again and this applies only what the pass it ran in reported.
///
/// Returns whether the session's box was shown in this pass, even if an edit then ended the session (the Move tool's
/// transform controls share its id and must not open a second box in the same pass), and the box's snap lines, which
/// the session's canvas tool hands to the host in this frame's pass ([`super::canvas_tool`]).
pub fn show_in_canvas(app: &mut PhotocraftApp, ui: &mut egui::Ui, rect: egui::Rect, now: f64, doc: DocId) -> SessionShown {
    if let Some(pv) = app.transform_preview.as_mut() {
        pv.warp_grid.sync(app.ui.transform.as_ref().and_then(|t| t.session.warp()));
    }
    let shown = {
        let (Some(t), Some(pv)) = (&app.ui.transform, &app.transform_preview) else {
            super::gpu_mask::clear(app);
            return SessionShown::default();
        };
        // A tab can switch after the frame's `end_if_left` check, while the old box still exists: the
        // document the box belongs to is the only one that shows its preview.
        if pv.doc.id != doc {
            return SessionShown::default();
        }
        show_session(app, t, pv, ui, rect)
    };
    let Shown { edits, snapped, held, pointed, apply, far_press, near_click, discard, mesh, picked, cylinder, bend, busy, picture, menu_command } = shown;
    if let Some(pv) = app.transform_preview.as_mut() {
        pv.warp_grid.picked = picked;
        // The pass that lands or cancels a drag ends it; the button is down for the passes between its steps.
        pv.warp_grid.pressed = busy || ui.ctx().input(|i| i.pointer.primary_down());
    }
    let mut need_warp = false;
    let mut turned = None;
    let settings = super::settings(app);
    if let Some(t) = app.ui.transform.as_mut() {
        let had_warp = t.session.warp().is_some();
        let hint = t.hint_state();
        let angle = crate::haptics::box_angle(t.session.quad());
        let was_dragging = t.session.dragging();
        need_warp = apply_edits(t, &edits, now);
        turned = (held == Some(BoxPart::Outside)).then(|| (angle, crate::haptics::box_angle(t.session.quad())));
        // Before `note_press`: it reads the press the last pass held.
        let hover_unread = t.note_pointed(pointed, was_dragging);
        t.note_press(held, craft::ui::runtime::pointer::mods(ui.ctx()), &settings);
        // The Info panel may have run before the canvas in this frame: its hint names the drag (#25382) or, for
        // Content-Aware Scale, what is under the pointer (#30956).
        if hover_unread || t.hint_state() != hint {
            ui.ctx().request_repaint();
        }
        // The box's menu can switch Warp off: its texels come back as on [`begin::leave_warp`].
        begin::swap_texels_if_warp_left(app, had_warp);
    }
    if let Some((before, after)) = turned {
        crate::haptics::on_rotation(app, craft::ui::runtime::pointer::mods(ui.ctx()).shift, before, after);
    }
    if need_warp && let Err(error) = begin::enter_warp(app, ui.ctx()) {
        app.ui.status = error;
    }
    if let Some((events, split)) = &mesh {
        warp::grid_edit(app, events, *split);
    }
    if let Some(events) = &cylinder {
        warp::cylinder_edit(app, events);
    }
    if let Some(events) = &bend {
        warp::bend_edit(app, events);
    }
    match apply {
        // Enter after a click in the Properties › Transform fields stays in the panel (#18645).
        Some(ApplyBy::Key) if app.properties_transform_holds_enter => {}
        // The placement menu's Place (#16732) applies as Enter does.
        Some(ApplyBy::Key | ApplyBy::DoubleClick | ApplyBy::Menu | ApplyBy::SecondaryClickOutside { .. }) => commit::apply_box(app),
        // A far press applies by its own rule, also when its click ends in the same pass (#25012).
        _ if let Some(at) = far_press => {
            commit::apply_far_press(app, at);
            app.transform_controls_ignore_press = true;
        }
        Some(ApplyBy::ClickOutside { at, .. }) => commit::apply_click(app, at, near_click),
        _ => {}
    }
    if discard {
        cancel(app);
    }
    commit::auto_commit(app, &edits);
    // Warp's right-click menu: the picked row runs as Edit › Transform runs it (#12493).
    if let Some(id) = menu_command
        && let Err(error) = crate::menus::invoke(app, ui.ctx(), id, serde_json::json!({}))
    {
        app.ui.status = error;
        app.ui.status_error = true;
    }
    if let Some(t) = app.ui.transform.as_mut() {
        t.session.settle(now, busy);
    }
    // A pass that ended the session (Cancel, or a commit that finished at once) hands back no picture: its moving
    // pixels would paint over the restored document. A commit still running in the background keeps the preview, and
    // with it the picture.
    let picture = if app.transform_preview.is_some() { picture } else { Vec::new() };
    SessionShown { shown: true, snapped, picture }
}

/// Applies the edits the box's controls reported, in order, and whether one asked for the warp. The right-click
/// menu's flips come as presets: they mirror the box as it lies on screen, like the task bar's (#19621).
pub(super) fn apply_edits(t: &mut FreeTransform, edits: &[TransformEdit<SessionWarp>], now: f64) -> bool {
    let mut need_warp = false;
    for edit in edits.iter().cloned() {
        let edit = match edit {
            TransformEdit::Preset(preset) => TransformEdit::Preset(commit::on_screen(preset, t.session.state())),
            other => other,
        };
        if matches!(t.session.apply(edit, now), Some(TransformRequest::NeedWarp { .. })) {
            need_warp = true;
        }
    }
    need_warp
}

/// The pass's shows, in paint order.
fn show_session(app: &PhotocraftApp, t: &FreeTransform, pv: &OpenPreview, ui: &mut egui::Ui, rect: egui::Rect) -> Shown {
    let mut out = Shown { picture: show_preview(app, t, pv, ui, rect), ..Shown::default() };
    if pv.committing.is_some() {
        // The moving pixels stay without the box until the commit job lands.
        return out;
    }
    if let Some(outline) = path_outline(t, pv) {
        let selection = PathSelection::default();
        // The outline is display-only: nothing in its output is acted on.
        let _ = BezierOverlay::new("Transform path outline", Bind::given(vec![outline]), &selection)
            .tool(BezierTool::Anchors)
            .anchors(AnchorsShown::Hidden)
            .show_at(ui, rect);
    }
    match t.session.warp() {
        Some(w) => show_warp(app, t, pv, w, ui, rect, &mut out),
        None => {
            let settings = super::settings(app);
            // Content-Aware Scale: same box, but every right-click menu entry greyed (#16733).
            if t.content_aware.is_some() {
                let shown = crate::cas_transform::show_overlay(&t.session, &settings, ui, rect);
                out.edits = shown.edits;
                out.snapped = shown.snapped;
                out.apply = shown.apply;
                out.discard = shown.discard;
                out.held = shown.held;
                out.pointed = shown.pointed;
            } else {
                // Resolved against the canvas `ui` before `with_env` opens its child, so the id matches the Move tool's controls.
                let id = super::box_id(ui);
                // Content-Aware Scale and Puppet Warp, greyed in their own group (#16728). The placement menu of an
                // embedded smart object lists neither (#16732).
                let app_rows = crate::canvas_tool_menu::transform_app_rows();
                let rows: &[_] = if t.session.has_placement_menu() { &[] } else { &app_rows };
                let show = |ui: &mut egui::Ui| {
                    let overlay = TransformOverlay::new("Free Transform", &t.session, &settings);
                    // Frame geometry uses this overlay too; keep its existing context-menu reach and rotate pointer.
                    // Free Transform's rotate pointer shows within 200 points of the box's upright screen
                    // bounds, at any distance with Ctrl or Shift held, and the arrow beyond (#19616). Inside the box,
                    // with no key held and no drag running, it is the black arrow (#28312).
                    let overlay = if crate::frame_tool::frame_transform(t) {
                        overlay
                    } else {
                        overlay.context_menu_reach(200.0).rotate_pointer_reach(Some(BoundsReach::new(OUTSIDE_ROTATION_REACH))).inside_arrow_pointer(true)
                    };
                    let overlay = match box_bands(ui, t) {
                        Some(MeasuredBands { line, edge, corner, rotate, handle }) => {
                            overlay.control_bands(ControlZones::new().inside(-line).outside(edge).corner(corner).rotate(rotate).handles(handle))
                        }
                        None => overlay,
                    };
                    overlay.reference_point_pointer(!crate::frame_tool::frame_transform(t)).id(id).menu_rows(rows).show_at(ui, rect)
                };
                let shown = match box_menu_words(t, pv) {
                    Some(words) => with_env(ui, |set| set.words = Some(WordsOverride::Overlay(words)), show),
                    None => show(ui),
                };
                out.far_press = far_plain_press(ui, t, shown.held);
                out.near_click = near_click(ui, t, shown.apply.as_ref());
                out.held = shown.held;
                out.edits = shown.edits;
                out.snapped = shown.snapped;
                out.apply = shown.apply;
                out.discard = shown.discard;
            }
        }
    }
    out
}

/// Free Transform's zone around the box's upright screen bounds, in screen points: the rotate pointer shows within it
/// (#19616), a click within it leaves the box open (#28323) and a plain press past it is an outside click.
const OUTSIDE_ROTATION_REACH: f32 = 200.0;

/// The measured zones of the box's handles and edges (#28327), in the mode they were measured in; frame geometry and
/// the other modes keep the box's own.
fn box_bands(ui: &egui::Ui, t: &FreeTransform) -> Option<MeasuredBands> {
    if t.session.current_mode() != TransformMode::Free || crate::frame_tool::frame_transform(t) {
        return None;
    }
    let view = canvas_space(&Env::of(ui).view())?.view;
    crate::canvas::session_bands(&view, t.session.applied_state().quad, ui.ctx().pixels_per_point())
}

/// Use the initial press and the box's own hit result so a covered press or a drag that starts
/// nearby and crosses the boundary cannot apply the transform.
fn far_plain_press(ui: &egui::Ui, t: &FreeTransform, held: Option<BoxPart>) -> Option<Point> {
    if held != Some(BoxPart::Outside) || t.session.current_mode() != TransformMode::Free || crate::frame_tool::frame_transform(t) {
        return None;
    }
    let pointer = craft::ui::runtime::pointer::frame(ui.ctx());
    let press = pointer.press.filter(|_| pointer.press_mods.unwrap_or(pointer.mods).is_none())?;
    let view = canvas_space(&Env::of(ui).view())?.view;
    (!outside_zone(t, |corner| view.to_screen(corner)).contains(press.origin)).then(|| view.to_doc(press.origin))
}

/// The box as it is now, in upright screen bounds, with [`OUTSIDE_ROTATION_REACH`] around it.
fn outside_zone(t: &FreeTransform, to_screen: impl Fn(Point) -> egui::Pos2) -> egui::Rect {
    egui::Rect::from_points(&t.session.quad().map(to_screen)).expand(OUTSIDE_ROTATION_REACH)
}

/// Whether `apply` is a click outside a Free Transform box within its zone. Not measured in the reference, so `false`:
/// the other modes, Content-Aware Scale, the Frame tool's box, and a box that is turned, skewed or distorted.
fn near_click(ui: &egui::Ui, t: &FreeTransform, apply: Option<&ApplyBy>) -> bool {
    let Some(ApplyBy::ClickOutside { at, .. }) = apply else { return false };
    let free_transform = t.session.current_mode() == TransformMode::Free && t.content_aware.is_none() && !crate::frame_tool::frame_transform(t);
    if !free_transform || !upright(t.session.quad()) {
        return false;
    }
    let Some(space) = canvas_space(&Env::of(ui).view()) else { return false };
    outside_zone(t, |corner| space.view.to_screen(corner)).contains(space.view.to_screen(*at))
}

/// Whether every side of `quad` runs along an axis of the document, but for the float noise of scaling and quarter turns.
fn upright(quad: [Point; 4]) -> bool {
    const NOISE: f64 = 1e-6;
    let [a, b, c, d] = quad;
    [(a, b), (b, c), (c, d), (d, a)].iter().all(|(p, q)| (p.x - q.x).abs().min((p.y - q.y).abs()) <= NOISE)
}

/// The menu names the resolved session target, independently of the current tool or active layer.
fn box_menu_words(t: &FreeTransform, pv: &OpenPreview) -> Option<WordRows> {
    // An anchor-only box keeps the inherited label rather than naming the entire path.
    if pv.path_points.is_some() {
        return None;
    }
    let shape = t.layers.is_empty()
        && !t.selection
        && t.target.is_none()
        && t.content_aware.is_none()
        && pv.doc.layer(LayerId(t.layer)).is_some_and(|layer| matches!(layer.content, LayerContent::Shape(_)));
    (t.path.is_some() || shape).then(|| WordRows::new().row(Word::keyed("transformMenu.freeTransform", "Free Transform"), tl!("Free Transform Path")))
}

/// What [`show_in_canvas`] showed in one pass.
#[derive(Default)]
pub struct SessionShown {
    /// A session was shown.
    pub shown: bool,
    /// The snap lines of the box's drag.
    pub snapped: Vec<SnapLine>,
    /// The preview's shapes (the moving pixels, then the layers above them), which the canvas adds to its picture
    /// slot after the document's picture.
    pub picture: Vec<egui::Shape>,
}

/// The moving pixels as the session maps them (warped, skewed or styled), then the layers above
/// them, both in the canvas's picture, under the grid, guides and controls. Nothing is shown for the Frame tool's transform.
fn show_preview(app: &PhotocraftApp, t: &FreeTransform, pv: &OpenPreview, ui: &mut egui::Ui, rect: egui::Rect) -> Vec<egui::Shape> {
    if !pv.ready() || crate::frame_tool::frame_transform(t) {
        return Vec::new();
    }
    // Painted in place after this mark, then taken out for the picture slot.
    let mark = PaintSlot::reserve(ui.painter());
    let display = preview_display(app, ui.ctx());
    let boxed = t.session.phase() == TransformPhase::Box;
    let canvas = [pv.doc.size.width, pv.doc.size.height];
    // Multiplied in f64 like the view's own conversion (`View::set_zoom`): at a fractional display scale an exact 100 %
    // must stay 1.0, which the threshold of the hard edges compares.
    let zoom = canvas_space(&Env::of(ui).view()).map_or(1.0, |s| (s.view.zoom * f64::from(s.pixels_per_point)) as f32);
    let nearest = preview_nearest(app, t, zoom);
    // A smart object's hard-edged composite is drawn here: the framework files a composite under the linear filter
    // below 200 %, by a zoom of its own that can fall just short of 200 % at a fractional display scale.
    let box_scale = PreviewMap::quad(texture_quad(t, pv)).source_scale(pv.textures.size());
    let painted = nearest == Nearest::ZoomedIn && box_scale <= PreviewQuality::CRISP_SCALE;
    // Content that shows only in its place in the stack (#17296): the area it changes is composited.
    if let Some(source) = InPlaceSource::new(app, zoom) {
        if let Some(area) = source.quad().filter(|_| painted) {
            let mut frame = StyledFrame::new(&pv.textures, area, canvas, composite_zoom(nearest, zoom));
            frame.quad_scale = PreviewMap::quad(area).source_scale(pv.textures.size());
            frame.dragging = dragging(ui.ctx(), t);
            if let Some((texture, at)) = source.kept.canvas.composite(ui.ctx(), &frame, &source, display.as_ref()) {
                paint_composite(ui, rect, texture, at, canvas);
            }
        } else if let Some(area) = source.quad() {
            // Without a composite the framework draws the moving pixels over `area`, which is not
            // their place: nothing is drawn then. A composite is drawn at full opacity regardless.
            let mut preview = TransformPreview::new("Free Transform preview", &pv.textures)
                .map(PreviewMap::quad(area))
                .opacity(0.0)
                .clip(canvas)
                .dragging(dragging(ui.ctx(), t))
                .styled(&source.kept.canvas, &source);
            if let Some(display) = display.as_ref() {
                preview = preview.display(display);
            }
            preview.show_at(ui, rect);
        }
        show_above(pv, ui, rect);
        return mark.take_after(ui.ctx());
    }
    // The layers that get the styled preview stay PhotoCraft's: a visible layer with a style or
    // in a clipping group.
    let held = held_mesh(t, pv);
    let source = composited(app).filter(|_| boxed && pv.styled.is_some() && held.is_none());
    let (map, textures) = match (t.session.warp(), &held) {
        (Some(w), _) => (PreviewMap::mesh(&w.mesh, t.session.rect()), &pv.textures),
        (None, Some((mesh, frame))) => (PreviewMap::mesh(mesh, *frame), held_texels(pv)),
        (None, None) => {
            let live = pv.content_aware.as_ref().filter(|_| source.is_none()).and_then(|live| live.shown(t)).map(|(textures, _)| textures);
            (PreviewMap::quad(texture_quad(t, pv)), live.unwrap_or(&pv.textures))
        }
    };
    // Mask-only previews (unlinked layer mask and/or enclosing group masks, no styles or backdrop
    // blend) composite the moving layer directly against a cached stationary mask texture on the GPU
    // (#36025), avoiding per-frame CPU resampling and texture re-uploads.
    if boxed
        && pv.styled.is_some()
        && held.is_none()
        && pv.several.is_none()
        && pv.content_aware.is_none()
        && ClipSource::new(app).is_none()
        && let Some(layer_source) = LayerStyleSource::new(app).filter(LayerStyleSource::is_mask_only)
        && let Some(shape) = super::gpu_mask::try_show(app, ui, rect, &map, display.as_ref(), &layer_source)
    {
        ui.painter().add(shape);
        show_above(pv, ui, rect);
        return mark.take_after(ui.ctx());
    }
    // What stays past a box over several layers is composited too: the textures, drawn there bare, would be misplaced.
    let widened = source.as_ref().filter(|_| pv.several.is_some()).and_then(|_| StackSource::new(app)).and_then(|stack| stack.widened());
    let (map, opacity) = widened.map_or((map, pv.opacity), |area| (PreviewMap::quad(area), 0.0));
    let mut preview = TransformPreview::new("Free Transform preview", textures)
        .map(map)
        .opacity(opacity)
        .nearest(nearest.at(f64::from(zoom), map.source_scale(textures.size())))
        .clip(canvas)
        .dragging(dragging(ui.ctx(), t));
    if let Some(display) = display.as_ref() {
        preview = preview.display(display);
    }
    let mut composited_here = false;
    if let (Some(styled), Some(source)) = (&pv.styled, &source) {
        match map {
            // As in-place content above.
            PreviewMap::Quad(quad) if painted => {
                let mut frame = StyledFrame::new(textures, quad, canvas, composite_zoom(nearest, zoom));
                frame.quad_scale = map.source_scale(textures.size());
                frame.dragging = dragging(ui.ctx(), t);
                sample_composite(&mut frame, source.as_ref(), nearest);
                if let Some((texture, at)) = styled.composite(ui.ctx(), &frame, source.as_ref(), display.as_ref()) {
                    paint_composite(ui, rect, texture, at, canvas);
                    composited_here = true;
                }
            }
            _ => preview = preview.styled(styled, source.as_ref()),
        }
    }
    if !composited_here {
        preview.show_at(ui, rect);
    }
    show_above(pv, ui, rect);
    mark.take_after(ui.ctx())
}

/// Whether the preview point samples the moving pixels, which shows them with hard edges.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Nearest {
    Never,
    /// Nearest Neighbor is picked.
    Always,
    /// The zoom-based smart-object override (#33279), when the box enlarges the pixels by at most the framework's crisp
    /// scale and the sampling resolution is high enough to use level 0.
    ZoomedIn,
}

impl Nearest {
    /// The answer where the box scales the pixels by `source_scale` and they are sampled at `drawn` pixels per document
    /// pixel: the view's zoom for the bare pixels, or the sampling resolution in a composite.
    pub(super) fn at(self, drawn: f64, source_scale: f32) -> bool {
        match self {
            Self::Never => false,
            Self::Always => true,
            Self::ZoomedIn => source_scale <= PreviewQuality::CRISP_SCALE && drawn as f32 * source_scale >= PreviewQuality::MIP_BELOW,
        }
    }
}

/// How the preview of the open box samples the moving pixels at `zoom` screen pixels per document pixel: Nearest
/// Neighbor as picked, except for a lone smart object, whose bar has no Interpolation menu in any mode of the box
/// (#28340, #28339). Free Transform, Skew, Distort and Perspective can use hard edges in an 8-bit document at
/// 100 % zoom and from 200 % up (#33279).
pub(super) fn preview_nearest(app: &PhotocraftApp, t: &FreeTransform, zoom: f32) -> Nearest {
    if !shows_smart_object_bar(app, t) {
        if t.session.interpolation() == Interpolation::NearestNeighbor { Nearest::Always } else { Nearest::Never }
    } else if (zoom == 1.0 || zoom >= PreviewQuality::CRISP_ZOOM)
        && t.session.phase() == TransformPhase::Box
        && matches!(t.session.current_mode(), TransformMode::Free | TransformMode::Skew | TransformMode::Distort | TransformMode::Perspective)
        && !app.session.active().is_some_and(|st| matches!(st.doc.depth, photocraft_doc::SampleType::U16 | photocraft_doc::SampleType::F32))
    {
        Nearest::ZoomedIn
    } else {
        Nearest::Never
    }
}

/// Sets how `frame`'s pixels are sampled for `source`'s composite: by the scale of its plan, which is the document's at
/// most and less where the time budget asks for it, not by the view's zoom.
fn sample_composite(frame: &mut StyledFrame<'_>, source: &dyn StyledSource, nearest: Nearest) {
    let pixels = frame.budget.pixels(source.pixel_cost_ns(), frame.dragging);
    let plan = StylePlan::new(frame.quad, frame.canvas, frame.zoom, pixels, |scale| source.reach(scale));
    frame.nearest = plan.is_some_and(|plan| nearest.at(plan.scale, frame.quad_scale));
}

/// For the smart-object override, ask the framework to display a full-resolution composite with nearest filtering.
/// The composite plan caps zoom at 100 %, so raising it to the framework’s crisp zoom leaves the plan intact.
fn composite_zoom(nearest: Nearest, zoom: f32) -> f32 {
    if nearest == Nearest::ZoomedIn { zoom.max(PreviewQuality::CRISP_ZOOM) } else { zoom }
}

/// Draws a composite `texture` over the document rectangle `at`, in the canvas `rect`, as the framework draws it: cut
/// to the document of `canvas` pixels, which a composite of reduced resolution can reach past.
fn paint_composite(ui: &egui::Ui, rect: egui::Rect, texture: egui::TextureId, at: Rect, canvas: [u32; 2]) {
    let Some(space) = canvas_space(&Env::of(ui).view()) else { return };
    let shown = at.intersect(Rect::new(0.0, 0.0, f64::from(canvas[0]), f64::from(canvas[1])));
    if shown.width() <= 0.0 || shown.height() <= 0.0 {
        return;
    }
    let corners = [(shown.x0, shown.y0), (shown.x1, shown.y0), (shown.x1, shown.y1), (shown.x0, shown.y1)];
    let mut mesh = egui::Mesh::with_texture(texture);
    mesh.vertices = corners
        .iter()
        .map(|&(x, y)| egui::epaint::Vertex {
            pos: space.view.to_screen(Point::new(x, y)),
            uv: egui::pos2(((x - at.x0) / at.width()) as f32, ((y - at.y0) / at.height()) as f32),
            color: egui::Color32::WHITE,
        })
        .collect();
    mesh.indices = vec![0, 1, 2, 0, 2, 3];
    ui.painter().with_clip_rect(rect.intersect(ui.clip_rect())).add(egui::Shape::mesh(mesh));
}

/// The mesh and frame of the warp held under a box mode, which moves with the box (#12493).
fn held_mesh(t: &FreeTransform, pv: &OpenPreview) -> Option<(WarpMesh, Rect)> {
    let w = super::held_warp(t, pv)?;
    let b = w.bounds;
    Some((SessionWarp::new(w, false).mesh, Rect::new(b[0], b[1], b[2], b[3])))
}

/// The texels a held warp is drawn with: Warp's when it made them for a mask that stays in place
/// ([`begin::hold_warp`]), as the box's leave it to the composite.
fn held_texels(pv: &OpenPreview) -> &PreviewTextures {
    pv.other_texels.as_ref().filter(|o| !o.stored_warp).map_or(&pv.textures, |o| &o.texture)
}

/// Whether the preview is being dragged, which a composite answers at a lower resolution: a gesture of the box or
/// its fields, or a Warp edit with the primary button down. Warp's edits go through `TransformEdit::Warp`, which
/// starts no gesture of the session.
fn dragging(ctx: &egui::Context, t: &FreeTransform) -> bool {
    t.session.dragging() || (t.session.warp().is_some() && ctx.input(|i| i.pointer.primary_down()))
}

/// The layers over the moving one, drawn over its pixels.
fn show_above(pv: &OpenPreview, ui: &mut egui::Ui, rect: egui::Rect) {
    if let Some(above) = &pv.above
        && let Some(frame) = above.frame()
    {
        RasterDisplay::new("", above).mapped(frame, 1).show_at(ui, rect);
    }
}

/// The open Free Transform's moving pixels, then the layers over them, as shapes in the Navigator's picture `rect`
/// (the document's whole area), for the panel to paint over its image of the document under the box (#17186).
/// That image has the moving layer left out, as the canvas's does; the canvas draws the layer through the box,
/// and this does the same at the Navigator's scale from the same textures, so a drag costs a mesh and no
/// recomposite, except for a layer in a clipping group (#6700) or in a masked group (#27058), which is composited
/// at that scale as the canvas composites it, and several layers with a layer between them or over them that blends
/// with them (#17842, #27067), whose stack is. Empty without a box over a layer's pixels (a mask, a channel, a
/// selection, a path or a frame is not part of the picture).
pub(crate) fn navigator_shapes(app: &PhotocraftApp, ctx: &egui::Context, rect: egui::Rect) -> Vec<egui::Shape> {
    let (Some(t), Some(pv)) = (&app.ui.transform, &app.transform_preview) else { return Vec::new() };
    let active = app.session.active().is_some_and(|st| st.doc.id == pv.doc.id);
    let [width, height] = [pv.doc.size.width, pv.doc.size.height];
    if !active
        || width == 0
        || height == 0
        || !rect.is_positive()
        || t.selection
        || t.target.is_some()
        || t.path.is_some()
        || crate::frame_tool::frame_transform(t)
    {
        return Vec::new();
    }
    let scale = rect.width() / width as f32;
    let at = |p: Point| rect.min + egui::vec2(p.x as f32, p.y as f32) * scale;
    let mut shapes = Vec::new();
    let mut push = |texture: egui::TextureId, points: &[Point], uv: &[[f32; 2]], indices: Vec<u32>, tint: egui::Color32| {
        let mut mesh = egui::Mesh::with_texture(texture);
        mesh.vertices = points.iter().zip(uv).map(|(p, uv)| egui::epaint::Vertex { pos: at(*p), uv: egui::pos2(uv[0], uv[1]), color: tint }).collect();
        mesh.indices = indices;
        shapes.push(egui::Shape::mesh(mesh));
    };
    let display = preview_display(app, ctx);
    // A layer in a clipping group, where the canvas draws the group's composite: bare, a clipped layer would cover
    // its whole box and the layers clipped to a moving base would be missing.
    let boxed = t.session.phase() == TransformPhase::Box && t.session.warp().is_none();
    // In a masked group, bare pixels would show what the group's mask hides.
    let masked = app.session.active().is_some_and(|st| crate::transform_fx::in_masked_group(&st.doc, LayerId(t.layer)));
    // The layers clipped to a moving base are drawn by the composite alone, which doesn't bend: a held
    // warp on such a base is left out here, rather than those layers.
    let carries = |c: &super::clip::ClipPreview| c.drawn().any(|id| app.session.active().is_some_and(|st| st.doc.layer(id).is_some_and(|l| l.visible)));
    let held = held_mesh(t, pv).filter(|_| !pv.clip.as_ref().is_some_and(carries));
    // Several layers with a layer between them or over them that blends with them: their stack, as the canvas composites it.
    let stack = pv.several.as_ref().and_then(|_| StackSource::new(app)).filter(|_| boxed);
    let clip =
        if masked { composited(app) } else { ClipSource::new(app).map(|s| Box::new(s) as Box<dyn StyledSource + '_>) }.filter(|_| boxed && held.is_none());
    let (map, textures) = match (t.session.warp(), &held) {
        (Some(w), _) => (PreviewMap::mesh(&w.mesh, t.session.rect()), &pv.textures),
        (None, Some((mesh, frame))) => (PreviewMap::mesh(mesh, *frame), held_texels(pv)),
        (None, None) => {
            let live = pv.content_aware.as_ref().filter(|_| clip.is_none()).and_then(|live| live.shown(t)).map(|(textures, _)| textures);
            (PreviewMap::quad(texture_quad(t, pv)), live.unwrap_or(&pv.textures))
        }
    };
    let zoom = scale * ctx.pixels_per_point();
    let nearest = preview_nearest(app, t, zoom);
    let composite_zoom = composite_zoom(nearest, zoom);
    let source_scale = map.source_scale(textures.size());
    // The override uses the same sampling scale as the Navigator’s existing mip selection.
    let choice = PreviewTextures::choose(scale, source_scale, nearest.at(f64::from(scale), source_scale));
    let styled_source: Option<&dyn StyledSource> = match (&stack, &clip) {
        (Some(stack), _) => Some(stack),
        (None, Some(clip)) => Some(clip.as_ref()),
        (None, None) => None,
    };
    let composite = styled_source.filter(|_| pv.styled.is_some()).and_then(|source| {
        // Its own cache: the canvas's composite is at the canvas's zoom.
        let cache = pv.navigator_styled.get_or_init(|| StyledPreview::new(format!("transform-{}-navigator", pv.session)));
        let quad = stack.as_ref().and_then(StackSource::widened).unwrap_or_else(|| texture_quad(t, pv));
        let mut frame = StyledFrame::new(textures, quad, [width, height], composite_zoom);
        frame.quad_scale = source_scale;
        frame.dragging = dragging(ctx, t);
        sample_composite(&mut frame, source, nearest);
        cache.composite(ctx, &frame, source, display.as_ref())
    });
    // Content that shows only in its place in the stack (#17296), as the canvas composites it.
    let in_place = InPlaceSource::new(app, zoom);
    let composite = match &in_place {
        Some(source) => source.quad().and_then(|area| {
            let mut frame = StyledFrame::new(textures, area, [width, height], composite_zoom);
            frame.dragging = dragging(ctx, t);
            source.kept.navigator.composite(ctx, &frame, source, display.as_ref())
        }),
        None => composite,
    };
    if let Some((texture, area)) = composite {
        // The layer's opacity and fill are in the composite already.
        let (points, uv) = whole_texture(area);
        push(texture, &points, &uv, vec![0, 1, 2, 0, 2, 3], egui::Color32::WHITE);
    } else if in_place.is_none()
        && stack.as_ref().is_none_or(|stack| stack.widened().is_none())
        && let Some((texture, uv)) = textures.pick(ctx, choice, display.as_ref())
    {
        let mesh = map.build(f64::from(scale), uv);
        let tint = egui::Color32::from_white_alpha((pv.opacity.clamp(0.0, 1.0) * 255.0).round() as u8);
        push(texture, &mesh.points, &mesh.uv, mesh.indices, tint);
    }
    if let Some(above) = &pv.above
        && let Some((image, area)) = &above.shown
    {
        // One texture for the layers over the box, kept until they change or the monitor profile does. The covering
        // pixels are document values like the moving ones, so they take the same monitor conversion.
        let key = navigator_above_key(pv.doc.id);
        let revision = (pv.session, above.composites(), display.as_ref().map_or(0, |d| d.key));
        let kept: Option<NavigatorAbove> = ctx.data(|d| d.get_temp(key));
        let handle = match kept {
            Some((r, handle)) if r == revision => handle,
            _ => {
                // The Navigator draws it small: shrink it before the colour conversion and the upload, so a large
                // composite costs neither a full-size copy nor a full-size texture on the UI thread.
                let small = navigator_size(image.size, [area.width() as usize, area.height() as usize], [width as usize, height as usize])
                    .map(|size| shrink(image, size));
                let image = small.as_ref().unwrap_or(image);
                let shown = display.as_ref().map_or_else(|| image.clone(), |d| (d.convert)(image));
                let handle = ctx.load_texture("navigator-above", shown, egui::TextureOptions::LINEAR);
                ctx.data_mut(|d| d.insert_temp(key, (revision, handle.clone())));
                handle
            }
        };
        let (points, uv) = whole_texture(Rect::new(f64::from(area.x0), f64::from(area.y0), f64::from(area.x1), f64::from(area.y1)));
        push(handle.id(), &points, &uv, vec![0, 1, 2, 0, 2, 3], egui::Color32::WHITE);
    }
    shapes
}

/// The corners of `area`, clockwise from the top left, and the uv that lays a whole texture over them.
fn whole_texture(area: Rect) -> ([Point; 4], [[f32; 2]; 4]) {
    let points = [Point::new(area.x0, area.y0), Point::new(area.x1, area.y0), Point::new(area.x1, area.y1), Point::new(area.x0, area.y1)];
    (points, [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]])
}

/// How many texels the Navigator's picture of the whole document keeps along its longer side. It draws the
/// document at about 512 pixels, so this leaves room for a high-density screen.
const NAVIGATOR_TEXELS: f32 = 1024.0;

/// The size to shrink the covering composite (`image`, spanning `area` canvas pixels of a `document`) to for the
/// Navigator: the area at the scale the Navigator keeps. `None` when the composite is no larger than that.
pub(super) fn navigator_size(image: [usize; 2], area: [usize; 2], document: [usize; 2]) -> Option<[usize; 2]> {
    let longer = document[0].max(document[1]);
    if longer == 0 {
        return None;
    }
    let keep = (NAVIGATOR_TEXELS / longer as f32).min(1.0);
    let target = area.map(|side| ((side as f32 * keep).ceil() as usize).max(1));
    (image[0] > target[0] || image[1] > target[1]).then(|| [target[0].min(image[0]), target[1].min(image[1])])
}

/// `image` (premultiplied texels) averaged down to `size`: each new texel takes at most 4 × 4 evenly spaced texels
/// of the block it covers, so the work follows the new size and not the old one.
pub(super) fn shrink(image: &egui::ColorImage, size: [usize; 2]) -> egui::ColorImage {
    let [width, height] = image.size;
    let [out_width, out_height] = size;
    let mut pixels = Vec::with_capacity(out_width * out_height);
    let block = |index: usize, out: usize, whole: usize| {
        let (from, to) = (index * whole / out, ((index + 1) * whole / out).max(index * whole / out + 1).min(whole));
        (from, to, (to - from).div_ceil(4).max(1))
    };
    for oy in 0..out_height {
        let (y0, y1, ystep) = block(oy, out_height, height);
        for ox in 0..out_width {
            let (x0, x1, xstep) = block(ox, out_width, width);
            let (mut sum, mut count) = ([0u32; 4], 0u32);
            for y in (y0..y1).step_by(ystep) {
                for x in (x0..x1).step_by(xstep) {
                    if let Some(p) = image.pixels.get(y * width + x) {
                        for (s, c) in sum.iter_mut().zip(p.to_array()) {
                            *s += u32::from(c);
                        }
                        count += 1;
                    }
                }
            }
            let count = count.max(1);
            let [r, g, b, a] = sum.map(|s| ((s + count / 2) / count) as u8);
            pixels.push(egui::Color32::from_rgba_premultiplied(r, g, b, a));
        }
    }
    egui::ColorImage { size, pixels, source_size: egui::vec2(out_width as f32, out_height as f32) }
}

/// The Navigator's texture for the layers over the box: the state it was built for, and the handle.
pub(crate) type NavigatorAbove = ((u64, u64, u64), egui::TextureHandle);

pub(crate) fn navigator_above_key(doc: photocraft_doc::DocId) -> egui::Id {
    egui::Id::unique(("navigator-above", doc.0))
}

/// Drops the Navigator's texture for the layers over `doc`'s box, when the document closes (#17186).
pub(crate) fn forget_navigator_above(ctx: &egui::Context, doc: photocraft_doc::DocId) {
    ctx.data_mut(|d| d.remove::<NavigatorAbove>(navigator_above_key(doc)));
}

/// What composites the moving layer in place of its bare pixels: its clipping group (#6700),
/// which takes its style along, else its style.
/// A box over several layers composites only their stack, with a shown layer between them (#17842).
fn composited(app: &PhotocraftApp) -> Option<Box<dyn StyledSource + '_>> {
    if app.transform_preview.as_ref().is_some_and(|pv| pv.several.is_some()) {
        return super::preview::StackSource::new(app).map(|s| Box::new(s) as Box<dyn StyledSource + '_>);
    }
    match ClipSource::new(app) {
        Some(clip) => Some(Box::new(clip)),
        None => LayerStyleSource::new(app).map(|s| Box::new(s) as Box<dyn StyledSource + '_>),
    }
}

/// What the box draws for the styled or clipped layer at `zoom`, as the framework's styled preview builds it: the
/// composite and its plan, or `None` when the box draws the bare pixels (no style and no clipping group, a warp, a
/// part of the layer, the Frame tool). Tests read the pixels here; the preview keeps them as a texture.
#[cfg(test)]
pub(crate) fn styled_composite(app: &PhotocraftApp, zoom: f32) -> Option<(egui::ColorImage, StylePlan)> {
    use craft::behavior::geometry::Homography;
    use craft::imaging::ui::transform_preview::resample;
    let (t, pv) = (app.ui.transform.as_ref()?, app.transform_preview.as_ref()?);
    if crate::frame_tool::frame_transform(t) {
        return None;
    }
    let in_place = InPlaceSource::new(app, zoom);
    if in_place.is_none() && (t.session.phase() != TransformPhase::Box || t.session.warp().is_some()) {
        return None;
    }
    let quad = match &in_place {
        Some(source) => source.quad()?,
        None => pv.several.as_ref().and_then(|_| StackSource::new(app)).and_then(|s| s.widened()).unwrap_or_else(|| texture_quad(t, pv)),
    };
    let source: Box<dyn StyledSource + '_> = match in_place {
        Some(source) => Box::new(source),
        None => {
            pv.styled.as_ref()?;
            composited(app)?
        }
    };
    let mut frame = StyledFrame::new(&pv.textures, quad, [pv.doc.size.width, pv.doc.size.height], zoom);
    frame.quad_scale = PreviewMap::quad(quad).source_scale(pv.textures.size());
    sample_composite(&mut frame, source.as_ref(), preview_nearest(app, t, zoom));
    let plan = StylePlan::new(frame.quad, frame.canvas, frame.zoom, frame.budget.pixels(source.pixel_cost_ns(), false), |scale| source.reach(scale))?;
    let level = PreviewTextures::choose(plan.scale as f32, frame.quad_scale, frame.nearest).level;
    let (image, uv) = frame.textures.level_image(level)?;
    let scaled = frame.quad.map(|p| Point::new(p.x * plan.scale, p.y * plan.scale));
    let to_unit = Homography::unit_to_quad(scaled)?.inverse()?;
    let inside = Point::new(scaled.iter().map(|p| p.x / 4.0).sum(), scaled.iter().map(|p| p.y / 4.0).sum());
    let content = resample(&image, uv, &to_unit, inside, plan.content, frame.nearest);
    Some((source.compose(&plan, &content)?, plan))
}

/// The grid's guide lines as the framework takes them, from the remembered options (#12501, values
/// as measured by the maintainers on 2026-11-26): the picked colour entry - Classic keeps the theme's
/// own overlay line - Opacity scales the line's alpha, Density is the number of thin lines inside
/// every cell each way on every patch, and the Show Guides row says when they draw: Auto only while a
/// drag of the grid runs, Never not at all, leaving the patch boundaries.
pub(super) fn guide_look(options: &WarpGuideOptions) -> WarpGuides {
    let mut guides = WarpGuides::default();
    guides.line = options.color.rgb().map(|[r, g, b]| DataColor::new(egui::Color32::from_rgb(r, g, b)));
    guides.share = if options.opacity.is_finite() { (options.opacity / 100.0).clamp(0.0, 1.0) } else { 1.0 };
    let lines = if options.density.is_finite() { options.density.round() } else { WarpGuideOptions::default().density };
    guides.density = Some(lines.clamp(1.0, 10.0) as usize);
    guides.show = match options.show {
        WarpGuideShow::Auto => WarpGuidesShow::WhileDragging,
        WarpGuideShow::Always => WarpGuidesShow::Always,
        WarpGuideShow::Never => WarpGuidesShow::Never,
    };
    guides
}

/// The warp grid, or the cylinder editor for a cylinder, with its events for the caller to apply.
pub(super) fn show_warp(app: &PhotocraftApp, t: &FreeTransform, pv: &OpenPreview, w: &SessionWarp, ui: &mut egui::Ui, rect: egui::Rect, out: &mut Shown) {
    if w.warp.style == WarpStyle::Cylinder {
        if let Some(values) = w.cylinder() {
            let shown = CylinderWarp::new("Warp cylinder", Bind::given(values), &w.mesh).show_at(ui, rect);
            out.busy |= gesture_open(&shown.values.events);
            out.cylinder = Some(shown.values.events);
        }
        return;
    }
    // No mesh over type (#12499): Warp Text takes only the styles, so nothing is drawn over it.
    if w.on_type {
        return;
    }
    let split = pv.split;
    // `preset`: a split cuts the mesh as it is. The Default grid's thirds are only guide lines, so a split of it adds
    // its own line and nothing at the thirds (#27820); a grid of several patches has none to add.
    let mut grid = WarpGrid::new("Warp grid", Bind::given(w.mesh.clone()), t.session.rect()).id_salt((pv.session, pv.warp_grid.generation)).preset();
    // The Default grid shows its edge handles at once; a preset style's grid only near the pointer (#28591).
    if w.warp.style.is_preset() {
        grid = grid.handles_near_pointer();
    }
    if let Some(split) = split {
        grid = grid.split(split);
    }
    grid = grid.guides(guide_look(&app.ui.tool_options.warp_guides));
    // A preset style shows its bend handle only (below); its corners are the keyboard's alone (#29157).
    if w.warp.style.is_preset() {
        grid = grid.points_by_keyboard();
    }
    grid = grid.rule(|mesh, edit| warp::edited_mesh(&w.warp, mesh, edit));
    let shown = grid.show_at(ui, rect);
    out.busy |= gesture_open(&shown.mesh.events);
    out.picked = shown.picked;
    // A right-click over the grid opens the transform menu in its Warp form, not the tool's own menu (#12493).
    let words = Env::of(ui).words::<TransformMenuWords>();
    let entries = warp_menu(app, t, &words);
    let mut menu = Menu::context(tl!("Free Transform").to_owned(), &shown.mesh.response);
    // An embedded smart object's menu opens upward from the pointer, as over its box (#27208).
    if t.session.has_placement_menu() {
        menu = menu.side(Side::Above);
    }
    match menu.pick(ui, &entries).picked {
        // Place and Cancel end the session as the box's menu does: the options bar's check mark and cancel button.
        Some(TransformChoice::Place) => out.apply = Some(ApplyBy::Menu),
        Some(TransformChoice::Cancel) => out.discard = true,
        Some(choice) => out.menu_command = warp_menu_command(&choice),
        None => {}
    }
    out.mesh = Some((shown.mesh.events, matches!(shown.edit, Some(WarpEdit::Split { .. }))));
    // A preset style's one square, over the grid so it takes the press first (#22370).
    if let Some((at, per_unit)) = warp::bend_handle(&w.warp) {
        // The handle stays under the pointer: the bend whose handle lies nearest to where the drag took it.
        let (pressed, moved) = (w.warp.clone(), w.moved);
        let rule = move |bend: f64, to: Point| Warp { bend, ..pressed.clone() }.bend_for_handle([to.x - moved.x, to.y - moved.y]);
        let shown = WarpBend::new("Bend", Bind::given(w.warp.bend), at + moved, per_unit).rule(rule).show_at(ui, rect);
        out.busy |= gesture_open(&shown.bend.events);
        out.bend = Some(shown.bend.events);
    }
}

/// Whether the canvas shows the warp grid, whose right-click opens [`warp_menu`] in place of the tool's own menu
/// (#12493): Warp is open and not committing, not a cylinder (its own editor) and not over type (no grid, #12499).
pub(crate) fn warp_grid_menu(app: &PhotocraftApp) -> bool {
    let (Some(t), Some(pv)) = (&app.ui.transform, &app.transform_preview) else { return false };
    pv.committing.is_none() && t.session.warp().is_some_and(SessionWarp::draws_grid)
}

/// Warp's right-click menu, as the reference lists it in Warp (#12493): the session's menu (Free Transform / the box
/// modes / Warp, the three Split Warp rows, Remove Warp Split / Convert Warp Anchor Point / Toggle Guides / Rotate
/// Object / the rotations / the flips) with Content-Aware Scale and Puppet Warp as their own group before Rotate
/// Object, as the box's menu has them. The Split Warp rows and Remove Warp Split are enabled as Edit › Transform enables
/// them (Remove Warp Split and Convert Warp Anchor Point only with a point on a split line picked); Toggle Guides is
/// always enabled here. An embedded smart object keeps its placement menu, which lists neither Content-Aware Scale nor
/// Puppet Warp (#27208).
pub(super) fn warp_menu(app: &PhotocraftApp, t: &FreeTransform, words: &TransformMenuWords) -> Vec<Entry<TransformChoice>> {
    let mut entries: Vec<Entry<TransformChoice>> = t
        .session
        .menu(words)
        .into_iter()
        .map(|entry| match entry.value() {
            Some(
                choice @ (TransformChoice::SplitWarpHorizontally
                | TransformChoice::SplitWarpVertically
                | TransformChoice::SplitWarpCrosswise
                | TransformChoice::RemoveWarpSplit
                | TransformChoice::ConvertWarpAnchorPoint
                | TransformChoice::ToggleGuides),
            ) => {
                // The session greys Remove Warp Split and Convert Warp Anchor Point always; Edit › Transform's rules
                // decide them and Toggle Guides.
                let enabled = warp_menu_command(choice).is_some_and(|id| !crate::menus::enable_rules::disabled(app, id));
                entry.enabled(enabled)
            }
            _ => entry,
        })
        .collect();
    if t.session.has_placement_menu() {
        return entries;
    }
    let app_rows = crate::canvas_tool_menu::transform_app_rows()
        .into_iter()
        .enumerate()
        .map(|(i, row)| Entry::new(TransformChoice::Row(i), row.label().clone()).enabled(false))
        .chain(std::iter::once(Entry::separator()));
    let at = entries.iter().position(|entry| entry.value() == Some(&TransformChoice::RotateObject)).unwrap_or(entries.len());
    entries.splice(at..at, app_rows);
    entries
}

/// The Edit › Transform command a pick in [`warp_menu`] runs, as the Edit menu runs it: a box mode sets the session's
/// mode, the Split Warp rows cut the grid. Warp (already open) and the greyed rows run nothing; [`show_warp`] handles
/// Place and Cancel, which are no commands.
fn warp_menu_command(choice: &TransformChoice) -> Option<&'static str> {
    match choice {
        TransformChoice::Mode(mode) => [
            "edit.freeTransform",
            "edit.transform.scale",
            "edit.transform.rotate",
            "edit.transform.skew",
            "edit.transform.distort",
            "edit.transform.perspective",
        ]
        .into_iter()
        .find(|id| super::mode_for_command(id) == *mode),
        TransformChoice::SplitWarpHorizontally => Some("edit.transform.splitWarpHorizontally"),
        TransformChoice::SplitWarpVertically => Some("edit.transform.splitWarpVertically"),
        TransformChoice::SplitWarpCrosswise => Some("edit.transform.splitWarpCrosswise"),
        TransformChoice::RemoveWarpSplit => Some("edit.transform.removeWarpSplit"),
        TransformChoice::ConvertWarpAnchorPoint => Some("edit.transform.convertWarpAnchorPoint"),
        TransformChoice::ToggleGuides => Some("edit.transform.toggleWarpGuides"),
        _ => None,
    }
}

/// Whether a control's events of this pass leave an edit gesture open: its latest event is a
/// `Begin` or an `Update` (a `Commit` or `Cancel` closes it).
fn gesture_open<T>(events: &EditEvents<T>) -> bool {
    matches!(events.iter().last(), Some(craft::behavior::EditEvent::Begin { .. } | craft::behavior::EditEvent::Update { .. }))
}

/// Where the box puts the moving texture's corners: the box's own, or, when the texture covers
/// more than the frame (the styles of a box over several layers, a paragraph's letters outside
/// its text box, or point type's ink outside its text box, reach past it), where the frame's
/// transform takes the texture's rect.
/// The document columns the open session's layer keeps once committed, when the commit drops edge
/// columns: a turned, skewed or distorted box with smooth interpolation keeps those from its rounded
/// leftmost to its rounded rightmost corner (#17885). `None` when it keeps every column it covers:
/// an axis-aligned box, Nearest Neighbor, a smart object over its source (a placed box, rendered from its source).
/// A smart object with no placed box (its source can't be read, or its stored warp gives it none) is warped from its
/// cached pixels with the method the commit sends, so it follows the session's interpolation like a pixel layer.
pub(crate) fn committed_columns(app: &PhotocraftApp) -> Option<(f64, f64)> {
    let (t, pv) = (app.ui.transform.as_ref()?, app.transform_preview.as_ref()?);
    if t.placed.is_some() || t.session.interpolation() == Interpolation::NearestNeighbor {
        return None;
    }
    let quad = texture_quad(t, pv);
    let axis_aligned = (0..4).all(|i| {
        let (a, b) = (quad[i], quad[(i + 1) % 4]);
        a.x == b.x || a.y == b.y
    });
    let left = quad.iter().map(|p| p.x).fold(f64::MAX, f64::min).round();
    let right = quad.iter().map(|p| p.x).fold(f64::MIN, f64::max).round();
    (!axis_aligned && left < right).then_some((left, right))
}

/// The document area the moving texture covers when it is not the box's own frame.
pub(super) fn texture_area(pv: &OpenPreview) -> Option<Rect> {
    pv.texture_frame.or_else(|| {
        let r = pv.several.as_ref().filter(|sv| sv.rect != sv.frame).map(|sv| sv.rect).or(pv.texture_rect)?;
        Some(Rect::new(f64::from(r.x0), f64::from(r.y0), f64::from(r.x1), f64::from(r.y1)))
    })
}

pub(super) fn texture_quad(t: &FreeTransform, pv: &OpenPreview) -> [Point; 4] {
    let quad = t.session.quad();
    // A smart object's box is over its source: the texture is the layer's pixels over the document
    // rect it opened on, carried by what the box did since.
    if let (Some(p), Some(m)) = (t.placed, t.doc_map()) {
        let b = p.frame;
        return [(b.x0, b.y0), (b.x1, b.y0), (b.x1, b.y1), (b.x0, b.y1)].map(|(x, y)| m.apply(Point::new(x, y)));
    }
    let Some(r) = texture_area(pv) else { return quad };
    let Some(h) = t.session.homography() else { return quad };
    [(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)].map(|(x, y)| h.apply(Point::new(x, y)))
}

/// The monitor conversion of the preview, or `None` when the display is the identity. Selection
/// tint and lone mask or channel values are UI diagnostics, not document colours, so those boxes
/// show their texels as they are.
pub(super) fn preview_display(app: &PhotocraftApp, ctx: &egui::Context) -> Option<PreviewDisplay> {
    let (t, pv) = (app.ui.transform.as_ref()?, app.transform_preview.as_ref()?);
    if t.selection || t.target.is_some() || t.path.is_some() {
        return None;
    }
    let output = crate::monitor_status::view_display(app, ctx);
    let (display, _) = crate::canvas::canvas_display(app, &pv.doc, output);
    let display = display.filter(|d| !d.is_identity())?;
    Some(PreviewDisplay::new(display.key, move |image| display_image(image, &display)))
}

/// Premultiplied preview texels -> straight document values -> monitor values. The temporary float
/// buffer is bounded by converting in chunks.
fn display_image(image: &egui::ColorImage, display: &photocraft_engine::display_color::CanvasDisplay) -> egui::ColorImage {
    let mut out = image.clone();
    let convert = |pixels: &mut [egui::Color32]| {
        let px = pixels.iter().map(|p| p.to_srgba_unmultiplied().map(|c| f32::from(c) / 255.0)).collect();
        let buffer = photocraft_compose::Buffer { rect: photocraft_geom::Rect::new(0, 0, pixels.len() as i32, 1), px };
        let converted = display.to_rgba8(&buffer);
        for (p, rgba) in pixels.iter_mut().zip(converted.pixels.as_chunks::<4>().0) {
            *p = egui::Color32::from_rgba_unmultiplied(rgba[0], rgba[1], rgba[2], rgba[3]);
        }
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;
        out.pixels.par_chunks_mut(4096).for_each(convert);
    }
    #[cfg(target_arch = "wasm32")]
    out.pixels.chunks_mut(4096).for_each(convert);
    out
}

/// The Transform Path outline through the session's map: every flattened point goes through the
/// box's homography (points behind a Distort's horizon are left out) or the warp, and the result
/// is corner-only subpaths for an overlay that shows no anchors. `None` without a path.
fn path_outline(t: &FreeTransform, pv: &OpenPreview) -> Option<EditPath> {
    let path = pv.path.as_ref()?;
    let source = crate::vector_ui::edit_path(path, OUTLINE_KEY);
    let warp = t.session.warp().map(SessionWarp::applied).or_else(|| super::held_warp(t, pv));
    let (map, bends): (Box<dyn Fn(Point) -> Option<Point>>, bool) = match warp {
        Some(w) => (
            Box::new(move |p| {
                let (x, y) = w.map(p.x, p.y);
                Some(Point::new(x, y))
            }),
            true,
        ),
        None => match t.doc_map() {
            Some(m) => (Box::new(move |p| m.apply_in_front(p)), false),
            None => {
                let h = t.session.homography()?;
                let rect: Rect = t.session.rect();
                (Box::new(move |p| h.apply_in_front(p, rect)), false)
            }
        },
    };
    // Free Transform Points (#13209): the box carries only the anchors it was opened on, so those
    // points go through its map here and the outline of the whole path is drawn where it then stands.
    let (source, map, bends) = match pv.path_points.as_deref() {
        Some(anchors) => (points_through_box(source, anchors, &*map), Box::new(stays_where_it_is) as Box<dyn Fn(Point) -> Option<Point>>, false),
        None => (source, map, bends),
    };
    let subpaths = source.subpaths.iter().flat_map(|sub| mapped_runs(&flatten(sub, bends), sub.closed, &*map)).collect();
    Some(EditPath::new(source.key, subpaths).colored(source.color))
}

/// The map of a point transform's outline: the points it leaves alone keep their place.
fn stays_where_it_is(p: Point) -> Option<Point> {
    Some(p)
}

/// Free Transform Points (#13209): `source` with the knots `anchors` names put where the box puts
/// them — each named knot's anchor and its own handles follow the map, every other point of the path
/// stays exactly where it is. A point the map sends behind a Distort's horizon keeps its place.
fn points_through_box(mut source: EditPath, anchors: &[[usize; 2]], map: &dyn Fn(Point) -> Option<Point>) -> EditPath {
    for &[sub, knot] in anchors {
        let Some(node) = source.subpaths.get_mut(sub).and_then(|sub| sub.knots.get_mut(knot)) else { continue };
        for p in [&mut node.anchor, &mut node.in_ctrl, &mut node.out_ctrl] {
            if let Some(q) = map(*p) {
                *p = q;
            }
        }
    }
    source
}

/// `sub`'s outline as points: each segment's start, and for a curved segment (or any segment when
/// `bends`, since the map then bends a straight one) points along it. An open subpath ends with
/// its last anchor.
fn flatten(sub: &EditSubpath, bends: bool) -> Vec<Point> {
    let n = sub.knots.len();
    let mut points = Vec::new();
    for (i, a) in sub.knots.iter().enumerate().take(sub.segment_count()) {
        let Some(b) = sub.knots.get((i + 1) % n) else { continue };
        points.push(a.anchor);
        let straight = a.out_ctrl == a.anchor && b.in_ctrl == b.anchor;
        if straight && !bends {
            continue;
        }
        let curve = CubicBez::new(a.anchor, a.out_ctrl, b.in_ctrl, b.anchor);
        points.extend((1..OUTLINE_STEPS).map(|k| curve.eval(k as f64 / OUTLINE_STEPS as f64)));
    }
    if !sub.closed
        && let Some(last) = sub.knots.last()
    {
        points.push(last.anchor);
    }
    points
}

/// `points` through `map` as corner-only subpaths: one closed subpath when every point maps and
/// the original was closed, else one open subpath per run of mapped points (a run of one point
/// draws nothing).
fn mapped_runs(points: &[Point], closed: bool, map: &dyn Fn(Point) -> Option<Point>) -> Vec<EditSubpath> {
    let mapped: Vec<Option<Point>> = points.iter().map(|p| map(*p)).collect();
    let corners = |run: &[Point]| run.iter().map(|p| Knot::corner(*p)).collect::<Vec<_>>();
    if closed && mapped.iter().all(Option::is_some) {
        let all: Vec<Point> = mapped.into_iter().flatten().collect();
        return vec![EditSubpath::new(corners(&all), true)];
    }
    let mut runs = Vec::new();
    let mut run: Vec<Point> = Vec::new();
    for p in mapped {
        match p {
            Some(p) => run.push(p),
            None => runs.push(std::mem::take(&mut run)),
        }
    }
    runs.push(run);
    runs.into_iter().filter(|run| run.len() >= 2).map(|run| EditSubpath::new(corners(&run), false)).collect()
}

/// Applying the open box moves the selection outline with it: `edit.transform` and
/// `edit.transform.warp` map it like the pixels, and Transform Selection's box maps it alone. Not a
/// path, Content-Aware Scale, a type layer's Warp Text or layers that all move whole (a shape,
/// #21860), which leave the selection alone.
fn carries_selection(app: &PhotocraftApp, t: &FreeTransform) -> bool {
    t.selection
        || (!crate::frame_tool::frame_transform(t)
            && t.path.is_none()
            && t.content_aware.is_none()
            && !(t.session.warp().is_some() && super::warps_type(app))
            && (t.target.is_some() || carries_layers_selection(app, t)))
}

/// Do the layers the box moves take the selection along (`transform_cmds::carries_selection`)? The
/// layers `edit.transform` gets: those listed, or the active one with its links; a warp moves the
/// active layer alone.
fn carries_layers_selection(app: &PhotocraftApp, t: &FreeTransform) -> bool {
    use photocraft_engine::transform_cmds::{box_targets, carries_selection};
    let Some(st) = app.session.active() else { return false };
    let ids: Vec<LayerId> = if t.session.warp().is_some() {
        vec![LayerId(t.layer)]
    } else if t.layers.is_empty() {
        box_targets(&st.doc, &[LayerId(t.layer)])
    } else {
        t.layers.iter().map(|&id| LayerId(id)).collect()
    };
    carries_selection(&st.doc, &ids)
}

/// Applying the open box moves the selection outline: Transform Selection's own box, or a box
/// that [carries the selection along](carries_selection). A path, Content-Aware Scale or Warp Text
/// leaves it where it is, so its edges stay snap targets.
pub(crate) fn moves_selection(app: &PhotocraftApp, t: &FreeTransform) -> bool {
    t.selection || carries_selection(app, t)
}

/// A transform of `document` is open that carries its selection along (#5297): the canvas traces
/// the whole outline, not only the part in view where it started, through [`selection_map`].
pub(crate) fn carries_selection_of(app: &PhotocraftApp, document: DocId) -> bool {
    matches!((&app.ui.transform, &app.transform_preview), (Some(t), Some(pv)) if pv.doc.id == document && carries_selection(app, t))
}

/// Where the open box puts the selection of `document` (#5297): the selection follows a move,
/// scale, rotation, skew, distort, perspective or warp while it is made, to where applying it
/// leaves it. `None` when no open transform carries that selection: the canvas shows it where it is.
/// A degenerate box maps nothing, so no outline shows.
pub(crate) fn selection_map(app: &PhotocraftApp, document: DocId) -> Option<PointMap<'_>> {
    if !carries_selection_of(app, document) {
        return None;
    }
    let t = app.ui.transform.as_ref()?;
    let held = app.transform_preview.as_ref().and_then(|pv| super::held_warp(t, pv));
    if let Some(w) = t.session.warp().map(SessionWarp::applied).or(held) {
        return Some(
            PointMap::new(move |p| {
                let (x, y) = w.map(p.x, p.y);
                Some(Point::new(x, y))
            })
            .bends(),
        );
    }
    let rect = t.session.rect();
    if t.placed.is_some() {
        return Some(match t.doc_map() {
            Some(m) => PointMap::new(move |p| m.apply_in_front(p)).bends(),
            None => PointMap::new(|_| None),
        });
    }
    Some(match t.session.homography() {
        Some(h) => PointMap::new(move |p| h.apply_in_front(p, rect)).bends(),
        None => PointMap::new(|_| None),
    })
}

#[cfg(test)]
#[path = "warp_grid_type_tests.rs"]
mod warp_grid_type_tests;

#[cfg(test)]
#[path = "context_menu_path_label_tests.rs"]
mod context_menu_path_label_tests;

#[cfg(test)]
#[path = "context_menu_entries_tests.rs"]
mod context_menu_entries_tests;

#[cfg(test)]
#[path = "smart_object_menu_tests.rs"]
mod smart_object_menu_tests;

#[cfg(test)]
#[path = "smart_object_warp_menu_tests.rs"]
mod smart_object_warp_menu_tests;

#[cfg(test)]
#[path = "../../free_transform_far_drag_tests.rs"]
mod free_transform_far_drag_tests;
