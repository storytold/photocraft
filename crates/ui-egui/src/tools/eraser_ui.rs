//! UI for the Eraser group's colour-aware tools: Magic Eraser (click → `paint.magicEraser`) and
//! Background Eraser (stroke → `paint.backgroundEraser`), with their options-bar members.
//!
//! A Magic Eraser press in an Indexed Color or Bitmap document shows the reference's alert (message
//! + OK) and runs nothing: the document keeps its pixels and its History (#12032).

use craft::behavior::IconId;
use craft::ui::buttons::ToggleButton;
use craft::ui::choice::{Checkbox, Segmented};
use craft::ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _, bind_tracked};
use craft::ui::display::Divider;
use craft::ui::form::Field;
use craft::ui::pickers::Select;
use craft::ui::primitives::IconSpec;
use photocraft_doc::ColorMode;
use photocraft_engine::eraser_cmds::{MAGIC_ERASER_ALPHA_ERROR, MAGIC_ERASER_BITMAP_ERROR, MAGIC_ERASER_INDEXED_ERROR, MAGIC_ERASER_MASK_ERROR};
use photocraft_engine::history_source::ERASER_MODE_MISMATCH;
use serde_json::{Value, json};

use super::option_cells;
use crate::PhotocraftApp;
use crate::state::Tool;

const HISTORY_CANVAS_MISMATCH: &str = "Erase to History is unavailable because the canvas and history source have different sizes.";
/// Alt with Erase to History on a layer its source state lacks (#17692): the same text as the missing mask layer's
/// release alert (`canvas::strokes`).
const HISTORY_MISSING_LAYER: &str = "Cannot erase to history because the source history state has no matching layer.";
const MAGIC_ERASER_QUICK_MASK_ERROR: &str = photocraft_engine::eraser_cmds::MAGIC_ERASER_QUICK_MASK_ERROR;
/// The same when the source has the layer or group but not its mask (#28521), or lacks the filter mask (#28514).
const HISTORY_MISSING_MASK: &str = "Cannot erase to history because the source history state has no matching mask.";
/// The same when the source lacks the targeted alpha channel or the Quick Mask (#28521).
const HISTORY_MISSING_CHANNEL: &str = "Cannot erase to history because the source history state has no matching channel.";

fn report(app: &mut PhotocraftApp, r: Result<Value, String>) {
    if let Err(e) = r {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

/// The alert this document gets instead of a Magic Eraser click (#12032): `Some(text)` means the
/// click is refused. The check is the engine's, so the press and `paint.magicEraser` can never
/// disagree about what is erased.
fn document_alert(app: &PhotocraftApp) -> Option<&'static str> {
    app.session.active().and_then(|st| photocraft_engine::eraser_cmds::magic_eraser_refusal(&st.doc))
}

/// The Background Eraser in an Indexed Color document (#11912): the cursor is a "no" sign and a press does nothing,
/// with no alert and no History step, as in Photoshop.
pub(crate) fn background_eraser_blocked(app: &PhotocraftApp, tool: Tool) -> bool {
    use photocraft_engine::eraser_cmds::{BACKGROUND_ERASER_INDEXED_ERROR, background_eraser_refusal};
    tool == Tool::BackgroundEraser && app.session.active().and_then(|st| background_eraser_refusal(&st.doc)) == Some(BACKGROUND_ERASER_INDEXED_ERROR)
}

/// A `paint.magicEraser` error as the alert it was meant to be (#12032), so a click that reaches
/// the command shows the same dialog the press shows rather than only the status bar.
fn error_alert(error: &str) -> Option<&'static str> {
    [MAGIC_ERASER_INDEXED_ERROR, MAGIC_ERASER_BITMAP_ERROR, MAGIC_ERASER_QUICK_MASK_ERROR, MAGIC_ERASER_MASK_ERROR, MAGIC_ERASER_ALPHA_ERROR]
        .into_iter()
        .find(|text| *text == error)
}

/// Opens the alert: the message and one OK button, as a refused Move press does
/// (`move_lock::prompt`).
fn refuse(app: &mut PhotocraftApp, message: &str) {
    crate::dialogs::alerts::alert(app, alert_text(message));
}

/// The alert in the UI language. Literal keys, so the translation report lists every alert for the
/// translators; `alert_keys_match_the_engine_texts` keeps them equal to the engine's texts.
pub(crate) fn alert_text(message: &str) -> &str {
    match message {
        MAGIC_ERASER_INDEXED_ERROR => {
            tl!("Could not use the magic eraser because it does not work with Indexed Color images (convert image to RGB Color mode to edit).")
        }
        MAGIC_ERASER_BITMAP_ERROR => {
            tl!("Could not use the magic eraser because it does not work with Bitmap images (convert image to Grayscale mode to edit).")
        }
        MAGIC_ERASER_QUICK_MASK_ERROR => tl!("The Magic Eraser does not work on channels. Leave Quick Mask, then click again."),
        MAGIC_ERASER_MASK_ERROR => tl!("Could not use the magic eraser because the target channels do not cover the composite."),
        MAGIC_ERASER_ALPHA_ERROR => tl!("Could not use the magic eraser because it does not work with alpha channels."),
        HISTORY_CANVAS_MISMATCH => tl!("Erase to History is unavailable because the canvas and history source have different sizes."),
        HISTORY_MISSING_LAYER => tl!("Cannot erase to history because the source history state has no matching layer."),
        HISTORY_MISSING_MASK => tl!("Cannot erase to history because the source history state has no matching mask."),
        HISTORY_MISSING_CHANNEL => tl!("Cannot erase to history because the source history state has no matching channel."),
        other => tl!(other),
    }
}

/// Magic Eraser click at document `(x, y)`. Returns false for other tools.
pub fn click(app: &mut PhotocraftApp, tool: Tool, x: f64, y: f64) -> bool {
    if tool != Tool::MagicEraser {
        return false;
    }
    // An Indexed Color or Bitmap document (#12032): the reference answers the click with its alert
    // and erases nothing, so the command is never reached - and the document keeps its History.
    if let Some(message) = document_alert(app) {
        refuse(app, message);
        return true;
    }
    let o = &app.ui.tool_options;
    // Tolerance and Opacity are sent as the whole numbers the bar shows, so a fraction restored from
    // tool memory erases the same as it reads. The bar's 0-decimal formatting rounds a .5 tie to the
    // even neighbour, so this does too (42.5 shows 42, 43.5 shows 44).
    let p = json!({
        "x": x.floor(),
        "y": y.floor(),
        "tolerance": o.magic_eraser_tolerance.round_ties_even(),
        "antiAlias": o.magic_eraser_anti_alias,
        "contiguous": o.magic_eraser_contiguous,
        "sampleAllLayers": o.sample_all.magic_eraser,
        "opacity": o.magic_eraser_opacity.round_ties_even(),
    });
    let r = app.run("paint.magicEraser", p);
    if let Err(e) = &r
        && let Some(message) = error_alert(e)
    {
        refuse(app, message);
    }
    report(app, r);
    true
}

/// Finishes a Background Eraser stroke. Returns false for other tools.
/// `mouse`: the stroke came from a mouse ([`mouse_stroke`]).
pub fn finish_stroke(app: &mut PhotocraftApp, tool: Tool, points: &[[f64; 3]], line: bool, mouse_shift_click: bool, mouse: bool) -> bool {
    if tool != Tool::BackgroundEraser {
        return false;
    }
    let mut p = background_eraser_params(app, points, line, mouse);
    crate::canvas::unsmoothed_line(&mut p, line);
    if mouse_shift_click {
        p["mouseShiftClick"] = json!(true);
    }
    let r = app.run("paint.backgroundEraser", p);
    report(app, r);
    true
}

/// `paint.backgroundEraser` params for a stroke along `points`: shared by the live preview and
/// the commit, with the jitter seed from the first point (`retouch_ui::stroke_seed`). `line`: the
/// first point is a confirmed ⇧-click's anchor, inserted ahead of the drag's recorded samples.
pub(crate) fn background_eraser_params(app: &PhotocraftApp, points: &[[f64; 3]], line: bool, mouse: bool) -> Value {
    let o = &app.ui.tool_options;
    json!({
        "points": background_eraser_points(app, points, line, mouse),
        "sampling": o.bg_sampling,
        "limits": o.bg_limits,
        "tolerance": stored_tolerance(o.bg_tolerance),
        "toleranceControl": o.bg_tolerance_control,
        "protectForegroundColor": o.bg_protect_fg,
        "seed": crate::retouch_ui::stroke_seed(points),
    })
}

/// The stroke's points, each with its pressure's source, so a mouse point (no pressure) stays
/// distinct from a pen at full pressure: Brush Pose gives the mouse its pressure, and Tolerance:
/// Pen Pressure follows it (#18057). A ⇧-click anchor keeps its recorded numeric pressure; the
/// samples after it match the stylus records of this drag, which do not include the anchor.
fn background_eraser_points(app: &PhotocraftApp, points: &[[f64; 3]], line: bool, mouse: bool) -> Value {
    let (anchor, drawn) = match points.split_first() {
        Some((anchor, drawn)) if line => (Some(anchor), drawn),
        _ => (None, points),
    };
    let drawn = drawn.iter().enumerate().map(|(i, p)| json!(background_eraser_sample(&app.stylus, i, p, mouse)));
    Value::Array(anchor.map(|a| json!(a)).into_iter().chain(drawn).collect())
}

/// Drag sample `i` at `p` as the Background Eraser's preview and commit both get it. The canvas
/// gives a mouse pointer a full-pressure reading, so a mouse stroke drops the pressure's presence
/// here: Brush Pose then supplies the mouse's pressure, as for a point without pen data.
pub(crate) fn background_eraser_sample(stylus: &crate::stylus::Stylus, i: usize, p: &[f64; 3], mouse: bool) -> photocraft_engine::paint::StrokePoint {
    let mut sp = stylus.stroke_point(i, p);
    sp.pressure_present &= !mouse;
    sp
}

/// Whether a Background Eraser stroke comes from a mouse: neither a pen pointer nor a pen
/// reading from the tablet feed (which a pen gives where the pointer itself reads as a mouse).
pub(crate) fn mouse_stroke(stylus: &crate::stylus::Stylus, pen: bool) -> bool {
    !pen && stylus.feed.get().is_none()
}

/// The tool a drag with `tool` runs as: the History Brush for an Eraser that erases to history. ⌥
/// at the press reverses the option for that stroke, as in Photoshop.
pub fn drag_tool(app: &mut PhotocraftApp, tool: Tool, alt: bool, connecting_line: bool) -> Option<Tool> {
    let planned = planned_drag_tool(app, tool, alt, connecting_line);
    if planned.is_none() {
        refuse(app, history_unavailable(app).unwrap_or(HISTORY_CANVAS_MISMATCH));
    }
    planned
}

/// [`drag_tool`] without the refusal: `None` is a stroke that is refused. The pointer's cursor reads it too.
pub(crate) fn planned_drag_tool(app: &PhotocraftApp, tool: Tool, alt: bool, connecting_line: bool) -> Option<Tool> {
    // A first Shift press has no line to preserve. Only a connection to an earlier point keeps the old route.
    if tool == Tool::Eraser && !connecting_line && !history_available(app) {
        return if alt { None } else { Some(Tool::Eraser) };
    }
    Some(if tool == Tool::Eraser && app.ui.tool_options.erase_to_history != alt { Tool::HistoryBrush } else { tool })
}

/// Writes the Erase to History checkbox. In Block mode a change forgets the last point, so the next ⇧-click makes a
/// mark of its own (#28494). Brush and Pencil modes were not measured and keep the point.
pub(crate) fn set_erase_to_history(app: &mut PhotocraftApp, on: bool) {
    if app.ui.tool_options.erase_to_history != on {
        app.ui.tool_options.erase_to_history = on;
        if block_mode(app, app.ui.tool) {
            app.last_stroke_end = None;
        }
    }
}

/// Follows Erase to History as the Block Eraser has it while ⌥ is held or not (`alt`): a change forgets the last
/// point, also when it turns back before the next click (#28494). Called at each press ([`track_history_press`]) and,
/// through [`track_history_input`], for every change of ⌥ that counts. While the option is unavailable ⌥ changes nothing, so the point stays.
pub(crate) fn track_history_option(app: &mut PhotocraftApp, alt: bool) {
    let now = block_mode(app, app.ui.tool).then_some(app.ui.tool_options.erase_to_history != alt);
    let before = std::mem::replace(&mut app.block_eraser_history, now);
    if before.is_some() && now.is_some() && before != now && history_available(app) {
        app.last_stroke_end = None;
        app.block_eraser_history_changed = true;
    }
}

/// [`track_history_option`] over the input of a window's pass, before its canvas runs: each change of the keyboard's ⌥
/// in turn, as a tap that begins and ends inside one frame leaves the sampled ⌥ as it was, then ⌥ as it is now, with an
/// ⌥ latched in the Modifier Keys panel held as at the press. A pass's input ends at its press (the framework's
/// one-press rule), so a tap before a press counts before it and a tap after it counts in the next pass. Only the window
/// that has the keyboard knows ⌥, so the others leave it as that one last had it.
///
/// Automation lets a request's modifiers go on its own after a click or key, in an injected step that moves no pointer.
/// That is no key going up between clicks: outside a held painting stroke it does not count, and ⌥ stays as the last
/// press had it ([`track_history_press`]).
pub(crate) fn track_history_input(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let injected = craft::ui::runtime::windows::WindowHost::of(ctx).injected_pass();
    let (changes, held, moved) = ctx.input(|i| {
        let changes: Vec<bool> = i.events.iter().filter_map(|e| if let egui::Event::ModifiersChanged(m) = e { Some(m.alt) } else { None }).collect();
        (changes, i.focused.then_some(i.modifiers.alt), i.events.iter().any(|e| matches!(e, egui::Event::PointerMoved(_))))
    });
    let release_counts = !injected || moved || crate::canvas::paint_tool::stroking(app).is_some();
    for alt in changes.into_iter().chain(held) {
        if std::mem::replace(&mut app.block_eraser_keyboard_alt, alt) != alt && (alt || release_counts) {
            app.block_eraser_alt = alt;
            track_history_option(app, alt || app.ui.shell.latched.alt);
        }
    }
    track_history_option(app, app.block_eraser_alt || app.ui.shell.latched.alt);
}

/// [`track_history_option`] at a press with `alt`, the latched ⌥ included: ⌥ can go down in the same pass as the press,
/// and automation's press carries an ⌥ of its own, which is kept as the one held. A latched ⌥ hides the key's, so it
/// leaves that as it was.
pub(crate) fn track_history_press(app: &mut PhotocraftApp, alt: bool) {
    if !app.ui.shell.latched.alt {
        app.block_eraser_alt = alt;
    }
    track_history_option(app, alt);
    app.block_eraser_history_changed = false;
}

/// Whether Erase to History changed between the press and the release of the Block Eraser's `stroke`, also when it is
/// back at the press's value: the stroke's end then starts no line (#28494). The stroke's own ⌥ is compared too: a
/// release can carry modifiers that no change of ⌥ in the window's input announced.
pub(crate) fn history_changed_since_press(app: &PhotocraftApp, stroke: &crate::canvas::paint_tool::PaintStroke) -> bool {
    block_mode(app, app.ui.tool) && (app.block_eraser_history_changed || (stroke.modifiers.alt != stroke.live.alt && history_available(app)))
}

/// The measured Erase to History availability without a selection ([`history_unavailable`]). This does
/// not alter the saved flag, so Undo, a same-size rotation or a DPI-only change restores it.
pub(crate) fn history_available(app: &PhotocraftApp) -> bool {
    history_unavailable(app).is_none()
}

/// Whether the unavailable checkbox keeps its stored check mark: greyed on a layer its source lacks (#17692), hidden
/// for a source of another canvas size (#17691) and for a mask or channel its source lacks (#28514, #28521), as measured.
/// In a converted Bitmap document (#27167) the mark was not measured and stays as stored.
pub(crate) fn history_keeps_check(app: &PhotocraftApp) -> bool {
    crate::canvas::paint_target(app).as_str() == Some("pixels") && matches!(history_unavailable(app), Some(HISTORY_MISSING_LAYER | ERASER_MODE_MISMATCH))
}

/// Why Erase to History is unavailable, as the alert ⌥ gets: the source has another canvas size, the document is a
/// Bitmap and the source is not (#27167; other modes stay available and refuse the stroke, #17685), the source holds
/// two or more layers but not the active one (#17692), or it lacks the targeted mask (#28514, #28521), alpha channel or
/// Quick Mask (#28521). A selection was not measured, nor were Pencil and Block mode on a layer's mask, an alpha channel
/// or the Quick Mask: they keep the command's own refusals.
fn history_unavailable(app: &PhotocraftApp) -> Option<&'static str> {
    use photocraft_engine::history_source::{
        MissingMask, canvas_size_mismatch, checked_source, eraser_source_lacks_channel, eraser_source_lacks_layer, eraser_source_lacks_mask,
    };
    let st = app.session.active()?;
    if st.doc.selection.is_some() {
        return None;
    }
    let brush_mode = !pencil_mode(app, Tool::Eraser) && !block_mode(app, Tool::Eraser);
    let group = || st.active_layer.and_then(|id| st.doc.layer(id)).is_some_and(|layer| matches!(layer.content, photocraft_doc::LayerContent::Group(_)));
    let bitmap_mismatch = || {
        st.doc.mode == ColorMode::Bitmap && matches!(checked_source(st, &Value::Null, "paint.historyBrush"), Ok(Ok(source)) if source.mode != ColorMode::Bitmap)
    };
    let target = crate::canvas::paint_target(app);
    let filter = match target.as_str() {
        Some("pixels") if canvas_size_mismatch(st) => return Some(HISTORY_CANVAS_MISMATCH),
        Some("pixels") if bitmap_mismatch() => return Some(ERASER_MODE_MISMATCH),
        Some("pixels") => return st.active_layer.is_some_and(|id| eraser_source_lacks_layer(st, id)).then_some(HISTORY_MISSING_LAYER),
        Some("mask") if brush_mode || group() => false,
        Some("filterMask") => true,
        Some("mask") => return None,
        _ => return (brush_mode && eraser_source_lacks_channel(st, &target)).then_some(HISTORY_MISSING_CHANNEL),
    };
    Some(match eraser_source_lacks_mask(st, st.active_layer?, filter)? {
        MissingMask::Layer => HISTORY_MISSING_LAYER,
        MissingMask::Mask => HISTORY_MISSING_MASK,
    })
}

/// Whether `tool` is the Eraser in Pencil mode: it erases hard, aliased pixels through
/// `paint.pencil` (`"erase": true`) and shows the Pencil's pixel-grid cursor (#2662).
pub fn pencil_mode(app: &PhotocraftApp, tool: Tool) -> bool {
    tool == Tool::Eraser && app.ui.tool_options.eraser_mode == "pencil"
}

/// Whether `tool` is the Eraser in Block mode: it erases a hard square of 16 screen pixels
/// (`16 / zoom` document pixels) through `paint.pencil` (`"block": true`); Size, Hardness,
/// Opacity and Flow don't apply (#2770).
pub fn block_mode(app: &PhotocraftApp, tool: Tool) -> bool {
    tool == Tool::Eraser && app.ui.tool_options.eraser_mode == "block"
}

/// Whether the fired command `id` is a brush size or hardness key (`[`, `]`, ⇧[, ⇧]) that the Eraser in Block mode
/// ignores, as in Photoshop: the block is 16 screen pixels whatever the tip, so the keys change nothing and leave the
/// stored tip for Brush and Pencil mode, with no journal or history entry (#17695).
pub(crate) fn block_mode_ignores_key(app: &PhotocraftApp, id: &str) -> bool {
    block_mode(app, app.ui.tool)
        && matches!(id, "tools.decreaseBrushSize" | "tools.increaseBrushSize" | "tools.decreaseBrushHardness" | "tools.increaseBrushHardness")
}

/// The Block's edge in document pixels at the current zoom, as the cursor and the line preview outline it: what the
/// engine erases, but never less than one pixel. Above 1600 % the engine's square can cover nothing (#28498).
pub fn block_size(app: &PhotocraftApp) -> f32 {
    photocraft_engine::brush_cmds::block_size(f64::from(app.point_zoom()), f64::from(app.canvas_ppp())).max(1.0)
}

/// A Tolerance as the field stores it: a whole number in 1..=100, the default 50 for a value
/// that is no number. Strokes use it too, so a restored setting erases the same before and after
/// the options bar shows it.
pub(crate) fn stored_tolerance(v: f32) -> f32 {
    if v.is_finite() { v.round().clamp(1.0, 100.0) } else { 50.0 }
}

/// A check box named `label` over `value`.
fn check(ui: &mut egui::Ui, label: &str, value: Bind<'_, bool>, tip: Option<&str>) {
    let mut checkbox = Checkbox::new(value).label(label.to_owned());
    if let Some(tip) = tip {
        checkbox = checkbox.tooltip(tip.to_owned());
    }
    checkbox.show(ui);
}

/// The members of the Eraser group's options bars, added to the host's `Bar` body. Returns false
/// for other tools. The Eraser's own Mode is `PaintBar::eraser_mode`, not a member here.
pub fn options_bar(ui: &mut egui::Ui, app: &mut PhotocraftApp, tool: Tool) -> bool {
    match tool {
        Tool::MagicEraser => magic_eraser_members(ui, app),
        Tool::BackgroundEraser => background_eraser_members(ui, app),
        _ => return false,
    }
    true
}

fn magic_eraser_members(ui: &mut egui::Ui, app: &mut PhotocraftApp) {
    // Whole numbers; a value past the range keeps the closest one and says so (#12019).
    let mut alerts = Vec::new();
    let tolerance = option_cells::number(tl!("Tolerance:"), bind_tracked!(app.ui.tool_options => magic_eraser_tolerance), 0.0..=255.0)
        .whole()
        .tooltip(tl!("Erase range of similar colors"))
        .show(ui);
    alerts.extend(tolerance.out_of_range);
    let (anti_alias, contiguous, sample_all) = bind_tracked!(app.ui.tool_options => magic_eraser_anti_alias, magic_eraser_contiguous, sample_all.magic_eraser);
    check(ui, tl!("Anti-alias"), anti_alias, Some(tl!("Smoothes edge transition")));
    check(ui, tl!("Contiguous"), contiguous, Some(tl!("Erase only contiguous pixels")));
    check(ui, tl!("Sample All Layers"), sample_all, Some(tl!("Use merged data to determine areas to erase")));
    Divider::vertical().show(ui);
    let opacity = option_cells::number(tl!("Opacity:"), bind_tracked!(app.ui.tool_options => magic_eraser_opacity), 1.0..=100.0)
        .whole()
        .unit("%")
        .tooltip(tl!("Set opacity for fill"))
        .show(ui);
    for alert in &alerts {
        option_cells::range_alert(app, ui, alert);
    }
    // The framework would write "1 %" with a space; the reference writes "1%", as for the Paint Bucket's Opacity.
    if opacity.out_of_range.is_some() {
        let _ = crate::dialogs::alerts::alert(app, tl!(crate::panels::options_bar::fill::PAINT_BUCKET_OPACITY_ALERT));
    }
}

/// The brush tip's whole-degree angle control in a tool's options bar.
pub(crate) fn brush_angle_field(angle: &mut f32) -> option_cells::NumberCell<'_> {
    option_cells::number(tl!("Angle"), Bind::bound(angle), -180.0..=180.0)
        .whole()
        .unit("°")
        .icon(IconSpec::svg(IconId::new("rotate_cw")))
        .tooltip(tl!("Set the brush angle"))
}

fn background_eraser_members(ui: &mut egui::Ui, app: &mut PhotocraftApp) {
    let mut alerts = Vec::new();
    {
        let sampling = [
            Entry::new("continuous".to_string(), tl!("Sampling: Continuous")).icon(IconId::new("eyedropper")),
            Entry::new("once".to_string(), tl!("Sampling: Once")).icon(IconId::new("target")),
            Entry::new("backgroundSwatch".to_string(), tl!("Sampling: Background Swatch")).icon(IconId::new("square")),
        ];
        let picked = Segmented::new(tl!("Sampling"), Bind::given(app.ui.tool_options.bg_sampling.clone()), &sampling).show(ui).value().cloned();
        if let Some(sampling) = picked {
            app.ui.tool_options.bg_sampling = sampling;
        }
        Divider::vertical().show(ui);

        let limits = [
            Entry::new("discontiguous".to_string(), tl!("Discontiguous")),
            Entry::new("contiguous".to_string(), tl!("Contiguous")),
            Entry::new("findEdges".to_string(), tl!("Find Edges")),
        ];
        // In a `Field`, as Color Replacement's Limits: a bare control's label only names it (#16338).
        let picked = Field::new(tl!("Limits:"))
            .show(ui, |ui, _| {
                Select::new(tl!("Limits:"), Bind::given(app.ui.tool_options.bg_limits.clone()), &limits)
                    .tooltip(tl!("How far to let the erasing spread").to_owned())
                    .show(ui)
                    .events
                    .committed()
                    .cloned()
            })
            .inner
            .flatten();
        if let Some(limits) = picked {
            app.ui.tool_options.bg_limits = limits;
        }

        // Shown as the stroke reads it; written back only when the user edits it.
        let shown = stored_tolerance(app.ui.tool_options.bg_tolerance);
        let mut tolerance = shown;
        let alert = option_cells::number(tl!("Tolerance:"), Bind::bound(&mut tolerance), 1.0..=100.0)
            .whole()
            .unit("%")
            .tooltip(tl!("Erase range of similar colors"))
            .show(ui)
            .out_of_range;
        if tolerance != shown {
            app.ui.tool_options.bg_tolerance = tolerance;
        }
        alerts.extend(alert);
    }

    // Angle and Pressure for Size edit the tool's own brush (the shell swaps one in per tool).
    let before = (*app.session.tools.brush).clone();
    let mut brush = before.clone();
    let angle_out = brush_angle_field(&mut brush.angle).show(ui);
    // One scrub is one gesture, so one history step.
    let mut key = angle_out.events.iter().find_map(|e| crate::history_keys::coalesce("brush", e));
    alerts.extend(angle_out.out_of_range);

    check(ui, tl!("Protect Foreground Color"), bind_tracked!(app.ui.tool_options => bg_protect_fg), Some(tl!("Do not erase the foreground swatch color")));

    let (picked, pressure_key) = pressure_size_toggle(ui, brush.pressure_size);
    if let Some(on) = picked {
        brush.pressure_size = on;
        key = pressure_key.or(key);
    }
    crate::brush_panel::commit_keyed(app, &before, &brush, key);

    for alert in &alerts {
        option_cells::range_alert(app, ui, alert);
    }
}

/// The options bar's "Pressure for Size" toggle button over a tool brush's `pressure_size` (the Background Eraser's,
/// Smudge's and the Blur tool's, #12648).
/// Returns the value picked this frame and the history key of its gesture.
pub(crate) fn pressure_size_toggle(ui: &mut egui::Ui, on: bool) -> (Option<bool>, Option<String>) {
    let out = ToggleButton::new(tl!("Always use pressure for size"), Bind::given(on))
        .icon(IconId::new("target"))
        .icon_only()
        .tooltip(tl!("Always use Pressure for Size. When off, Brush Preset controls pressure").to_owned())
        .show(ui);
    (out.value().copied(), out.events.iter().find_map(|e| crate::history_keys::coalesce("brush", e)))
}

#[cfg(test)]
mod tests {
    use super::super::brush_refusal::brush_refusal_alert_tests::alerts;
    use super::*;
    use photocraft_doc::{Color, ColorMode, Document, SampleType, Size};

    /// #12032: the literal translation keys are the engine's alert texts, so an English UI shows
    /// exactly what `paint.magicEraser` answers and the catalogs translate the right string.
    #[test]
    fn alert_keys_match_the_engine_texts() {
        crate::i18n::with_language(crate::i18n::Lang::EN, || {
            for text in
                [MAGIC_ERASER_INDEXED_ERROR, MAGIC_ERASER_BITMAP_ERROR, MAGIC_ERASER_QUICK_MASK_ERROR, MAGIC_ERASER_MASK_ERROR, MAGIC_ERASER_ALPHA_ERROR]
            {
                assert_eq!(alert_text(text), text);
            }
        });
    }

    /// The app with a white 64x48 document in `mode` open and the Magic Eraser picked: a click on
    /// it would wipe the flat canvas out.
    fn app_in(mode: ColorMode) -> Box<PhotocraftApp> {
        let mut s = photocraft_engine::Session::new();
        s.add_document(Document::with_background("p", Size::new(64, 48), mode, SampleType::U8, Color::WHITE), None);
        let mut app = PhotocraftApp::new(s, crate::Services::default());
        app.ui.tool = Tool::MagicEraser;
        app
    }

    /// #12032: the press in an Indexed Color or a Bitmap document shows the reference's alert - the
    /// measured text and an OK button - and runs nothing: no History step, no erase, the Background
    /// stays a Background, and the alert rather than the status bar carries the message.
    #[test]
    fn a_press_in_an_indexed_or_bitmap_document_shows_the_alert_and_erases_nothing() {
        for (case, mode, want) in [("Indexed", ColorMode::Indexed, MAGIC_ERASER_INDEXED_ERROR), ("Bitmap", ColorMode::Bitmap, MAGIC_ERASER_BITMAP_ERROR)] {
            let mut app = app_in(mode);
            let st = app.session.active().unwrap();
            let (doc, steps) = (st.doc.clone(), st.history.past_len());
            let id = st.active_layer.unwrap();
            assert!(click(&mut app, Tool::MagicEraser, 2.0, 2.0), "{case}: the Magic Eraser takes the click");
            assert_eq!(alerts(&app), [want], "{case}: one alert with the reference's text");
            let st = app.session.active().unwrap();
            assert!(std::sync::Arc::ptr_eq(&doc, &st.doc), "{case}: the command never ran");
            assert_eq!(st.history.past_len(), steps, "{case}: no History step");
            assert_eq!(st.doc.layer(id).unwrap().name, "Background", "{case}: still a Background");
            assert!(st.doc.layer(id).unwrap().surface().unwrap().rgba(2, 2)[3] > 0.0, "{case}: nothing erased");
            assert!(!app.ui.status_error, "{case}: the alert is the answer, not the status bar");
            // OK closes it, and the next press answers the same way: the document is no more
            // erasable than it was.
            let id = app.framework.dialogs.open_dialogs().first().map(|d| d.id).unwrap();
            let ctx = app.ctx().clone();
            crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
            click(&mut app, Tool::MagicEraser, 10.0, 10.0);
            assert_eq!(alerts(&app), [want], "{case}: the next press is refused too");
            assert_eq!(app.session.active().unwrap().history.past_len(), steps, "{case}: still no History step");
        }
    }

    /// #12032: the new press check leaves every document the tool can edit exactly as it was: the
    /// click erases, no alert opens.
    #[test]
    fn a_press_in_an_editable_document_still_erases() {
        for (case, mode) in [
            ("RGB", ColorMode::Rgb),
            ("Grayscale", ColorMode::Grayscale),
            ("CMYK", ColorMode::Cmyk),
            ("Lab", ColorMode::Lab),
            ("Duotone", ColorMode::Duotone),
            ("Multichannel", ColorMode::Multichannel),
        ] {
            let mut app = app_in(mode);
            let steps = app.session.active().unwrap().history.past_len();
            assert!(click(&mut app, Tool::MagicEraser, 2.0, 2.0), "{case}");
            assert!(alerts(&app).is_empty(), "{case}: no alert");
            let st = app.session.active().unwrap();
            let id = st.active_layer.unwrap();
            assert_eq!(st.doc.layer(id).unwrap().name, "Layer 0", "{case}: the Background became a layer");
            assert_eq!(st.doc.layer(id).unwrap().surface().unwrap().rgba(2, 2)[3], 0.0, "{case}: erased to transparency");
            assert_eq!(st.history.past_len(), steps + 1, "{case}: one undo step");
        }
    }
}

#[cfg(test)]
#[path = "eraser_history_bitmap_greyed_tests.rs"]
mod eraser_history_bitmap_greyed_tests;

#[cfg(test)]
#[path = "eraser_block_mode_keys_tests.rs"]
mod eraser_block_mode_keys_tests;

#[cfg(test)]
#[path = "bg_eraser_tolerance_pose_tests.rs"]
mod bg_eraser_tolerance_pose_tests;

#[cfg(test)]
#[path = "eraser_preset_mode_tests.rs"]
mod eraser_preset_mode_tests;
