use craft::behavior::geometry::OutlineDraft;
use craft::behavior::kurbo::Rect;
use craft::behavior::{EditEvent, IconId};
use craft::color_ui::ui::Paint;
use craft::draw::ui::pen::PathOptionsPopover;
use craft::draw::ui::shape::{self as fw, Arrowheads, ArrowheadsPopover, ShapePanel, VectorMode, VectorModeSelect};
use craft::theme::Srgba;
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _, SideLabel, bind_tracked, clicked};
use craft::ui::display::{Divider, Elide, Text};
use craft::ui::form::Field;
use craft::ui::layout_components::Row;
use craft::ui::runtime::env::{Label, UnitKind};
use craft::ui::text::NumberField;
use photocraft_engine::presets::PresetsExt;

use super::path_menus::{path_alignment_menu, path_arrangement_menu, path_operations_menu};
use super::path_ops::{active_path_name, indexed_document};
use super::shapes::is_shape_tool;
use super::{LayerContent, PhotocraftApp, Tool, Value, copy_arrow_to_tool_defaults, json};
use crate::history_keys;

// ---------------------------------------------------------------------------------------------
// Options bars

/// The popover flags of the bar, kept by the framework per viewer.
#[derive(Clone, Copy, Default)]
struct BarOpen {
    path_options: bool,
    arrows: bool,
    box_gear: bool,
    /// The tool the bar last showed: another one starts with its gear closed.
    tool: Option<Tool>,
}

/// A label from a translated string.
fn label(text: &str) -> Label {
    Label::from(text.to_string())
}

/// The document's pixels per inch, which sizes lengths typed in inches or points.
fn document_ppi(app: &PhotocraftApp) -> f64 {
    app.session.active().map_or(72.0, |st| f64::from(st.doc.resolution_dpi))
}

/// A line of muted help text in the bar. It stays one line, cut at the end when the bar runs out of room: a
/// wrapped hint makes the bar's line taller than the shell's options slot (#21965).
fn hint(ui: &mut egui::Ui, text: &str) {
    Text::new(label(text)).elide(Elide::End).show(ui);
}

const PEN_MODES: [(VectorMode, bool); 3] = [(VectorMode::Shape, true), (VectorMode::Path, true), (VectorMode::Pixels, false)];
const OTHER_PEN_MODES: [(VectorMode, bool); 2] = [(VectorMode::Path, true), (VectorMode::Shape, true)];
const SHAPE_TOOL_MODES: [(VectorMode, bool); 2] = [(VectorMode::Shape, true), (VectorMode::Path, true)];
/// While the Quick Mask or an alpha channel is edited there is no shape layer to draw (#33437).
const CHANNEL_SHAPE_MODES: [(VectorMode, bool); 3] = [(VectorMode::Shape, false), (VectorMode::Path, true), (VectorMode::Pixels, true)];
const SHAPE_ONLY: [(VectorMode, bool); 1] = [(VectorMode::Shape, true)];

/// Options bar for vector tools; false for other tools.
pub fn options_bar(app: &mut PhotocraftApp, ui: &mut egui::Ui, tool: Tool) -> bool {
    if !(is_shape_tool(tool)
        || matches!(
            tool,
            Tool::Pen | Tool::FreeformPen | Tool::CurvaturePen | Tool::AddAnchorPoint | Tool::DeleteAnchorPoint | Tool::PathSelection | Tool::DirectSelection
        ))
    {
        return false;
    }
    Row::new().show(ui, |ui, cx| {
        // PLAN: assumed the bar's popover flags live in the body's shown-memory slot (`BodyCx::memory.shown`); the contract lists no public accessor.
        let open = cx.memory.shown::<BarOpen>(cx.id);
        bar(app, ui, tool, open);
    });
    true
}

/// The cells of the bar for `tool`.
fn bar(app: &mut PhotocraftApp, ui: &mut egui::Ui, tool: Tool, open: &mut BarOpen) {
    if open.tool.replace(tool) != Some(tool) {
        open.box_gear = false;
    }
    let target = selected_shape(&app.session);
    let path_tool = matches!(tool, Tool::PathSelection | Tool::DirectSelection);
    // Select: which layers' shapes a press picks, one choice for both tools and first on their bars (#13272, #33164).
    if path_tool {
        let choices = [craft::ui::contract::Entry::new(false, tl!("Active Layers")), craft::ui::contract::Entry::new(true, tl!("All Layers"))];
        let picked = Field::new(tl!("Select:"))
            .show(ui, |ui, _| {
                craft::ui::pickers::Select::new(tl!("Select:"), Bind::given(app.ui.tool_options.path_select_all_layers), &choices)
                    .show(ui)
                    .events
                    .committed()
                    .copied()
            })
            .inner
            .flatten();
        if let Some(all) = picked {
            app.ui.tool_options.path_select_all_layers = all;
        }
        Divider::vertical().show(ui);
    }
    // Direct Selection shares the Path Selection bar (#13219).
    if path_tool {
        path_selection_bar(app, ui, tool, target, open);
        return;
    }
    if tool == Tool::AddAnchorPoint {
        hint(ui, tl!("No options for the Add Anchor Point Tool."));
        return;
    }
    if tool == Tool::DeleteAnchorPoint {
        hint(ui, tl!("No options for the Delete Anchor Point Tool."));
        return;
    }
    if matches!(tool, Tool::Pen | Tool::FreeformPen | Tool::CurvaturePen) {
        pen_bar(app, ui, tool, open);
        return;
    }
    if is_shape_tool(tool) {
        // Shape draws a shape layer, Path adds the outline to the work path (#9453).
        if photocraft_engine::channel_cmds::edits_channel(&app.session) {
            let shown = drawing_mode(app);
            let mut mode = shown;
            VectorModeSelect::new(Bind::bound(&mut mode), &CHANNEL_SHAPE_MODES).show(ui);
            // Pixels is what Shape mode means here, so Shape is what is kept: it is back once the layers are edited again.
            if mode != shown {
                app.ui.tool_options.shape_mode = if mode == VectorMode::Path { VectorMode::Path } else { VectorMode::Shape };
            }
        } else {
            VectorModeSelect::new(bind_tracked!(app.ui.tool_options => shape_mode), &SHAPE_TOOL_MODES).show(ui);
        }
        if draws_path(&app.ui.tool_options) {
            Divider::vertical().show(ui);
            make_buttons(app, ui);
        }
    }
    Divider::vertical().show(ui);
    // The Shape tools' Path mode hides Fill and Stroke (an outline has no paint); the tool's
    // geometry, the Line's arrowheads included, stays. A mask or channel takes the foreground colour instead.
    let into_channel = shape_tool_paints_channel(app);
    let paint = !(is_shape_tool(tool) && draws_path(&app.ui.tool_options)) && !into_channel;
    crate::shape_options::options_bar(app, ui, tool, paint);
    if is_shape_tool(tool) {
        // Path operations, alignment and arrangement, in Shape and Path mode.
        Divider::vertical().show(ui);
        ui.add_enabled_ui(!into_channel, |ui| path_operations_menu(app, ui));
        path_alignment_menu(app, ui);
        path_arrangement_menu(app, ui);
    }
    if let Some(gear) = super::shapes::constraints_of(&app.ui.tool_options, tool) {
        // The gear: what a drag is kept to (square or circle, fixed size, proportional) and From Center. The Ellipse's
        // leads with the Path Options it shares with the Pen (#13233).
        Divider::vertical().show(ui);
        let ppi = document_ppi(app);
        let mut popover = fw::BoxConstraintsPopover::new(Bind::given(gear), Bind::bound(&mut open.box_gear), ppi).kind(super::kind_of(tool));
        if tool == Tool::EllipseShape {
            popover = popover.path_options(app.ui.tool_options.path_options);
        }
        let out = popover.show(ui);
        if let Some(picked) = out.edits.iter().rev().find_map(EditEvent::value) {
            super::shapes::store_constraints(&mut app.ui.tool_options, tool, picked);
        }
        if let Some(path_options) = out.path_options {
            app.ui.tool_options.path_options = path_options;
        }
        if let Some(request) = &out.pick_color {
            pick_path_color(app, ui, request.color);
        }
        if let Some(alert) = out.out_of_range {
            crate::option_cells::range_alert(app, ui, &alert);
        }
    }
    if tool == Tool::Line {
        Divider::vertical().show(ui);
        let ppi = document_ppi(app);
        let o = &mut app.ui.tool_options;
        let mut arrows = Arrowheads::new();
        arrows.start = o.arrow_start;
        arrows.end = o.arrow_end;
        arrows.width = f64::from(o.arrow_width);
        arrows.length = f64::from(o.arrow_length);
        arrows.concavity = f64::from(o.arrow_concavity);
        let out = ArrowheadsPopover::new(Bind::given(arrows), Bind::bound(&mut open.arrows), ppi).show(ui);
        // A Concavity typed past -50..50 % raises the reference's alert (#13258).
        let alert = out.out_of_range;
        if let Some(a) = out.edits.iter().rev().find_map(EditEvent::value) {
            o.arrow_start = a.start;
            o.arrow_end = a.end;
            o.arrow_width = a.width as f32;
            o.arrow_length = a.length as f32;
            o.arrow_concavity = a.concavity as f32;
        }
        if let Some(alert) = alert {
            crate::option_cells::range_alert(app, ui, &alert);
        }
    }
    // Every shape tool's one Align Edges, at the bar's right end after the gear (#13346, #13370,
    // #13326, #16869 for the Star tool). Only a shape layer has pixel edges to align: greyed in Path
    // mode (and in a pixels mode).
    if is_shape_tool(tool) {
        Divider::vertical().show(ui);
        super::alignment::shape_tool_option(app, ui);
    }
}

/// Opens the colour picker for the Path Options' colour, on `color` the gear asked for; with no colour of its own the
/// gear draws in the theme's overlay line colour, so the picker opens on that.
fn pick_path_color(app: &mut PhotocraftApp, ui: &egui::Ui, color: Option<Srgba>) {
    let shown = color.unwrap_or_else(|| Srgba::from(craft::ui::runtime::env::Env::of(ui).tokens.tokens().color.overlay.line));
    crate::color_picker_ui::open_for(app, "Color Picker (Path Color)", shown, None, crate::color_picker_ui::PickTarget::PathOptionsColor);
}

/// The Path Selection bar, in the reference's order (#13808): the selected shape layer's cells (Fill, Stroke, stroke
/// width, stroke type, W, link and H), then the Path operations button, then Align Edges, the gear and Constrain Path
/// Dragging. With no shape layer selected, or with a saved or work path targeted, stroke width, stroke type, W and H show
/// greyed and empty in place of the shape's cells.
///
/// Direct Selection draws the same bar (#13219) with the cells measured for it (#33507): no mode list, Path alignment and
/// Path arrangement after Path operations, and every cell there with no shape too, greyed. It has no hint, and Constrain
/// Path Dragging is an item of its own (#13214).
fn path_selection_bar(app: &mut PhotocraftApp, ui: &mut egui::Ui, tool: Tool, target: Option<photocraft_doc::LayerId>, open: &mut BarOpen) {
    // A saved or work path targeted over a shape layer: Path Selection edits that path, not the shape.
    let saved_path = matches!(super::path_ops::target_path(app), Some((crate::direct_select::PathRef::Saved(_) | crate::direct_select::PathRef::Work, _)));
    let shape = target.filter(|_| !saved_path);
    let direct = tool == Tool::DirectSelection;
    if shape.is_some() {
        if !direct {
            // Path Selection edits the selected shape layer: the Shape tools' Path mode isn't its to show or change.
            let mut mode = VectorMode::Shape;
            VectorModeSelect::new(Bind::bound(&mut mode), &SHAPE_ONLY).show(ui);
            Divider::vertical().show(ui);
        }
        crate::shape_options::options_bar(app, ui, tool, true);
        // W, link and H after the shape's cells, before the Path operations button (#22745).
        if !crate::shape_options::path_selection_size_fields(app, ui, tool) && direct {
            // A shape layer whose path is empty has no size.
            greyed_size_cells(ui, direct);
        }
    } else {
        if direct {
            Row::new().enabled(false).show(ui, |ui, _| crate::shape_options::pen_paint_swatches(app, ui, false));
        }
        greyed_stroke_cells(ui);
        greyed_size_cells(ui, direct);
    }
    // Direct Selection's anchors may be on a layer that is not active: the menu acts on those too.
    let has_path = !crate::direct_select::active_paths(app).is_empty() || (direct && crate::path_components::operated(app).is_some());
    if has_path || direct {
        Divider::vertical().show(ui);
        Row::new().enabled(has_path).show(ui, |ui, _| path_operations_menu(app, ui));
    }
    if direct {
        Row::new().enabled(has_path).show(ui, |ui, _| {
            path_alignment_menu(app, ui);
            path_arrangement_menu(app, ui);
        });
    }
    Divider::vertical().show(ui);
    path_selection_cells(app, ui, tool, target, open);
    if target.is_none() && !direct {
        Divider::vertical().show(ui);
        hint(ui, if app.ui.vector_mask_target { "Drag to move the targeted vector mask" } else { tl!("Drag to move the selected path") });
    }
}

/// Stroke width and stroke type with no shape to show: greyed, the width empty and the type showing no stroke (#13808).
fn greyed_stroke_cells(ui: &mut egui::Ui) {
    let words = craft::ui::runtime::env::Env::of(ui).words::<fw::ShapeWords>();
    Row::new().enabled(false).show(ui, |ui, _| {
        let side = SideLabel::new().kind(craft::ui::contract::LabelKind::Hidden);
        let _ = Field::new(words.stroke_width.clone()).id_salt("stroke-width-greyed").side(side).show(ui, |ui, _| {
            let _ = NumberField::new(words.stroke_width.clone(), Bind::given(None)).unit_kind(UnitKind::Pixels).show(ui);
        });
        let _ = craft::draw::ui::StrokeButton::new(words.stroke_style.clone(), Bind::given(craft::draw::ui::StrokeStyle::default()), Bind::given(false))
            .stroked(false)
            .show(ui);
    });
}

/// W and H with no shape to show: greyed and empty (#22745). `link` draws the link between them: measured for Direct
/// Selection (#33507), not for Path Selection.
fn greyed_size_cells(ui: &mut egui::Ui, link: bool) {
    Divider::vertical().show(ui);
    Row::new().enabled(false).show(ui, |ui, _| {
        for (key, caption) in [("path-selection-w-greyed", tl!("W:")), ("path-selection-h-greyed", tl!("H:"))] {
            let _ = Field::new(label(caption)).id_salt(key).side(SideLabel::new().scrub(false)).show(ui, |ui, _| {
                let _ = NumberField::new(label(caption), Bind::given(None)).unit_kind(UnitKind::Pixels).show(ui);
            });
            if link && key == "path-selection-w-greyed" {
                let _ = craft::ui::text::link_toggle(label(tl!("Maintain aspect ratio")), Bind::given(false)).show(ui);
            }
        }
    });
}

/// The Path Selection bar's Align Edges, Path Options gear and Constrain Path Dragging, in that
/// order after the path menus (#13279). Align Edges shows and edits the selected shape layer's
/// flag; it is greyed with no shape layer selected, or while a saved path, the work path or a
/// vector mask is the target. The gear edits the Pen's Path Options, the overlay's line thickness
/// and colour. Constrain Path Dragging changes how Direct Selection drags a curve (#13214).
/// Its effect with Path Selection was not measured.
fn path_selection_cells(app: &mut PhotocraftApp, ui: &mut egui::Ui, tool: Tool, target: Option<photocraft_doc::LayerId>, open: &mut BarOpen) {
    let live = target.filter(|id| {
        matches!(super::path_ops::target_path(app), Some((crate::direct_select::PathRef::Layer(t), _)) if t == id.0)
            && super::path_ops::targeted_vector_mask(app).is_none()
    });
    super::alignment::option(app, ui, live, false, live.is_some());
    path_options_gear(app, ui, tool, &mut open.path_options);
    if tool == Tool::DirectSelection && target.is_some() {
        Divider::vertical().show(ui);
    }
    Checkbox::new(bind_tracked!(app.ui.tool_options => path_constrain_dragging)).label(label(tl!("Constrain Path Dragging"))).show(ui);
}

/// The Path Options gear and its popover (the Pen's, the Freeform Pen's, Path Selection's and Direct Selection's), bound to the
/// `path_options` the path overlay draws with. The popover's opener is manual and the pinned
/// craft-libs `PathOptionsPopover` doesn't apply the gear's click (storytold/craft-libs#2228 moves
/// that into the pattern), so a click toggles `open` here; one the pattern already applied is not
/// applied twice. The popover shows on the next pass. Its Color swatch opens the Color Picker,
/// whose OK stores the colour in `path_options` ([`PickTarget::PathOptionsColor`](crate::color_picker_ui::PickTarget)).
/// The Freeform Pen's has Curve Fit in place of Rubber Band, and an alert for an entry it refused (#12828).
fn path_options_gear(app: &mut PhotocraftApp, ui: &mut egui::Ui, tool: Tool, open: &mut bool) {
    let was = *open;
    let line = Srgba::from(craft::ui::runtime::env::Env::of(ui).tokens.tokens().color.overlay.line);
    let mut fit = app.ui.tool_options.curve_fit;
    let mut popover =
        PathOptionsPopover::new(label(tl!("Set additional pen and path options")), bind_tracked!(app.ui.tool_options => path_options)).default_color(line);
    if tool == Tool::FreeformPen {
        popover = popover.rubber_band(false).curve_fit(Bind::bound(&mut fit));
    }
    let out = popover.show(ui, open);
    // Only a change is written: every write moves the tool options' revision.
    if fit != app.ui.tool_options.curve_fit {
        app.ui.tool_options.curve_fit = fit;
    }
    if clicked(&out.response) && *open == was {
        *open = !was;
        // The popover was drawn this frame with the old flag: draw it again with the new one.
        ui.ctx().request_repaint();
    }
    if let Some(request) = &out.pick_color {
        pick_path_color(app, ui, request.color);
    }
    if let Some(alert) = out.curve_fit_out_of_range {
        crate::option_cells::range_alert(app, ui, &alert);
    }
    if let Some(alert) = out.curve_fit_invalid_entry {
        crate::option_cells::invalid_entry_alert(app, ui, &alert);
    }
}

/// The Pen, Freeform Pen and Curvature Pen bar.
fn pen_bar(app: &mut PhotocraftApp, ui: &mut egui::Ui, tool: Tool, open: &mut BarOpen) {
    // Photoshop's Pen lists Shape, Path and a greyed Pixels; the other pens keep theirs.
    let offered: &[(VectorMode, bool)] = if tool == Tool::Pen { &PEN_MODES } else { &OTHER_PEN_MODES };
    // Photoshop's Freeform Pen stays in Path mode in an Indexed Color document (#12840). The
    // mode is shared with the other pens, so one set to Shape elsewhere is reset here too. Only a
    // change is written: every write moves the tool options' revision.
    let path_only = tool == Tool::FreeformPen && indexed_document(app);
    if path_only && app.ui.tool_options.vector_mode != VectorMode::Path {
        app.ui.tool_options.vector_mode = VectorMode::Path;
    }
    let mode_before = app.ui.tool_options.vector_mode;
    VectorModeSelect::new(bind_tracked!(app.ui.tool_options => vector_mode), offered).show(ui);
    // Measured for the Pen (#12910) and the Curvature Pen (#33443): in an Indexed Color document they
    // list Shape and keep the entry enabled, but picking it leaves the tool in Path mode. Only a pick
    // through this dropdown counts: a Shape mode that arrived another way (a tool preset, `penMode`)
    // is not measured and keeps today's behaviour.
    if (path_only && app.ui.tool_options.vector_mode != VectorMode::Path)
        || (matches!(tool, Tool::Pen | Tool::CurvaturePen)
            && mode_before == VectorMode::Path
            && app.ui.tool_options.vector_mode == VectorMode::Shape
            && indexed_document(app))
    {
        app.ui.tool_options.vector_mode = VectorMode::Path;
    }
    Divider::vertical().show(ui);
    if app.ui.tool_options.vector_mode == VectorMode::Shape {
        // #12907: the row leads with the Fill and Stroke swatches, the shape tools' chips with
        // their popups; a pick sets the tool defaults the next Pen shape is painted with.
        crate::shape_options::pen_paint_swatches(app, ui, true);
        let ppi = document_ppi(app);
        crate::shape_options::pen_stroke_cells(app, ui, ppi);
        // W and H (#12907): 0 px with no shape and the live size of the shape being drawn. What
        // typing into them does was not measured, so it keeps today's behaviour — there was no
        // field and no effect: these fields apply no edit (the Shape tools have no size fields
        // yet either, #2496).
        let (w, h) = pen_shape_size(app, tool);
        // The Field shows the "W:" / "H:" caption, as the reference's row prints them; in a bar a
        // Field already takes its content width. The fields are views: their output applies nothing,
        // so their label offers no scrub handle either (scrub(false), unlike the editing fields).
        let _ = Field::new(label(tl!("W:")))
            .id_salt("pen-w")
            .side(SideLabel::new().scrub(false))
            .show(ui, |ui, _| NumberField::new(label(tl!("W:")), Bind::given(Some(w))).unit_kind(UnitKind::Pixels).show(ui));
        let _ = Field::new(label(tl!("H:")))
            .id_salt("pen-h")
            .side(SideLabel::new().scrub(false))
            .show(ui, |ui, _| NumberField::new(label(tl!("H:")), Bind::given(Some(h))).unit_kind(UnitKind::Pixels).show(ui));
    }
    // Align Edges, enabled in Shape mode only (greyed in Path mode).
    super::alignment::pen_option(app, ui);
    Divider::vertical().show(ui);
    path_operations_menu(app, ui);
    // Path alignment and Path arrangement right after Path Operations (#12901). The Pen tools show no component
    // selection, so every entry stays greyed, as measured with no path or a single component.
    path_alignment_menu(app, ui);
    path_arrangement_menu(app, ui);
    if matches!(tool, Tool::Pen | Tool::CurvaturePen | Tool::FreeformPen) {
        Divider::vertical().show(ui);
        // The gear's popover replaces the Rubber Band item (tools-03 D3).
        path_options_gear(app, ui, tool, &mut open.path_options);
    }
    if tool == Tool::Pen {
        Checkbox::new(bind_tracked!(app.ui.tool_options => pen_auto_add_delete)).label(label(tl!("Auto Add/Delete"))).show(ui);
    }
    let enter = crate::shortcuts::pretty("Enter");
    match tool {
        Tool::FreeformPen => {
            Divider::vertical().show(ui);
            let alt = crate::shortcuts::pretty("Alt");
            hint(ui, &crate::i18n::fmt(tl!("Drag: draw freehand · {alt}-click: straight segment · Release on the start point: close"), &[("alt", &alt)]));
        }
        Tool::CurvaturePen => hint(
            ui,
            &crate::i18n::fmt(
                tl!("Click: smooth point · Double-click: corner · Drag a point: move · Click first point: close · {key} finish"),
                &[("key", &enter)],
            ),
        ),
        _ => hint(
            ui,
            &crate::i18n::fmt(
                tl!("Click: corner · Drag: smooth · {alt}-drag: break handle · Click or drag first point: close · {key} finish · Esc cancel"),
                &[("alt", &crate::shortcuts::pretty("Alt")), ("key", &enter)],
            ),
        ),
    }
    if app.ui.tool_options.vector_mode == VectorMode::Path {
        Divider::vertical().show(ui);
        make_buttons(app, ui);
    }
}

/// The W / H the Pen Shape-mode bar shows (#12907): the size of the shape being drawn, else the
/// selected shape layer's (#26846), 0 px when there is neither. The Pen and the Curvature Pen draw
/// into `app.ui.pen`, measured along the curve: a handle that reaches past it does not count. What
/// a typed size does was not measured and changes nothing today. A Freeform Pen trace is not a path
/// while the pointer is down: the tool keeps its live points in its own outline draft and fits them
/// into a path only when the pass ends, so that tool's row measures the draft's points and falls back to `app.ui.pen` (the fitted
/// path of a trace whose commit failed) once no trace is in progress.
fn pen_shape_size(app: &PhotocraftApp, tool: Tool) -> (f64, f64) {
    if tool == Tool::FreeformPen
        && let Some(size) = freeform_trace_size(&app.canvas_tools.vector.freeform.draft)
    {
        return size;
    }
    let Some(pen) = app.ui.pen.as_ref().filter(|p| !p.draft.knots.is_empty()) else {
        return crate::shape_options::selected_shape_size(&app.session).unwrap_or((0.0, 0.0));
    };
    super::outline_bounds(&super::pen_path(pen)).map_or((0.0, 0.0), |b| (b.width(), b.height()))
}

/// The box the Freeform Pen's live trace covers, from the points the tool paints between presses
/// (document units); `None` with no trace in progress. One point is the flat 0 x 0 the pen drafts
/// show. The draft never holds a non-finite point — a non-finite sample is dropped where it comes
/// in — so this needs no guard of its own.
fn freeform_trace_size(draft: &OutlineDraft) -> Option<(f64, f64)> {
    let first = *draft.points().first()?;
    let box_ = draft.points().iter().fold(Rect::from_points(first, first), |box_, &at| box_.union_pt(at));
    Some((box_.width(), box_.height()))
}

/// Path mode's "Make:" row, as in Photoshop's options bar: Selection…, Mask and Shape, from the
/// path being drawn or the active path; all greyed without one.
fn make_buttons(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    hint(ui, tl!("Make:"));
    let pending = app.ui.pen.as_ref().is_some_and(|p| p.draft.knots.len() >= 2);
    let has_path = pending || active_path_name(app).is_some();
    // A draft that finishes into the targeted vector mask has no path of its own to make a mask
    // from, as in the canvas menu's Create Vector Mask.
    let has_mask_path = has_path && !(pending && super::path_ops::targeted_vector_mask(app).is_some());
    // Make: Shape turns the path into a shape layer with the shape fill and stroke.
    let has_shape_path = pending || super::path_ops::shape_source_path(app).is_some();
    let compact = app.session.prefs().workspace.narrow_options_bar();
    let selection = crate::option_cells::action(ui, label(tl!("Selection…")), IconId::new("rect_dashed"), has_path, compact).clicked();
    let mask = crate::option_cells::action(ui, label(tl!("Mask")), IconId::new("layer_mask"), has_mask_path, compact).clicked();
    let shape = crate::option_cells::action(ui, label(tl!("Shape")), IconId::new("vector-shape"), has_shape_path, compact).clicked();
    let made = if selection {
        crate::canvas_tool_menu::pen_dialogs::make_selection(app)
    } else if mask {
        make_mask(app)
    } else if shape {
        super::make_shape(app).map(|_| ())
    } else {
        Ok(())
    };
    if let Err(e) = made {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

/// Make: Mask: a vector mask on the active layer from the path being drawn (finished
/// first, as the canvas menu's Create Vector Mask does) or the active path. The command records
/// the History step Add Vector Mask and turns the Background into a normal layer in that edit.
fn make_mask(app: &mut PhotocraftApp) -> Result<(), String> {
    if app.ui.pen.as_ref().is_some_and(|p| p.draft.knots.len() >= 2) && !super::pen::pen_commit(app, false) {
        return Err(app.ui.status.clone());
    }
    let name =
        active_path_name(app).ok_or_else(|| tl!("No path to make a mask from: draw one with the Pen tool or select one in the Paths panel.").to_string())?;
    app.run("layer.vectorMask.fromPath", json!({"name": name})).map(|_| ())
}

/// Whether the Shape tools are in Path mode: a drag adds its outline to the work path.
pub(crate) fn draws_path(o: &crate::state::ToolOptions) -> bool {
    o.shape_mode == VectorMode::Path
}

/// The mode a shape tool draws in now: its own, but Pixels instead of Shape while the Quick Mask or an alpha channel is
/// edited, as the reference application switches it (#33437).
pub(crate) fn drawing_mode(app: &PhotocraftApp) -> VectorMode {
    match app.ui.tool_options.shape_mode {
        VectorMode::Shape if photocraft_engine::channel_cmds::edits_channel(&app.session) => VectorMode::Pixels,
        mode => mode,
    }
}

/// Whether a shape tool's drag paints into the Quick Mask or the targeted alpha channel.
pub(crate) fn paints_channel(app: &PhotocraftApp) -> bool {
    !draws_path(&app.ui.tool_options) && photocraft_engine::channel_cmds::edits_channel(&app.session)
}

/// Whether the selected tool is a shape tool that paints a mask or channel ([`paints_channel`]): the selected shape
/// layers' handles then neither show nor take the press.
pub(crate) fn shape_tool_paints_channel(app: &PhotocraftApp) -> bool {
    is_shape_tool(app.ui.tool) && paints_channel(app)
}

/// Whether the active layer supplies the selected-shape options.
pub(super) fn selected_shape(session: &photocraft_engine::Session) -> Option<photocraft_doc::LayerId> {
    let st = session.active()?;
    let layer = st.active_layer?;
    matches!(st.doc.layer(layer)?.content, LayerContent::Shape(_)).then_some(layer)
}

// ---------------------------------------------------------------------------------------------
// Properties (shape layers)

#[cfg(test)]
pub(super) fn solid_paint(c: [f32; 4]) -> photocraft_doc::Fill {
    photocraft_doc::Fill::Solid(photocraft_doc::Color::rgba(c[0], c[1], c[2], c[3]))
}

pub(crate) fn enabled_stroke_width(width: f32) -> f32 {
    if width.is_finite() && width > 0.0 { width } else { 3.0 }
}

/// One corner of the live rectangle, preserving the other three radii.
/// The engine takes the full [top-left, top-right, bottom-right, bottom-left] array.
pub(super) fn corner_radii_patch(radii: [f64; 4], corner: usize, radius: f32) -> Value {
    let mut next = radii;
    if let Some(r) = next.get_mut(corner) {
        *r = f64::from(radius.max(0.0));
    }
    json!({"radii": next})
}

/// The other selected live rectangles a corner radius edit of `id` reaches (#31453), with their radii; locked ones stay out.
fn selected_rects(st: &photocraft_engine::DocState, id: photocraft_doc::LayerId) -> Vec<(photocraft_doc::LayerId, [f64; 4])> {
    let rect = |layer: photocraft_doc::LayerId| match &st.doc.layer(layer)?.content {
        LayerContent::Shape(sh) => match sh.live.as_ref()? {
            photocraft_doc::vector::LiveShape::Rect { radii, .. } => Some((layer, *radii)),
            _ => None,
        },
        _ => None,
    };
    if rect(id).is_none() {
        return Vec::new();
    }
    let free = |layer: &photocraft_doc::LayerId| {
        let locks = st.doc.effective_locks(*layer);
        *layer != id && !(locks.all || locks.pixels)
    };
    st.selected_layers().iter().copied().filter(free).filter_map(rect).collect()
}

/// Whether a live rectangle and a live ellipse are selected together: the reference application then shows no radius fields.
fn rect_with_ellipse(st: &photocraft_engine::DocState) -> bool {
    use photocraft_doc::vector::LiveShape as Doc;
    let any = |is: fn(&Doc) -> bool| {
        st.selected_layers().iter().any(|id| matches!(st.doc.layer(*id).map(|l| &l.content), Some(LayerContent::Shape(sh)) if sh.live.as_ref().is_some_and(is)))
    };
    any(|live| matches!(live, Doc::Rect { .. })) && any(|live| matches!(live, Doc::Ellipse { .. }))
}

/// How far off each corner's radius is given to the panel while an edit also reaches other rectangles. The panel reports the
/// four radii and not the field: a corner's own field hands the other three back as given, Corner radius hands back none.
/// Far below the decimals the fields show.
const CORNER_MARKS: [f64; 4] = [1e-9, 2e-9, 3e-9, 4e-9];

/// `radii` as the panel gets them, see [`CORNER_MARKS`].
fn marked(radii: [f64; 4]) -> [f64; 4] {
    std::array::from_fn(|i| radii[i] + CORNER_MARKS[i])
}

/// The corners the edit to `new` sets, without their marks: one for a corner's own field, all four for Corner radius.
fn edited_corners(shown: [f64; 4], new: [f64; 4]) -> [Option<f64>; 4] {
    let given = marked(shown);
    let kept = |i: usize| (new[i] - given[i]).abs() < CORNER_MARKS[0] / 2.0;
    let all = (0..4).filter(|i| kept(*i)).count() < 3;
    std::array::from_fn(|i| (all || !kept(i)).then(|| f64::from(((new[i] * 1e6).round() / 1e6) as f32).max(0.0)))
}

/// The framework's live shape for the layer's.
fn live_of(live: &photocraft_doc::vector::LiveShape) -> fw::LiveShape {
    use photocraft_doc::vector::LiveShape as Doc;
    match live {
        Doc::Rect { rect, radii } => fw::LiveShape::rect(rect[2], rect[3], *radii),
        Doc::Ellipse { rect } => fw::LiveShape::ellipse(rect[2], rect[3]),
        Doc::Polygon { rect, sides, star_ratio, corner_radius, .. } => fw::LiveShape::polygon(rect[2], rect[3], *corner_radius, *sides, *star_ratio),
        // One Corner radius field: a triangle has no sides or star ratio.
        Doc::Triangle { rect, corner_radius } => fw::LiveShape::triangle(rect[2], rect[3], *corner_radius),
        Doc::Line { weight, .. } => fw::LiveShape::line(*weight),
        Doc::ArrowLine { weight, start, end, width, length, concavity, .. } => {
            let mut arrows = Arrowheads::new();
            arrows.start = *start;
            arrows.end = *end;
            arrows.width = *width;
            arrows.length = *length;
            arrows.concavity = *concavity;
            fw::LiveShape::arrow_line(*weight, arrows)
        }
    }
}

/// One field's edit as a `shape.edit` patch, with the colour a solid pick adds to the Recently Used Colors and the
/// gradient a gradient pick adds to the Gradient tab's Recent row.
struct Edit {
    field: &'static str,
    patch: Value,
    recent: Option<[f32; 3]>,
    gradient: Option<photocraft_doc::Fill>,
}

/// The gradient a chip's `paint` stands for over `base`; `None` for a paint that is no gradient.
fn picked_gradient(paint: &Paint, base: &photocraft_doc::Fill) -> Option<photocraft_doc::Fill> {
    match paint {
        Paint::Gradient(preview) => Some(crate::shape_paint_ui::gradient_fill(preview, base)),
        _ => None,
    }
}

/// The `shape.edit` patch of `change` on the layer `sh`; `None` when the change is no edit. `gradients` are the fill's
/// and the stroke's [`ChipLibrary::gradient`](crate::shape_paint_ui::ChipLibrary::gradient), which a gradient paint
/// is laid over.
fn edit_of(change: &fw::ShapeChange, sh: &photocraft_doc::ShapeLayer, gradients: &[photocraft_doc::Fill; 2], inks: [Option<[f32; 4]>; 2]) -> Option<Edit> {
    let plain = |field, patch| Some(Edit { field, patch, recent: None, gradient: None });
    let width_now = sh.stroke.as_ref().map_or(0.0, |s| s.width);
    match change {
        fw::ShapeChange::Fill(paint) => Some(Edit {
            field: "fill",
            patch: json!({"fill": crate::shape_paint_ui::fill_param(paint, &gradients[0], inks[0])}),
            recent: crate::shape_paint_ui::solid_rgb(paint),
            gradient: picked_gradient(paint, &gradients[0]),
        }),
        fw::ShapeChange::Stroke { paint, width, .. } => {
            let color = crate::shape_paint_ui::fill_param(paint, &gradients[1], inks[1]);
            let stroke = if color.is_null() {
                Value::Null
            } else {
                json!({"color": color, "width": width.unwrap_or_else(|| f64::from(enabled_stroke_width(width_now)))})
            };
            Some(Edit {
                field: "stroke",
                patch: json!({"stroke": stroke}),
                recent: crate::shape_paint_ui::solid_rgb(paint),
                gradient: picked_gradient(paint, &gradients[1]),
            })
        }
        fw::ShapeChange::StrokeWidth(w) => {
            // A step that clamps at 0 on a shape with no stroke is no change.
            if sh.stroke.is_none() && *w <= 0.0 {
                return None;
            }
            plain("stroke-w", json!({"stroke": {"width": w}}))
        }
        fw::ShapeChange::StrokeStyle { style, width, .. } => {
            let mut stroke = crate::shape_stroke_ui::StrokeOptions::from_style(style).params();
            if let Some(w) = width {
                stroke["width"] = json!(w);
            }
            plain("style", json!({"stroke": stroke}))
        }
        fw::ShapeChange::Size { width, height, .. } => {
            let rect = match sh.live.as_ref()? {
                photocraft_doc::vector::LiveShape::Rect { rect, .. }
                | photocraft_doc::vector::LiveShape::Ellipse { rect }
                | photocraft_doc::vector::LiveShape::Polygon { rect, .. }
                | photocraft_doc::vector::LiveShape::Triangle { rect, .. } => *rect,
                _ => return None,
            };
            plain("wh", json!({"rect": [rect[0], rect[1], width.round(), height.round()]}))
        }
        fw::ShapeChange::Radii(new) => {
            let Some(photocraft_doc::vector::LiveShape::Rect { radii, .. }) = sh.live.as_ref() else { return None };
            let mut next = *radii;
            let mut patch = json!({"radii": next});
            for (corner, radius) in new.iter().enumerate() {
                if (radius - next[corner]).abs() > f64::EPSILON {
                    patch = corner_radii_patch(next, corner, *radius as f32);
                    next[corner] = f64::from((*radius as f32).max(0.0));
                }
            }
            plain("radii", patch)
        }
        fw::ShapeChange::CornerRadius(r) => plain("corner-radius", json!({"cornerRadius": r})),
        fw::ShapeChange::Sides(n) => plain("sides", json!({"sides": n})),
        fw::ShapeChange::StarRatio(f) => plain("star", json!({"starRatio": f})),
        fw::ShapeChange::Weight(w) => plain("weight", json!({"weight": w})),
        fw::ShapeChange::Arrowheads(a) => {
            // Only the field that changed, so the step is named after it, as in the reference application (#31390); a
            // change of several at once sends them all, as before. A field reports the value it applied as typed again
            // when it commits: that is no edit. Sent as all five, it is refused on a head scaled past a new size's range.
            let now = match sh.live.as_ref() {
                Some(photocraft_doc::vector::LiveShape::ArrowLine { start, end, width, length, concavity, .. }) => (*start, *end, *width, *length, *concavity),
                _ => {
                    let d = Arrowheads::new();
                    (d.start, d.end, d.width, d.length, d.concavity)
                }
            };
            let differs = |x: f64, y: f64| (x - y).abs() > f64::EPSILON;
            let changed: Vec<(&str, Value)> = [
                ("arrowStart", a.start != now.0, json!(a.start)),
                ("arrowEnd", a.end != now.1, json!(a.end)),
                ("arrowWidth", differs(a.width, now.2), json!(a.width)),
                ("arrowLength", differs(a.length, now.3), json!(a.length)),
                ("arrowConcavity", differs(a.concavity, now.4), json!(a.concavity)),
            ]
            .into_iter()
            .filter(|(_, changed, _)| *changed)
            .map(|(key, _, value)| (key, value))
            .collect();
            match changed.as_slice() {
                [] => None,
                [(key, value)] => plain("arrow", json!({ *key: value })),
                _ => plain(
                    "arrow",
                    json!({"arrowStart": a.start, "arrowEnd": a.end, "arrowWidth": a.width, "arrowLength": a.length, "arrowConcavity": a.concavity}),
                ),
            }
        }
        _ => None,
    }
}

/// Properties panel for a shape layer: Appearance (fill, stroke) and live shape geometry.
///
/// Each pass reads the layer fresh and applies only the events the panel reports in that pass, so a
/// second pass in the same frame applies nothing the first already did.
pub fn shape_properties(app: &mut PhotocraftApp, ui: &mut egui::Ui, id: photocraft_doc::LayerId) {
    let Some(st) = app.session.active() else { return };
    let doc = st.doc.id;
    let locks = st.doc.effective_locks(id);
    let locked = locks.all || locks.pixels;
    let ppi = f64::from(st.doc.resolution_dpi);
    let Some(sh) = st.doc.layer(id).and_then(|l| match &l.content {
        LayerContent::Shape(sh) => Some(sh.clone()),
        _ => None,
    }) else {
        return;
    };
    let (fg, bg) = (app.session.tools.foreground, app.session.tools.background);
    let appearance = crate::shape_paint_ui::appearance_of(&sh, locked);
    let own_fields = sh.live.is_some() && !rect_with_ellipse(st);
    let rects = selected_rects(st, id);
    let shown = match sh.live.as_ref() {
        Some(photocraft_doc::vector::LiveShape::Rect { rect, radii }) if !rects.is_empty() => fw::LiveShape::rect(rect[2], rect[3], marked(*radii)),
        live => live.map_or_else(|| fw::LiveShape::line(1.0), live_of),
    };
    let target = (doc.0, id.0);
    let was_linked = app.ui.arrow_default == Some(target);
    let mut linked = was_linked;
    let recent_colors: Vec<Srgba> = crate::paint_picker::recent_colors(&app.session).into_iter().map(|c| Srgba::new(c[0], c[1], c[2], 1.0)).collect();
    let sampled =
        [fw::ShapePaint::Fill, fw::ShapePaint::Stroke].into_iter().find_map(|p| crate::screen_picker::take(app, ("shape-properties", p)).map(|c| (p, c)));
    let groups = crate::shape_gradient_ui::ShapeGradients::groups_of(&app.session.presets().gradients, fg, bg);
    let gradients = crate::shape_gradient_ui::ShapeGradients { groups, current: &app.session.presets().gradient, recent: &mut app.ui.recent_gradients, fg, bg };
    let current = [sh.fill.clone(), sh.stroke.as_ref().map(|s| s.paint.clone())];
    let cmyk_document = app.session.active().is_some_and(|st| st.doc.mode == photocraft_doc::ColorMode::Cmyk);
    let mut library = crate::shape_paint_ui::ChipLibrary::new(
        &recent_colors,
        &app.session.presets().swatches,
        &mut app.ui.paint_folders,
        gradients,
        &mut app.ui.shape_gradient_state,
        current,
    );
    let output = ShapePanel::new(label(tl!("Shape properties")), &shown, &appearance, ppi)
        .sections(true, own_fields)
        .sampled(sampled)
        .stroke_open(Bind::bound(&mut app.ui.shape_stroke_open))
        .chips(|which, chip, chip_ui| crate::shape_paint_ui::decorate_chip(chip, which, &mut library, chip_ui))
        .fallbacks(Srgba::new(fg[0], fg[1], fg[2], fg[3]), Srgba::new(bg[0], bg[1], bg[2], bg[3]))
        .arrow_default(Bind::bound(&mut linked))
        .show(ui);
    let fw::ShapePanelOutput { events, pick_color, screen_pick, out_of_range, .. } = output;
    let paint_gradients = [library.gradient(fw::ShapePaint::Fill), library.gradient(fw::ShapePaint::Stroke)];
    let stop_color = library.color_requested;
    let inks = library.inks(cmyk_document);
    super::alignment::option(app, ui, Some(id), false, true);

    let mut applied = false;
    let mut recent: Option<[f32; 3]> = None;
    let mut remembered: Vec<photocraft_doc::Fill> = Vec::new();
    let prefix = |field: &str| format!("shape-{doc:?}-{}-{field}", id.0);
    for event in &events {
        let Some(change) = event.value() else { continue };
        let Some(edit) =
            edit_of(change, &sh, &paint_gradients, if matches!(event, EditEvent::Update { .. } | EditEvent::Cancel { .. }) { [None; 2] } else { inks })
        else {
            continue;
        };
        let mut patch = edit.patch;
        patch["layer"] = json!(id.0);
        if let Some(key) = history_keys::coalesce(&prefix(edit.field), event) {
            patch["coalesce"] = json!(key);
        }
        let mut others: Vec<Value> = Vec::new();
        if let (fw::ShapeChange::Radii(new), Some(photocraft_doc::vector::LiveShape::Rect { radii, .. })) = (change, sh.live.as_ref())
            && !rects.is_empty()
        {
            if patch.get("coalesce").is_none() {
                patch["coalesce"] = json!(format!("{}:set-{}", prefix(edit.field), app.ui.alloc_id()));
            }
            let corners = edited_corners(*radii, *new);
            let with = |own: &[f64; 4]| -> [f64; 4] { std::array::from_fn(|i| corners[i].unwrap_or(own[i])) };
            patch["radii"] = json!(with(radii));
            for (layer, own) in &rects {
                let next = with(own);
                if next != *own {
                    others.push(json!({"layer": layer.0, "radii": next, "coalesce": patch["coalesce"]}));
                }
            }
        }
        let result = app.run("shape.edit", patch).and_then(|_| others.into_iter().try_for_each(|other| app.run("shape.edit", other).map(|_| ())));
        match result {
            Ok(()) => {
                applied = true;
                recent = edit.recent.or(recent);
                if !matches!(event, EditEvent::Update { .. } | EditEvent::Cancel { .. }) {
                    remembered.extend(edit.gradient);
                }
            }
            Err(e) => {
                app.ui.status = e;
                app.ui.status_error = true;
            }
        }
    }
    if applied && let Some(rgb) = recent {
        // A colour picked in a Fill/Stroke popover joins the Recently Used Colors once the edit took it.
        crate::paint_picker::remember(app, rgb);
    }
    for g in &remembered {
        crate::shape_gradient_ui::remember_recent(&mut app.ui.recent_gradients, g);
    }
    if linked != was_linked {
        app.ui.arrow_default = linked.then_some(target);
        if linked {
            copy_arrow_to_tool_defaults(app, id);
        }
    } else if applied && linked {
        // Only a successful Properties edit updates new-arrow defaults, and only while the box is checked.
        copy_arrow_to_tool_defaults(app, id);
    }
    if let Some((which, index)) = stop_color {
        let which = match which {
            fw::ShapePaint::Fill => crate::shape_fill_ui::Paint::Fill,
            _ => crate::shape_fill_ui::Paint::Stroke,
        };
        let _ = crate::shape_fill_ui::open_gradient_stop(app, id, which, index);
    } else if let Some((which, _request)) = pick_color {
        // The chip's general picker starts from the layer's paint.
        let which = match which {
            fw::ShapePaint::Fill => crate::shape_fill_ui::Paint::Fill,
            _ => crate::shape_fill_ui::Paint::Stroke,
        };
        let _ = crate::shape_fill_ui::open_paint(app, which, Some(id), false, fg);
    }
    if let Some((which, gesture)) = screen_pick {
        crate::screen_picker::hold(app, ui.ctx(), ("shape-properties", which), gesture);
    }
    // A Concavity typed past -50..50 % raises the reference's alert (#13258).
    if let Some(alert) = out_of_range {
        crate::option_cells::range_alert(app, ui, &alert);
    }
}

#[cfg(test)]
#[path = "arrowhead_panel_history_tests.rs"]
mod arrowhead_panel_history_tests;
#[cfg(test)]
#[path = "line_arrow_concavity_field_tests.rs"]
mod line_arrow_concavity_field_tests;

#[cfg(test)]
#[path = "multi_radii_tests.rs"]
mod multi_radii_tests;

#[cfg(test)]
#[path = "pen_make_mask_tests.rs"]
mod pen_make_mask_tests;

#[cfg(test)]
#[path = "triangle_path_make_tests.rs"]
mod triangle_path_make_tests;

#[cfg(test)]
#[path = "pen_hint_bar_height_tests.rs"]
mod pen_hint_bar_height_tests;
