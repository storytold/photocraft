//! UI for the retouching tools (healing, patch, clone, history brush, art history brush,
//! blur/sharpen/smudge, dodge/burn/sponge, Mixer Brush, Color Replacement) and the smart
//! selection tools (Quick Selection, Object Selection): gesture → engine command, options bars,
//! and the clone-source marker point. The options bars are in [`bar`].

use craft::keymap::Mods;
use photocraft_engine::presets::PresetsExt;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::state::Tool;

/// The tool a stroke uses with ⌥ held: Dodge and Burn swap, as do Blur and Sharpen.
pub(crate) fn alt_flipped(tool: Tool, alt: bool) -> Tool {
    match (tool, alt) {
        (Tool::Dodge, true) => Tool::Burn,
        (Tool::Burn, true) => Tool::Dodge,
        (Tool::Blur, true) => Tool::Sharpen,
        (Tool::Sharpen, true) => Tool::Blur,
        _ => tool,
    }
}

/// Fits the params `p` of a stroke of `tool` that ⌥ swapped from the other tool (`alt_flipped`).
/// Dodge and Burn are marked, so the engine tones them as the reference does with Protect Tones off
/// (#12676); with Protect Tones on the result stays the other tool's own. They keep the options of
/// the tool in hand, not those of the tool it swaps to (#33244). Blur and Sharpen take the
/// Strength of the tool that was pressed, the one the options bar shows (#33405).
pub(crate) fn alt_swap(app: &PhotocraftApp, tool: Tool, alt: bool, p: &mut Value) {
    if !alt {
        return;
    }
    let o = &app.ui.tool_options;
    match tool {
        Tool::Dodge | Tool::Burn => {
            let own = o.tone(alt_flipped(tool, alt));
            p["range"] = json!(own.range);
            p["exposure"] = json!(own.exposure);
            p["protectTones"] = json!(own.protect_tones);
            p["altSwap"] = json!(true);
        }
        Tool::Sharpen => p["strength"] = json!(o.strength),
        Tool::Blur => p["strength"] = json!(o.sharpen_strength),
        _ => {}
    }
}

/// A Smudge stroke with ⌥ held at the press turns Finger Painting the other way for that one stroke, as in Photoshop
/// (#12957): `p` is the stroke's `paint.smudge` params. The options bar keeps its value. Only measured at Strength
/// 100 %, so a lower Strength keeps today's behaviour (the issue's "not measured" case).
pub(crate) fn alt_finger_painting(tool: Tool, alt: bool, p: &mut Value) {
    if tool == Tool::Smudge
        && alt
        && p.get("strength").and_then(Value::as_f64).is_some_and(|s| s >= 100.0)
        && let Some(on) = p.get("fingerPainting").and_then(Value::as_bool)
    {
        p["fingerPainting"] = json!(!on);
    }
}

/// Clone Stamp / Healing Brush params for the options bar and the clone source (without
/// `points` and `target`): shared by the live preview and the commit. `None` when no source
/// point is set yet.
pub(crate) fn clone_params(app: &PhotocraftApp) -> Option<Value> {
    clone_params_for(app, app.ui.tool)
}

// A release can arrive after a tool switch; Aligned and Behind follow the stroke's press tool
// (#12100, #12602).
fn clone_params_for(app: &PhotocraftApp, stroke_tool: Tool) -> Option<Value> {
    // Refused there (`healing_refused`): no live preview either.
    if healing_in_indexed(app, app.ui.tool) {
        return None;
    }
    let o = &app.ui.tool_options;
    // The options bar's Mode is the tool's own brush's; a Healing stroke released after switching to
    // the Clone Stamp must not send Behind to `paint.healingBrush`, which has no such mode.
    let behind = stroke_tool == Tool::CloneStamp && app.ui.tool == Tool::CloneStamp && app.session.tools.brush.behind;
    let mode = if behind { "Behind" } else { crate::blend_keys::brush_tool_mode(app.ui.tool, app.session.tools.brush.mode).label() };
    // View › Pattern Preview: both tools carry a stroke on across the canvas edges (#8883).
    let sample = if clone_stamp_indexed(app) { "current" } else { o.clone_sample.as_str() };
    let aligned = if stroke_tool == Tool::Healing { o.healing_aligned } else { o.clone_aligned };
    let mut p = json!({"aligned": aligned, "sampleLayer": sample, "mode": mode, "wrap": crate::view_cmds::pattern_preview_on(app)});
    if stroke_tool == Tool::Healing {
        p["ignoreAdjustments"] = json!(o.healing_ignore_adjustments);
    }
    // The Healing Brush's Replace row (#12101): the stroke copies the source; the word rides the
    // params in place of the brush's blend mode. The Clone Stamp never sends it.
    if app.ui.tool == Tool::Healing && o.healing_replace {
        p["mode"] = json!("replace");
    }
    // The Healing Brush's Source: Pattern (#12104). The control alone decides: an Alt-click puts
    // it back to Sampled (`set_source`), and Pattern picked after that paints the pattern again.
    // The stroke's press tool speaks for it, as Aligned and Behind already do: a tool key pressed
    // while the Healing button is held must not drop the pattern source at the release.
    let mut pattern_source = false;
    if stroke_tool == Tool::Healing && o.healing_source == "pattern" {
        pattern_source = true;
        p["sourceMode"] = json!("pattern");
        // The tool's last pick while the library still has it, as the bar's swatch shows.
        let items = &app.session.patterns.items;
        let id = items
            .iter()
            .find(|p| p.id == o.healing_pattern)
            .or_else(|| photocraft_engine::presets::patterns::current(&app.session))
            .or(items.first())
            .map(|p| p.id.clone());
        if let Some(id) = id {
            p["pattern"] = json!(id);
        }
    }
    if app.ui.tool == Tool::CloneStamp {
        p["opacity"] = json!(app.session.tools.brush.opacity * 100.0);
        p["flow"] = json!(app.session.tools.brush.flow * 100.0);
    }
    // The Clone Source panel's active slot (set by ⌥-click) drives the stroke: the engine keeps
    // the aligned pairing and applies the slot's scale/rotation/flip. An empty slot refuses to
    // paint, as with no source at all: `ui.clone_source` / `ui.clone_offset` carry no document,
    // so falling back to them would read another document's coordinates from this one's pixels.
    // A pattern-source stroke asks for no source point at all (#12104).
    if pattern_source {
        return Some(p);
    }
    app.session.presets().clone.active().source?;
    Some(p)
}

/// The Spot Healing Brush in an Indexed Color document, which it refuses; its options bar then offers only Create
/// Texture and greys Sample All Layers, as the reference's does (#12582).
pub(crate) fn spot_healing_indexed(app: &PhotocraftApp) -> bool {
    app.ui.tool == Tool::SpotHealing && app.session.active().is_some_and(|st| st.doc.mode == photocraft_doc::ColorMode::Indexed)
}

/// The Clone Stamp in an Indexed Color document, where the reference greys Sample at Current Layer
/// and names the Normal Mode "Threshold" (#12613).
pub(crate) fn clone_stamp_indexed(app: &PhotocraftApp) -> bool {
    app.ui.tool == Tool::CloneStamp && app.session.active().is_some_and(|st| st.doc.mode == photocraft_doc::ColorMode::Indexed)
}

/// History Brush params for the live preview and the commit (without `points` and `target`): the
/// options bar's Mode and the tool's own brush. For an Eraser with Erase to History they also
/// carry `eraseToHistory` and the Eraser's Pencil or Block tip.
pub(crate) fn history_brush_params(app: &PhotocraftApp) -> Value {
    history_brush_params_with(app, app.ui.tool_options.erase_to_history)
}

/// [`history_brush_params`], with Erase to History on whatever the option says: ⌥ reverses the
/// option for one stroke.
fn history_brush_params_with(app: &PhotocraftApp, erase_to_history: bool) -> Value {
    // The tool's tip goes in the params: the session's brush changes with the tool, if a tool key
    // is pressed mid-stroke.
    let brush = &*app.session.tools.brush;
    let mut p = json!({
        // Behind is a mode of the History Brush's list (#12849), as of the Pattern Stamp's.
        "mode": if brush.behind && app.ui.tool == Tool::HistoryBrush { "Behind" } else { brush.mode.label() },
        "opacity": brush.opacity * 100.0,
        "flow": brush.flow * 100.0,
        "size": brush.size,
        "hardness": brush.hardness * 100.0,
        "spacing": brush.spacing * 100.0,
    });
    // The whole brush too (tip shape, sampled tip, dynamics, smoothing), so the commit and any
    // replay paint with the brush the stroke was pressed with. Stored tips go as references
    // (`recorded_settings`, as each tool's remembered brush); only with a sampled tip or pattern
    // too big for that, not yet in the preset store, does the brush go in full. `square` is
    // written out even when off.
    let mut whole = photocraft_engine::brush_cmds::recorded_settings(brush);
    if let Some(o) = whole.as_object_mut() {
        o.insert("square".into(), json!(brush.square));
        p["brush"] = whole;
    }
    if app.ui.tool == Tool::Eraser && erase_to_history {
        p["eraseToHistory"] = json!(true);
        // The Eraser's Pencil and Block tips (as `strokes::stroke_params`).
        if crate::eraser_ui::pencil_mode(app, Tool::Eraser) {
            p["pencil"] = json!(true);
            // Pencil mode has no Flow control: the Brush mode's setting must not carry over.
            p["flow"] = json!(100.0);
        }
        if crate::eraser_ui::block_mode(app, Tool::Eraser) {
            p["block"] = json!(true);
            p["zoom"] = json!(app.point_zoom());
            p["displayScale"] = json!(app.canvas_ppp());
        }
    }
    p
}

/// The options a stroke of `tool` keeps from its press (`canvas::Drag::history_params`).
pub(crate) fn history_params_at_press(app: &PhotocraftApp, tool: Tool, alt: bool) -> Option<Value> {
    (tool == Tool::HistoryBrush).then(|| history_brush_params_with(app, alt != app.ui.tool_options.erase_to_history))
}

/// The command and options-bar params (without `points` and `target`) of a sequential-dab tool:
/// Blur, Sharpen, Smudge, Dodge, Burn, Sponge. Shared by the live preview and the commit.
pub(crate) fn dab_params(app: &PhotocraftApp, tool: Tool) -> Option<(&'static str, Value)> {
    let o = &app.ui.tool_options;
    Some(match tool {
        Tool::Blur => ("paint.blur", json!({"strength": o.strength, "sampleAllLayers": o.sample_all.blur, "mode": o.blur_mode.label()})),
        Tool::Sharpen => (
            "paint.sharpen",
            json!({"strength": o.sharpen_strength, "protectDetail": o.protect_detail, "sampleAllLayers": o.sample_all.sharpen, "mode": o.sharpen_mode.label()}),
        ),
        Tool::Smudge => (
            "paint.smudge",
            json!({"strength": o.smudge_strength, "fingerPainting": o.finger_painting, "sampleAllLayers": o.sample_all.smudge, "mode": o.smudge_mode.label()}),
        ),
        Tool::Dodge | Tool::Burn => {
            let t = o.tone(tool);
            (if tool == Tool::Dodge { "paint.dodge" } else { "paint.burn" }, json!({"range": t.range, "exposure": t.exposure, "protectTones": t.protect_tones}))
        }
        // Flow as the bar's field stores it (#12976), so a restored fraction paints what the bar shows.
        Tool::Sponge => ("paint.sponge", json!({"mode": o.sponge_mode, "flow": crate::eraser_ui::stored_tolerance(o.sponge_flow), "vibrance": o.vibrance})),
        _ => return None,
    })
}

/// `paint.colorReplacement` params from the options bar (without `points`): shared by the live
/// preview and the commit. The replacement `color` is the foreground, recorded so a replayed
/// stroke paints the same colour; Background Swatch sampling matches the background colour.
pub(crate) fn color_replacement_params(app: &PhotocraftApp) -> Value {
    let o = &app.ui.tool_options;
    json!({
        "color": app.session.tools.foreground,
        "mode": o.cr_mode,
        "sampling": o.cr_sampling,
        "limits": o.cr_limits,
        // As the field stores it (#11930), so a restored fraction replaces the same pixels before
        // and after the options bar shows it.
        "tolerance": crate::eraser_ui::stored_tolerance(o.cr_tolerance),
        // The popup's "Tolerance:" control (#17786): on Pen Pressure each dab's tolerance follows the pen.
        "toleranceControl": o.cr_tolerance_control,
        "antiAlias": o.cr_anti_alias,
        // A mask or channel target is refused: the tool recolours layer pixels only.
        "target": crate::canvas::paint_target(app),
    })
}

/// `paint.patternStamp` params from the options bar and the Patterns panel (without `points` and
/// `target`): shared by the live preview and the commit. The jitter `seed` comes from the stroke's
/// first point, so the live stroke (which starts with only that point) and the commit agree.
pub(crate) fn pattern_stamp_params(app: &PhotocraftApp, points: &[[f64; 3]]) -> Value {
    let o = &app.ui.tool_options;
    let mut p = json!({
        "aligned": o.pattern_stamp_aligned,
        "impressionist": o.pattern_stamp_impressionist,
        "scale": o.pattern_stamp_scale,
        "angle": o.pattern_stamp_angle,
        "seed": stroke_seed(points),
        // The options bar's Mode is the tool's own brush's; Behind is a mode of that list.
        "mode": if app.session.tools.brush.behind { "Behind" } else { app.session.tools.brush.mode.label() },
        "opacity": app.session.tools.brush.opacity * 100.0,
        "flow": app.session.tools.brush.flow * 100.0,
    });
    if o.pattern_stamp_aligned
        && let Some(ph) = app.ui.pattern_stamp_phase
    {
        p["phase"] = json!(ph);
    }
    if let Some(id) = pattern_stamp_pattern_id(app) {
        p["pattern"] = json!(id);
    }
    p
}

/// The pattern the Pattern Stamp paints with (#12868): its own choice when it has one and that
/// pattern still exists, else the shared selection Fill and the Paint Bucket read, else the first
/// pattern in the library. Reset Tool sets the tool's own choice without touching the shared one.
pub(crate) fn pattern_stamp_pattern_id(app: &PhotocraftApp) -> Option<String> {
    app.ui
        .tool_options
        .pattern_stamp_pattern
        .as_deref()
        .and_then(|id| app.session.patterns.items.iter().find(|p| p.id == id))
        .map(|p| p.id.clone())
        .or_else(|| photocraft_engine::presets::patterns::current(&app.session).or(app.session.patterns.items.first()).map(|x| x.id.clone()))
}

/// The jitter seed of a stroke drawn live and committed on release: from its first position, which
/// the live stroke and the commit share (the engine's default hashes every point, which the live
/// stroke doesn't have yet).
pub(crate) fn stroke_seed(points: &[[f64; 3]]) -> u64 {
    // Position only: a pen tap raises the first point's pressure on release (#1798).
    let first = points.first().map(|p| json!([p[0], p[1]]).to_string()).unwrap_or_default();
    photocraft_engine::paint::rng::seed_from_bytes(first.as_bytes())
}

/// A Clone Stamp press with no source point yet: the reference application's alert, opened at
/// the press (#12609) and once while it is up. Returns whether it refused the stroke. After the
/// desktop took an ⌥-click (`alt_grab`), the alert also says so and how to get ⌥-click back
/// (#21421): the status bar's line is easy to miss behind the alert.
pub(crate) fn clone_stamp_without_source(app: &mut PhotocraftApp, tool: Tool) -> bool {
    if tool != Tool::CloneStamp || clone_params(app).is_some() {
        return false;
    }
    let message = if cfg!(target_os = "macos") {
        tl!("Could not use the clone stamp tool because the area to clone has not been defined (Option-click to define a source point).")
    } else {
        tl!("Could not use the clone stamp tool because the area to clone has not been defined (Alt-click to define a source point).")
    };
    // macOS doesn't move windows with Option-drag, so the hint can only be a false detection there.
    let message =
        if app.ui.alt_click_grabbed && !cfg!(target_os = "macos") { format!("{message}\n\n{}", crate::alt_grab::message()) } else { message.to_string() };
    let _ = crate::dialogs::alerts::alert(app, message);
    true
}

/// The `points` a sequential-dab stroke paints with: the drag's positions and pressures. A Dodge or
/// Burn stroke whose brush has Airbrush build-up on carries each point's time as well, in the
/// `[x, y, pressure, tiltX, tiltY, rotation, timeMs]` shape `paint.stroke` uses, so the dabs a
/// pointer held still keeps laying are part of the stroke its command replays (#12682). The live
/// preview is fed the same times, so its pixels and the command's agree. A Color Replacement stroke
/// carries the pen's tilt, or with Use Tablet Pressure off that it has no pen data (Brush Pose fills
/// it in), which its preview and its command both read (#16714).
///
/// A mouse drag with an erodible tip carries the pressure-presence marker (`paint_tool::press`, #28360) on every
/// point, as the live preview's points do: the three-number form reads as a pen's pressure, so a retouching stroke
/// would print thicker when it commits than it did in the preview. The marker does not bring the times with it:
/// those follow the policy above.
pub(crate) fn dab_points(app: &PhotocraftApp, tool: Tool, points: &[[f64; 3]]) -> Value {
    if (matches!(tool, Tool::Dodge | Tool::Burn) && app.session.tools.brush.build_up) || (tool == Tool::Smudge && !app.session.tools.brush.spacing_enabled) {
        json!(app.stylus.stroke_points(points))
    } else if tool == Tool::ColorReplacement {
        let tilted = |(i, p): (usize, &[f64; 3])| {
            let sp = app.stylus.stroke_point(i, p);
            match (sp.pressure_present, sp.tilt_x == 0.0 && sp.tilt_y == 0.0) {
                (true, true) => json!(p),
                (true, false) => json!([p[0], p[1], p[2], sp.tilt_x, sp.tilt_y]),
                // No rotation or time, a full wheel, and the marker for missing pen data.
                (false, _) => json!([p[0], p[1], p[2], sp.tilt_x, sp.tilt_y, 0.0, 0.0, 1.0, 0.0]),
            }
        };
        points.iter().enumerate().map(tilted).collect()
    } else if app.stylus.no_pen && app.session.tools.brush.tip.erodible().is_some() {
        json!(app.stylus.stroke_points_timed(points, false))
    } else {
        json!(points)
    }
}

/// Whether the `cmd` stroke with params `p` (its `target` set) sends its points as
/// [`crate::stylus::Stylus::stroke_points`] writes them, times and pressure-presence marker
/// included: only a timed Erase to History does (#18659). Another History Brush stroke sends
/// `[x, y, pressure]`, which reads as supplied pressure. Its live preview follows the same choice.
pub(crate) fn sends_timed_points(app: &PhotocraftApp, p: &Value, cmd: &str) -> bool {
    p["brush"]["buildUp"].as_bool() == Some(true) && photocraft_engine::retouch_cmds::history_eraser_takes_time(&app.session, p, cmd)
}

/// Finish a stroke with a retouching tool. Returns false if `tool` isn't one.
pub fn finish_stroke(app: &mut PhotocraftApp, tool: Tool, points: &[[f64; 3]], mods: Mods, line: bool) -> bool {
    finish_stroke_with(app, tool, points, mods, line, None)
}

/// A Remove stroke that only adds to (or subtracts from) the pending brushed area and runs no
/// command: Remove after each stroke is off, Subtract is on, or Alt is held.
pub(crate) fn remove_stays_pending(o: &crate::state::ToolOptions, mods: Mods) -> bool {
    !o.remove_after_each_stroke || o.remove_subtract || mods.alt
}

/// [`finish_stroke`], with a History Brush stroke's options as they were at the press, or params added to an Art History
/// Brush stroke's.
pub(crate) fn finish_stroke_with(app: &mut PhotocraftApp, tool: Tool, points: &[[f64; 3]], mods: Mods, line: bool, history: Option<Value>) -> bool {
    let art_history_extra = history.clone().filter(|_| tool == Tool::ArtHistoryBrush);
    let o = app.ui.tool_options.clone();
    let pts = if tool == Tool::ArtHistoryBrush { json!(art_history_points(app, points, &o)) } else { dab_points(app, tool, points) };
    // Which Remove stroke writes its fill to a new layer above a Smart Object (#12555), settled
    // before the run: the new layer is the active one afterwards.
    let remove_edits = tool == Tool::Remove && remove_on_smart_object(app);
    let (cmd, mut p): (&str, Value) = match tool {
        Tool::SpotHealing => {
            // Indexed Color: the reference's alert with OK, and nothing heals (#12582); the engine refuses with the same
            // words.
            // The stroke's own tool decides, not the tool chosen now: it may have changed before the release
            // (CodeRabbit on #16105).
            if app.session.active().is_some_and(|st| st.doc.mode == photocraft_doc::ColorMode::Indexed) {
                let _ = crate::dialogs::alerts::alert(
                    app,
                    tl!("Could not use the spot healing brush because it does not work with Indexed Color images (convert image to RGB Color mode to edit)."),
                );
                return true;
            }
            ("paint.spotHealing", json!({"type": o.spot_type, "mode": o.spot_mode, "sampleAllLayers": o.sample_all.spot_healing}))
        }
        Tool::Remove => {
            // The bar's Subtract from brushed area, or Alt held during the drag (#12543), takes the
            // stroke's footprint out of the pending area instead of adding to it. That holds with
            // Remove after each stroke on too: such a stroke never removes pixels itself.
            let subtract = o.remove_subtract || mods.alt;
            if remove_stays_pending(&o, mods) {
                remove_pending_stroke(app, points, subtract);
                if subtract && o.remove_after_each_stroke && app.remove_pending.is_empty() {
                    app.ui.status = tl!("No brushed area to subtract from. Turn off Remove after each stroke to brush one first.").into();
                    app.ui.status_error = false;
                }
                return true;
            }
            ("paint.remove", remove_params(&o, crate::canvas::paint_target(app).as_str() == Some("pixels"), remove_edits))
        }
        Tool::MixerBrush => ("paint.mixerBrush", json!({})),
        Tool::ColorReplacement => ("paint.colorReplacement", color_replacement_params(app)),
        Tool::PatternStamp => ("paint.patternStamp", pattern_stamp_params(app, points)),
        Tool::Healing | Tool::CloneStamp => {
            if healing_refused(app, tool) {
                return true;
            }
            let Some(p) = clone_params_for(app, tool) else {
                if clone_stamp_without_source(app, tool) {
                    return true;
                }
                // Option-click on the Mac, Alt-click on Windows.
                app.ui.status = if cfg!(target_os = "macos") {
                    tl!("Option-click to define a source point to clone from")
                } else {
                    tl!("Alt-click to define a source point to clone from")
                }
                .into();
                app.ui.status_error = true;
                return true;
            };
            (if tool == Tool::Healing { "paint.healingBrush" } else { "paint.cloneStamp" }, p)
        }
        Tool::HistoryBrush => ("paint.historyBrush", history.unwrap_or_else(|| history_brush_params(app))),
        Tool::ArtHistoryBrush => (
            "paint.artHistoryBrush",
            json!({
                "style": o.art_history_style,
                "area": o.art_history_area,
                "tolerance": o.art_history_tolerance,
                // Every press paints its own random strokes; recorded, it repeats them (#31194).
                "seed": photocraft_engine::filters_ext::fresh_seed(),
                "opacity": app.session.tools.brush.opacity * 100.0,
                // The tip's Spacing sets the distance of the dabs (#31192): it goes with the
                // stroke, so a recorded step replays with the spacing it was drawn with, however
                // the brush changes afterwards.
                "spacing": app.session.tools.brush.spacing * 100.0,
                // The bar's Mode list (#18329): the engine paints it or refuses it with a message.
                "mode": app.session.tools.brush.mode.label(),
                "pressureOpacity": app.session.tools.brush.pressure_opacity,
                // The bar's override, or the preset's Size control on Pen Pressure (#18333).
                "pressureSize": app.session.tools.brush.pressure_size
                    || crate::bg_eraser_popup::size_control(&app.session.tools.brush) == crate::bg_eraser_popup::PEN_PRESSURE,
            }),
        ),
        Tool::Blur | Tool::Sharpen | Tool::Smudge | Tool::Dodge | Tool::Burn | Tool::Sponge => match dab_params(app, tool) {
            Some(cp) => cp,
            None => return false,
        },
        Tool::SelectionBrush => {
            selection_brush_stroke(app, points, mods.alt, line && points.len() == 2);
            return true;
        }
        Tool::QuickSelection => {
            // Indexed Color and Bitmap: the reference application's alert with OK (#12934), and nothing runs.
            if let Some(why) = app.session.active().and_then(|st| photocraft_engine::smartselect_cmds::quick_mode_refusal(st.doc.mode)) {
                let _ = crate::dialogs::alerts::alert(app, tl!(why));
                return true;
            }
            let size = app.session.tools.brush.size;
            let xy: Vec<[f64; 2]> = points.iter().map(|q| [q[0], q[1]]).collect();
            let (sample_all, enhance) = (o.sample_all.quick_selection, o.enhance_edge);
            let selected = crate::tool_feedback::has_selection(app);
            // Mode New over an existing selection, with no ⇧ or ⌥ (#12925): a press inside the
            // selection clicks deselect it (one "Deselect" step) and drags move the outline
            // ("Move Selection"), leaving the bar New; a stroke outside replaces the selection
            // below. A drag that starts inside and ends outside was not measured and keeps
            // today's Add stroke.
            let inside = !xy.is_empty() && quick_selection_moves_outline(app, xy[0], mods);
            if inside {
                let (start, end) = (xy[0], xy[xy.len() - 1]);
                // A click never leaves the press point; a drag that comes back to it moves by zero.
                if xy.iter().all(|p| *p == start) {
                    let _ = app.run("select.deselect", json!({}));
                    return true;
                }
                if patch_drags_selection(app, end, mods) {
                    // The outline may move partly off the canvas, as a marquee drag moves it; no
                    // clamp to the canvas the way the Patch tool holds its source.
                    let (dx, dy) = ((end[0] - start[0]).round(), (end[1] - start[1]).round());
                    if dx.is_finite() && dy.is_finite() && (dx, dy) != (0.0, 0.0) {
                        let (dx, dy) = (dx.clamp(-1e7, 1e7) as i64, dy.clamp(-1e7, 1e7) as i64);
                        let _ = app.run("select.transformSelection", json!({"dx": dx, "dy": dy, "stepName": "Move Selection"}));
                    }
                    return true;
                }
            }
            let mode = if inside {
                "add"
            } else {
                crate::tool_feedback::mode_name(crate::tool_feedback::selection_op(Tool::QuickSelection, o.quick_selection_mode.bar(), mods, selected))
            };
            let r = app.run("select.quick", json!({"points": xy, "size": size, "mode": mode, "enhanceEdge": enhance, "sampleAllLayers": sample_all}));
            // The first plain New-mode stroke on an empty image switches the bar to Add (#12925).
            // It stays Add after a Deselect until New is clicked or Reset Tool sets New again.
            if o.quick_selection_mode == crate::state::QuickSelectionMode::New
                && !mods.shift
                && !mods.alt
                && !selected
                && r.as_ref().is_ok_and(|v| v.get("changed").and_then(Value::as_bool) == Some(true))
            {
                app.ui.tool_options.quick_selection_mode = crate::state::QuickSelectionMode::Add;
            }
            report_smart_result(app, r, tl!("Quick Selection found nothing there"));
            return true;
        }
        _ => return false,
    };
    alt_finger_painting(tool, mods.alt, &mut p);
    alt_swap(app, tool, mods.alt, &mut p);
    // The layer mask, an alpha channel or the Quick Mask when targeted, as the Brush paints.
    p["target"] = if tool == Tool::Remove { remove_paint_target(app) } else { crate::canvas::paint_target(app) };
    if let (Some(p), Some(Value::Object(extra))) = (p.as_object_mut(), art_history_extra) {
        p.extend(extra);
    }
    p["points"] = if sends_timed_points(app, &p, cmd) { json!(app.stylus.stroke_points(points)) } else { pts };
    crate::canvas::unsmoothed_line(&mut p, line);
    let pixels = crate::brush_refusal::pixels_target(&p["target"]);
    let mask = crate::brush_refusal::mask_target(&p["target"]);
    let quick_mask = p["target"].as_str() == Some("quickMask");
    let result = app.run(cmd, p);
    app.retouch_from_live = matches!(&result, Ok(r) if r.get("fromLive").and_then(Value::as_bool) == Some(true));
    match result {
        // Healing still being computed: `crate::jobs_ui` ends the stroke when it lands.
        Ok(r) if crate::jobs_ui::pending_job(&r).is_some() => {}
        Ok(r) if matches!(tool, Tool::Healing | Tool::CloneStamp) => remember_clone_offset(app, &r),
        Ok(r) if tool == Tool::PatternStamp => {
            app.ui.pattern_stamp_phase = r.get("phase").and_then(|v| serde_json::from_value(v.clone()).ok()).filter(|_| o.pattern_stamp_aligned);
        }
        // A removal that wrote to a new layer above a Smart Object says so in its result: the inline
        // one lands here, the job one in [`crate::jobs_ui`]'s end (#12555).
        Ok(r) if removal_edits_a_smart_object(&r) => notice_edits_layer(app),
        Ok(_) => {}
        // The Art History Brush's source refusals are alerts with OK, for pixel and measured
        // layer-mask targets (#12638, #18337) and a Quick Mask the source lacks (#32243), and not in
        // the status bar as well; alpha channel targets and the other Quick Mask refusals keep the
        // status bar. Erase to History reports a source in the wrong colour mode the same way.
        Err(e)
            if (tool == Tool::ArtHistoryBrush
                && ((pixels && e.starts_with("Could not use the art history brush because"))
                    || (quick_mask && e.ends_with("because the history state lacks a corresponding channel."))
                    || (mask
                        && matches!(
                            e.as_str(),
                            "Could not use the art history brush because the history state lacks a corresponding channel."
                                | "Could not use the art history brush because the target layer is hidden."
                                | "Could not use the art history brush because the layer is locked."
                        ))))
                || (tool == Tool::HistoryBrush && e == photocraft_engine::history_source::ERASER_MODE_MISMATCH) =>
        {
            app.ui.status.clear();
            app.ui.status_error = false;
            let _ = crate::dialogs::alerts::alert(app, tl!(&e).to_owned());
        }
        // The History Brush's colour-mode and bit-depth refusals are alerts with OK too (#18026),
        // on a layer's pixels as measured; its other refusals keep the status bar.
        Err(e) if tool == Tool::HistoryBrush && pixels && history_format_refusal(&e) => {
            app.ui.status.clear();
            app.ui.status_error = false;
            let _ = crate::dialogs::alerts::alert(app, tl!(&e).to_owned());
        }
        Err(e) => {
            use photocraft_engine::retouch_cmds::{HISTORY_BRUSH_MISSING_CHANNEL, HISTORY_BRUSH_MISSING_LAYER};
            if tool == Tool::HistoryBrush && matches!(e.as_str(), HISTORY_BRUSH_MISSING_LAYER | HISTORY_BRUSH_MISSING_CHANNEL) {
                app.ui.status.clear();
                app.ui.status_error = false;
                let _ = crate::dialogs::alerts::alert(app, tl!(&e).to_owned());
            } else {
                app.ui.status = e;
                app.ui.status_error = true;
            }
        }
    }
    true
}

/// Aligned: keep the offset for later strokes; non-aligned: every stroke restarts at the source.
pub(crate) fn remember_clone_offset(app: &mut PhotocraftApp, result: &Value) {
    let aligned = result.get("aligned").and_then(Value::as_bool) == Some(true);
    app.ui.clone_offset = result.get("offset").and_then(|v| serde_json::from_value(v.clone()).ok()).filter(|_| aligned);
}

/// Whether `e` is the History Brush's refusal of a source state of another colour mode or bit
/// depth (`photocraft_engine_paint::history_source::refuse_other_format`, #12842, #17841).
fn history_format_refusal(e: &str) -> bool {
    matches!(
        e,
        "Could not use the history brush because the current color mode does not match that of the history state."
            | "Could not use the history brush because the current bit depth does not match that of the history state."
    )
}

/// A Selection Brush stroke (#20339): the drag's points painted into the selection with the tool's
/// own brush (Size, Hardness and the options bar's Opacity, #16848). Alt held at the press does the
/// other of Add and Subtract than the bar shows, as measured. A Bitmap document answers with an
/// alert and nothing is selected.
fn selection_brush_stroke(app: &mut PhotocraftApp, points: &[[f64; 3]], alt: bool, include_endpoint: bool) {
    use photocraft_engine::selection_brush_cmds::BITMAP_REFUSAL;
    if app.session.active().is_some_and(|st| st.doc.mode == photocraft_doc::ColorMode::Bitmap) {
        let _ = crate::dialogs::alerts::alert(app, tl!(BITMAP_REFUSAL));
        return;
    }
    let s = selection_brush_settings(app, alt);
    let xy: Vec<[f64; 2]> = points.iter().map(|q| [q[0], q[1]]).collect();
    let mut p = json!({
        "points": xy,
        "size": s.size,
        "hardness": s.hardness,
        "opacity": s.opacity,
        "mode": if s.subtract { "subtract" } else { "add" },
    });
    if include_endpoint {
        p["includeEndpoint"] = Value::Bool(true);
    }
    if let Err(e) = app.run("select.brush", p) {
        app.ui.status = e;
        app.ui.status_error = true;
    }
    // A Subtract stroke that removed everything puts the bar back on Add.
    settle_selection_brush_mode(app);
}

/// What a Selection Brush stroke sends to `select.brush`, in its units (size px, hardness and opacity
/// in per cent). The live preview (#20340) paints with the same values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SelectionBrushSettings {
    pub(crate) size: f32,
    pub(crate) hardness: f32,
    pub(crate) opacity: f32,
    pub(crate) subtract: bool,
}

/// The settings of a Selection Brush stroke now; `alt`: Alt held at the press, which flips the mode.
pub(crate) fn selection_brush_settings(app: &PhotocraftApp, alt: bool) -> SelectionBrushSettings {
    let brush = &app.session.tools.brush;
    SelectionBrushSettings {
        size: brush.size.round().clamp(1.0, 5000.0),
        hardness: (brush.hardness * 100.0).round().clamp(0.0, 100.0),
        opacity: (brush.opacity * 100.0).round().clamp(1.0, 100.0),
        subtract: selection_brush_subtracts(app) != alt,
    }
}

/// Whether the Selection Brush's options bar is on Subtract (#16848): chosen, and the document has
/// a selection. Without one Subtract is greyed and the bar shows Add.
pub(crate) fn selection_brush_subtracts(app: &PhotocraftApp) -> bool {
    app.ui.tool_options.selection_brush_subtract && crate::tool_feedback::has_selection(app)
}

/// Puts the Selection Brush's bar back on Add once the selection is gone (Deselect, or a Subtract
/// stroke that removed everything), as the reference application does: a later selection does not
/// bring Subtract back.
pub(crate) fn settle_selection_brush_mode(app: &mut PhotocraftApp) {
    if app.ui.tool_options.selection_brush_subtract && !crate::tool_feedback::has_selection(app) {
        app.ui.tool_options.selection_brush_subtract = false;
    }
}

/// A held Art History Brush press starts a new stroke this often (ms), the canvas's hold repeat.
const ART_HISTORY_HOLD_MS: f64 = 16.0;
/// New strokes per hold: about 4 s of them, when the reference application's growth has stopped
/// (the Area circle is covered).
const ART_HISTORY_HOLD_MAX: usize = 250;
/// A press held still for less than this (ms) is a click, which paints at its point alone, as
/// Shift-click does (#12627); a longer hold starts its new strokes counted from the press.
const ART_HISTORY_CLICK_MS: f64 = 200.0;
/// Once the pointer has moved during a press, new strokes start ten times as often, moving or
/// held, until release (#18332).
const ART_HISTORY_FAST_MS: f64 = ART_HISTORY_HOLD_MS / 10.0;
/// New strokes at the fast rate per press: about 4 s of them.
const ART_HISTORY_FAST_MAX: usize = 2500;

/// The points an Art History Brush press commits. Where the pointer was held still (its repeats,
/// `canvas::stroke_wants_time`), new strokes keep starting inside the circle of diameter Area
/// around it, one per `ART_HISTORY_HOLD_MS` held, as in Photoshop (#12625): the engine paints
/// nothing for a repeated point. Once the pointer has left the press point, they start one per
/// `ART_HISTORY_FAST_MS` of the press's time from then on, around wherever the pointer is, moving
/// or still, until release (#18332): how many depends on the time, not on how many moves arrive.
/// The R2 low-discrepancy sequence, one for the whole press, spreads them evenly over the circle
/// at any hold length, and the same press gives the same points (its strokes follow its `seed`).
///
/// The engine refuses a stroke of more than `MAX_DABS` points (its `MAX_POINTS` is the same) or
/// dabs, one per `spacing_px` of the path, or whose dabs cover more than `MAX_COVERAGE`, so the
/// holds stop adding before the press would be refused and paint nothing.
fn art_history_points(app: &PhotocraftApp, points: &[[f64; 3]], o: &crate::state::ToolOptions) -> Vec<[f64; 3]> {
    use photocraft_algo::art_history::{MAX_COVERAGE, MAX_DABS, Style, halo_radius, spacing_px};
    const R2: (f64, f64) = (0.754_877_666_246_693, 0.569_840_290_998_053);
    let dist = |a: &[f64; 3], b: &[f64; 3]| (a[0] - b[0]).hypot(a[1] - b[1]);
    let near = |a: &[f64; 3], b: &[f64; 3]| (a[0] - b[0]).abs() + (a[1] - b[1]).abs() <= 0.25;
    let r = f64::from(o.art_history_area.max(0.0)) / 2.0;
    let style = Style::parse(&o.art_history_style).unwrap_or(Style::TightMedium);
    let Some(spacing) = spacing_px(app.session.tools.brush.size, o.art_history_area, style).map(f64::from).filter(|_| r > 0.0) else {
        // No circle to spread new strokes over: drop the held repeats, so a long hold is not
        // refused as too many points.
        let mut out: Vec<[f64; 3]> = Vec::new();
        for q in points {
            if out.last().is_none_or(|p| !near(p, q)) {
                out.push(*q);
            }
        }
        return out;
    };
    // What the drag alone takes: its points but the held repeats, and its dabs.
    let mut held_points = 0;
    let mut anchor: Option<&[f64; 3]> = None;
    for q in points {
        match anchor {
            Some(h) if near(q, h) => held_points += 1,
            _ => anchor = Some(q),
        }
    }
    let mut room = MAX_DABS.saturating_sub(points.len() - held_points);
    let mut dabs = 1.0 + points.windows(2).map(|w| dist(&w[0], &w[1])).sum::<f64>() / spacing;
    // Every dab lies within `halo` of the points' box, and the engine adds one pixel around the
    // dabs' bounds, so a new start that keeps this estimate under `MAX_COVERAGE` cannot get the
    // press refused.
    let halo = halo_radius(app.session.tools.brush.size, style).map_or(f64::INFINITY, |h| f64::from(h) + 4.0);
    let grow = |b: [f64; 4], q: &[f64; 3]| [b[0].min(q[0]), b[1].min(q[1]), b[2].max(q[0]), b[3].max(q[1])];
    let fits = |b: [f64; 4]| (b[2] - b[0] + 2.0 * halo).ceil() * (b[3] - b[1] + 2.0 * halo).ceil() <= MAX_COVERAGE as f64;
    let mut bounds = points.iter().fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], grow);
    // The press's burst reaches over the Area circle around it.
    if let Some(p) = points.first() {
        bounds = grow(grow(bounds, &[p[0] - r, p[1] - r, 0.0]), &[p[0] + r, p[1] + r, 0.0]);
    }
    let mut out: Vec<[f64; 3]> = Vec::with_capacity(points.len());
    let mut k = 0usize;
    // The held point, when the hold began, and the strokes it started.
    let mut hold: Option<([f64; 3], f64, usize)> = None;
    // When the pointer first left the press point, and the strokes started since at the fast rate.
    let mut moved_at: Option<f64> = None;
    let mut fast = 0usize;
    for (i, q) in points.iter().enumerate() {
        let t = app.stylus.point_ms(i);
        if !hold.is_some_and(|(h, _, _)| near(q, &h)) {
            // The drag moves on from a hold that started new strokes: back to the held point
            // first, so the path to the next point does not cut across from the last start.
            // Its way is the reserve the first start added.
            if let Some((h, _, _)) = hold.filter(|&(_, _, n)| n > 0) {
                out.push(h);
            }
            hold = Some((*q, t, 0));
            out.push(*q);
        }
        // A point at the press point itself, without a position change, keeps the slow rate.
        if moved_at.is_none() && points.first().is_some_and(|p| !near(q, p)) {
            moved_at = Some(t);
        }
        let Some((h, since, n)) = hold.as_mut() else { continue };
        let mut new = match moved_at {
            Some(m) => (((t - m) / ART_HISTORY_FAST_MS) as usize).min(ART_HISTORY_FAST_MAX).saturating_sub(fast),
            None => {
                let held = t - *since;
                let due = if held < ART_HISTORY_CLICK_MS { 0 } else { ((held / ART_HISTORY_HOLD_MS) as usize).min(ART_HISTORY_HOLD_MAX) };
                due.saturating_sub(*n)
            }
        };
        // One point is kept back for the return to the held point, when the drag moves on.
        while new > 0 && room > 1 {
            let kf = (k + 1) as f64;
            let (a, d) = ((kf * R2.0).fract() * std::f64::consts::TAU, r * (kf * R2.1).fract().sqrt());
            let p = [h[0] + d * a.cos(), h[1] + d * a.sin(), h[2]];
            // The first new start also lengthens the way on to the next drag point, by r at most.
            let cost = (out.last().map_or(0.0, |l| dist(l, &p)) + if *n == 0 { r } else { 0.0 }) / spacing;
            let grown = grow(bounds, &p);
            if dabs + cost > MAX_DABS as f64 || (grown != bounds && !fits(grown)) {
                room = 0;
                break;
            }
            bounds = grown;
            (dabs, room, k, *n) = (dabs + cost, room - 1, k + 1, *n + 1);
            if moved_at.is_some() {
                fast += 1;
            }
            new -= 1;
            out.push(p);
        }
    }
    out
}

/// `paint.remove` params from the options bar (without the strokes). A Smart Object is never
/// painted into: its fill always goes to a new layer above it (#12555).
fn remove_params(o: &crate::state::ToolOptions, composite: bool, smart_object: bool) -> Value {
    json!({"sampleAllLayers": o.sample_all.remove, "newLayer": (o.remove_new_layer || smart_object) && composite})
}

/// The `paint.remove` params a press with the Remove tool leads to (without the strokes).
pub(crate) fn remove_press_params(app: &PhotocraftApp) -> Value {
    let mut params = remove_params(&app.ui.tool_options, crate::canvas::paint_target(app).as_str() == Some("pixels"), remove_on_smart_object(app));
    params["target"] = remove_paint_target(app);
    params
}

/// What a Remove stroke fills: the paint target, except that a pixel layer's selected mask stays as it is and the
/// layer's pixels are filled (#32972).
pub(crate) fn remove_paint_target(app: &PhotocraftApp) -> Value {
    let target = crate::canvas::paint_target(app);
    if crate::brush_refusal::mask_target(&target) && photocraft_engine::channel_cmds::remove_fills_pixels(&app.session, &json!({})) {
        return json!("pixels");
    }
    target
}

/// Whether the Remove tool's stroke lands on a Smart Object layer, which keeps its own pixels while
/// the fill goes to a new layer above it (#12555).
fn remove_on_smart_object(app: &PhotocraftApp) -> bool {
    app.session
        .active()
        .is_some_and(|st| st.active_layer.is_some_and(|id| st.doc.layer(id).is_some_and(|l| matches!(l.content, photocraft_doc::LayerContent::Smart(_)))))
}

/// What the reference says the first time the Remove tool keeps a Smart Object intact (#12555).
pub(crate) const EDITS_NOTICE: &str = "We created a new layer with your edits to help you make changes without affecting the original content.";

/// The notice's dismiss key: the card's Do not show again stores it, and the notice center then
/// keeps the notice out of later removals.
pub(crate) const EDITS_NOTICE_PREF: &str = "removeTool.newLayerNotice";

/// Whether a finished `paint.remove` wrote its fill to a new layer above a Smart Object, which kept
/// its own pixels (#12555). The result says so itself, which is how the job path learns it too.
pub(crate) fn removal_edits_a_smart_object(result: &Value) -> bool {
    result.get("smartObject").and_then(Value::as_bool) == Some(true)
}

/// Post [`EDITS_NOTICE`]: it stays until closed, and one card at a time.
pub(crate) fn notice_edits_layer(app: &mut PhotocraftApp) {
    if crate::notices::shown_titled(app, EDITS_NOTICE) {
        return;
    }
    let id = crate::notices::post(app, EDITS_NOTICE, Vec::new(), craft::theme::variant::Tone::Neutral, Some(EDITS_NOTICE_PREF));
    if let Some(notice) = app.ui.notices.iter_mut().find(|notice| notice.id == id) {
        notice.sticky = true;
    }
}

/// The selection a queued Remove stroke was drawn against. A later selection must not
/// redirect the queued strokes to a different layer or colour component, nor may showing or
/// hiding the mask move them between the layer's pixels and its mask (#32972).
#[derive(Clone, PartialEq)]
pub(crate) struct RemoveTarget {
    doc: photocraft_doc::DocId,
    layer: Option<photocraft_doc::LayerId>,
    channel: photocraft_engine::channel_cmds::ChannelTarget,
    paint: Value,
    /// What the strokes would fill ([`remove_paint_target`]): it can change while `paint` stays.
    fill: Value,
}

fn remove_target(app: &PhotocraftApp) -> Option<RemoveTarget> {
    let st = app.session.active()?;
    let (paint, fill) = (crate::canvas::paint_target(app), remove_paint_target(app));
    Some(RemoveTarget { doc: st.doc.id, layer: st.active_layer, channel: st.channel_view.target, paint, fill })
}

/// [`remove_pending_stroke`] with the stroke adding its footprint: the bar's Add to brushed area.
pub fn remove_pending_add(app: &mut PhotocraftApp, points: &[[f64; 3]]) {
    remove_pending_stroke(app, points, false);
}

/// Remove after each stroke off: a finished stroke waits with the others, tinted on the canvas,
/// until ↩ or the options bar's ✓ applies them all as one removal (Esc or ⊘ drops them).
///
/// `subtract` is the bar's Subtract from brushed area, or an Alt held through the drag (#12543):
/// the stroke waits as a `paint.remove` subtract entry, so ↩ leaves its pixels as they were. Its
/// own footprint is no part of what the tint shows; with nothing waiting the stroke changes nothing
/// and adds no History state.
pub fn remove_pending_stroke(app: &mut PhotocraftApp, points: &[[f64; 3]], subtract: bool) {
    let Some(target) = remove_target(app) else { return };
    let Some(st) = app.session.active() else { return };
    let size = [st.doc.size.width, st.doc.size.height];
    if app.remove_pending_target.as_ref() != Some(&target) {
        app.remove_pending.clear();
        app.remove_trail = None;
        app.remove_pending_target = Some(target);
    }
    if subtract && app.remove_pending.is_empty() {
        // Nothing waiting to take a footprint out of: the stroke is dropped as the no-op the issue
        // pins, and no subtract-only removal ever reaches the command.
        return;
    }
    // The brush it was drawn with goes with it: the tint shows it, the removal uses it, however
    // the brush changes before ↩.
    let b = &app.session.tools.brush;
    let mut entry = json!({"points": points, "size": b.size, "hardness": b.hardness * 100.0, "spacing": b.spacing * 100.0, "pressureSize": b.pressure_size});
    if subtract {
        entry["subtract"] = json!(true);
    }
    // While every waiting stroke adds, the new one is stamped into the tint as it stands; the first
    // Subtract stroke, and every stroke after it, rebuilds the tint from the whole set.
    let adds_only = !subtract && !app.remove_pending.iter().any(pending_subtracts);
    if adds_only && let Some(trail) = app.remove_trail.as_mut() {
        // With the tip as the waiting strokes before it left it (an erodible tip wears along them).
        let queue: Vec<Value> = app.remove_pending.iter().cloned().chain([entry.clone()]).collect();
        let brush = photocraft_engine::retouch_cmds::queued_remove_brushes(&app.session.tools.brush, &queue).pop();
        trail.feed_stroke_reach(points, || brush.unwrap_or_else(|| photocraft_engine::retouch_cmds::queued_remove_brush(&app.session.tools.brush, &entry)));
        app.remove_pending.push(entry);
    } else {
        app.remove_pending.push(entry);
        retint_remove_pending(app, size);
    }
    app.ui.status = crate::i18n::fmt(tl!("Strokes to remove: {n} (Enter applies, Esc cancels)"), &[("n", &app.remove_pending.len().to_string())]);
    app.ui.status_error = false;
}

/// Rebuild the tint from every waiting stroke. What the canvas tints is what Enter removes, so the
/// tint is rebuilt from everything that waits instead of only growing. A coverage mask cannot forget
/// what an Add stroke stamped into it, so an Add stroke's tint would otherwise still stand where a
/// Subtract stroke has taken the pixels out of the removal, and an Add drawn after a Subtract would
/// show as if it removed again (#16613 review). Each waiting stroke brings the brush it was drawn
/// with, as the removal uses them.
fn retint_remove_pending(app: &mut PhotocraftApp, size: [u32; 2]) {
    let brushes = photocraft_engine::retouch_cmds::queued_remove_brushes(&app.session.tools.brush, &app.remove_pending);
    let waiting: Vec<_> = app.remove_pending.iter().zip(brushes).map(|(e, brush)| (pending_points(e), brush, pending_subtracts(e))).collect();
    let mut trail = crate::stroke_trail::Trail::new(&mut app.texture_serials, size);
    trail.restamp_waiting(&waiting);
    app.remove_trail = Some(trail);
}

/// Whether a waiting stroke takes its footprint out of the removal (#12543).
fn pending_subtracts(entry: &Value) -> bool {
    entry["subtract"].as_bool().unwrap_or(false)
}

/// The points a waiting stroke was drawn with, as its footprint needs them.
fn pending_points(entry: &Value) -> Vec<[f64; 3]> {
    entry["points"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|p| {
                    p.as_array().filter(|v| v.len() == 3).map(|v| [v[0].as_f64().unwrap_or(0.0), v[1].as_f64().unwrap_or(0.0), v[2].as_f64().unwrap_or(1.0)])
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Apply the waiting strokes as one removal (one job, one undo step). False when none wait.
pub fn remove_pending_commit(app: &mut PhotocraftApp) -> bool {
    // Enter can arrive before the next canvas frame checks pending-stroke lifetime.
    if !remove_pending_live(app) {
        return false;
    }
    let strokes = std::mem::take(&mut app.remove_pending);
    let (trail, target) = (app.remove_trail.take(), app.remove_pending_target.take());
    // Taken before the run: a removal that writes to a new layer above a Smart Object makes that
    // layer the active one (#12555).
    let smart_object = remove_on_smart_object(app);
    let mut p = remove_params(&app.ui.tool_options, crate::canvas::paint_target(app).as_str() == Some("pixels"), smart_object);
    p["strokes"] = json!(strokes);
    p["target"] = remove_paint_target(app);
    app.ui.status.clear();
    // A paced action playback that waits for these strokes goes on after them: asked before they change the document.
    let playback = crate::actions::playback::before_removal(app);
    match app.run("paint.remove", p) {
        // Inline (the web build, and the tests): the notice. With background jobs on, the run ends
        // in [`crate::jobs_ui`]'s end, which posts the same notice from the job's result.
        Ok(r) => {
            crate::actions::playback::after_removal(app, playback, &r);
            if removal_edits_a_smart_object(&r) {
                notice_edits_layer(app);
            }
        }
        Err(e) => {
            // A refused removal changed nothing: the strokes keep waiting, to be changed or applied again.
            app.remove_pending = strokes;
            (app.remove_trail, app.remove_pending_target) = (trail, target);
            app.ui.status = e;
            app.ui.status_error = true;
        }
    }
    true
}

/// Drop the waiting strokes. False when none wait.
pub fn remove_pending_cancel(app: &mut PhotocraftApp) -> bool {
    if app.remove_pending.is_empty() {
        return false;
    }
    app.remove_pending.clear();
    app.remove_trail = None;
    app.remove_pending_target = None;
    app.ui.status.clear();
    app.ui.status_error = false;
    true
}

/// Undo while strokes wait takes back the last one, as the Pen takes back its last point (#12544): the document and
/// its history stay as they are, and the tint is redrawn from the strokes left. The last one taken back leaves nothing
/// waiting. False when none wait, so Undo goes on to the document.
pub fn remove_pending_undo_last(app: &mut PhotocraftApp) -> bool {
    if !remove_pending_live(app) {
        return false;
    }
    if app.remove_pending.len() == 1 {
        return remove_pending_cancel(app);
    }
    app.remove_pending.pop();
    if let Some(st) = app.session.active() {
        let size = [st.doc.size.width, st.doc.size.height];
        retint_remove_pending(app, size);
    }
    app.ui.status = crate::i18n::fmt(tl!("Strokes to remove: {n} (Enter applies, Esc cancels)"), &[("n", &app.remove_pending.len().to_string())]);
    app.ui.status_error = false;
    true
}

/// Whether Remove strokes are still waiting: they are dropped when the tool or the document
/// changed under them (checked every frame).
pub fn remove_pending_live(app: &mut PhotocraftApp) -> bool {
    if app.remove_pending.is_empty() {
        return false;
    }
    if app.ui.tool == Tool::Remove && remove_target(app).as_ref() == app.remove_pending_target.as_ref() {
        return true;
    }
    remove_pending_cancel(app);
    false
}

/// Patch Tool and Content-Aware Move Tool: a drag that starts inside the selection (without ⇧ or
/// ⌥) drags the selection; any other drag draws a lasso selection.
pub fn patch_drags_selection(app: &PhotocraftApp, at: [f64; 2], mods: Mods) -> bool {
    if mods.shift || mods.alt {
        return false;
    }
    let Some(sel) = app.session.active().and_then(|st| st.doc.selection.as_ref()) else { return false };
    sel.sample_channel(at[0].floor() as i32, at[1].floor() as i32, 0) > 0.0
}

/// Whether a Quick Selection press at `at` takes the selection's outline instead of painting: mode
/// New, inside the selection, without ⇧ or ⌥ (#12925). The release and the pointer both ask it, so
/// the pointer shows what the press does (#28278). Color modes the tool refuses move nothing.
pub(crate) fn quick_selection_moves_outline(app: &PhotocraftApp, at: [f64; 2], mods: Mods) -> bool {
    app.ui.tool_options.quick_selection_mode == crate::state::QuickSelectionMode::New
        && app.session.active().is_some_and(|st| photocraft_engine::smartselect_cmds::quick_mode_refusal(st.doc.mode).is_none())
        && patch_drags_selection(app, at, mods)
}

/// The Patch or Content-Aware Move press.
#[derive(Clone, Debug)]
pub(crate) struct PatchPress {
    /// The tool pressed.
    pub tool: Tool,
    /// The press point, in document pixels.
    pub start: [f64; 2],
    /// The modifiers held at the press.
    pub modifiers: Mods,
}

impl PatchPress {
    /// The press of `tool` at `start` with `modifiers` held.
    pub(crate) fn new(tool: Tool, start: [f64; 2], modifiers: Mods) -> Self {
        Self { tool, start, modifiers }
    }
}

/// Where a Patch or Content-Aware Move drag ends: with ⇧ pressed after the press (⇧ at the press adds to the selection
/// instead, so this never sees it) the end is held to the dominant axis from the start, 0 or 90
/// degrees only (#12129, #33331). Other tools, and a drag without ⇧, end at `end`; so does a drag that
/// never moved.
pub(crate) fn patch_end(press: &PatchPress, end: [f64; 2], shift: bool) -> [f64; 2] {
    if !matches!(press.tool, Tool::Patch | Tool::ContentAwareMove) || !shift {
        return end;
    }
    let (dx, dy) = (end[0] - press.start[0], end[1] - press.start[1]);
    if dx.abs() >= dy.abs() { [end[0], press.start[1]] } else { [press.start[0], end[1]] }
}

/// Whole-pixel offset for a drag from `start` to `end`. The Patch Tool keeps the whole dragged
/// outline on the canvas (the engine rejects a patch that leaves it); the Content-Aware Move Tool
/// only needs one pixel of the selection's bounding box there (what goes past the edge is dropped); the
/// engine also refuses a drop where no selected pixel lands, so the user gets an error and nothing changes.
pub fn patch_offset(app: &mut PhotocraftApp, start: [f64; 2], end: [f64; 2]) -> [i32; 2] {
    // The drag in progress names its own tool; the toolbar may have changed since it started.
    let tool = app.canvas_tools.retouch.press().map_or(app.ui.tool, |press| press.tool);
    patch_offset_for(app, tool, start, end)
}

/// The area a Content-Aware Move plans over: the canvas for an inverted selection (its default pixel
/// selected), else the selection's bounds on the canvas. Mirrors the engine's `patch::selection_area` rule.
pub(crate) fn cam_area(app: &mut PhotocraftApp, sel: &photocraft_raster::Surface, canvas: photocraft_geom::Rect, key: u64) -> photocraft_geom::Rect {
    if sel.default_pixel().first().is_some_and(|v| *v > 0.0) { canvas } else { app.cached_bounds(key, sel).intersect(&canvas) }
}

/// [`patch_offset`] for a drag made with `tool` (the finishers know theirs; the recorded press is gone by then).
fn patch_offset_for(app: &mut PhotocraftApp, tool: Tool, start: [f64; 2], end: [f64; 2]) -> [i32; 2] {
    let (dx, dy) = ((end[0] - start[0]).round(), (end[1] - start[1]).round());
    let (dx, dy) = if dx.is_finite() && dy.is_finite() { (dx.clamp(-1e7, 1e7) as i32, dy.clamp(-1e7, 1e7) as i32) } else { (0, 0) };
    let Some((canvas, sel)) = app.session.active().and_then(|st| Some((st.doc.bounds(), st.doc.selection.clone()?))) else { return [dx, dy] };
    let key = u64::MAX - app.session.active().map_or(0, |st| st.doc.id.0);
    // Only the Content-Aware Move plans over the canvas for an inverted selection; the engine's
    // `patch::selection_area` rule is mirrored by `cam_area`.
    let b = if tool == Tool::ContentAwareMove { cam_area(app, &sel, canvas, key) } else { app.cached_bounds(key, &sel).intersect(&canvas) };
    if b.is_empty() {
        return [dx, dy];
    }
    let clamp = |d: i32, lo: i32, hi: i32| if lo > hi { 0 } else { d.clamp(lo, hi) };
    if tool == Tool::ContentAwareMove {
        // The clamp keeps one pixel of the selection's bounding box on the canvas; the rest may go past the
        // edge. The engine also refuses a drop where no selected pixel lands (an error, nothing changes).
        let span = |lo: i32, hi: i32, c0: i32, c1: i32| (c0.saturating_sub(hi).saturating_add(1), c1.saturating_sub(lo).saturating_sub(1));
        let (xl, xh) = span(b.x0, b.x1, canvas.x0, canvas.x1);
        let (yl, yh) = span(b.y0, b.y1, canvas.y0, canvas.y1);
        return [clamp(dx, xl, xh), clamp(dy, yl, yh)];
    }
    [clamp(dx, canvas.x0 - b.x0, canvas.x1 - b.x1), clamp(dy, canvas.y0 - b.y0, canvas.y1 - b.y1)]
}

/// Status-bar hint for the Patch and Content-Aware Move tools: the selection is the patch and it
/// has to be dragged somewhere. Without it a lasso, or a click inside the selection, changes
/// nothing on the canvas and the tool looks dead (#1715).
pub fn patch_hint(app: &mut PhotocraftApp) {
    app.ui.status = tl!("Now drag the selection onto another area").into();
    app.ui.status_error = false;
}

/// Patch Tool: the patch was dragged from `start` to `end`.
pub fn finish_patch(app: &mut PhotocraftApp, start: [f64; 2], end: [f64; 2]) {
    let off = patch_offset_for(app, Tool::Patch, start, end);
    if off == [0, 0] {
        patch_hint(app);
        return;
    }
    let preview = crate::patch_preview::take(app);
    let o = &app.ui.tool_options;
    if o.patch_content_aware {
        // A background job (progress dialog, Esc cancels), like the Content-Aware Move.
        let p = json!({
            "offset": off,
            "contentAware": true,
            "structure": o.patch_structure.round().clamp(1.0, 7.0),
            "color": o.patch_color.round().clamp(0.0, 10.0),
            "sampleAllLayers": o.sample_all.patch,
            "target": crate::canvas::paint_target(app),
        });
        // Its refusals (a locked layer, Indexed Color, a hidden layer) come as the reference's alert too, not only in
        // the status bar (CodeRabbit on #16178).
        if let Err(e) = app.run("paint.patch", p) {
            match patch_refusal(&e) {
                Some(alert) => {
                    let _ = crate::dialogs::alerts::alert(app, alert);
                }
                None => {
                    app.ui.status = e;
                    app.ui.status_error = true;
                }
            }
        }
        return;
    }
    let mut p = json!({"offset": off, "mode": o.patch_mode, "target": crate::canvas::paint_target(app)});
    if o.patch_transparent {
        p["transparent"] = json!(true);
    }
    let diffusion = o.patch_diffusion.round().clamp(1.0, 7.0) as u8;
    // The engine defaults to 5, so the default leaves older recorded steps unchanged.
    if diffusion != 5 {
        p["diffusion"] = json!(diffusion);
    }
    // #12121: on a Type layer the reference asks its rasterize question instead of refusing, and OK
    // applies this very patch on the layer it just rasterized. Only the measured case asks: the
    // layer's own pixels in plain mode, and only on a layer that is actually shown: the engine never
    // writes to a hidden one, so a prompt there would let OK destroy the text for no patch. Every
    // other target, hidden layer and layer kind keeps the engine's refusal.
    if let Some((kind, layer)) = crate::rasterize_prompt::needed(app)
        && kind == crate::rasterize_prompt::Kind::Type
        && photocraft_engine::hidden_target::refusal(&app.session, "paint.patch", &p).is_none()
    {
        crate::rasterize_prompt::open_patch(app, kind, layer, p);
        return;
    }
    match app.run("paint.patch", p) {
        Ok(_) => crate::patch_preview::committed(app, preview, off),
        Err(e) => match patch_refusal(&e) {
            // The reference's refusals come as an alert with OK (#12120); other errors stay in the status bar.
            Some(alert) => {
                let _ = crate::dialogs::alerts::alert(app, alert);
            }
            None => {
                app.ui.status = e;
                app.ui.status_error = true;
            }
        },
    }
}

/// The alert of a Patch the engine refused as the reference does (#12120), in the UI's language; `None` for other
/// errors. The engine's own constants classify the error, so a refusal keeps its alert when its words change.
pub(crate) fn patch_refusal(error: &str) -> Option<&'static str> {
    use photocraft_engine::retouch_cmds::{PATCH_EMPTY_AREA, PATCH_INDEXED, PATCH_LOCKED};
    let alerts = [
        (PATCH_EMPTY_AREA, tl!("Could not use the patch tool because the selected area is empty.")),
        (PATCH_LOCKED, tl!("Could not use the patch tool because the layer is locked.")),
        (photocraft_engine::hidden_target::PATCH_HIDDEN, tl!("Could not use the patch tool because the target layer is hidden.")),
        (PATCH_INDEXED, tl!("Could not use the patch tool because it does not work with Indexed Color images (convert image to RGB Color mode to edit).")),
    ];
    alerts.into_iter().find(|(engine, _)| *engine == error).map(|(_, alert)| alert)
}

/// Content-Aware Move Tool: the selection was dragged from `start` to `end`. The engine runs it as
/// a background job (progress dialog, Esc cancels); the selection follows the content. With
/// Transform On Drop a transform box comes up on the dropped patch first ([`crate::cam_transform`]).
/// A group is refused with an alert, and a type layer or Smart Object is asked about first (#12187, #33348).
pub fn finish_content_aware_move(app: &mut PhotocraftApp, start: [f64; 2], end: [f64; 2]) {
    let off = patch_offset_for(app, Tool::ContentAwareMove, start, end);
    if off == [0, 0] {
        patch_hint(app);
        return;
    }
    if crate::canvas::tools::group_alert(app, Tool::ContentAwareMove) || crate::rasterize_prompt::intercept_content_aware_move(app, off) {
        return;
    }
    let _ = apply_content_aware_move(app, off);
}

/// Complete a Content-Aware Move drop of `off`: open the Transform On Drop box when enabled,
/// otherwise run `paint.contentAwareMove` directly (#12187). `Err` is why the engine refused the move
/// right away, which the user has been told by then.
pub fn apply_content_aware_move(app: &mut PhotocraftApp, off: [i32; 2]) -> Result<(), String> {
    if app.ui.tool_options.cam_transform_on_drop && crate::cam_transform::begin(app, off) {
        return Ok(());
    }
    let p = content_aware_move_params(app, [i64::from(off[0]), i64::from(off[1])]);
    app.run("paint.contentAwareMove", p).map(|_| ()).inspect_err(|e| content_aware_move_failed(app, e.clone()))
}

/// A `paint.contentAwareMove` error from a drag or a Transform On Drop commit: the four measured
/// refusals are an alert with one OK button. Other engine errors (too large, a zero offset that
/// reached the command) stay on the status bar.
pub(crate) fn content_aware_move_failed(app: &mut PhotocraftApp, e: String) {
    if let Some(message) = content_aware_move_alert(&e) {
        // `run_command_at_depth` already put the English engine text on the status bar.
        app.ui.status.clear();
        app.ui.status_error = false;
        let _ = crate::dialogs::alerts::alert(app, message);
    } else {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

/// The four alerts `paint.contentAwareMove` returns word for word (#12181), in the UI language:
/// `None` for any other message.
fn content_aware_move_alert(message: &str) -> Option<&'static str> {
    Some(match message {
        "Could not use the Content-Aware Move tool because the selected area is empty." => {
            tl!("Could not use the Content-Aware Move tool because the selected area is empty.")
        }
        "Could not use the Content-Aware Move tool because the layer is locked." => {
            tl!("Could not use the Content-Aware Move tool because the layer is locked.")
        }
        "Could not use the Content-Aware Move tool because the target layer is hidden." => {
            tl!("Could not use the Content-Aware Move tool because the target layer is hidden.")
        }
        "Could not use the Content-Aware Move tool because it does not work with Indexed Color images (convert image to RGB Color mode to edit)." => {
            tl!("Could not use the Content-Aware Move tool because it does not work with Indexed Color images (convert image to RGB Color mode to edit).")
        }
        _ => return None,
    })
}

/// The Content-Aware Move tool's "Don't show again" for [`content_aware_move_no_pixels`].
pub(crate) const CAM_NO_PIXELS_PREF: &str = "contentAwareMove.noPixelsSelected";

/// Content-Aware Move Tool with no selection: a drag whose lasso would select no pixel (a click,
/// a straight line) selects nothing and adds no History state, and says so in the alert "No pixels
/// are selected." with "Don't show again" (#12192). Returns whether this drag was such a one. With
/// a selection, or a lasso that selects pixels, it is the tool's lasso as before.
pub fn content_aware_move_no_pixels(app: &mut PhotocraftApp, points: &[[f64; 2]]) -> bool {
    let Some(canvas) = app.session.active().filter(|s| s.doc.selection.is_none()).map(|s| s.doc.bounds()) else { return false };
    if lasso_selects_pixels(points, canvas, app.ui.tool_options.anti_alias) {
        return false;
    }
    let _ = crate::dialogs::alerts::alert_once(app, tl!("No pixels are selected."), CAM_NO_PIXELS_PREF);
    true
}

/// The Spot Healing Brush's "Don't show again" for [`spot_healing_alt_click`].
pub(crate) const SPOT_HEALING_ALT_PREF: &str = "spotHealing.altClick";

/// The Spot Healing Brush samples by itself, so an Alt-click (Option-click) heals nothing and adds
/// no History state: it says so in the reference's alert, with Continue, Cancel and "Don't show
/// again", and the tool stays (#12563). Returns whether `mods` make the press such a one; once the
/// box was ticked the press still heals nothing, with no alert.
pub(crate) fn spot_healing_alt_click(app: &mut PhotocraftApp, tool: Tool, mods: Mods) -> bool {
    if tool != Tool::SpotHealing || !mods.alt {
        return false;
    }
    let message = tl!(
        "The Spot Healing Brush Tool automatically samples pixels to correct a spot with one step. To manually set the source, use the Healing Brush Tool."
    );
    let _ = crate::dialogs::alerts::alert_once_continue(app, message, SPOT_HEALING_ALT_PREF);
    true
}

/// Whether `select.lasso` through `points` would select any pixel of `canvas`: the same
/// rasterization (its coverage over the canvas's coordinates), kept where it rounds to a nonzero
/// 8-bit value as the selection stores it. Only the lasso's bounds are rasterized, a strip of rows
/// at a time, stopping at the first selected pixel. The strips start at 64 rows, so a lasso that
/// selects is answered after the first, and double up to about 4 MP (16 MB), so a lasso that
/// selects nothing (a long line) is rasterized and scanned in parallel: a corner-to-corner line
/// on 7360 x 4912 takes 25-32 ms, about what the `select.lasso` it replaces took (23-27 ms).
fn lasso_selects_pixels(points: &[[f64; 2]], canvas: photocraft_geom::Rect, anti_alias: bool) -> bool {
    const FIRST_STRIP: u32 = 64;
    const MAX_STRIP_PIXELS: u32 = 1 << 22;
    // `coverage8` of the selection combine: the 8-bit value a pixel's coverage is stored as. It
    // only grows with the coverage, so a pixel is kept from the least coverage it keeps (found
    // once over the f32 bits in [0, 1]), and the scan is a single compare per pixel.
    let stored = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    let (mut below, mut kept) = (0u32, 1.0f32.to_bits());
    while kept - below > 1 {
        let mid = below + (kept - below) / 2;
        if stored(f32::from_bits(mid)) > 0 { kept = mid } else { below = mid }
    }
    let least = f32::from_bits(kept);
    // As `select.lasso` reads the points.
    let pts: Vec<(f32, f32)> = points.iter().map(|p| (p[0] as f32, p[1] as f32)).collect();
    if pts.len() < 3 {
        return false;
    }
    let (mut lo, mut hi) = ((f32::INFINITY, f32::INFINITY), (f32::NEG_INFINITY, f32::NEG_INFINITY));
    for &(x, y) in pts.iter().filter(|(x, y)| x.is_finite() && y.is_finite()) {
        lo = (lo.0.min(x), lo.1.min(y));
        hi = (hi.0.max(x), hi.1.max(y));
    }
    if lo.0 > hi.0 || lo.1 > hi.1 {
        return false;
    }
    // Saturating float-to-int casts; the canvas clips them.
    let bounds =
        photocraft_geom::Rect::new(lo.0.floor() as i32, lo.1.floor() as i32, (hi.0.ceil() as i32).saturating_add(1), (hi.1.ceil() as i32).saturating_add(1));
    let window = bounds.intersect(&canvas);
    let max_rows = (MAX_STRIP_PIXELS / window.width().max(1)).max(FIRST_STRIP);
    let (mut y, mut rows) = (window.y0, FIRST_STRIP);
    while y < window.y1 {
        let strip = photocraft_geom::Rect::new(window.x0, y, window.x1, y.saturating_add_unsigned(rows).min(window.y1));
        if any_at_least(&photocraft_algo::selection::lasso_window(&pts, canvas, strip, anti_alias), least) {
            return true;
        }
        y = strip.y1;
        rows = rows.saturating_mul(2).min(max_rows);
    }
    false
}

/// Whether any of `mask` is at least `least`: in parallel blocks, each one a branch-free pass the
/// compiler vectorizes.
fn any_at_least(mask: &[f32], least: f32) -> bool {
    let block = |b: &[f32]| b.iter().fold(false, |found, v| found | (*v >= least));
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;
        mask.par_chunks(1 << 16).any(block)
    }
    #[cfg(target_arch = "wasm32")]
    mask.chunks(1 << 16).any(block)
}

/// `paint.contentAwareMove`'s params for a drag by `offset`, from the options bar.
pub fn content_aware_move_params(app: &PhotocraftApp, offset: [i64; 2]) -> Value {
    let o = &app.ui.tool_options;
    json!({
        "offset": offset,
        "mode": o.cam_mode,
        "structure": o.cam_structure.round().clamp(1.0, 7.0),
        "color": o.cam_color.round().clamp(0.0, 10.0),
        "sampleAllLayers": o.sample_all.content_aware_move,
        "target": crate::canvas::paint_target(app),
    })
}

/// Minimum width and height of the rectangle in document pixels.
pub(crate) const OBJECT_SELECTION_MIN_RECT_SIDE: f64 = 2.0;

/// Object Selection: the dragged rectangle. A click (or a sub-2 px nudge) cannot be a
/// rectangle: with Object Finder on it selects the object under the pointer, the one hovering
/// highlighted (#4087), and finding nothing stays silent. With it off a click or a nudge does
/// nothing at all: no selection, no History state and no message, so the tool is not mistaken
/// for a Quick Selection brush (#12864). Larger drags run the rectangle GrabCut; one that finds
/// nothing opens the reference application's alert with "Don't show again" (#12861). Both
/// combine as the options bar's New / Add / Subtract / Intersect buttons say, with ⇧ adding, ⌥
/// subtracting and ⇧⌥ intersecting (#12853).
pub fn finish_object_selection(app: &mut PhotocraftApp, start: [f64; 2], end: [f64; 2], mods: Mods) {
    // Indexed Color and Bitmap: the reference application's alert with OK (#12867), and nothing runs.
    if let Some(why) = app.session.active().and_then(|st| photocraft_engine::smartselect_cmds::object_mode_refusal(st.doc.mode)) {
        crate::object_finder::clear(app);
        let _ = crate::dialogs::alerts::alert(app, tl!(why));
        return;
    }
    let (x, y) = (start[0].min(end[0]), start[1].min(end[1]));
    let (w, h) = ((end[0] - start[0]).abs(), (end[1] - start[1]).abs());
    let sample_all = app.ui.tool_options.sample_all.object_selection;
    let hard_edge = app.ui.tool_options.object_hard_edge;
    let mode = crate::tool_feedback::mode_name(crate::tool_feedback::selection_op(
        Tool::ObjectSelection,
        app.ui.tool_options.selection_mode(Tool::ObjectSelection),
        mods,
        crate::tool_feedback::has_selection(app),
    ));
    if (w < OBJECT_SELECTION_MIN_RECT_SIDE || h < OBJECT_SELECTION_MIN_RECT_SIDE) && app.ui.tool_options.object_finder {
        // Object Finder (#4087): the object under the click, as hovering highlighted it.
        // A click that finds nothing stays silent, as in the reference application (#12861):
        // where the point click would only report the engine's empty-sampled-pixels error, the
        // command is not run at all - gated on the shared #12863 predicate, so a plain-group
        // click and the flat-area answers keep running and commit their selection (#12863).
        let here = photocraft_geom::Rect::from_xywh((end[0] as f32).floor() as i32, (end[1] as f32).floor() as i32, 1, 1);
        let no_pixels = photocraft_engine::smartselect_cmds::click_reports_sampled_pixels_error(&app.session, sample_all, here);
        if !no_pixels {
            let _ = app.run("select.object", json!({"point": [end[0], end[1]], "mode": mode, "sampleAllLayers": sample_all, "hardEdge": hard_edge}));
        }
        crate::object_finder::clear(app);
        return;
    }
    if w < OBJECT_SELECTION_MIN_RECT_SIDE || h < OBJECT_SELECTION_MIN_RECT_SIDE {
        // Object Finder off: the click has nothing to select from, so it does nothing (#12864).
        return;
    }
    let r = app.run(
        "select.object",
        json!({"rect": [x.round(), y.round(), w.round(), h.round()], "mode": mode, "sampleAllLayers": sample_all, "hardEdge": hard_edge, "recordEmptyArea": true}),
    );
    if matches!(r, Ok(ref v) if v.get("changed").and_then(Value::as_bool) == Some(false)) {
        let why = tl!("Couldn't find an object to select. There might not be enough edge contrast, or the object might be too small.");
        let _ = crate::dialogs::alerts::alert_once(app, why, OBJECT_NOT_FOUND_PREF);
    }
}

/// The "Don't show again" of the alert for an Object Selection rectangle that finds nothing.
const OBJECT_NOT_FOUND_PREF: &str = "objectSelection.notFound";

/// Reports a smart-selection command result in the status bar. Engine errors are already
/// reported by [`PhotocraftApp::run`], but an empty result (`changed: false`) is a silent
/// success that looks like a dead button (Select Subject finding nothing on a busy photo).
/// `empty_msg` says what to try next.
pub fn report_smart_result(app: &mut PhotocraftApp, res: Result<Value, String>, empty_msg: &str) {
    if matches!(res, Ok(ref v) if v.get("changed").and_then(Value::as_bool) == Some(false)) {
        app.ui.status = empty_msg.into();
        app.ui.status_error = false;
    }
}

/// The Healing Brush in an Indexed Color document: the reference's alert with OK at the ⌥-click
/// and at a stroke, and nothing changes (#12112). The engine refuses the stroke with the same words.
fn healing_refused(app: &mut PhotocraftApp, tool: Tool) -> bool {
    if !healing_in_indexed(app, tool) {
        return false;
    }
    let _ = crate::dialogs::alerts::alert(
        app,
        tl!("Could not set the clone source because it does not work with Indexed Color images (convert image to RGB Color mode to edit)."),
    );
    true
}

fn healing_in_indexed(app: &PhotocraftApp, tool: Tool) -> bool {
    tool == Tool::Healing && app.session.active().is_some_and(|st| st.doc.mode == photocraft_doc::ColorMode::Indexed)
}

/// ⌥-click with Clone Stamp / Healing Brush sets the source. A refused `cloneSource.set` keeps the
/// source it had and says why in the status bar, not that the source was set.
pub fn set_source(app: &mut PhotocraftApp, x: f64, y: f64) {
    if healing_refused(app, app.ui.tool) {
        return;
    }
    if let Err(error) = app.run("cloneSource.set", json!({"source": [x.round(), y.round()]})) {
        // `run` reports most refusals itself; one that returns early leaves the status as it was.
        app.ui.status = crate::app::refusal_status(&error);
        app.ui.status_error = true;
        return;
    }
    app.ui.clone_source = Some([x.round(), y.round()]);
    app.ui.clone_offset = None;
    // Sampling a source with ⌥/Alt puts the Healing Brush's Source control back to Sampled (#12104).
    app.ui.tool_options.healing_source = "sampled".into();
    let template = "Clone source set at {x}, {y}";
    app.ui.status = crate::i18n::fmt(tl!(template), &[("x", &format!("{x:.0}")), ("y", &format!("{y:.0}"))]);
    app.ui.status_error = false;
}

/// Where the clone source is sampled from, shown only while a Clone Stamp or Healing Brush stroke
/// is painted, as in Photoshop: setting the source (⌥-click) leaves nothing on the canvas (#668).
/// `at` is the last point of the running stroke, `None` while none runs. A source in another open
/// document has no point on this canvas.
pub fn source_marker_point(app: &PhotocraftApp, at: Option<[f64; 2]>) -> Option<[f64; 2]> {
    if !matches!(app.ui.tool, Tool::CloneStamp | Tool::Healing) {
        return None;
    }
    let slot = app.session.presets().clone.active();
    if slot.document_closed || slot.document.is_some_and(|id| app.session.active().is_none_or(|st| st.doc.id != id)) {
        return None;
    }
    crate::preset_panels::clone_sample_point(app, Some(at?))
}

pub(crate) mod bar;
pub(crate) mod wait;

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "../healing_indexed_alert_tests.rs"]
mod healing_indexed_alert_tests;

#[cfg(test)]
#[path = "../spot_healing_indexed_alert_tests.rs"]
mod spot_healing_indexed_alert_tests;

#[cfg(test)]
#[path = "../patch_content_aware_alert_tests.rs"]
mod patch_content_aware_alert_tests;

#[cfg(test)]
#[path = "../clone_stamp_no_source_alert_tests.rs"]
mod clone_stamp_no_source_alert_tests;

#[cfg(test)]
#[path = "../healing_bar_angle_pressure_tests.rs"]
mod healing_bar_angle_pressure_tests;

#[cfg(test)]
#[path = "remove_options_bar_labels_tests.rs"]
mod remove_options_bar_labels_tests;

#[cfg(test)]
#[path = "remove_pending_undo_tests.rs"]
mod remove_pending_undo_tests;

#[cfg(test)]
#[path = "remove_pending_menus_tests.rs"]
mod remove_pending_menus_tests;

#[cfg(test)]
#[path = "object_selection_finder_off_tests.rs"]
mod object_selection_finder_off_tests;

#[cfg(test)]
#[path = "../smudge_bar_angle_tests.rs"]
mod smudge_bar_angle_tests;

#[cfg(test)]
#[path = "../healing_aligned_default_tests.rs"]
mod healing_aligned_default_tests;

#[cfg(test)]
#[path = "../healing_ignore_adjustments_bar_tests.rs"]
mod healing_ignore_adjustments_bar_tests;

#[cfg(test)]
#[path = "../smudge_bar_pressure_size_tests.rs"]
mod smudge_bar_pressure_size_tests;

#[cfg(test)]
#[path = "quick_selection_mode_tests.rs"]
mod quick_selection_mode_tests;

#[cfg(test)]
#[path = "remove_subtract_mode_tests.rs"]
mod remove_subtract_mode_tests;

#[cfg(test)]
#[path = "../spot_healing_alt_click_tests.rs"]
mod spot_healing_alt_click_tests;

#[cfg(test)]
#[path = "../selection_brush_tool_tests.rs"]
mod selection_brush_tool_tests;

#[cfg(test)]
#[path = "history_brush_mask_channel_alert_tests.rs"]
mod history_brush_mask_channel_alert_tests;

#[cfg(test)]
#[path = "remove_generative_mode_tests.rs"]
mod remove_generative_mode_tests;

#[cfg(test)]
#[path = "remove_pending_controls_tests.rs"]
mod remove_pending_controls_tests;

#[cfg(test)]
#[path = "art_history_hold_tests.rs"]
mod art_history_hold_tests;

#[cfg(test)]
#[path = "art_history_random_strokes_tests.rs"]
mod art_history_random_strokes_tests;

#[cfg(test)]
#[path = "art_history_move_rate_tests.rs"]
mod art_history_move_rate_tests;

#[cfg(test)]
#[path = "healing_job_tests.rs"]
mod healing_job_tests;
