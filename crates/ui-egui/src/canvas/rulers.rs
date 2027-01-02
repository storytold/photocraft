//! View extras: rulers (⌘R), grid (⌘'), guides (⌘;) on the framework's `Rulers`, `CanvasGrid` and `Guides`. Guides
//! are dragged out of the rulers and moved with the Move tool (dropped off the document or on a ruler they go), and
//! every change runs as an undoable engine command (`view.newGuide` / `view.moveGuide` / `view.deleteGuide`).

use craft::behavior::kurbo::{Point, Rect as DocRect, Vec2};
use craft::behavior::{Axis, CanvasView, EditEvent, GesturePhase, RulerUnits, Ticks};
use craft::theme::Rgba;
use craft::ui::canvas::{Guide, GuideDrag, GuideKey, GuideLine, RulerText, Rulers};
use craft::ui::canvas_controls::{CanvasGrid, GridLine, Guides, GuidesOutput};
use craft::ui::contract::{Bind, Show as _};
use craft::ui::runtime::env::UnitKind;
use craft::ui::style::DataColor;
use egui::Color32;
use photocraft_color::{ColorMode, SampleType};
use photocraft_engine::prefs::{GuideLineStyle, GuidesGridAndSlices, LineStyle, UiDensity, Unit};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::document_display::CanvasHost;
use crate::canvas::tools::Family;
use crate::guide_select;
use crate::prefs::unit_kind;
use crate::state::Tool;

/// Every length unit, in the Preferences › Units & Rulers order.
const UNITS: [Unit; 7] = [Unit::Pixels, Unit::Inches, Unit::Centimeters, Unit::Millimeters, Unit::Points, Unit::Picas, Unit::Percent];

/// [`UNITS`] as the rulers' own units menu lists them.
static UNIT_KINDS: [UnitKind; 7] =
    [UnitKind::Pixels, UnitKind::Inches, UnitKind::Centimetres, UnitKind::Millimetres, UnitKind::Points, UnitKind::Picas, UnitKind::Percent];

/// Grid spacing in document pixels. Percentages use each axis's own extent.
pub(crate) fn grid_major_px(g: &GuidesGridAndSlices, dpi: f64, size: [f64; 2], ppi: f64) -> [f64; 2] {
    size.map(|extent| g.major_px(dpi, extent, ppi))
}

/// A `#rrggbb` preference colour.
fn pref_rgb(s: &str, fallback: [u8; 3]) -> [u8; 3] {
    photocraft_engine::prefs::parse_hex(s).map_or(fallback, |c| [c[0], c[1], c[2]])
}

/// The framework's line for a Guides, Grid & Slices line style.
fn guide_line(style: LineStyle) -> GuideLine {
    match style {
        LineStyle::Lines => GuideLine::Solid,
        LineStyle::Dashed => GuideLine::Dashed,
        LineStyle::Dots => GuideLine::Dots,
    }
}

/// Pixel-aligned grid styles are measured in RGB/8. Other documents keep the theme's grid.
fn grid_line(style: LineStyle, mode: ColorMode, depth: SampleType) -> GridLine {
    if (mode, depth) != (ColorMode::Rgb, SampleType::U8) {
        return GridLine::from(guide_line(style));
    }
    match style {
        LineStyle::Lines => GridLine::SolidWithPixelDashes,
        LineStyle::Dashed => GridLine::PixelDashes,
        LineStyle::Dots => GridLine::PixelCrossings,
    }
}

/// The measured #828282 style has separate subdivision and leading-edge inks.
fn grid_inks(line: GridLine, rgb: [u8; 3]) -> (Option<Color32>, Option<Color32>) {
    if rgb != [130; 3] {
        return (None, None);
    }
    match line {
        GridLine::SolidWithPixelDashes => (Some(Color32::from_gray(195)), Some(Color32::from_gray(86))),
        GridLine::PixelDashes => (Some(Color32::from_gray(195)), None),
        _ => (None, None),
    }
}

/// The framework's line for a guide style, which has no dots.
fn guide_style_line(style: GuideLineStyle) -> GuideLine {
    match style {
        GuideLineStyle::Lines => GuideLine::Solid,
        GuideLineStyle::Dashed => GuideLine::Dashed,
    }
}

fn orientation(vertical: bool) -> &'static str {
    if vertical { "vertical" } else { "horizontal" }
}

/// A vertical guide runs along the y axis, at an x position.
fn is_vertical(along: Axis) -> bool {
    along == Axis::Y
}

fn along(vertical: bool) -> Axis {
    if vertical { Axis::Y } else { Axis::X }
}

/// A guide position as the engine stores it.
fn round(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// A guide preference's colour and line.
type Look = ([u8; 3], GuideLine);

/// The Artboard and Inactive Artboard guide colours' default, Light Blue (#4a84ff).
const BOARD_GUIDE_RGB: [u8; 3] = [74, 132, 255];

/// The framework's line for an Artboard or Inactive Artboard guide style.
fn board_guide_line(style: GuideLineStyle) -> GuideLine {
    match style {
        GuideLineStyle::Lines => GuideLine::Solid,
        GuideLineStyle::Dashed => GuideLine::Dashed,
    }
}

/// The looks [`guides_of`] draws guides in: canvas guides in `canvas`, and on an artboard document (#8650) the active
/// board's guides in the Artboard preference and, with Show Inactive Artboard Guides on, the other boards' guides in the
/// Inactive Artboard preference.
struct Looks {
    canvas: Look,
    board: Look,
    /// `None` while Show Inactive Artboard Guides is off: guides on a board other than the active one are not drawn.
    inactive: Option<Look>,
}

impl Looks {
    fn new(g: &GuidesGridAndSlices, canvas: Look) -> Self {
        let board = (pref_rgb(&g.artboard_guide_color, BOARD_GUIDE_RGB), board_guide_line(g.artboard_guide_style));
        let inactive = g
            .show_inactive_artboard_guides
            .then(|| (pref_rgb(&g.inactive_artboard_guide_color, BOARD_GUIDE_RGB), board_guide_line(g.inactive_artboard_guide_style)));
        Self { canvas, board, inactive }
    }
}

/// A choice of the two kinds of guide: canvas guides, and artboard guides, which lie on an artboard (#26787).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct GuideKinds {
    pub(crate) canvas: bool,
    pub(crate) artboard: bool,
}

impl GuideKinds {
    const ALL: Self = Self { canvas: true, artboard: true };

    /// The kinds a document shows: View › Show › Canvas Guides and Artboard Guides, each under Guides and Extras.
    pub(crate) fn shown(app: &PhotocraftApp, doc: Option<photocraft_doc::DocId>) -> Self {
        let show = app.document_show(doc);
        let shown = |kind: bool| show.guides && app.ui.view.shows(kind);
        Self { canvas: shown(show.canvas_guides), artboard: shown(show.artboard_guides) }
    }

    /// The kinds that `guides` have on the artboards of `doc`.
    pub(crate) fn among(doc: &photocraft_doc::Document, guides: &photocraft_doc::Guides) -> Self {
        let boards = boards_of(doc, None);
        let any = |on_board: bool| positions(guides).any(|(vertical, position)| on_any(&boards, vertical, position) == on_board);
        Self { canvas: any(false), artboard: any(true) }
    }

    pub(crate) fn any(self) -> bool {
        self.canvas || self.artboard
    }

    fn includes(self, on_board: bool) -> bool {
        if on_board { self.artboard } else { self.canvas }
    }
}

/// Every guide as (vertical, position), the vertical ones first.
fn positions(guides: &photocraft_doc::Guides) -> impl Iterator<Item = (bool, f64)> + '_ {
    guides.vertical.iter().map(|&position| (true, position)).chain(guides.horizontal.iter().map(|&position| (false, position)))
}

/// Whether a guide at `position` belongs to the board `rect`: it falls strictly inside the board across the guide, as
/// Clear Selected Artboard Guides decides.
fn crosses(rect: &DocRect, vertical: bool, position: f64) -> bool {
    if vertical { rect.x0 < position && position < rect.x1 } else { rect.y0 < position && position < rect.y1 }
}

fn on_any(boards: &[(bool, DocRect)], vertical: bool, position: f64) -> bool {
    boards.iter().any(|(_, rect)| crosses(rect, vertical, position))
}

/// Shows the kind of the active document's guide just placed at, or moved to, `position`.
pub(crate) fn reveal_kind_at(app: &mut PhotocraftApp, vertical: bool, position: f64) {
    let Some(st) = app.session.active() else { return };
    let on_board = on_any(&boards_of(&st.doc, None), vertical, position);
    app.reveal_guide_kinds(GuideKinds { canvas: !on_board, artboard: on_board });
}

/// Runs `command`, which adds guides, and shows the kinds it added unless every guide is hidden.
pub(crate) fn run_adding_guides(app: &mut PhotocraftApp, command: &str, params: serde_json::Value) -> photocraft_engine::Result<serde_json::Value> {
    let before = app.session.active().map(|st| st.doc.guides.clone()).unwrap_or_default();
    let result = app.run_typed(command, params)?;
    if let Some(st) = app.session.active().filter(|st| GuideKinds::shown(app, Some(st.doc.id)).any()) {
        let mut added = st.doc.guides.clone();
        // The command adds its guides after those already there.
        added.vertical.drain(..before.vertical.len().min(added.vertical.len()));
        added.horizontal.drain(..before.horizontal.len().min(added.horizontal.len()));
        let kinds = GuideKinds::among(&st.doc, &added);
        app.reveal_guide_kinds(kinds);
    }
    Ok(result)
}

/// How the guide at `position` across a vertical (`vertical`) or horizontal guide is drawn among `boards` (each board's
/// rect, with whether it is the active one): its look and where it runs along its length, or `None` when it is not
/// drawn (#8650). A guide of a board ([`crosses`]) runs only across that board; the active board wins over the
/// others. A guide on no board is a canvas guide and runs across the whole view, as before. While no board is active
/// every guide looks like a canvas guide, but `kinds` still hides a board's guide by its own kind (#26787).
fn place(boards: &[(bool, DocRect)], kinds: GuideKinds, looks: &Looks, vertical: bool, position: f64) -> Option<(Look, Option<(f64, f64)>)> {
    if !kinds.includes(on_any(boards, vertical, position)) {
        return None;
    }
    let on = |rect: &DocRect| crosses(rect, vertical, position);
    let span = |rect: &DocRect| if vertical { (rect.y0, rect.y1) } else { (rect.x0, rect.x1) };
    if !boards.iter().any(|(active, _)| *active) {
        return Some((looks.canvas, None));
    }
    if let Some((_, rect)) = boards.iter().find(|(active, rect)| *active && on(rect)) {
        return Some((looks.board, Some(span(rect))));
    }
    match boards.iter().find(|(_, rect)| on(rect)) {
        Some((_, rect)) => looks.inactive.map(|look| (look, Some(span(rect)))),
        None => Some((looks.canvas, None)),
    }
}

/// The guides `rulers::show` hands to `Guides`: `list` (the document's, or a dialog's preview) keyed with
/// [`guide_select::key`], placed among `boards` by [`place`] (none for a preview: every guide a canvas guide), each in
/// its own colour or its look's. A guide that is not drawn (`kinds` hides it too) is left out, so it takes no click and
/// no drag.
fn guides_of(list: &photocraft_doc::Guides, kinds: GuideKinds, looks: &Looks, boards: &[(bool, DocRect)], locked: bool) -> Vec<Guide> {
    let mut out = Vec::with_capacity(list.vertical.len() + list.horizontal.len());
    let stored_color = list.color_lookup();
    for (vertical, positions) in [(true, &list.vertical), (false, &list.horizontal)] {
        for (index, &position) in positions.iter().enumerate() {
            let Some(((color, line), span)) = place(boards, kinds, looks, vertical, position) else { continue };
            let [r, g, b] = stored_color(vertical, position).unwrap_or(color);
            let mut guide = Guide::new(guide_select::key(vertical, index), along(vertical), position);
            guide.span = span;
            guide.color = Some(Rgba::rgb(r, g, b));
            guide.line = line;
            guide.locked = locked;
            out.push(guide);
        }
    }
    out
}

/// Whether the active document's guide of an orientation at `position` is drawn, as [`show`] places it: a guide of a
/// hidden kind, or on an inactive board while Show Inactive Artboard Guides is off, is not drawn and cannot stay
/// selected.
pub(crate) fn is_drawn(app: &PhotocraftApp, vertical: bool, position: f64) -> bool {
    let Some(st) = app.session.active() else { return false };
    let looks = document_looks(&app.session.prefs().guides_grid_and_slices);
    let kinds = GuideKinds::shown(app, Some(st.doc.id));
    place(&boards_of(&st.doc, st.active_layer), kinds, &looks, vertical, position).is_some()
}

/// The looks of the document's own guides.
fn document_looks(g: &GuidesGridAndSlices) -> Looks {
    Looks::new(g, (pref_rgb(&g.guide_color, [74, 255, 255]), guide_style_line(g.guide_style)))
}

/// The colour [`show`] draws a guide of `doc` in when it has no colour of its own, as a function of (vertical, position):
/// its look's, so the Artboard or Inactive Artboard preference for a guide on an artboard and the Guides preference
/// otherwise. A guide that is not drawn (an inactive board's while Show Inactive Artboard Guides is off) has the Guides
/// preference's. The preferences and the boards are read once, however many guides the function is asked about.
pub(crate) fn unstored_guide_rgb(app: &PhotocraftApp, doc: &photocraft_doc::Document) -> impl Fn(bool, f64) -> [u8; 3] {
    let looks = document_looks(&app.session.prefs().guides_grid_and_slices);
    let active_layer = app.session.documents().iter().find(|st| st.doc.id == doc.id).and_then(|st| st.active_layer);
    let boards = boards_of(doc, active_layer);
    move |vertical, position| match place(&boards, GuideKinds::ALL, &looks, vertical, position) {
        Some(((rgb, _), _)) => rgb,
        None => looks.canvas.0,
    }
}

/// A guide of the document as [`show`] draws it.
pub(crate) struct DrawnGuide {
    /// The axis it runs along.
    pub(crate) along: Axis,
    pub(crate) position: f64,
    /// The length it is drawn over; `None` across the whole view.
    pub(crate) extent: Option<(f64, f64)>,
}

/// The guides of `doc` of the shown `kinds` drawn while `active_layer` is active, as [`show`] places them. Snapping
/// pulls to these (#27081).
pub(crate) fn drawn_guides(
    doc: &photocraft_doc::Document,
    active_layer: Option<photocraft_doc::LayerId>,
    kinds: GuideKinds,
    g: &GuidesGridAndSlices,
) -> Vec<DrawnGuide> {
    let (boards, looks) = (boards_of(doc, active_layer), document_looks(g));
    let placed = |vertical: bool, position: f64| {
        place(&boards, kinds, &looks, vertical, position).map(|(_, extent)| DrawnGuide { along: along(vertical), position, extent })
    };
    let vertical = doc.guides.vertical.iter().filter_map(|x| placed(true, *x));
    vertical.chain(doc.guides.horizontal.iter().filter_map(|y| placed(false, *y))).collect()
}

/// The artboards of `doc` as (active, rect): the board of `active_layer` is the active one, as the canvas's page frames
/// mark it (`artboard_ui::pages`).
fn boards_of(doc: &photocraft_doc::Document, active_layer: Option<photocraft_doc::LayerId>) -> Vec<(bool, DocRect)> {
    let active = active_layer.and_then(|id| doc.artboard_of(id));
    doc.artboards()
        .into_iter()
        .map(|(id, _, board)| {
            let r = board.rect;
            (active == Some(id), DocRect::new(f64::from(r.x0), f64::from(r.y0), f64::from(r.x1), f64::from(r.y1)))
        })
        .collect()
}

/// Whether `tool` takes guides with the platform command key held: the selection tools and every tool on which ⌘ is
/// the Move tool (`tools::takes_command_stand_in`), not while a lasso outline is open, Free Transform runs or type
/// is being edited. A tool's own drag holds the pointer, so the guides get no press during one.
pub(crate) fn moves_with_command(app: &PhotocraftApp, tool: Tool) -> bool {
    let takes = crate::canvas::tools::takes_command_stand_in(tool) || crate::canvas::tools::family(tool) == Family::Selection;
    let idle = !app.canvas_tools.selection.outline_open() && app.ui.transform.is_none() && app.ui.text_edit.is_none();
    takes && idle
}

/// The units document `idx`'s canvas measures in along X and Y: the Units & Rulers unit at the document's resolution,
/// Percent against its width and height. The rulers count, label and snap in them; without them the canvas measures in
/// pixels whatever the unit (#22160).
pub(crate) fn texts(app: &PhotocraftApp, idx: usize) -> Option<(RulerText, RulerText)> {
    texts_in(app, idx, None)
}

/// [`texts`] for the rulers of the canvas shown in `view`: the left one leaves its numbers in view room.
pub(crate) fn texts_in(app: &PhotocraftApp, idx: usize, view: Option<&CanvasView>) -> Option<(RulerText, RulerText)> {
    let doc = &app.session.documents().get(idx)?.doc;
    let ur = &app.session.prefs().units_and_rulers;
    let (unit, dpi, ppi) = (ur.rulers, f64::from(doc.resolution_dpi), ur.point_size.per_inch());
    let per_px = |extent: f64| unit.from_px(1.0, dpi, extent, ppi);
    let text = |per_px: f64, ticks: Ticks| RulerText::new(RulerUnits::new(per_px, ticks), unit_kind(unit));
    let (across, down) = (per_px(f64::from(doc.size.width)), per_px(f64::from(doc.size.height)));
    let digits = whole_digits(farthest_down(doc, view) * down);
    Some((text(across, ticks::<ACROSS, false>(unit)), text(down, left_ticks(unit, digits, larger_text(app)))))
}

/// The least distance between two labelled ticks, in screen points: at 100 % a 300 ppi document is labelled every
/// 50 px, 1 in, 1 cm, 5 mm, 12 pt and 1 pica (#26013).
const LABEL_GAP: f64 = 40.0;
/// How wide one unit must be on screen before its labels step in fractions of it: below this an inch, a centimetre
/// or a pica is labelled whole, as at 100 %.
const FRACTIONS_FROM: f64 = 8.0 * LABEL_GAP;
/// The `DIGITS` of [`ticks`] for numbers written across.
const ACROSS: u32 = 0;

/// The farthest a point of `doc`, or of what `view` shows, lies above or below the zero point, in document pixels.
fn farthest_down(doc: &photocraft_doc::Document, view: Option<&CanvasView>) -> f64 {
    let [x, y] = doc.ruler_origin;
    let shown = view.map(|view| view.level(Point::new(x, y))).map(|level| [level.rect.left_top(), level.rect.left_bottom()].map(|at| level.to_doc(at).y));
    let ends = [0.0, f64::from(doc.size.height)].into_iter().chain(shown.into_iter().flatten());
    ends.map(|end| (end - y).abs()).fold(0.0, f64::max)
}

/// The digits of the whole part of `value`.
fn whole_digits(value: f64) -> u32 {
    value.max(1.0).log10().floor() as u32 + 1
}

/// Whether the interface's text is larger than by default.
fn larger_text(app: &PhotocraftApp) -> bool {
    let interface = &app.session.prefs().interface;
    interface.density == UiDensity::Comfortable || crate::theme::font_scale(interface.ui_font_size) > 1.0
}

/// The left ruler stacks the characters of a number, so its labels stand further apart the more `digits` they have
/// (#26874).
fn left_ticks(unit: Unit, digits: u32, larger_text: bool) -> Ticks {
    if larger_text { stacked_ticks::<true>(unit, digits) } else { stacked_ticks::<false>(unit, digits) }
}

fn stacked_ticks<const LARGER_TEXT: bool>(unit: Unit, digits: u32) -> Ticks {
    match digits {
        1 => ticks::<1, LARGER_TEXT>(unit),
        2 => ticks::<2, LARGER_TEXT>(unit),
        3 => ticks::<3, LARGER_TEXT>(unit),
        4 => ticks::<4, LARGER_TEXT>(unit),
        5 => ticks::<5, LARGER_TEXT>(unit),
        6 => ticks::<6, LARGER_TEXT>(unit),
        _ => ticks::<7, LARGER_TEXT>(unit),
    }
}

/// How the rulers step their labels in `unit` (#26013): pixels in whole 1, 2, 5 × 10ⁿ; points in multiples of 12
/// (and 6, 3, 2, 1 when zoomed in); the other units in whole 1, 2, 5 × 10ⁿ, in fractions only once one unit is wider
/// than [`FRACTIONS_FROM`]. Guides snap to the same ticks with Shift. `DIGITS` is the most a stacked number has
/// before its decimals, or [`ACROSS`].
fn ticks<const DIGITS: u32, const LARGER_TEXT: bool>(unit: Unit) -> Ticks {
    match unit {
        Unit::Pixels => Ticks::Custom(|scale| pixel_step(scale, label_gap::<DIGITS, LARGER_TEXT>)),
        Unit::Points => Ticks::Custom(|scale| point_step(scale, label_gap::<DIGITS, LARGER_TEXT>)),
        Unit::Picas => Ticks::Custom(|scale| pica_step(scale, label_gap::<DIGITS, LARGER_TEXT>)),
        _ => Ticks::Custom(|scale| unit_step(scale, label_gap::<DIGITS, LARGER_TEXT>)),
    }
}

/// The least distance between two ticks labelled every `step` units, in screen points.
fn label_gap<const DIGITS: u32, const LARGER_TEXT: bool>(step: f64) -> f64 {
    if DIGITS == ACROSS {
        return LABEL_GAP;
    }
    let decimals = *RulerUnits::new(1.0, Ticks::decimal(false)).label_decimals(step).end();
    let point = usize::from(decimals > 0);
    stack_height(DIGITS as usize + point + decimals, LARGER_TEXT).max(LABEL_GAP)
}

/// The room `characters` take one under the other, set as close as they stay clear of each other, in screen points.
fn stack_height(characters: usize, larger_text: bool) -> f64 {
    let (first, next) = if larger_text { (22.0, 11.5) } else { (15.3, 8.4) };
    first + next * (characters - 1) as f64
}

/// 1, 2, 5 × 10ⁿ for n from 0 up.
fn whole_steps() -> impl Iterator<Item = f64> {
    (0..=12).flat_map(|e| [1.0, 2.0, 5.0].map(|m| m * 10f64.powi(e)))
}

/// 1, 2, 2.5, 5 × 10ⁿ for n below 0: the fractions the rulers labelled in before (`Ticks::decimal`).
fn fraction_steps() -> impl Iterator<Item = f64> {
    (-6..0).flat_map(|e| [1.0, 2.0, 2.5, 5.0].map(|m| m * 10f64.powi(e)))
}

/// The first of `steps` (units) at least its `gap` wide when a unit is `points_per_unit` points; `None` when
/// none is, or the scale is no number.
fn first_wide(points_per_unit: f64, gap: fn(f64) -> f64, steps: impl Iterator<Item = f64>) -> Option<f64> {
    (points_per_unit.is_finite() && points_per_unit > 0.0).then_some(())?;
    steps.into_iter().find(|step| *step * points_per_unit >= gap(*step))
}

/// A whole step, or a fraction of the unit once it is wider than [`FRACTIONS_FROM`].
fn decimal_step(points_per_unit: f64, gap: fn(f64) -> f64) -> f64 {
    let fraction = (points_per_unit > FRACTIONS_FROM).then(|| first_wide(points_per_unit, gap, fraction_steps())).flatten();
    fraction.or_else(|| first_wide(points_per_unit, gap, whole_steps())).unwrap_or(1.0)
}

fn pixel_step(points_per_unit: f64, gap: fn(f64) -> f64) -> (f64, u32) {
    (first_wide(points_per_unit, gap, whole_steps()).unwrap_or(1.0), 10)
}

fn unit_step(points_per_unit: f64, gap: fn(f64) -> f64) -> (f64, u32) {
    (decimal_step(points_per_unit, gap), 10)
}

/// Points: 1, 2, 3, 6, 12, 24, 36, 72, then 144 × 1, 2, 5 × 10ⁿ; a step of 6 or more is cut in sixths.
fn point_step(points_per_unit: f64, gap: fn(f64) -> f64) -> (f64, u32) {
    if points_per_unit > FRACTIONS_FROM {
        return unit_step(points_per_unit, gap);
    }
    let ladder = [1.0, 2.0, 3.0, 6.0, 12.0, 24.0, 36.0, 72.0].into_iter().chain(whole_steps().map(|step| step * 144.0));
    let step = first_wide(points_per_unit, gap, ladder).unwrap_or(1.0);
    (step, if step >= 6.0 { 6 } else { 10 })
}

/// Picas: as the other units, with a whole pica cut in sixths (2 pt).
fn pica_step(points_per_unit: f64, gap: fn(f64) -> f64) -> (f64, u32) {
    let step = decimal_step(points_per_unit, gap);
    (step, if step == 1.0 { 6 } else { 10 })
}

/// The rulers of document `host.idx`'s canvas, which the canvas shows along its top and left edges while View >
/// Rulers is on: the view lies inside them. Give the document's committed zero point to the ruler, which keeps the
/// drag proposal between passes until [`run_rulers`] applies its completed edit. Only the active canvas takes the pointer.
/// A right-click on the corner opens no menu (either ruler still opens the units menu), and the pointer over the
/// rulers and the corner is the plain arrow, as in the reference application (#19590). A double press on either ruler
/// opens its Preferences page ([`run_rulers`]); while [`modal_edit`] holds the canvas it still places a guide.
pub(crate) fn strips(app: &PhotocraftApp, host: CanvasHost) -> Option<Rulers<'static>> {
    let doc = &app.session.documents().get(host.idx)?.doc;
    let zero = Point::new(doc.ruler_origin[0], doc.ruler_origin[1]);
    let primary = app.session.active_index() == Some(host.idx);
    app.ui.extras.rulers.then(|| {
        Rulers::new("Rulers", Bind::given(zero))
            .interactive(primary)
            .units(&UNIT_KINDS[..])
            .corner_menu(false)
            .arrow_pointer(true)
            .double_press_guide(modal_edit(app))
    })
}

/// Whether an edit that waits for its commit or cancel holds the canvas: text, a transform (Transform Symmetry's box
/// too) or warp, a crop, or strokes of the Remove tool.
fn modal_edit(app: &PhotocraftApp) -> bool {
    let ui = &app.ui;
    ui.text_edit.is_some()
        || ui.transform.is_some()
        // A large layer's box still being prepared.
        || app.transform_preparing.is_some()
        || ui.type_transform.is_some()
        || ui.cam_transform.is_some()
        || app.distort.active()
        || crate::crop_ui::pending(app)
        || crate::perspective_crop_ui::pending(app)
        || crate::retouch_ui::bar::strokes_wait(app)
}

/// Whether the primary button went down this pass over the top or left ruler strip of the canvas shown over `canvas`,
/// or is held from a press that began there. The rulers report their guide only from inside the canvas's pass, after
/// the canvas's snap is built, and a double press on a strip that places a guide (see [`strips`]) commits it in that
/// first pass with no drag before it, so the snap reads this to know a guide is placed. A press on the corner is the
/// zero point's, not a guide's.
pub(crate) fn strip_pressed(ui: &egui::Ui, canvas: egui::Rect) -> bool {
    let (top, left, _corner) = Rulers::strips(ui, canvas);
    let ctx = ui.ctx();
    let to_viewport = ctx.layer_transform_to_global(ui.layer_id()).unwrap_or_default();
    let pressed = ctx.input(|i| {
        let pointer = &i.pointer;
        if pointer.primary_pressed() {
            pointer.latest_pos()
        } else if pointer.primary_down() {
            pointer.press_origin()
        } else {
            None
        }
    });
    pressed.is_some_and(|at| {
        let at = to_viewport.inverse() * at;
        top.contains(at) || left.contains(at)
    })
}

/// The pointer while a guide is dragged out of a ruler: the double arrow across it, following the direction Alt turns
/// it to. The rulers keep the arrow with `arrow_pointer` and nothing else sets a pointer for such a drag over the
/// canvas. `drag` is what the rulers reported for the pass, `view` the canvas's view.
pub(crate) fn guide_pointer(ctx: &egui::Context, view: &craft::behavior::CanvasView, drag: Option<GuideDrag>) {
    use craft::behavior::geometry::motion_across;
    use craft::behavior::{CursorPriority, resize_cursor};
    if let Some(drag) = drag.filter(|drag| matches!(drag.phase, GesturePhase::Begin | GesturePhase::Update)) {
        craft::ui::runtime::cursor::request(ctx, resize_cursor(view, motion_across(drag.along)).into(), CursorPriority::Drag);
    }
}

/// The pointer while the zero point is dragged out of the corner: the crosshair, from the drag's start to the button's
/// release. `canvas` is the rect the rulers were shown at, whose top left square (up to where the view lies) is the
/// corner. Read the pointer so the cursor also follows passes with no new zero-point edit event.
pub(crate) fn zero_pointer(ctx: &egui::Context, canvas: egui::Rect, rulers: &craft::ui::canvas::RulersOutput) {
    use craft::behavior::{CursorIcon, CursorPriority};
    let corner = egui::Rect::from_min_max(canvas.min, rulers.content_rect().min);
    let dragging =
        ctx.input(|i| i.pointer.primary_down() && i.pointer.is_decidedly_dragging() && i.pointer.press_origin().is_some_and(|at| corner.contains(at)));
    if dragging {
        craft::ui::runtime::cursor::request(ctx, CursorIcon::Crosshair.into(), CursorPriority::Drag);
    }
}

/// The view extras of document `host.idx`'s canvas, in the canvas body after the selection overlay and before the
/// tools: the grid and the guides, with every edit run as its engine command. Only the active document's
/// canvas takes the pointer; another tile or window shows them as they are. Returns the guides' output, which
/// `canvas_tool_menu::run` reads for the guide menu.
pub(crate) fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui, host: CanvasHost, ruler: Option<GuideDrag>) -> Option<GuidesOutput> {
    let st = app.session.documents().get(host.idx)?;
    let doc = &st.doc;
    let primary = app.session.active_index() == Some(host.idx);
    // A guide let go over the status bar is let go off the canvas, though the view goes on under the bar.
    let content = super::document_display::above_status(ui, ui.max_rect());
    let prefs = app.session.prefs();
    let g = &prefs.guides_grid_and_slices;
    let ppi = prefs.units_and_rulers.point_size.per_inch();
    let (w, h) = (f64::from(doc.size.width), f64::from(doc.size.height));
    let zero = Point::new(doc.ruler_origin[0], doc.ruler_origin[1]);
    let page = DocRect::new(0.0, 0.0, w, h);

    if app.grid_visible(Some(doc.id)) {
        let preview = crate::prefs_ui::overlay_preview(app);
        let grid = preview.as_ref().unwrap_or(g);
        let major = grid_major_px(grid, f64::from(doc.resolution_dpi.max(1.0)), [w, h], ppi);
        let [r, gr, b] = pref_rgb(&grid.grid_color, [130, 130, 130]);
        let line = grid_line(grid.grid_style, doc.mode, doc.depth);
        let (minor, leading_edge) = grid_inks(line, [r, gr, b]);
        let mut control = CanvasGrid::new("Grid")
            .spacing(Vec2::new(major[0], major[1]))
            .subdivisions(grid.subdivisions.max(1))
            .origin(zero)
            .bounds(page)
            .color(DataColor::new(Color32::from_rgb(r, gr, b)))
            .line(line);
        if let Some(color) = minor {
            control = control.minor_color(DataColor::new(color));
        }
        if let Some(color) = leading_edge {
            control = control.leading_edge_color(DataColor::new(color));
        }
        control.show_at(ui, content);
    }

    // New Guide's edit preview, else Guide Layout's, else the document's guides. Guides show while a preview is open
    // even with View › Show › Guides off; a preview only draws.
    let edit_preview = crate::new_guide_ui::edit_preview(app, doc);
    let layout_preview = crate::guide_layout_ui::preview(app, doc);
    let previewing = edit_preview.is_some() || layout_preview.is_some();
    let preference = pref_rgb(&g.guide_color, [74, 255, 255]);
    let (list, color) = match (edit_preview, layout_preview.as_ref()) {
        (Some(list), _) => (list, preference),
        (None, Some((list, c))) => (list, [c.r(), c.g(), c.b()]),
        (None, None) => (&doc.guides, preference),
    };
    // Each kind follows its own View › Show entry (#26787); the same kinds decide which guides take clicks and snap.
    let kinds = if previewing { GuideKinds::ALL } else { GuideKinds::shown(app, Some(doc.id)) };
    // A guide dragged out of a ruler is placed with the guides hidden, and placing it shows its kind.
    if !kinds.any() && ruler.is_none() {
        return None;
    }
    // The document's guides on an artboard document draw on their boards (#8650); a preview's draw as canvas guides.
    let boards = if previewing { Vec::new() } else { boards_of(doc, st.active_layer) };
    let looks = Looks::new(g, (color, guide_style_line(g.guide_style)));
    let shown = guides_of(list, kinds, &looks, &boards, app.ui.extras.lock_guides);
    // The selected guides, each found by its position in the list shown, the first-selected one first (the guides'
    // Delete key removes it); none while New Guide edits a guide.
    let selected: Vec<GuideKey> = if edit_preview.is_some() { Vec::new() } else { guide_select::selected_all(app) }
        .into_iter()
        .filter_map(|(vertical, index)| {
            let positions = if vertical { &doc.guides.vertical } else { &doc.guides.horizontal };
            let position = *positions.get(index)?;
            shown.iter().find(|guide| is_vertical(guide.along) == vertical && guide.position == position).map(|guide| guide.key)
        })
        .collect();
    let takes = primary && !previewing && guide_select::interactive(app);
    let tool = app.ui.tool;
    // The engine applies the guide edit on commit. The widget keeps the live proposal across frames.
    let mut guides = Guides::new("Guides", host.canvas_id(), Bind::given(shown.clone()))
        // Dashed Lines, as measured in the reference application: one screen pixel on, one off; the gaps show the
        // image on the canvas and are black on the pasteboard (#18989).
        .pixel_dash_gap((page, Color32::BLACK))
        .interactive(takes && tool == Tool::Move)
        // PLAN: the sheet makes the selection tools `interactive`; they take guides only with ⌘ held, as
        // `command_guide_at` had it, so a plain marquee drag over a guide still draws a marquee.
        // No bounds: a guide released on the pasteboard stays there (#19582); only a release off the canvas body,
        // over a ruler, removes it.
        .moves_with_command(takes && tool != Tool::Move && moves_with_command(app, tool));
    if !selected.is_empty() {
        guides = guides.selected_guides(&selected);
    }
    let output = guides.show_at(ui, content);
    // The rulers place a new guide anywhere in the view, so one let go below the canvas is dropped here.
    let below = ruler.is_some() && ui.input(|input| input.pointer.latest_pos()).is_some_and(|at| at.y > content.bottom());
    // A preview's guides are not the document's: nothing they report is an edit.
    if primary && !previewing && !below {
        let ctx = ui.ctx().clone();
        run_guides(app, &ctx, &shown, &output);
    }
    Some(output)
}

/// The rulers' zero point and unit pick, as engine commands, and the Units & Rulers page a double press on a ruler opens.
pub(crate) fn run_rulers(app: &mut PhotocraftApp, rulers: &craft::ui::canvas::RulersOutput) {
    let result = match rulers.zero.events.ended() {
        // A double click on the corner and the menu's Reset Zero Point set the origin back.
        Some(EditEvent::Set { after, .. }) if *after == Point::ZERO => app.run("view.resetRulerOrigin", json!({})).map(drop),
        Some(EditEvent::Commit { after, .. } | EditEvent::Set { after, .. }) => {
            app.run("view.setRulerOrigin", json!({"x": round(after.x), "y": round(after.y)})).map(drop)
        }
        _ => Ok(()),
    };
    if let Err(e) = result {
        app.ui.status = e;
    }
    if let Some(unit) = rulers.unit_picked.and_then(|kind| UNITS.into_iter().find(|&u| unit_kind(u) == kind)) {
        let _ = app.run("prefs.set", json!({"path": "unitsAndRulers.rulers", "value": unit.name()}));
    }
    if rulers.double_pressed.is_some() {
        let ctx = app.ctx().clone();
        if let Err(e) = crate::menus::invoke(app, &ctx, "edit.preferences.unitsAndRulers", json!({})) {
            app.ui.status = e;
        }
    }
}

/// The guides' edit, selection and clicks as engine commands and the app's guide selection. `shown` is the list the
/// guides were given: only its keys decode to a document guide, and a committed guide with another key is the one a
/// ruler drag created. The guides report an edit, a click or a selection only in the pass that took the input, so a
/// second pass of a frame runs nothing again. A click with no drag commits nothing: it only selects (or, with ⌥, turns;
/// with ⌥⇧ and the Move tool, adds to the selection, #30846).
fn run_guides(app: &mut PhotocraftApp, ctx: &egui::Context, shown: &[Guide], output: &GuidesOutput) {
    let passed = |key: GuideKey| shown.iter().find(|guide| guide.key == key);
    // Where the selection lands after the commands ran: (vertical, position). A guide the commands placed is at its
    // rounded position; one they left alone keeps the document's own.
    let select_at = |after: &[Guide], key: GuideKey| {
        let guide = after.iter().find(|guide| guide.key == key)?;
        let unchanged = passed(key).is_some_and(|before| before.position == guide.position && before.along == guide.along);
        Some((is_vertical(guide.along), if unchanged { guide.position } else { round(guide.position) }))
    };
    let committed = output.edit.events.committed();
    // Whether several guides were selected before this pass's commands ran: a drag of one of them moves only it and
    // leaves none selected, as measured.
    let several = guide_select::selected_all(app).len() > 1;
    // ⌥⇧ adds to the selection with the Move tool (as measured); with the other tools that take guides, ⌥ still turns.
    let move_tool = app.ui.tool == Tool::Move;
    let adds = |mods: craft::keymap::Mods| move_tool && mods.alt && mods.shift;
    let press_adds = adds(craft::ui::runtime::pointer::mods(ctx));
    // Whether a command of this pass's commit was refused: the guides did not change, so the selection stays.
    let mut refused = false;
    if let Some(after) = committed {
        let mut status = Ok(());
        // A drag moves one guide and a delete removes one, so a commit carries one change; deletions run from the
        // highest index so the ones before keep their numbers.
        for guide in after {
            let Some(before) = passed(guide.key) else { continue };
            if before.position != guide.position || before.along != guide.along {
                let (vertical, index) = guide_select::unkey(guide.key);
                let params = json!({
                    "orientation": orientation(vertical),
                    "index": index,
                    "position": round(guide.position),
                    "toOrientation": orientation(is_vertical(guide.along)),
                });
                let moved = app.run("view.moveGuide", params).map(drop);
                if moved.is_ok() {
                    // A guide moved onto or off a board stays shown.
                    reveal_kind_at(app, is_vertical(guide.along), round(guide.position));
                }
                status = status.and(moved);
            }
        }
        let mut gone: Vec<(bool, usize)> = shown.iter().filter(|g| !after.iter().any(|a| a.key == g.key)).map(|g| guide_select::unkey(g.key)).collect();
        gone.sort_by_key(|a| std::cmp::Reverse(a.1));
        for (vertical, index) in gone {
            status = status.and(app.run("view.deleteGuide", guide_select::delete_params(vertical, index)).map(drop));
        }
        for guide in after.iter().filter(|guide| passed(guide.key).is_none()) {
            let params = json!({"orientation": orientation(is_vertical(guide.along)), "position": round(guide.position)});
            status = status.and(app.run("view.newGuide", params).map(drop));
            // A guide placed out of a ruler shows its kind.
            app.ui.view.extras = true;
            reveal_kind_at(app, is_vertical(guide.along), round(guide.position));
        }
        if let Err(e) = status {
            refused = true;
            app.ui.status = e;
        }
    }
    match output.select {
        // A drag of one of several selected guides leaves none selected; a refused one changed nothing and keeps them.
        Some(Some(_)) if committed.is_some() && several => {
            if !refused {
                guide_select::clear(app);
            }
        }
        Some(Some(key)) if committed.is_none() && passed(key).is_some() => {
            let (vertical, index) = guide_select::unkey(key);
            match output.clicked {
                // A click: the modifiers held then decide. With the Move tool, ⌥⇧ (⌘ may be held too) adds the guide to
                // the selection.
                Some((_, mods, _)) if adds(mods) => guide_select::add(app, vertical, index),
                Some(_) => guide_select::select(app, vertical, index),
                // The press: ⌥⇧ adds at once; a press on one of several keeps them (it may start a drag of it, and a
                // click without ⌥⇧ then selects only it).
                None if press_adds => guide_select::add(app, vertical, index),
                None if guide_select::is_one_of_several(app, vertical, index) => {}
                None => guide_select::select(app, vertical, index),
            }
        }
        Some(Some(key)) => {
            if let Some((vertical, position)) = select_at(committed.map_or(shown, |after| after.as_slice()), key) {
                select_position(app, vertical, position);
            }
        }
        Some(None) => guide_select::clear(app),
        None => {}
    }
    // ⌥-click turns the guide at its own number (a vertical guide at x 800 becomes a horizontal one at y 800, wherever
    // along it the click lands), with the same History operation as a drag; the turned guide stays selected. With ⌘ held
    // too, as measured for the Move tool, no guide is selected afterwards (#29718). With the Move tool, ⌥⇧ adds the guide
    // to the selection instead (above).
    if let Some((key, mods, position)) =
        output.clicked.filter(|(_, mods, _)| mods.alt && !adds(*mods)).and_then(|(key, mods, _)| Some((key, mods, passed(key)?.position)))
    {
        let deselect = mods.cmd && move_tool;
        let (vertical, index) = guide_select::unkey(key);
        let params = json!({"orientation": orientation(vertical), "index": index, "toOrientation": orientation(!vertical), "position": position});
        match app.run("view.moveGuide", params) {
            Ok(_) => {
                reveal_kind_at(app, !vertical, position);
                if deselect {
                    guide_select::clear(app);
                } else {
                    select_position(app, !vertical, position);
                }
            }
            Err(e) => app.ui.status = e,
        }
    }
    if output.double_clicked.is_some_and(|key| passed(key).is_some())
        && let Err(e) = crate::menus::invoke(app, ctx, "edit.preferences.guidesGridAndSlices", json!({}))
    {
        app.ui.status = e;
    }
}

/// Selects the active document's guide of an orientation at `position`, if there is one.
fn select_position(app: &mut PhotocraftApp, vertical: bool, position: f64) {
    let index = app.session.active().and_then(|st| {
        let list = if vertical { &st.doc.guides.vertical } else { &st.doc.guides.horizontal };
        list.iter().position(|p| *p == position)
    });
    if let Some(index) = index {
        guide_select::select(app, vertical, index);
    }
}

#[cfg(test)]
mod grid_styles_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod guide_dashed_style_tests;

#[cfg(test)]
#[path = "guide_alt_click_flip_tests.rs"]
mod guide_alt_click_flip_tests;

#[cfg(test)]
#[path = "artboard_guides_tests.rs"]
mod artboard_guides_tests;

#[cfg(test)]
#[path = "rulers_double_click_prefs_tests.rs"]
mod rulers_double_click_prefs_tests;
