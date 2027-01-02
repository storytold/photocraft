//! The Adjustment Brush Tool (#12519): its options bar and its stroke. Painting runs
//! `paint.adjustmentBrush`, which makes an adjustment layer of the dropdown's kind whose mask is
//! the stroke, or paints into the mask of the active adjustment layer of that kind. The stroke
//! shows as the painting tools' trail while it is drawn and is applied on release.

use craft::behavior::kurbo::{Point, Rect};
use craft::behavior::{IconId, Mixed};
use craft::imaging::ui::select::SelectWords;
use craft::ui::buttons::{Button, ToggleButton};
use craft::ui::canvas::ToolContext;
use craft::ui::canvas_controls::{Marquee, TaskBar};
use craft::ui::choice::{Checkbox, Segmented};
use craft::ui::contract::{Bind, Entry, PopupKind, Props as _, Show as _, Trigger, bind_tracked};
use craft::ui::display::Divider;
use craft::ui::menu::Menu;
use craft::ui::pickers::Select;
use photocraft_engine::adjustment_brush_cmds::{self as ab, ENTRIES, INDEXED_ALERT, NO_MASK_ERROR};
use photocraft_engine::paint::MAX_BRUSH_SIZE;
use serde_json::json;

use super::option_cells;
use crate::PhotocraftApp;
use crate::state::{TaskBarContext, Tool};

fn stored_kind(app: &PhotocraftApp) -> &'static str {
    ab::entry_of(&app.ui.tool_options.adjustment_brush_kind).map_or(ab::DEFAULT_KIND, |entry| entry.kind)
}

/// The first offered entry is still used for the task bar and the legacy fallback cases.
pub fn kind(app: &PhotocraftApp) -> &'static str {
    offered_or_fallback(app, stored_kind(app))
}

/// `stored`, or the kind the dropdown falls back to where the document doesn't offer it.
fn offered_or_fallback(app: &PhotocraftApp, stored: &'static str) -> &'static str {
    match app.session.active() {
        Some(_) if ab::offered_now(&app.session, stored) => stored,
        Some(st) => ab::offered_kind(stored, st.doc.mode, st.doc.depth),
        None => stored,
    }
}

/// These measured mode changes keep the chosen entry visible but refuse to paint with it (#25443, in Lab #28455).
fn unavailable_kind(app: &PhotocraftApp) -> Option<&'static str> {
    use photocraft_doc::{ColorMode, SampleType};

    let st = app.session.active()?;
    let (mode, depth) = (st.doc.mode, st.doc.depth);
    let stored = stored_kind(app);
    let measured = matches!(
        (stored, mode, depth),
        ("colorVibrance" | "grain", ColorMode::Grayscale, _) | ("colorVibrance", ColorMode::Rgb, SampleType::F32) | ("colorVibrance", ColorMode::Lab, _)
    );
    (measured && !ab::enabled_in(stored, mode, depth)).then_some(stored)
}

/// Keeps the tool's options in step with the active layer: the dropdown's kind, and Add wherever a stroke would make
/// a new layer, as Subtract acts on an existing adjustment layer's mask only. Without an active layer "Choose an
/// object" ends: its greyed buttons could not turn it off, and a stroke then paints a new layer (#28456).
pub fn follow_active_layer(app: &mut PhotocraftApp) {
    if !can_choose_object(app) {
        app.ui.tool_options.adjustment_brush_choose_object = false;
    }
    follow_kind(app);
    if app.ui.tool_options.adjustment_brush_subtract && !stroke_paints_active(app) {
        app.ui.tool_options.adjustment_brush_subtract = false;
    }
}

/// Selecting an adjustment layer sets the dropdown to its kind, once per selection, so a later
/// pick in the dropdown sticks.
fn follow_kind(app: &mut PhotocraftApp) {
    let active = app.session.active().and_then(|st| st.active_layer).map(|l| l.0);
    if app.ui.tool_options.adjustment_brush_followed == active {
        return;
    }
    if let Some(k) = kind_to_follow(app) {
        app.ui.tool_options.adjustment_brush_kind = k.into();
    }
    app.ui.tool_options.adjustment_brush_followed = active;
}

/// The selected adjustment layer's kind, where the dropdown has yet to take it over. Inspection reports it as the
/// dropdown's kind until an options bar follows it.
pub fn kind_to_follow(app: &PhotocraftApp) -> Option<&'static str> {
    let active = app.session.active().and_then(|st| st.active_layer).map(|l| l.0);
    if app.ui.tool_options.adjustment_brush_followed == active {
        return None;
    }
    // In a mode without the Light entry (Multichannel) a Brightness/Contrast layer without a mask can't be
    // painted, so the chosen adjustment stays.
    ab::active_kind(&app.session).filter(|k| *k != "light" || ab::offered_now(&app.session, k))
}

/// Whether a stroke now paints into the active layer's mask. It asks with the kind the stroke will have, so the answer
/// doesn't wait for an options bar to follow the selection (`ui.inspect` can come first).
fn stroke_paints_active(app: &PhotocraftApp) -> bool {
    let kind = kind_to_follow(app).map_or_else(|| kind(app), |k| offered_or_fallback(app, k));
    ab::paints_active(&app.session, kind)
}

/// Whether a stroke now paints into the active adjustment layer's mask with that mask's own swatches as the current
/// pair, so the foreground colour is what it paints (#31172). Quick Mask and an alpha channel bring other swatches.
fn paints_with_foreground(app: &PhotocraftApp) -> bool {
    let tools = &app.session.tools;
    tools.mask_targeted && !tools.alpha_swatches && !tools.quick_mask_on && stroke_paints_active(app)
}

/// Whether the tool subtracts: on an existing layer's mask Subtract and a black foreground are the same state (#31172),
/// so X switches it too; elsewhere it is the button's own, and off where a stroke would make a new layer. A grey or
/// coloured foreground doesn't subtract (not measured).
pub fn subtracts(app: &PhotocraftApp) -> bool {
    if paints_with_foreground(app) {
        let [r, g, b, _] = app.session.tools.foreground;
        return r <= 0.0 && g <= 0.0 && b <= 0.0;
    }
    app.ui.tool_options.adjustment_brush_subtract && stroke_paints_active(app)
}

/// Reset Tool and a tool preset write the mode to the tool's options alone, but on an existing layer's mask the
/// foreground colour holds it (#31172): sets the colours where they say otherwise.
pub fn apply_stored_mode(app: &mut PhotocraftApp) {
    let subtract = app.ui.tool_options.adjustment_brush_subtract;
    if paints_with_foreground(app) && (subtracts(app) != subtract || paints_neither(app)) {
        set_subtract(app, subtract);
    }
}

/// Whether a stroke now paints a grey or a colour into the mask: neither Subtract's black nor Add's white. The options
/// bar then picks neither, so a click on either sets its colours (#31172).
fn paints_neither(app: &PhotocraftApp) -> bool {
    let [r, g, b, _] = app.session.tools.foreground;
    let white = r >= 1.0 && g >= 1.0 && b >= 1.0;
    paints_with_foreground(app) && !subtracts(app) && !white
}

/// Subtract (black over white) or Add (white over black): the mode and the colours the stroke
/// paints the mask with. Subtract does nothing where a stroke would make a new layer.
pub fn set_subtract(app: &mut PhotocraftApp, subtract: bool) {
    follow_active_layer(app);
    if subtract && !stroke_paints_active(app) {
        return;
    }
    app.ui.tool_options.adjustment_brush_subtract = subtract;
    let (fg, bg) = if subtract { ("#000000", "#ffffff") } else { ("#ffffff", "#000000") };
    if let Err(e) = app.run("tools.setColors", json!({"foreground": fg, "background": bg})) {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

/// The reference application's alert for a press in an Indexed Color document, in the UI language.
fn indexed_alert() -> &'static str {
    tl!(
        "Could not complete your request because the tool does not work with Indexed Color images. Please convert the image to RGB or another supported mode before using."
    )
}

/// A press in an Indexed Color document: the reference application's alert, and no stroke.
pub fn press_refused(app: &mut PhotocraftApp) -> bool {
    let indexed = app.session.active().is_some_and(|st| st.doc.mode == photocraft_doc::ColorMode::Indexed);
    if indexed {
        let _ = crate::dialogs::alerts::alert(app, indexed_alert());
    }
    indexed
}

/// A press that would paint the mask of a hidden adjustment layer: an alert that says so, and no stroke (#31672).
pub fn hidden_refused(app: &mut PhotocraftApp) -> bool {
    follow_active_layer(app);
    // `finish_stroke` has its own alert for an entry the document can't take.
    if unavailable_kind(app).is_some() || ab::hidden_refusal(&app.session, kind(app)).is_none() {
        return false;
    }
    let message = crate::i18n::fmt(tl!(crate::brush_refusal::HIDDEN), &[("tool", tl!("adjustment brush"))]);
    let _ = crate::dialogs::alerts::alert(app, message);
    true
}

/// Whether a press of `tool` is a "Choose an object" click or drag (#17619, #17620): the Adjustment
/// Brush with its button on.
pub fn choosing(app: &PhotocraftApp, tool: Tool) -> bool {
    tool == Tool::AdjustmentBrush && choose_on(app)
}

/// Whether "Choose an object" is on and usable. Without an active layer a stroke paints a new layer
/// (#28456), so the mode counts as off for the cursor, the object finder and a drag's rectangle even
/// while no bar is drawn to end it ([`follow_active_layer`]).
pub fn choose_on(app: &PhotocraftApp) -> bool {
    app.ui.tool_options.adjustment_brush_choose_object && can_choose_object(app)
}

/// The ⌥-click (#20043, #31615): the pick goes to the foreground colour and the press paints
/// nothing, so it costs no history state and "Choose an object" stays as it is. False for another
/// tool or another key, which leave the press to the stroke.
pub fn alt_click(app: &mut PhotocraftApp, mods: craft::keymap::Mods, at: [f64; 2]) -> bool {
    if !crate::canvas::cursor_policy::adjustment_brush_alt_samples(app.ui.tool, mods) {
        return false;
    }
    // Off the image or over transparency the Eyedropper leaves both swatches alone and says nothing.
    if let Some([r, g, b]) = alt_pick(app, at)
        && let Err(e) = app.run("tools.setColors", json!({"foreground": [r, g, b, 1.0]}))
    {
        app.ui.status = e;
        app.ui.status_error = true;
    }
    true
}

/// What that ⌥-click reads: the targeted mask's value at the pixel under the pointer, else the
/// colour under the Eyedropper's own Sample and Sample Size settings.
fn alt_pick(app: &mut PhotocraftApp, at: [f64; 2]) -> Option<[f32; 3]> {
    if crate::canvas::paint_target(app) != serde_json::json!("mask") {
        return crate::canvas::sampling::eyedropper_color(app, at);
    }
    let value = {
        let st = app.session.active()?;
        let (x, y) = (at[0].floor() as i32, at[1].floor() as i32);
        // The mask surface answers its default value anywhere, also on the pasteboard.
        if !st.doc.bounds().contains(x, y) {
            return None;
        }
        let mask = st.doc.layer(st.active_layer?)?.mask.as_ref()?;
        mask.surface.sample_channel(x, y, 0)
    };
    value.is_finite().then_some([value, value, value])
}

/// The rectangle a "Choose an object" drag spans, from its first point to its last, in document
/// pixels; `None` for a click (under 2 px either way, as Object Selection tells a click from a
/// rectangle).
pub fn choose_rect(points: &[[f64; 3]]) -> Option<Rect> {
    let (a, b) = (points.first()?, points.last()?);
    let r = Rect::from_points(Point::new(a[0], a[1]), Point::new(b[0], b[1]));
    (r.width() >= 2.0 && r.height() >= 2.0).then_some(r)
}

/// The W and H of a "Choose an object" drag beside the pointer (#17620), in the selection marquee's
/// words and units; Show Transformation Values hides it, as it hides the marquee's.
pub fn choose_readout(app: &PhotocraftApp, tool: Tool, points: &[[f64; 3]], cx: &mut ToolContext<'_>) {
    let Some(r) = choose_rect(points).filter(|_| choosing(app, tool)) else { return };
    let (words, units) = (cx.words::<SelectWords>(), cx.units());
    cx.readout(vec![(words.width.clone(), units.pixels(r.width())), (words.height.clone(), units.pixels(r.height()))]);
}

/// The dashed rectangle of a "Choose an object" drag (#17620), over the canvas `canvas`.
pub fn show_choose_rect(app: &PhotocraftApp, ui: &mut egui::Ui, canvas: egui::Rect) {
    let Some(stroke) = crate::canvas::paint_tool::stroking(app).filter(|s| choosing(app, s.tool)) else { return };
    if let Some(r) = choose_rect(&stroke.points) {
        Marquee::rect(tl!("Choose an object rectangle"), r).show_at(ui, canvas);
    }
}

/// The reference application's alert for a "Choose an object" rectangle with no object in it, in
/// the UI language: the words of Object Selection's own alert.
fn no_object_alert() -> &'static str {
    tl!("Couldn't find an object to select. There might not be enough edge contrast, or the object might be too small.")
}

/// The "Don't show again" of the alert for a "Choose an object" rectangle that finds nothing.
pub const NO_OBJECT_PREF: &str = "adjustmentBrush.notFound";

/// Applies a finished drag. Returns false for another tool.
pub fn finish_stroke(app: &mut PhotocraftApp, tool: Tool, points: &[[f64; 3]], line: bool) -> bool {
    if tool != Tool::AdjustmentBrush {
        return false;
    }
    follow_active_layer(app);
    if unavailable_kind(app).is_some() {
        crate::dialogs::alerts::alert(
            app,
            tl!("Could not complete your request because the tool has an unavailable adjustment type selected for the current image mode."),
        );
        return true;
    }
    let choose = app.ui.tool_options.adjustment_brush_choose_object;
    let mut p = json!({
        "kind": kind(app),
        "zoom": app.point_zoom(),
    });
    if !choose && paints_with_foreground(app) {
        let [r, g, b, _] = app.session.tools.foreground;
        p["color"] = json!([r, g, b]);
    } else {
        p["subtract"] = json!(subtracts(app));
    }
    let rect = choose.then(|| choose_rect(points)).flatten();
    if let Some(r) = rect {
        // "Choose an object" drag (#17620): the object inside the rectangle, by the engine's `rect`
        // param, so this is headless too.
        p["rect"] = json!([r.x0, r.y0, r.width(), r.height()]);
    } else if choose {
        // "Choose an object" click (#17619): the release point, where the hover tint was last. The
        // engine's `point` param does the work, so this is headless too.
        if let Some(last) = points.last() {
            p["point"] = json!([last[0], last[1]]);
        }
    } else {
        p["points"] = json!(points);
        crate::canvas::unsmoothed_line(&mut p, line);
    }
    match app.run("paint.adjustmentBrush", p) {
        // An object was applied: the button is a one-shot and the mask is targeted.
        Ok(r) if choose && r.get("object") == Some(&json!(true)) => {
            app.ui.tool_options.adjustment_brush_choose_object = false;
            app.ui.mask_target = true;
            app.ui.vector_mask_target = false;
            app.ui.tool_options.adjustment_brush_followed = app.session.active().and_then(|st| st.active_layer).map(|l| l.0);
        }
        // A click that found no object: the reference application adds one history state, targets
        // nothing and keeps the button on. A rectangle also shows its alert (#17620).
        Ok(_) if choose => {
            if rect.is_some() {
                let _ = crate::dialogs::alerts::alert_once(app, no_object_alert(), NO_OBJECT_PREF);
            }
        }
        Ok(_) => {
            // The layer painted is active with its mask targeted, as after a New Adjustment Layer.
            app.ui.mask_target = true;
            app.ui.vector_mask_target = false;
            app.ui.tool_options.adjustment_brush_followed = app.session.active().and_then(|st| st.active_layer).map(|l| l.0);
        }
        Err(e) if e.contains(INDEXED_ALERT) => {
            let _ = crate::dialogs::alerts::alert(app, indexed_alert());
        }
        Err(e) if e.contains(NO_MASK_ERROR) => {
            app.ui.status = tl!("The active adjustment layer has no layer mask to paint on. Add a layer mask first.").into();
            app.ui.status_error = true;
        }
        Err(e) => {
            app.ui.status = e;
            app.ui.status_error = true;
        }
    }
    true
}

/// Whether the dropdown offers `kind`: in the active document, else as in an 8 bit RGB one.
fn offered(app: &PhotocraftApp, kind: &str) -> bool {
    match app.session.active() {
        Some(_) => ab::offered_now(&app.session, kind),
        None => ab::enabled_in(kind, photocraft_doc::ColorMode::Rgb, photocraft_doc::SampleType::U8),
    }
}

/// The Adjustment dropdown's rows: the entries in their groups, those the document can't take greyed.
fn kind_entries(app: &PhotocraftApp) -> Vec<Entry<&'static str>> {
    let mut rows = Vec::new();
    for e in ENTRIES.iter() {
        rows.push(Entry::new(e.kind, tl!(e.label).to_owned()).enabled(offered(app, e.kind)));
        if e.separator_after {
            rows.push(Entry::separator());
        }
    }
    rows
}

/// Subtract / Add, the options bar's and the task bar's: one state.
fn mask_mode(ui: &mut egui::Ui, app: &mut PhotocraftApp) {
    let modes = [
        Entry::new(true, tl!("Subtract from mask areas to remove adjustment from areas of the image").to_owned()).icon(IconId::new("minus")),
        Entry::new(false, tl!("Add to mask areas to apply adjustment to more of the image").to_owned()).icon(IconId::new("plus")),
    ];
    let held = if paints_neither(app) { Mixed::Mixed } else { Mixed::Same(subtracts(app)) };
    // The row writes only the pick of a segment it does not hold.
    if let Some(next) = Segmented::new(tl!("Mask mode").to_owned(), Bind::given(held), &modes).show(ui).value().copied() {
        set_subtract(app, next);
    }
}

/// Whether the active layer is an adjustment layer with a mask, which gives the task bar its mask controls.
fn on_masked_adjustment(app: &PhotocraftApp) -> bool {
    app.session
        .active()
        .and_then(|st| st.doc.layer(st.active_layer?))
        .is_some_and(|l| matches!(l.content, photocraft_doc::LayerContent::Adjustment(_)) && l.mask.is_some())
}

/// The task bar's "Add new adjustment" (#31781): a menu of the dropdown's kinds, the active layer's checked. A pick makes
/// that layer at once, with nothing painted yet, and the dropdown follows it.
fn add_new_adjustment(ui: &mut egui::Ui, app: &mut PhotocraftApp) {
    let button = Button::new(tl!("Add new adjustment").to_owned()).tooltip(tl!("Add a new adjustment").to_owned()).popup(PopupKind::Menu).show(ui).response;
    let current = ab::active_kind(&app.session);
    let mode_depth = app.session.active().map(|st| (st.doc.mode, st.doc.depth));
    let mut entries = Vec::new();
    for e in ENTRIES.iter() {
        // Greyed where a new layer of the kind can't be made; the dropdown also offers what can only be painted into.
        let makes = mode_depth.is_some_and(|(mode, depth)| ab::enabled_in(e.kind, mode, depth));
        entries.push(Entry::new(e.kind, tl!(e.label).to_owned()).enabled(makes).checked(current == Some(e.kind)));
        if e.separator_after {
            entries.push(Entry::separator());
        }
    }
    let Some(kind) = Menu::new(tl!("Add new adjustment").to_owned()).opened_by(&button, Trigger::Click).pick(ui, &entries).picked else { return };
    match app.run(ab::ADD_LAYER, json!({"kind": kind})) {
        Ok(_) => {
            app.ui.mask_target = true;
            app.ui.vector_mask_target = false;
        }
        Err(e) => {
            app.ui.status = e;
            app.ui.status_error = true;
        }
    }
}

/// The Adjustment dropdown named `name`, over the tool's kind: the options bar's and the task bar's.
/// Choosing an entry is no history state; a greyed entry can't be picked.
fn kind_select(ui: &mut egui::Ui, app: &mut PhotocraftApp, name: &str, selected: &'static str) {
    let entries = kind_entries(app);
    let picked = Select::new(name.to_owned(), Bind::given(selected), &entries).show(ui).events.committed().copied();
    if let Some(k) = picked.filter(|k| offered(app, k)) {
        app.ui.tool_options.adjustment_brush_kind = k.into();
    }
}

/// Whether the Adjustment Brush's contextual task bar can show now (#17621): the tool with a document
/// open, Window › Contextual Task Bar ticked, the chrome shown, no dialog, and no Free Transform box,
/// shape layer bar or Frame bar in its place.
pub fn task_bar_eligible(app: &PhotocraftApp) -> bool {
    app.ui.tool == Tool::AdjustmentBrush
        && app.ui.panels.context_task_bar
        && app.session.active().is_some()
        && !app.dialog_open()
        && !crate::view_cmds::chrome_hiding(app)
        && !crate::transform_task_bar::eligible(app)
        && !crate::shape_task_bar::eligible(app)
        && crate::frame_tool::task_bar::wanted(app).is_none()
}

/// The Adjustment Brush's contextual task bar (#17621), centred under the canvas like the image bar.
/// Left to right as in the reference application: the grip, the Adjustment dropdown, "Apply to
/// object" and the brush size, then the ⋯ menu; with a masked adjustment layer active also Subtract / Add before the
/// size, and the Overlay button and "Add new adjustment" after it. All but the last are the options bar's own state, so
/// a change in one bar shows in the other. Returns whether it showed.
pub fn task_bar(app: &mut PhotocraftApp, ui: &mut egui::Ui, area: egui::Rect) -> bool {
    // Shift+Tab hides the dock in this pass: the stored shell state lags a pass behind (#20092).
    if !task_bar_eligible(app) || crate::view_cmds::chrome_hiding_in(app, ui) {
        return false;
    }
    let Some(st) = app.session.active() else { return false };
    let doc = st.doc.id.0;
    let b = st.doc.bounds();
    let (x0, y0, x1, y1) = (f64::from(b.x0), f64::from(b.y0), f64::from(b.x1), f64::from(b.y1));
    let corners = [Point::new(x0, y0), Point::new(x1, y0), Point::new(x1, y1), Point::new(x0, y1)];
    // Another document is a new context: an unpinned bar goes back to automatic placement.
    app.ui.enter_task_bar_context(TaskBarContext::AdjustmentBrush { doc });
    let mut place = app.ui.panels.task_bar;
    let shown = TaskBar::new(tl!("Contextual Task Bar"), &corners, Bind::bound(&mut place)).show(ui, area, |ui, cx| {
        task_bar_contents(app, ui);
        cx.more_menu(ui);
    });
    app.ui.panels.task_bar = place;
    if shown.output.hide {
        app.ui.panels.context_task_bar = false;
        return true;
    }
    let r = shown.output.rect;
    app.ui.task_bar_shown = Some([r.min.x, r.min.y, r.max.x, r.max.y]);
    true
}

/// Whether "Choose an object" and "Apply to object" can be used: the document has an active layer
/// (#28456). A stroke needs none.
fn can_choose_object(app: &PhotocraftApp) -> bool {
    app.session.active().is_none_or(|st| st.active_layer.is_some())
}

fn task_bar_contents(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    follow_active_layer(app);
    let selected = kind(app);
    kind_select(ui, app, tl!("Adjustment"), selected);
    // The options bar's "Choose an object" under its own visible label: one state, both pressed or both released.
    let can_choose = can_choose_object(app);
    ToggleButton::new(tl!("Apply to object").to_owned(), bind_tracked!(app.ui.tool_options => adjustment_brush_choose_object))
        .enabled(can_choose)
        .icon(IconId::new("square-dashed-mouse-pointer"))
        .tooltip(tl!("Choose an object and have the adjustment applied to it").to_owned())
        .show(ui);
    Divider::vertical().show(ui);
    let masked = on_masked_adjustment(app);
    if masked {
        mask_mode(ui, app);
    }
    let before = app.session.tools.brush.clone();
    let mut brush = before.clone();
    let out = option_cells::number(tl!("Size:"), Bind::bound(&mut brush.size), 1.0..=f64::from(MAX_BRUSH_SIZE)).whole().unit("px").show(ui);
    let key = out.events.iter().find_map(|e| crate::history_keys::coalesce("brush", e));
    // The field writes only an edit, and an unchanged brush sends nothing.
    crate::brush_panel::commit_keyed(app, &before, &brush, key);
    if let Some(alert) = &out.out_of_range {
        option_cells::range_alert(app, ui, alert);
    }
    if masked {
        // The options bar's Overlay box as an icon: one state.
        let overlay = tl!("Turn the overlay on or off to quickly see the affected areas");
        ToggleButton::new(overlay.to_owned(), bind_tracked!(app.ui.tool_options => adjustment_brush_overlay))
            .icon(IconId::new("layer_mask"))
            .icon_only()
            .tooltip(overlay.to_owned())
            .show(ui);
        add_new_adjustment(ui, app);
    }
}

/// The options bar, left to right as in the reference application: (the tool preset picker) ·
/// Adjustment · Subtract / Add · Brush Preset · Pressure for Size · Choose an object · Overlay ·
/// Opacity · Pressure for Opacity · Flow · Airbrush. Returns false for another tool.
pub fn options_bar(ui: &mut egui::Ui, app: &mut PhotocraftApp, tool: Tool) -> bool {
    if tool != Tool::AdjustmentBrush {
        return false;
    }
    follow_active_layer(app);
    let selected = unavailable_kind(app).unwrap_or_else(|| kind(app));
    kind_select(ui, app, tl!("Adjustment:"), selected);
    mask_mode(ui, app);
    Divider::vertical().show(ui);
    crate::brush_picker::show_field(ui, app, true);
    crate::brush_picker::settings_toggle(ui, app);

    let before = app.session.tools.brush.clone();
    let mut brush = before.clone();
    let mut key = None;
    let pressure =
        ToggleButton::new(tl!("Always use pressure for size").to_owned(), Bind::given(brush.pressure_size)).icon(IconId::new("target")).icon_only().show(ui);
    if let Some(on) = pressure.value().copied() {
        brush.pressure_size = on;
        key = pressure.events.iter().find_map(|e| crate::history_keys::coalesce("brush", e));
    }
    Divider::vertical().show(ui);
    // The "Choose an object" toggle (#17619): on, the cursor becomes Object Selection's, hovering
    // tints the object the finder shows on the composite, and the click applies the adjustment to
    // it. It is a one-shot: applying an object turns it off again.
    let choose = tl!("Choose an object and have the adjustment applied to it");
    let can_choose = can_choose_object(app);
    ToggleButton::new(choose.to_owned(), bind_tracked!(app.ui.tool_options => adjustment_brush_choose_object))
        .enabled(can_choose)
        .icon(IconId::new("square-dashed-mouse-pointer"))
        .icon_only()
        .tooltip(choose.to_owned())
        .show(ui);
    // On, the canvas tints what the active adjustment layer's mask reveals (`raster_source::MaskTint`, #12520).
    Checkbox::new(bind_tracked!(app.ui.tool_options => adjustment_brush_overlay))
        .label(tl!("Overlay").to_owned())
        .tooltip(tl!("Show or hide the painted mask areas").to_owned())
        .show(ui);
    Divider::vertical().show(ui);

    let mut alerts = Vec::new();
    let mut opacity = (brush.opacity * 100.0).round();
    let out = option_cells::number(tl!("Opacity:"), Bind::bound(&mut opacity), 1.0..=100.0).whole().unit("%").show(ui);
    key = out.events.iter().find_map(|e| crate::history_keys::coalesce("brush", e)).or(key);
    brush.opacity = opacity / 100.0;
    alerts.extend(out.out_of_range);
    let pressure = ToggleButton::new(tl!("Always use pressure for opacity").to_owned(), Bind::given(brush.pressure_opacity))
        .icon(IconId::new("target"))
        .icon_only()
        .show(ui);
    if let Some(on) = pressure.value().copied() {
        brush.pressure_opacity = on;
        key = pressure.events.iter().find_map(|e| crate::history_keys::coalesce("brush", e)).or(key);
    }
    let mut flow = brush.flow * 100.0;
    let out = option_cells::number(tl!("Flow:"), Bind::bound(&mut flow), 1.0..=100.0).unit("%").show(ui);
    key = out.events.iter().find_map(|e| crate::history_keys::coalesce("brush", e)).or(key);
    brush.flow = flow / 100.0;
    alerts.extend(out.out_of_range);
    let airbrush = ToggleButton::new(tl!("Enable airbrush-style build-up effects").to_owned(), Bind::given(brush.build_up))
        .icon(IconId::new("sparkles"))
        .icon_only()
        .show(ui);
    if let Some(on) = airbrush.value().copied() {
        brush.build_up = on;
        key = airbrush.events.iter().find_map(|e| crate::history_keys::coalesce("brush", e)).or(key);
    }
    // A field shown without an edit keeps the brush's exact value (no rounding by showing the bar).
    if out_unchanged(&before, &brush) {
        return true;
    }
    crate::brush_panel::commit_keyed(app, &before, &brush, key);
    for alert in &alerts {
        option_cells::range_alert(app, ui, alert);
    }
    true
}

/// Whether showing the bar left the brush as it was, up to the rounding of the percent fields.
fn out_unchanged(before: &photocraft_engine::BrushSettings, after: &photocraft_engine::BrushSettings) -> bool {
    let near = |a: f32, b: f32| (a - b).abs() < 0.005;
    near(before.opacity, after.opacity)
        && near(before.flow, after.flow)
        && before.pressure_size == after.pressure_size
        && before.pressure_opacity == after.pressure_opacity
        && before.build_up == after.build_up
}

#[cfg(test)]
#[path = "../adjustment_brush_task_bar_tests.rs"]
mod adjustment_brush_task_bar_tests;

#[cfg(test)]
#[path = "../adjustment_brush_choose_object_enabled_tests.rs"]
mod adjustment_brush_choose_object_enabled_tests;

#[cfg(test)]
#[path = "../adjustment_brush_choose_object_tests.rs"]
mod adjustment_brush_choose_object_tests;

#[cfg(test)]
#[path = "../adjustment_brush_choose_object_keys_tests.rs"]
mod adjustment_brush_choose_object_keys_tests;

#[cfg(test)]
#[path = "../adjustment_brush_choose_rect_tests.rs"]
mod adjustment_brush_choose_rect_tests;

#[cfg(test)]
#[path = "../adjustment_brush_tool_tests.rs"]
mod adjustment_brush_tool_tests;

#[cfg(test)]
#[path = "../adjustment_brush_greyed_entry_tests.rs"]
mod adjustment_brush_greyed_entry_tests;
