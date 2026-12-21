//! The picks a hosted dialog arms on the canvas: the table the dialog tool (`canvas/tools/dialog.rs`) reads.
//!
//! [`armed`] says which pick applies from the dialog host's stack, and one function per pick does what a press (or a
//! drag step) on the image does for it. All points are document points. Nothing here routes presses: the tool maps
//! the host's pointer calls onto these functions. The precise crosshair under Caps Lock is the host's
//! (`ToolContext::precise`), so [`cursor`] has no argument for it.
//!
//! Each pick runs on the pass that received the press or drag event: the dialog tool gets those events from the tool
//! host once, so a second pass in the same frame gets none and runs no pick. The functions read the stack's top dialog,
//! the dialog's own value and the point they are given.

use craft::behavior::{Cursor, CursorIcon, IconId, PaintedCursor, PointerButton};
use craft::color_ui::ui::ColorPickerDialog;
use craft::draw::ui::pattern::PatternFillDialog;
use craft::imaging::layer_style::{EffectKind, EffectSpec};
use craft::imaging::ui::adjust::TonePicker;
use craft::imaging::ui::color_range::HostedColorRange;
use craft::imaging::ui::layer_style::HostedLayerStyle;
use craft::keymap::Mods;
use craft::theme::Srgba;
use craft::ui::canvas::PasteboardColor;
use craft::ui::dialog::{DialogId, StackDialog as _};
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use craft::ui::runtime::sampler::{CanvasGesture, pass_tool_gesture};
use craft::ui::style::{StyleCx, SurroundLook};

use crate::PhotocraftApp;
use crate::canvas::document_display::CanvasHost;
use crate::color_picker_ui::PickTarget;
use crate::state::Tool;

/// A pick a hosted dialog (or the Properties panel) arms on the canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum DialogPick {
    /// A Levels or Curves point picker, or the Properties panel's armed one.
    TonePicker(TonePicker),
    /// The Vibrance Properties' White balance eyedropper (#18838).
    WhiteBalance,
    /// A ⌘-click on the image with Curves open adds a point.
    CurvesPoint,
    /// The Color Picker's eyedropper.
    Color,
    /// A parameter dialog's eyedropper toggle.
    ParamDropper,
    /// Edit › Fill open: a click on the image picks the Foreground colour with the Eyedropper, which the toolbar and the
    /// options bar show as current meanwhile ([`shown_tool`], #14654).
    FillForeground,
    /// Image › Adjustments › Photo Filter open: a click on the image picks the previewed colour as the Foreground colour
    /// with the Eyedropper, which the toolbar and the options bar show as current meanwhile ([`shown_tool`], #25862).
    PreviewForeground,
    /// Color Range's sampling.
    ColorRange,
    /// A drag on the image moves the selected shadow's angle and distance.
    ShadowDrag,
    /// A drag on the image moves the selected Satin's angle and distance (#14985).
    SatinDrag,
    /// A drag on the image moves the selected Gradient Overlay's offset.
    GradientDrag,
    /// A drag on the image moves the selected Pattern Overlay's phase (#14966).
    PatternOverlayDrag,
    /// A drag on the image moves the Pattern Fill phase (`pattern_fill_ui`'s gesture).
    PatternPhase,
    /// A click on the image moves a filter preview's view to the point.
    Locator,
    /// Type › Match Font… is open: a drag moves or resizes its box (`match_font_ui`).
    MatchFontBox,
}

/// The pipette's tip, at the bottom left of its 24-unit icon box.
const PIPETTE_HOTSPOT: egui::Vec2 = egui::vec2(2.0, 22.0);

/// The pick the stack's top dialog arms now, or the Properties panel's armed picker when no dialog is open.
///
/// Reads the host's stack only. A dialog below the top never arms a pick: the dialog over it takes the input.
pub(crate) fn armed(app: &PhotocraftApp) -> Option<DialogPick> {
    let dialogs = &app.framework.dialogs;
    let Some(top) = dialogs.stack().top() else {
        if super::match_font_ui::is_open(app) {
            return Some(DialogPick::MatchFontBox);
        }
        return super::layer_picker::armed(app)
            .map(|(_, picker)| DialogPick::TonePicker(picker))
            .or_else(|| super::layer_picker::white_balance_armed(app).map(|_| DialogPick::WhiteBalance));
    };
    if let Some(open) = super::adjust_dialog::open_value(app).filter(|open| open.id == top) {
        let dialog = super::adjust_dialog::hosted(app, top)?;
        if let Some(picker) = dialog.picker() {
            return super::adjust_dialog::picker_applies(app, open, picker).then_some(DialogPick::TonePicker(picker));
        }
        // Photo Filter has no picker of its own: the Eyedropper picks the previewed colour as the Foreground (#25862).
        if open.kind == "photoFilter" {
            return Some(DialogPick::PreviewForeground);
        }
        // ⌘/Ctrl held on a press: the Curves dialog's own point. The modifier is the pass's state, not an event.
        return (open.kind == "curves" && app.ctx().input(|i| i.modifiers.command)).then_some(DialogPick::CurvesPoint);
    }
    if dialogs.get_by_id::<HostedColorRange>(top).is_some() {
        return Some(DialogPick::ColorRange);
    }
    if let Some(style) = dialogs.get_by_id::<HostedLayerStyle>(top) {
        let draft = style.draft();
        if draft.drags_shadow() {
            return Some(DialogPick::ShadowDrag);
        }
        if draft.drags_satin() {
            return Some(DialogPick::SatinDrag);
        }
        if draft.drags_gradient() {
            return Some(DialogPick::GradientDrag);
        }
        // Measured under the Hand tool only (#14966); with another tool a drag keeps doing what it did before.
        return (draft.drags_pattern() && app.ui.tool == Tool::Hand).then_some(DialogPick::PatternOverlayDrag);
    }
    if let Some((dropper, _)) = app.dialog_dropper.as_ref().filter(|(dropper, _)| *dropper == top) {
        if dialogs.get_by_id::<ColorPickerDialog>(*dropper).is_some() {
            return Some(DialogPick::Color);
        }
        if dialogs.get_by_id::<HostedParamDialog>(*dropper).is_some() {
            return Some(DialogPick::ParamDropper);
        }
    }
    // Fill is the top dialog: the Eyedropper it made current picks the Foreground colour.
    if dialogs.get_by_id::<HostedParamDialog>(top).and_then(|dialog| dialog.key()).is_some_and(super::fill_ui::owns) {
        return Some(DialogPick::FillForeground);
    }
    // PLAN: `pattern_fill_ui::drag_target(app)` takes the hosted dialog (dialogs-w60), not the base's field map.
    // The phase drag belongs to the Pattern Fill dialog while it is the top: a dialog opened above it takes the canvas.
    if dialogs.get_by_id::<PatternFillDialog>(top).is_some() && super::pattern_fill_ui::drag_target(app).is_some() {
        return Some(DialogPick::PatternPhase);
    }
    super::filter_preview_ui::locator(app).is_some().then_some(DialogPick::Locator)
}

/// The tool the toolbar and the options bar show as current: the Eyedropper while Fill or Photo Filter is open, since a
/// click on the image then picks the Foreground colour with it (#14654, #25862), and while Replace Color is open, whose droppers sample the
/// image (#26058); otherwise the selected tool. The selected tool itself stays as it is, so work in progress with it (a
/// path being drawn with the Pen, a lasso outline) is not ended by the dialog, and shows again once it closes.
pub(crate) fn shown_tool(app: &PhotocraftApp) -> Tool {
    if matches!(armed(app), Some(DialogPick::FillForeground | DialogPick::PreviewForeground)) || replace_color_open(app) {
        Tool::Eyedropper
    } else {
        app.ui.tool
    }
}

/// Whether Replace Color is open, also under a dialog it opened (the Result swatch's Color Picker).
fn replace_color_open(app: &PhotocraftApp) -> bool {
    let dialogs = &app.framework.dialogs;
    dialogs.stack().ids().any(|id| dialogs.get_by_id::<HostedParamDialog>(id).and_then(|dialog| dialog.key()) == Some(crate::filter_dialog::REPLACE_COLOR))
}

/// Records that the dialog `dialog` asked for a screen sample under the request `key`: the next presses on the image
/// answer it, while `dialog` is the stack's top. The takers of the eyedropper requests call this (`take_eyedropper`
/// hands a request once, so something has to remember it).
///
/// The foreground or background Color Picker's arm also makes the Eyedropper the active tool ([`dropper_tool`]).
pub(crate) fn arm_dropper(app: &mut PhotocraftApp, dialog: DialogId, key: String) {
    app.dialog_dropper = Some((dialog, key));
    dropper_tool(app);
}

/// What the foreground or background Color Picker's arm did with the active tool (#16746).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum DropperTool {
    /// The Eyedropper replaced this tool; [`disarm_dropper`] puts it back.
    Replaced(Tool),
    /// The tool stands as it is when the dropper is released: the Eyedropper was already active, or the user chose a
    /// tool while the picker was open.
    Kept,
}

/// The foreground or background Color Picker samples with the Eyedropper, as the reference application does: while its
/// dropper is armed the Eyedropper is the active tool (the toolbar and the options bar show it), and the tool it
/// replaced is remembered for [`disarm_dropper`] to put back (#16746). A gesture of the tool that runs when the picker
/// opens (a Move drag) keeps its tool to its release, so the switch waits for it: the picker's taker calls this once
/// per pass. Never while type is being edited, since another tool would commit the edit. The switch happens at most
/// once per arm, and a tool the user chooses meanwhile stands ([`tool_chosen`]).
pub(crate) fn dropper_tool(app: &mut PhotocraftApp) {
    let Some(dialog) = app.dialog_dropper.as_ref().map(|(dialog, _)| *dialog) else { return };
    pass_pasteboard_secondary(app);
    match app.dialog_dropper_tool {
        Some(DropperTool::Kept) => return,
        // A tool chosen by a letter tap (not through `tool_memory::select`) stands too; a held letter or the pen's
        // eraser end is temporary and keeps the Eyedropper as the selected tool.
        Some(DropperTool::Replaced(_)) => {
            if crate::tool_memory::selected(app) != Tool::Eyedropper {
                app.dialog_dropper_tool = Some(DropperTool::Kept);
            }
            return;
        }
        None => {}
    }
    if app.ui.text_edit.is_some() || crate::canvas::tools::in_gesture(app) {
        return;
    }
    if !matches!(crate::color_picker_ui::target(app, dialog), Some(PickTarget::Foreground | PickTarget::Background)) {
        return;
    }
    if app.ui.tool == Tool::Eyedropper {
        app.dialog_dropper_tool = Some(DropperTool::Kept);
        return;
    }
    // A temporary tool in effect (a held letter, the pen's eraser end) stands in for the selected tool: the picker
    // replaces the selected one, and the temporary one ends here, so its release changes nothing.
    app.dialog_dropper_tool = Some(DropperTool::Replaced(crate::tool_memory::selected(app)));
    app.ui.spring = None;
    app.stylus.tool_before_eraser = None;
    app.ui.tool = Tool::Eyedropper;
    crate::tool_memory::ended_by_tool(app);
}

/// Is the armed dropper the foreground or background Color Picker's (not a dialog's, like Fill's)?
pub(crate) fn tool_color_picker(app: &PhotocraftApp) -> bool {
    app.dialog_dropper
        .as_ref()
        .is_some_and(|(dialog, _)| matches!(crate::color_picker_ui::target(app, *dialog), Some(PickTarget::Foreground | PickTarget::Background)))
}

/// The Color Picker keeps its canvas open. Renew the app's extra button from the dialog pass, even while the canvas
/// replays. The sampler joins it to the same canvas only while the Picker is the top modal.
fn pass_pasteboard_secondary(app: &PhotocraftApp) {
    if armed(app) == Some(DialogPick::Color)
        && !app.ui.view.pattern_preview
        && app.session.active().is_some_and(|state| !state.doc.has_artboards())
        && let Some(idx) = app.session.active_index()
    {
        let host = CanvasHost::primary(app, idx);
        if crate::canvas::active_view(app).is_some() {
            pass_tool_gesture(app.ctx(), host.canvas_id(), CanvasGesture::press(PointerButton::Secondary));
        }
    }
}

/// An explicit tool choice (`tool_memory::select`) while a Color Picker's dropper is armed: the chosen tool stands when
/// the picker closes, even when it is the Eyedropper, and the picker no longer switches tools.
pub(crate) fn tool_chosen(app: &mut PhotocraftApp) {
    if app.dialog_dropper.is_some() {
        app.dialog_dropper_tool = Some(DropperTool::Kept);
    }
}

/// Forgets the armed dropper (the dialog closed or its toggle went off), and puts back the tool the Color Picker's arm
/// replaced with the Eyedropper, unless another tool was chosen meanwhile. A temporary tool still in effect (a held
/// letter, the pen's eraser end) stays until it ends, and then gives back the replaced tool instead of the Eyedropper.
pub(crate) fn disarm_dropper(app: &mut PhotocraftApp) {
    app.dialog_dropper = None;
    let Some(DropperTool::Replaced(tool)) = app.dialog_dropper_tool.take() else { return };
    if app.ui.tool == Tool::Eyedropper {
        app.ui.tool = tool;
        crate::tool_memory::ended_by_tool(app);
        return;
    }
    if crate::tool_memory::selected(app) != Tool::Eyedropper {
        return;
    }
    if app.ui.tool == Tool::Eraser && app.stylus.tool_before_eraser == Some(Tool::Eyedropper) {
        app.stylus.tool_before_eraser = Some(tool);
    }
    if let Some(s) = app.ui.spring.as_mut()
        && s.previous == Tool::Eyedropper
    {
        s.previous = tool;
    }
}

/// Whether `pick` keeps sampling while the primary button stays held and the pointer moves: the one rule of the
/// dialogs' eyedroppers (the Levels and Curves picker, the Color Picker's, a parameter dialog's, Color Range's), Add and
/// Subtract samples included: a held drag keeps adding or subtracting. The Properties panel's armed picker, a Curves
/// point and the preview locator act on the press alone.
pub(crate) fn follows_drag(app: &PhotocraftApp, pick: DialogPick) -> bool {
    match pick {
        DialogPick::TonePicker(_) => app.framework.dialogs.stack().top().is_some(),
        DialogPick::Color | DialogPick::ParamDropper | DialogPick::ColorRange => true,
        _ => false,
    }
}

/// A drag step at `at` of a pick that [`follows_drag`]: the pick runs again on the press's modifiers.
pub(crate) fn resample(app: &mut PhotocraftApp, pick: DialogPick, at: [f64; 2], mods: Mods) {
    match pick {
        DialogPick::TonePicker(_) => {
            pick_tone(app, at);
        }
        DialogPick::Color => {
            pick_color(app, at);
        }
        DialogPick::ParamDropper => {
            pick_dropper(app, at, mods);
        }
        DialogPick::ColorRange => {
            pick_color_range(app, at, mods);
        }
        _ => {}
    }
}

/// A press at `at` with the armed Levels or Curves point picker (the dialog's, or the Properties panel's when no dialog
/// is open). Consumes the press even when nothing changes: a refused mode or a point off the image.
pub(crate) fn pick_tone(app: &mut PhotocraftApp, at: [f64; 2]) -> bool {
    if app.framework.dialogs.stack().top().is_some() { super::adjust_dialog::pick(app, at) } else { super::layer_picker::sample_at(app, at[0], at[1]) }
}

/// A ⌘-click at `at` on the image with Curves open: a point on the shown curve (one per colour channel with
/// `every_channel`).
pub(crate) fn add_curve_point(app: &mut PhotocraftApp, at: [f64; 2], every_channel: bool) -> bool {
    super::adjust_dialog::add_point(app, at, every_channel)
}

/// The colour of the image at `at` for the armed dropper of the top dialog. `None` off the image or over transparency.
fn sampled(app: &mut PhotocraftApp, at: [f64; 2]) -> Option<Srgba> {
    crate::canvas::composite_color(app, at[0], at[1]).map(Srgba::from_rgb_array)
}

/// A physical canvas press outside the page, where the canvas draws its surround colour.
pub(crate) fn pick_pasteboard(app: &mut PhotocraftApp, at: [f64; 2], pasteboard: PasteboardColor) -> bool {
    let Some(state) = app.session.active() else { return false };
    let [x, y] = at;
    let outside = x.is_finite() && y.is_finite() && (x < 0.0 || y < 0.0 || x >= f64::from(state.doc.size.width) || y >= f64::from(state.doc.size.height));
    // The plain page has one surround. Artboard loose work and the repeating picture have their own coverage.
    if !outside || state.doc.has_artboards() || app.ui.view.pattern_preview {
        return false;
    }
    let Some((id, key)) = app.dialog_dropper.clone() else { return false };
    let fill = pasteboard.fill().map_or_else(|| StyleCx::with_root(app.ctx(), |style| SurroundLook::of(style.tokens).fill), |color| color.0);
    let Some(picker) = app.framework.dialogs.get_mut_by_id::<ColorPickerDialog>(id) else { return false };
    let color = Srgba::from_rgb_array([fill.r(), fill.g(), fill.b()].map(|value| f32::from(value) / 255.0));
    picker.requests().answer_eyedropper(key, color);
    true
}

/// A press at `at` with the Color Picker's eyedropper armed: the colour of the image answers the request. A point off
/// the image changes nothing but is still the dialog's press.
pub(crate) fn pick_color(app: &mut PhotocraftApp, at: [f64; 2]) -> bool {
    let Some((id, key)) = app.dialog_dropper.clone() else { return false };
    let options = app.ui.tool_options.eyedropper;
    if let Some((gray, rgb)) = crate::canvas::sampling::multichannel_ink_gray(app, at, options.size) {
        use craft::color_ui::ui::PickedColor;
        use craft::theme::ModelValues;

        let Some(picker) = app.framework.dialogs.get_mut_by_id::<ColorPickerDialog>(id) else { return false };
        let alpha = picker.current().map_or(1.0, |picked| picked.color.a);
        let color = Srgba::from_rgb_array(rgb).with_alpha(alpha);
        // The framework's Gray model stores ink percentage, so white is 0% and black is 100%.
        picker.set_color(PickedColor::in_model(color, ModelValues::new("gray", &[(1.0 - gray) * 100.0])));
        return true;
    }
    // The foreground and background pickers sample with the Eyedropper's Sample Size and Sample, as the tool itself
    // (#16746); the other pickers sample every layer, the composite when the native read has nothing.
    let toolbar = matches!(crate::color_picker_ui::target(app, id), Some(PickTarget::Foreground | PickTarget::Background));
    let source = if toolbar { options.source } else { craft::color_ui::ui::SampleSource::All };
    // A Lab document's pixel is taken as its stored L, a and b, without rounding it through 8-bit RGB first (#19720).
    if crate::color_picker_ui::lab_document(app)
        && let Some(lab) = crate::canvas::sampling::native_lab(app, at, options.size, source)
    {
        use craft::color_ui::ui::PickedColor;
        use craft::theme::{ColorModel as _, LabModel, ModelValues};

        let Some(picker) = app.framework.dialogs.get_mut_by_id::<ColorPickerDialog>(id) else { return false };
        let alpha = picker.current().map_or(1.0, |picked| picked.color.a);
        let values = ModelValues::new("lab", &lab);
        picker.set_color(PickedColor::in_model(LabModel.to_srgb(&values.values).with_alpha(alpha), values));
        return true;
    }
    let native = crate::canvas::sampling::native_color(app, at, options.size, source);
    let fallback = |app: &mut PhotocraftApp| {
        if toolbar { crate::canvas::sampling::sample_color(app, at, options.size, source).map(Srgba::from_rgb_array) } else { sampled(app, at) }
    };
    let Some(color) = native.map(|(rgb, _)| Srgba::from_rgb_array(rgb)).or_else(|| fallback(app)) else {
        return true;
    };
    let sampled_profile = if toolbar && native.is_some() { crate::color_picker_ui::document_converter(app) } else { None };
    let Some(picker) = app.framework.dialogs.get_mut_by_id::<ColorPickerDialog>(id) else { return false };
    if let Some((_, inks)) = native {
        if let Some(profile) = sampled_profile
            && app.tool_picker_converters.get(&id).is_none_or(|old| !old.profile().same_bytes(profile.profile()))
        {
            // The dialog exposes its converter as a builder. Keep the opening colour, requests and live state.
            let dialog = std::mem::replace(picker, ColorPickerDialog::foreground(color));
            *picker = dialog.cmyk(&profile);
            app.tool_picker_converters.insert(id, profile);
        }
        picker.set_color(craft::color_ui::ui::PickedColor::cmyk(color, inks.map(|v| v * 100.0)));
    } else {
        picker.requests().answer_eyedropper(key, color);
    }
    true
}

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
#[path = "color_picker_pasteboard_sample_tests.rs"]
mod color_picker_pasteboard_sample_tests;

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
#[path = "color_picker_canvas_right_click_tests.rs"]
mod color_picker_canvas_right_click_tests;

/// A press at `at` with a parameter dialog's eyedropper armed. Replace Color keeps its click order in the dialog
/// (`mods` add or subtract a sample), every other dialog takes the colour under its request key.
pub(crate) fn pick_dropper(app: &mut PhotocraftApp, at: [f64; 2], mods: Mods) -> bool {
    let Some((id, key)) = app.dialog_dropper.clone() else { return false };
    let replace_color = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).and_then(|dialog| dialog.key()) == Some(crate::filter_dialog::REPLACE_COLOR);
    if replace_color {
        return crate::filter_dialog::replace_color_sample(app, id, at, mods);
    }
    let Some(color) = sampled(app, at) else { return true };
    let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id) else { return false };
    dialog.answer_eyedropper(key, color);
    true
}

/// A press at `at` with Fill open: the Foreground colour becomes what the Eyedropper picks there, with its Sample Size
/// and Sample. An Alt press is not taken (the reference application's Alt-click there was not measured), and a point
/// off the image or over transparency changes nothing but is still the dialog's press.
pub(crate) fn pick_fill_foreground(app: &mut PhotocraftApp, at: [f64; 2], mods: Mods) -> bool {
    if mods.alt {
        return false;
    }
    let options = app.ui.tool_options.eyedropper;
    // The Eyedropper's pick, whatever tool is selected: a targeted mask gives its value, as with the tool itself.
    if let Some([r, g, b]) = crate::canvas::sampling::pick_for(app, at, options.size, options.source, true)
        && let Err(e) = app.run("tools.setColors", serde_json::json!({ "foreground": [r, g, b, 1.0] }))
    {
        crate::notices::error(app, e);
    }
    true
}

/// A press at `at` with Photo Filter open: the Foreground colour becomes the previewed colour there, with the
/// Eyedropper's Sample Size and Sample, as the reference application does (#25862). The dialog's own colour is not
/// changed and no history state is added. A press with Alt (not measured) takes nothing, as before.
pub(crate) fn pick_preview_foreground(app: &mut PhotocraftApp, at: [f64; 2], mods: Mods) -> bool {
    if mods.alt || !at.iter().all(|v| v.is_finite()) {
        return false;
    }
    let Some(idx) = app.session.active_index() else { return false };
    let options = app.ui.tool_options.eyedropper;
    let Some(which) = photocraft_engine::sample_cmds::SampleLayers::parse(options.source.id()) else { return false };
    let zoom = f64::from(app.current_zoom());
    // The canvas's previewed document while the dialog previews, else the document as it is.
    let shown = super::adjust_preview::display_doc(app, idx).map(|(doc, _)| doc);
    // No Adjustments leaves the previewed filter out. On the CPU path the filter is baked into the preview's pixels,
    // not held in an adjustment layer the sample could skip, so that sample reads the stored document instead.
    let leaves_out_adjustments = matches!(
        which,
        photocraft_engine::sample_cmds::SampleLayers::AllNoAdjustments | photocraft_engine::sample_cmds::SampleLayers::CurrentAndBelowNoAdjustments
    );
    let cpu = if shown.is_none() && !leaves_out_adjustments { cpu_preview(app) } else { None };
    let Some(st) = app.session.active() else { return false };
    let mut doc = shown.unwrap_or_else(|| st.doc.clone());
    let size = options.size.pixels();
    // A preview the layer path can't show (Blend If, a mask target...) is the filter run on a copy of the document, at
    // a reduced size for a large one. Its pixels are the canvas's: the sample's box is worked out on the document, at
    // the view's zoom, and mapped into the copy per axis (the copy is ceil(W / k) by ceil(H / k)).
    let mut reduced = None;
    let mut at = at;
    if let Some(result) = cpu {
        if result.size != st.doc.size {
            if size == 1 {
                // Point Sample reads the one pixel under the press, in the preview's own pixels.
                at = preview_point(at, st.doc.size, result.size);
            } else if let Some(rect) = photocraft_engine::sample_cmds::sample_rect_at(at[0], at[1], size, Some(zoom), st.doc.bounds()) {
                reduced = Some(preview_rect(rect, st.doc.size, result.size));
            }
        }
        doc = result;
    }
    // Current Layer is the active layer on its own, and the layer path's temporary adjustment sits above it as a
    // sibling: keep that one with the layer, as the canvas shows it.
    let mut which = which;
    if which == photocraft_engine::sample_cmds::SampleLayers::Current
        && let Some(active) = st.active_layer
        && let Some(solo) = current_layer_with_preview(&doc, active)
    {
        // The reduced document is already the layer on its own: the whole of it is sampled.
        doc = std::sync::Arc::new(solo);
        which = photocraft_engine::sample_cmds::SampleLayers::All;
    }
    // Current & Below ends at the active layer, which would leave out the temporary adjustment sitting just above it:
    // end at the adjustment instead (nothing else lies between), so the sample includes the filter, as the canvas shows
    // the layer. No Adjustments keeps leaving it out.
    let mut ends_at = st.active_layer;
    if which == photocraft_engine::sample_cmds::SampleLayers::CurrentAndBelow
        && let Some(active) = st.active_layer
        && preview_sits_above(&doc, active)
    {
        ends_at = Some(super::adjust_preview::PREVIEW_LAYER);
    }
    let picked = match reduced {
        Some(rect) => photocraft_engine::sample_cmds::average_over(&doc, ends_at, which, rect, |_, _| 1.0),
        None => Some(photocraft_engine::sample_cmds::sample_color_at(&doc, ends_at, at[0], at[1], size, Some(zoom), which)),
    };
    let Some([r, g, b, a]) = picked else { return true };
    if a > 0.0
        && let Err(e) = app.run("tools.setColors", serde_json::json!({ "foreground": [r, g, b, 1.0] }))
    {
        crate::notices::error(app, e);
    }
    true
}

/// `at`, a point in pixels of a document of size `from`, in the pixels of a preview of size `to` made from it, each axis
/// by its own ratio.
fn preview_point(at: [f64; 2], from: photocraft_doc::Size, to: photocraft_doc::Size) -> [f64; 2] {
    [at[0] * f64::from(to.width) / f64::from(from.width.max(1)), at[1] * f64::from(to.height) / f64::from(from.height.max(1))]
}

/// `rect`, in pixels of a document of size `from`, in the pixels of a preview of size `to` made from it: each side
/// rounded outward, so the box keeps every pixel it touched, and at least one pixel wide inside the preview.
fn preview_rect(rect: photocraft_geom::Rect, from: photocraft_doc::Size, to: photocraft_doc::Size) -> photocraft_geom::Rect {
    let side = |v: u32| i32::try_from(v).unwrap_or(i32::MAX).max(1);
    let (sx, sy) = (f64::from(to.width) / f64::from(from.width.max(1)), f64::from(to.height) / f64::from(from.height.max(1)));
    let x0 = ((f64::from(rect.x0) * sx).floor() as i32).clamp(0, side(to.width) - 1);
    let y0 = ((f64::from(rect.y0) * sy).floor() as i32).clamp(0, side(to.height) - 1);
    let x1 = ((f64::from(rect.x1) * sx).ceil() as i32).clamp(x0 + 1, side(to.width));
    let y1 = ((f64::from(rect.y1) * sy).ceil() as i32).clamp(y0 + 1, side(to.height));
    photocraft_geom::Rect::new(x0, y0, x1, y1)
}

/// The document the open adjustment dialog's CPU preview shows, when the dialog previews and that preview has
/// finished: what the canvas draws where the layer path can't (`adjust_preview::unsupported`).
fn cpu_preview(app: &PhotocraftApp) -> Option<std::sync::Arc<photocraft_doc::Document>> {
    let open = super::adjust_dialog::open_value(app)?;
    if !super::adjust_dialog::hosted(app, open.id)?.is_previewing() {
        return None;
    }
    let st = app.session.active()?;
    let preview = app.filter_preview.as_ref().filter(|p| p.key.dialog == open.id && p.key.doc == st.doc.id && !p.committing)?;
    preview.result.clone()
}

/// Whether the layer path's temporary adjustment sits directly above `active`, as a sibling in its container.
fn preview_sits_above(doc: &photocraft_doc::Document, active: photocraft_doc::LayerId) -> bool {
    let (Some(path), Some(above)) = (doc.path_of(active), doc.path_of(super::adjust_preview::PREVIEW_LAYER)) else { return false };
    path.len() == above.len() && path[..path.len() - 1] == above[..above.len() - 1] && above.last() == path.last().map(|n| n + 1).as_ref()
}

/// `doc` reduced to the layer `active` and the dialog's temporary adjustment clipped to it (the layer path puts that
/// one above the layer in its container), so that a Current Layer sample sees the previewed layer. `None` when the
/// preview layer isn't a sibling above `active`: an already clipped target holds it inside its own group, which a
/// Current Layer sample keeps, and a document without the layer path's preview has nothing to add.
fn current_layer_with_preview(doc: &photocraft_doc::Document, active: photocraft_doc::LayerId) -> Option<photocraft_doc::Document> {
    let preview = doc.layer(super::adjust_preview::PREVIEW_LAYER)?;
    if !preview_sits_above(doc, active) {
        return None;
    }
    let mut layer = doc.layer(active)?.clone();
    layer.visible = true;
    layer.clipped = false;
    layer.opacity = 1.0;
    layer.fill_opacity = 1.0;
    layer.blend = photocraft_color::BlendMode::Normal;
    let mut preview = preview.clone();
    preview.visible = true;
    let mut solo = doc.clone();
    let id = layer.id;
    solo.layers = vec![layer, preview].into();
    // As a Current Layer sample marks the layer it isolates: it stays inside its artboard.
    solo.mark_from_artboard(doc, [id]);
    Some(solo)
}

/// A press at `at` with Color Range open: samples the image under the dialog's sample tool and `mods`. `false` when
/// the select takes no samples or the point is off the document.
pub(crate) fn pick_color_range(app: &mut PhotocraftApp, at: [f64; 2], mods: Mods) -> bool {
    app.framework.dialogs.get_mut::<HostedColorRange>().is_some_and(|dialog| dialog.sample_canvas(at, mods))
}

/// A drag step with a shadow page selected in Layer Style. `total` is the travel since the press, which the press itself
/// passes as zero; the draft starts its drag from the shown angle and distance on that zero.
// PLAN: the draft takes `start: bool`; the dialog tool (canvas-widgets-w22) calls with a zero `total` on the press, so a zero travel is the start here.
pub(crate) fn drag_shadow(app: &mut PhotocraftApp, _start: [f64; 2], total: [f64; 2]) -> bool {
    let Some(dialog) = app.framework.dialogs.get_mut::<HostedLayerStyle>() else { return false };
    let draft = dialog.draft_mut();
    let Some(kind) = draft.selected_kind().filter(|_| draft.drags_shadow()) else { return false };
    let defaults = EffectSpec::photoshop(kind).defaults;
    draft.drag_shadow(&defaults, total == [0.0, 0.0], total);
    true
}

/// The options bar's hint while a drag on the image edits the selected Layer Style page (#14985). Only the Satin page has
/// one for now; other pages keep the bar they have.
pub(crate) fn drag_hint(app: &PhotocraftApp) -> Option<&'static str> {
    let top = app.framework.dialogs.stack().top()?;
    let draft = app.framework.dialogs.get_by_id::<HostedLayerStyle>(top)?.draft();
    draft.drags_satin().then(|| tl!("Click and drag to adjust the satin effect."))
}

/// A drag step with a Satin page selected in Layer Style (#14985). `start` is true on the press, `total` the pointer's
/// travel since it in document pixels; the draft sets the Angle and Distance (the maths lives in craft-libs). `false`
/// when no Satin page is selected; `true` when the page took the step, even if nothing changed.
pub(crate) fn drag_satin(app: &mut PhotocraftApp, start: bool, total: [f64; 2]) -> bool {
    let Some(dialog) = app.framework.dialogs.get_mut::<HostedLayerStyle>() else { return false };
    let draft = dialog.draft_mut();
    if !draft.drags_satin() {
        return false;
    }
    draft.drag_satin(&EffectSpec::photoshop(EffectKind::Satin).defaults, start, total);
    true
}

/// A drag step with a Gradient Overlay page selected in Layer Style: the offset moves by the travel over the layer's size.
/// Nothing for an empty or removed layer.
pub(crate) fn drag_gradient(app: &mut PhotocraftApp, _start: [f64; 2], total: [f64; 2]) -> bool {
    let Some(layer) = super::layer_style::open_layer(app) else { return false };
    let Some(size) = super::layer_style::gradient_layer_bounds(&app.session, layer) else { return false };
    let Some(dialog) = app.framework.dialogs.get_mut::<HostedLayerStyle>() else { return false };
    let draft = dialog.draft_mut();
    if !draft.drags_gradient() {
        return false;
    }
    draft.drag_gradient(total == [0.0, 0.0], total, size);
    true
}

/// A drag step with a Pattern Overlay page selected in Layer Style (#14966). `start` is true on the press, `total` the
/// pointer's travel since it in document pixels; the draft adds the travel to the phase, linked with the layer or not
/// (the maths lives in craft-libs). `false` when no Pattern Overlay page is selected; `true` when the page took the step,
/// even if nothing changed.
pub(crate) fn drag_pattern(app: &mut PhotocraftApp, start: bool, total: [f64; 2]) -> bool {
    let Some(dialog) = app.framework.dialogs.get_mut::<HostedLayerStyle>() else { return false };
    let draft = dialog.draft_mut();
    if !draft.drags_pattern() {
        return false;
    }
    draft.drag_pattern(start, total);
    true
}

/// A press at `at` with a filter preview's locator armed: the preview's view centres on the point.
pub(crate) fn locate(app: &mut PhotocraftApp, at: [f64; 2]) -> bool {
    super::filter_preview_ui::centre_on(app, at);
    true
}

/// The end of a gesture of `pick`: a Layer Style drag ends. The other picks have nothing to end.
pub(crate) fn release(app: &mut PhotocraftApp, pick: DialogPick) {
    if matches!(pick, DialogPick::ShadowDrag | DialogPick::SatinDrag | DialogPick::GradientDrag | DialogPick::PatternOverlayDrag)
        && let Some(dialog) = app.framework.dialogs.get_mut::<HostedLayerStyle>()
    {
        dialog.draft_mut().end_drag();
    }
}

/// The modifiers the pass holds that change what a Color Range press does.
fn held(app: &PhotocraftApp) -> Mods {
    let held = app.ctx().input(|i| i.modifiers);
    Mods { shift: held.shift, alt: held.alt, ..Mods::default() }
}

/// The cursor over the image while `pick` is armed: the pipette for the samplers (Color Range's with the badge of the
/// tool the held modifiers select), the move cursor for the drags, the locator mark for the locator.
pub(crate) fn cursor(app: &PhotocraftApp, pick: DialogPick) -> Cursor {
    let pipette = |badge| Cursor::Painted(PaintedCursor::tool(IconId::new("eyedropper"), PIPETTE_HOTSPOT, badge));
    match pick {
        DialogPick::TonePicker(_)
        | DialogPick::WhiteBalance
        | DialogPick::Color
        | DialogPick::ParamDropper
        | DialogPick::FillForeground
        | DialogPick::PreviewForeground => pipette(None),
        DialogPick::ColorRange => {
            let badge = app.framework.dialogs.get::<HostedColorRange>().and_then(|dialog| dialog.tool().with_mods(held(app)).badge());
            pipette(badge)
        }
        DialogPick::CurvesPoint => pipette(None),
        DialogPick::ShadowDrag | DialogPick::SatinDrag | DialogPick::GradientDrag | DialogPick::PatternOverlayDrag | DialogPick::PatternPhase => {
            Cursor::System(CursorIcon::Move)
        }
        DialogPick::Locator => Cursor::Painted(PaintedCursor::Locator),
        // `match_font_ui::cursor` gives the box's own pointer where the pointer is known.
        DialogPick::MatchFontBox => Cursor::System(CursorIcon::Default),
    }
}

#[cfg(test)]
#[path = "color_picker_multichannel_sample_tests.rs"]
mod color_picker_multichannel_sample_tests;

#[cfg(test)]
#[path = "photo_filter_eyedropper_tests.rs"]
mod photo_filter_eyedropper_tests;
