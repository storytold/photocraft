//! Photoshop's alerts when a painting tool can't paint (#11898): a press on a hidden target
//! layer, on a layer with Lock All, or with a group active (its pixels, not its mask) opens a
//! modal alert with OK instead of a status-bar message, and paints nothing. Only the tools whose
//! wording was measured have a name here ([`tool_name`]); the others keep today's status bar. The
//! Classic gradient has the same three alerts (#12017); the live Gradient keeps today's. The Remove
//! tool has one alert, without the tool's name: Lock All on a pixel layer (#12552).

use photocraft_engine::presets::PresetsExt;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

/// The alerts; `{tool}` is [`tool_name`].
pub const HIDDEN: &str = "Could not use the {tool} because the target layer is hidden.";
pub const LOCKED: &str = "Could not use the {tool} because the layer is locked.";
pub const GROUP: &str = "Could not use the {tool} because the pixels in a group cannot be edited without merging the group.";
/// The Eraser's alert on a group's mask or a smart filter mask inside a group with Lock All (#28516).
pub const GROUP_LOCKED: &str = "Could not use the {tool} because its group is locked.";
/// The Clone Stamp's group alert, measured with Sample: Current Layer (#12608): the group is its source.
pub const CLONE_STAMP_GROUP: &str = "Could not use the {tool} because the source is a group.";
/// The Remove tool's message on a group with Sample All Layers off (#13090): it doesn't name the tool.
pub const REMOVE_GROUP: &str = "The target layer is unsupported. Create a new layer, select Sample all layers, and try again.";
/// The Brush's alert when an adjustment layer's own content, not its mask, is targeted (#17640).
pub const CONTENT: &str = "Could not use the {tool} because the content of the layer is not directly editable.";
/// The Color Replacement tool's group alert (#11924): its own wording, not the Brush's [`GROUP`].
pub const TARGET_GROUP: &str = "Could not use the {tool} because the target is a group.";
/// The Remove tool's one measured alert, Lock All (#12552): it doesn't name the tool.
pub const REMOVE_LOCKED: &str = "Can't use the tool because the layer is locked.";
/// The Brush's (#31937), the Eraser's (#28517), the Background Eraser's (#33251), the Clone Stamp's (#33264), the History
/// Brush's (#33975), the Healing Brush's (#33978), the Color Replacement tool's (#33324) and the Burn tool's (#33250)
/// alert when more than one layer is selected.
pub const SEVERAL_LAYERS: &str = "Could not use the {tool} because more than one layer is selected.";

/// The colour-mode alerts (#12686); `{tool}` is [`mode_tool_name`]. The engine refuses the
/// command with the same words.
pub const INDEXED: &str = "Could not use the {tool} because it does not work with Indexed Color images (convert image to RGB Color mode to edit).";
pub const BITMAP: &str = "Could not use the {tool} because it does not work with Bitmap images (convert image to Grayscale mode to edit).";

/// The kind of canvas press being checked for refusal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PressContext {
    Stroke,
    MixerAltLoad,
}

/// The tool's name in the colour-mode alerts, for the tools whose wording was measured: the Dodge,
/// Burn, Sponge, Blur, Sharpen and Smudge tools. Kept apart from [`tool_name`]: the layer alerts
/// aren't wired for all of them yet (#12685).
fn mode_tool_name(tool: Tool) -> Option<&'static str> {
    match tool {
        Tool::Dodge => Some(tl!("dodge tool")),
        Tool::Burn => Some(tl!("burn tool")),
        Tool::Sponge => Some(tl!("sponge tool")),
        Tool::Blur => Some(tl!("blur tool")),
        Tool::Sharpen => Some(tl!("sharpen tool")),
        Tool::Smudge => Some(tl!("smudge tool")),
        _ => None,
    }
}

/// The tool's name in the alerts, for the tools whose wording was measured: the Brush, the Pencil (#32950), the
/// Blur tool (#12653), the Pattern Stamp (#12886), the Sharpen tool (#12952), the Sponge (#13030), the Smudge tool (#12965), the Burn tool (#12672), the Healing Brush (#12111), the Red Eye tool (#12574), the Art History Brush
/// (#12638), the Clone Stamp (#12608), the Paint Bucket (#12537), the Color Replacement tool (#11924) and the Classic gradient (the live Gradient makes a fill layer and isn't measured, #12017).
pub fn tool_name(app: &PhotocraftApp, tool: Tool) -> Option<&'static str> {
    match tool {
        Tool::Brush => Some(tl!("brush tool")),
        Tool::Pencil => Some(tl!("pencil")),
        // Measured on a pixel layer: its pixels while it is hidden or has Lock All (#28506), its mask with
        // Lock All (#17708) or, for Erase to History, while the layer is hidden (#28522). Other Eraser targets keep
        // their existing refusal path.
        Tool::Eraser if eraser_hidden_layer(app) || layer_refusal(app, tool) == Some(LOCKED) => Some(tl!("eraser")),
        Tool::Blur => Some(tl!("blur tool")),
        // The Magic Eraser's click (#12020).
        Tool::MagicEraser => Some(tl!("magic eraser")),
        Tool::PatternStamp => Some(tl!("pattern stamp")),
        Tool::Sharpen => Some(tl!("sharpen tool")),
        Tool::Sponge => Some(tl!("sponge tool")),
        // The Dodge tool (#12685).
        Tool::Dodge => Some(tl!("dodge tool")),
        Tool::Smudge => Some(tl!("smudge tool")),
        // The Spot Healing Brush (#12581).
        Tool::SpotHealing => Some(tl!("spot healing brush")),
        Tool::Burn => Some(tl!("burn tool")),
        Tool::Healing => Some(tl!("healing brush")),
        Tool::RedEye => Some(tl!("red eye removal tool")),
        Tool::ArtHistoryBrush => Some(tl!("art history brush")),
        Tool::CloneStamp => Some(tl!("clone stamp tool")),
        // The Paint Bucket's click (#12537).
        Tool::PaintBucket => Some(tl!("paint bucket")),
        Tool::ColorReplacement => Some(tl!("Color Replacement tool")),
        Tool::MixerBrush => Some(tl!("Mixer Brush tool")),
        Tool::Gradient if app.ui.tool_options.gradient_classic => Some(tl!("gradient tool")),
        _ => None,
    }
}

/// The alert a press with `tool` gets, if any. `hidden` is the press-time hidden-target refusal
/// (`canvas::tool_input`), which this only words; the lock and the group are checked here. Lock
/// transparent pixels is no refusal, and a group's targeted mask paints. A tool with a
/// [`mode_tool_name`] gets its colour-mode alert first, in an Indexed Color or Bitmap document. The
/// Pattern Stamp's layer alerts take priority over its colour-mode alert (#12886); that wording
/// depends on its pattern too (#12887).
pub fn alert(app: &PhotocraftApp, tool: Tool, hidden: bool) -> Option<String> {
    alert_for_press(app, tool, hidden, PressContext::Stroke)
}

/// The alert of a tool that cannot work on the edit target, whatever layer is behind it.
fn target_alert(app: &PhotocraftApp, tool: Tool, hidden: bool) -> Option<String> {
    // The Color Replacement tool's target alerts come before the hidden and locked ones (#17782).
    if tool == Tool::ColorReplacement
        && let Some(why) = photocraft_engine::hidden_target::color_replacement_target(&app.session, &json!({"target": crate::canvas::paint_target(app)}))
    {
        return Some(tl!(why).to_owned());
    }
    // The Magic Eraser has nothing to erase in Quick Mask (#31477) or on an alpha channel (#34062), whatever layer is
    // behind it, nor on a layer mask. A hidden layer's mask was not measured and keeps the hidden alert, as in the engine.
    if tool == Tool::MagicEraser
        && let Some(why) = photocraft_engine::eraser_cmds::magic_eraser_press_refusal(&app.session, &json!({"target": crate::canvas::paint_target(app)}))
        && !(hidden && why == photocraft_engine::eraser_cmds::MAGIC_ERASER_MASK_ERROR)
    {
        return Some(crate::eraser_ui::alert_text(why).to_owned());
    }
    None
}

pub(crate) fn alert_for_press(app: &PhotocraftApp, tool: Tool, hidden: bool, context: PressContext) -> Option<String> {
    if tool == Tool::HistoryBrush {
        // Which alert wins when a selected layer is also hidden, locked or a group, or when the source does not fit, was not
        // measured (#33975): those keep their alerts and the status bar's hidden refusal, and only an otherwise valid press
        // gets the several-layers one.
        return press_alert(app, tool, hidden, context).or_else(|| if hidden { None } else { several_layers_alert(app, tool) });
    }
    press_alert(app, tool, hidden, context)
}

fn press_alert(app: &PhotocraftApp, tool: Tool, hidden: bool, context: PressContext) -> Option<String> {
    // The Pattern Stamp's colour-mode alert depends on its pattern too (#12887), but a layer refusal
    // is the more specific reason the press cannot paint.
    if tool == Tool::PatternStamp {
        // The hidden-layer modal was measured on a layer's pixels only: a hidden mask keeps the
        // status bar, without replacing it with the Indexed Color message.
        if hidden && !pixels_target(&crate::canvas::paint_target(app)) {
            return None;
        }
        let template = if hidden { Some(HIDDEN) } else { layer_refusal(app, tool) };
        if let Some(template) = template {
            return Some(crate::i18n::fmt(tl!(template), &[("tool", tl!("pattern stamp"))]));
        }
        use photocraft_engine::retouch_cmds::{PATTERN_STAMP_INDEXED_REFUSAL, pattern_stamp_press_refusal};
        let p = crate::retouch_ui::pattern_stamp_params(app, &[]);
        if pattern_stamp_press_refusal(&app.session, &p).is_some() {
            return Some(tl!(PATTERN_STAMP_INDEXED_REFUSAL).to_owned());
        }
    }
    // The Background Eraser's own measured alerts (#11912). Indexed Color has none: the press is refused quietly
    // (`eraser_ui::background_eraser_blocked`).
    if tool == Tool::BackgroundEraser {
        use photocraft_engine::eraser_cmds::{BACKGROUND_ERASER_32BIT_ERROR, BACKGROUND_ERASER_BITMAP_ERROR, background_eraser_refusal};
        // Any other document is judged by its target below (hidden, group, content, channels).
        match app.session.active().and_then(|st| background_eraser_refusal(&st.doc)) {
            Some(BACKGROUND_ERASER_32BIT_ERROR) => {
                return Some(
                    tl!("Could not use the background eraser because it does not work with 32 bit per channel images (convert image to 8 or 16 bit per channel to edit).")
                        .to_owned(),
                );
            }
            Some(BACKGROUND_ERASER_BITMAP_ERROR) => {
                return Some(
                    tl!("Could not use the background eraser because it does not work with Bitmap images (convert image to Grayscale mode to edit).")
                        .to_owned(),
                );
            }
            _ => {}
        }
    }
    if let Some(name) = mode_tool_name(tool)
        && let Some(template) = match app.session.active()?.doc.mode {
            photocraft_doc::ColorMode::Indexed => Some(INDEXED),
            photocraft_doc::ColorMode::Bitmap => Some(BITMAP),
            _ => None,
        }
    {
        return Some(crate::i18n::fmt(tl!(template), &[("tool", name)]));
    }
    // Classic gradient on pixels in an Indexed Color document (#17536): alert on press, nothing drawn. A mask or
    // channel target, and a selected Gradient Fill the tool edits live whatever was stored (#18703), keep today's
    // behaviour.
    if tool == Tool::Gradient
        && app.ui.tool_options.gradient_classic
        && !crate::gradient_ui::live_mode(app)
        && pixels_target(&crate::canvas::paint_target(app))
        && app.session.active().is_some_and(|st| st.doc.mode == photocraft_doc::ColorMode::Indexed)
    {
        return Some(crate::i18n::fmt(tl!(INDEXED), &[("tool", tl!("gradient tool"))]));
    }
    // Classic gradient on pixels in a Bitmap document (#17540): alert before starting a drag, nothing drawn. A mask or
    // channel target is not measured and keeps today's behaviour.
    if tool == Tool::Gradient
        && app.ui.tool_options.gradient_classic
        && !crate::tools::gradient_ui::live_mode(app)
        && pixels_target(&crate::canvas::paint_target(app))
        && app.session.active().is_some_and(|st| st.doc.mode == photocraft_doc::ColorMode::Bitmap)
    {
        return Some(crate::i18n::fmt(tl!(BITMAP), &[("tool", tl!("gradient tool"))]));
    }
    if tool == Tool::Remove {
        return remove_alert(app, hidden);
    }
    if let Some(message) = early_layer_alert(app, tool, hidden) {
        return Some(message);
    }
    if tool == Tool::Brush && photocraft_engine::hidden_target::hidden_alpha_target(&app.session) {
        return Some(tl!("Could not use the brush tool because the target channel is hidden.").to_owned());
    }
    // Checked before `tool_name`, which names the Eraser for a pixel layer's alerts only.
    if tool == Tool::Eraser
        && let Some(message) = eraser_channel_or_mask_alert(app)
    {
        return Some(message);
    }
    // A Spot Healing press on a hidden empty pixel layer, Sample All Layers off, is refused quietly (#12581).
    if hidden && spot_healing_quiet(app, tool) {
        return None;
    }
    if let Some(message) = target_alert(app, tool, hidden) {
        return Some(message);
    }
    // Visible and hidden Levels content get the same Eraser refusal before the hidden-layer fallback (#17710).
    // Restrict it to Levels with a mask: other adjustments and missing masks were not measured.
    // Checked before `tool_name`, which names the Eraser for a pixel layer's alerts only.
    if tool == Tool::Eraser
        && adjustment_content_targeted(app)
        && app.session.active().and_then(|st| st.doc.layer(st.active_layer?)).is_some_and(|layer| {
            layer.mask.is_some() && matches!(layer.content, photocraft_doc::LayerContent::Adjustment(photocraft_doc::Adjustment::Levels { .. }))
        })
    {
        return Some(tl!("The Eraser cannot edit this adjustment layer's content directly.").to_owned());
    }
    if tool == Tool::BackgroundEraser {
        use photocraft_engine::hidden_target::{BACKGROUND_ERASER_HIDDEN, refusal};

        let params = app.with_mask_target("paint.backgroundEraser", json!({}));
        return match refusal(&app.session, "paint.backgroundEraser", &params) {
            Some(BACKGROUND_ERASER_HIDDEN) => Some(tl!(BACKGROUND_ERASER_HIDDEN).to_owned()),
            Some(_) => None,
            None => photocraft_engine::eraser_cmds::background_eraser_target_refusal(&app.session, &params).map(|why| tl!(why).to_owned()),
        };
    }
    // The History Brush's measured alerts, on a layer's pixels (#12850) and, for the hidden and locked
    // ones, on a pixel layer's mask (#28462): other masks, a channel target, and Indexed or Bitmap
    // documents (not measured) keep today's messages.
    let history_brush_measured_mode =
        !matches!(app.session.active().map(|st| st.doc.mode), Some(photocraft_doc::ColorMode::Indexed | photocraft_doc::ColorMode::Bitmap));
    let history_target = crate::canvas::paint_target(app);
    if tool == Tool::HistoryBrush
        && history_brush_measured_mode
        && (pixels_target(&history_target) || (mask_target(&history_target) && history_brush_mask_measured(app)))
    {
        use photocraft_engine::hidden_target::HISTORY_BRUSH_HIDDEN;
        use photocraft_engine::retouch_cmds::{HISTORY_BRUSH_GROUP, HISTORY_BRUSH_LOCKED, history_brush_refusal};
        if hidden {
            return Some(tl!(HISTORY_BRUSH_HIDDEN).to_owned());
        }
        // The command's order (`paint.historyBrush`): a group is refused by its precondition, then the
        // source is resolved, then the layer's locks. The press refuses in the same order, except that
        // a layer that must be rasterized first keeps the prompt: its source lookup would only report
        // the missing pixels. A mask has only the lock here; its source refusals open on release (#17806).
        if layer_refusal(app, tool) == Some(GROUP) {
            return Some(tl!(HISTORY_BRUSH_GROUP).to_owned());
        }
        if crate::dialogs::rasterize_prompt::needed(app).is_none() {
            let mut p = crate::retouch_ui::history_brush_params(app);
            p["target"] = history_target;
            if let Some(why) = history_brush_refusal(&app.session, &p) {
                return Some(tl!(&why).to_owned());
            }
        }
        if layer_refusal(app, tool) == Some(LOCKED) {
            return Some(tl!(HISTORY_BRUSH_LOCKED).to_owned());
        }
    }
    let name = tool_name(app, tool)?;
    // The Blur tool's (#12653), the Color Replacement tool's (#11924) and the Dodge tool's (#12685) hidden alerts were
    // measured on a layer's pixels only. The Art History Brush (#12638) also alerts for a hidden layer's mask (#18337);
    // alpha / Quick Mask stay on the status bar.
    let target = crate::canvas::paint_target(app);
    if hidden && matches!(tool, Tool::Blur | Tool::ColorReplacement | Tool::Dodge) && !pixels_target(&target) {
        return None;
    }
    if hidden && tool == Tool::ArtHistoryBrush && !pixels_target(&target) && !(mask_target(&target) && art_history_mask_measured(app)) {
        return None;
    }
    // In the cases measured for #18505 the Art History Brush's 16-bit alert outranks the hidden, Lock All and group
    // alerts on a layer's pixels, as `paint.artHistoryBrush` does; other cases keep their alerts.
    if tool == Tool::ArtHistoryBrush && pixels_target(&crate::canvas::paint_target(app)) && art_history_16_bit_first(app) {
        return Some(tl!(photocraft_engine::hidden_target::ART_HISTORY_BITS16).to_owned());
    }
    // With one layer selected, a group the Healing Brush does not sample (`named_group_alert`) is the no-source alert's
    // case (#12109): it keeps today's messages (the status bar for a hidden one, `refuse_group`'s alert for a shown one).
    if tool == Tool::Healing && app.session.active().and_then(|st| st.doc.layer(st.active_layer?)).is_some_and(photocraft_doc::Layer::is_group) {
        return None;
    }
    // The Clone Stamp's group alert was measured with Sample: Current Layer and a shown group only (#12608): a hidden
    // group, or Current & Below / All Layers, keep today's messages (the status bar, `refuse_group`'s alert).
    if tool == Tool::CloneStamp && app.session.active().and_then(|st| st.doc.layer(st.active_layer?)).is_some_and(photocraft_doc::Layer::is_group) {
        if hidden || app.ui.tool_options.clone_sample != "current" {
            return None;
        }
        return (layer_refusal(app, tool)? == GROUP).then(|| crate::i18n::fmt(tl!(CLONE_STAMP_GROUP), &[("tool", name)]));
    }
    // An adjustment layer's content targeted (its thumbnail, or ⌘2 / `channel.target composite`):
    // the Brush (#17640), the Pencil (#17563) and the Mixer Brush (#17750) alert instead of painting the mask that
    // `paint_target` falls back to. Measured for those three only, apart from the Eraser's own Levels refusal above (#17710);
    // the other tools keep painting the mask.
    let measured = match tool {
        Tool::Brush | Tool::Pencil => true,
        Tool::MixerBrush => app.session.active().is_some_and(crate::app::mixer_refuses_adjustment_content),
        _ => false,
    };
    let mixer_alt_load = tool == Tool::MixerBrush && context == PressContext::MixerAltLoad;
    // With Create new layer when brushing on, the Brush paints a new layer above it instead (#31693).
    let new_layer = crate::dialogs::rasterize_prompt::press_paints_new_layer(app, tool);
    if !hidden && measured && adjustment_content_targeted(app) && !mixer_alt_load && !new_layer {
        return Some(crate::i18n::fmt(tl!(CONTENT), &[("tool", name)]));
    }
    if tool == Tool::ColorReplacement
        && !hidden
        && let Some(message) = color_replacement_alert(app, name, &target)
    {
        return Some(message);
    }
    let template = if hidden {
        HIDDEN
    } else if tool == Tool::RedEye {
        layer_refusal(app, tool).or_else(|| red_eye_target_refusal(app))?
    } else {
        layer_refusal(app, tool)?
    };
    // The Color Replacement tool says a group differently (#11924).
    let template = if tool == Tool::ColorReplacement && template == GROUP { TARGET_GROUP } else { template };
    Some(crate::i18n::fmt(tl!(template), &[("tool", name)]))
}

/// The several-layers alert and the named group alerts, which come before the other layer alerts. The History Brush's
/// several-layers alert is added by `alert_for_press`, after its own alerts.
fn early_layer_alert(app: &PhotocraftApp, tool: Tool, hidden: bool) -> Option<String> {
    let several = if tool == Tool::HistoryBrush { None } else { several_layers_alert(app, tool) };
    several.or_else(|| named_group_alert(app, tool, hidden))
}

/// The Color Replacement tool's colour-mode and 32-bit alert (#27160), the command's own words, then the one for several
/// selected layers (#33324). Which alert wins on a hidden, locked or group layer wasn't measured: those keep theirs, and an
/// active type, shape, fill or Smart Object layer keeps the rasterize question.
fn color_replacement_alert(app: &PhotocraftApp, name: &str, target: &serde_json::Value) -> Option<String> {
    if layer_refusal(app, Tool::ColorReplacement).is_some() {
        return None;
    }
    let st = app.session.active()?;
    if let Some(why) = photocraft_engine::brush_cmds::color_replacement_mode_refusal(&st.doc) {
        return Some(tl!(why).to_owned());
    }
    let paints = *target == json!("pixels") && crate::dialogs::rasterize_prompt::needed(app).is_none();
    (paints && several_paintable_layers(st)).then(|| crate::i18n::fmt(tl!(SEVERAL_LAYERS), &[("tool", name)]))
}

/// Whether more than one layer is selected, none of them hidden, locked, a group, an adjustment or a filter layer: with one of those
/// among them the reference wasn't measured (#33324), and a press does what it does on the active layer alone.
fn several_paintable_layers(st: &photocraft_engine::DocState) -> bool {
    let paintable = |layer: &photocraft_doc::Layer| {
        !layer.is_group()
            && !matches!(layer.content, photocraft_doc::LayerContent::Adjustment(_) | photocraft_doc::LayerContent::Filter(_))
            && !locked(st.doc.effective_locks(layer.id), Tool::ColorReplacement)
            && st.doc.path_of(layer.id).is_some_and(|path| st.doc.shown_at(&path))
    };
    let selected = st.selected_layers();
    selected.len() > 1 && selected.iter().all(|&id| st.doc.layer(id).is_some_and(paintable))
}

/// The Remove tool's alerts: a shown group with Sample All Layers off (#13090), an Indexed Color image
/// (#32973), and Lock All on a pixel layer (#12552).
/// A hidden target, a type, shape, Smart Object or fill layer were not measured and keep today's behaviour.
fn remove_alert(app: &PhotocraftApp, hidden: bool) -> Option<String> {
    if hidden {
        return None;
    }
    if group_pixels_targeted(app) {
        return (!app.ui.tool_options.sample_all.remove).then(|| tl!(REMOVE_GROUP).to_owned());
    }
    let st = app.session.active()?;
    if st.doc.mode == photocraft_doc::ColorMode::Indexed && pixels_target(&crate::canvas::paint_target(app)) {
        return Some(crate::i18n::fmt(tl!(INDEXED), &[("tool", tl!("remove tool"))]));
    }
    let pixel_layer = st.active_layer.and_then(|id| st.doc.layer(id)).is_some_and(|l| matches!(l.content, photocraft_doc::LayerContent::Raster(_)));
    (pixel_layer && layer_refusal(app, Tool::Remove) == Some(LOCKED)).then(|| tl!(REMOVE_LOCKED).to_string())
}

/// The Eraser's and the Healing Brush's alerts over a shown group's pixels (#13090). The Eraser has a name in
/// [`tool_name`] only for a pixel layer (#28506).
fn named_group_alert(app: &PhotocraftApp, tool: Tool, hidden: bool) -> Option<String> {
    if hidden || !group_pixels_targeted(app) {
        return None;
    }
    let options = &app.ui.tool_options;
    let (template, name) = match tool {
        Tool::Eraser => (GROUP, tl!("eraser")),
        // Measured with a sampled source and Sample: Current Layer. Pattern mode reads no source, and the source is the
        // active Clone Source slot's, the one the stroke reads.
        Tool::Healing if options.healing_source == "sampled" && options.clone_sample == "current" && app.session.presets().clone.active().source.is_some() => {
            (CLONE_STAMP_GROUP, tl!("healing brush"))
        }
        _ => return None,
    };
    Some(crate::i18n::fmt(tl!(template), &[("tool", name)]))
}

/// Whether an Art History Brush press meets a case where the 16-bit alert replaces the layer's own (#18505).
fn art_history_16_bit_first(app: &PhotocraftApp) -> bool {
    let Some(st) = app.session.active() else { return false };
    st.active_layer.is_some_and(|id| photocraft_engine::hidden_target::art_history_bits16_first(&st.doc, id))
}

/// Whether `target`, a `canvas::paint_target` value, is a layer's pixels as the engine reads it
/// (`channel_cmds::target_of`): not a layer or filter mask, the Quick Mask or an alpha channel. A
/// set of colour channels edits the layer's pixels.
pub(crate) fn pixels_target(target: &serde_json::Value) -> bool {
    use serde_json::Value;
    match target {
        Value::String(s) => !matches!(s.as_str(), "mask" | "filterMask" | "quickMask"),
        Value::Object(o) => o.get("channel").and_then(Value::as_u64).is_none(),
        _ => true,
    }
}

/// Whether the active layer is a group or artboard and its pixels, not its mask, an alpha channel or Quick Mask, are
/// the target.
pub(crate) fn group_pixels_targeted(app: &PhotocraftApp) -> bool {
    pixels_target(&crate::canvas::paint_target(app))
        && app.session.active().and_then(|st| st.doc.layer(st.active_layer?)).is_some_and(photocraft_doc::Layer::is_group)
}

/// Whether the active layer's raster mask takes the Art History Brush's measured alerts (#18337): an enabled mask on a
/// layer that is not a group.
fn art_history_mask_measured(app: &PhotocraftApp) -> bool {
    let Some(st) = app.session.active() else { return false };
    st.active_layer.and_then(|id| st.doc.layer(id)).is_some_and(photocraft_engine::hidden_target::art_history_mask_measured)
}

/// Whether the active layer's raster mask takes the History Brush's measured alerts (#28462): an enabled mask on a pixel
/// layer.
fn history_brush_mask_measured(app: &PhotocraftApp) -> bool {
    let Some(st) = app.session.active() else { return false };
    st.active_layer.and_then(|id| st.doc.layer(id)).is_some_and(photocraft_engine::hidden_target::history_brush_mask_measured)
}

/// Whether `target` is the active layer's mask thumbnail (`"mask"`), not a filter mask or channel.
pub(crate) fn mask_target(target: &serde_json::Value) -> bool {
    target.as_str() == Some("mask")
}

/// The Brush's (#31937), the Eraser's (#28517), the Background Eraser's (#33251), the Clone Stamp's (#33264), the History
/// Brush's (#33975), the Healing Brush's (#33978) and the Burn tool's (#33250) alert when more than one layer is selected:
/// there is no single layer to paint, so it comes before the alerts about the active layer, a group's included. The History
/// Brush's comes after its hidden, group, source and lock alerts (`alert_for_press`). An alpha channel, the Quick Mask or a
/// filter mask as the target keeps each tool's own behaviour. For Burn only two pixel layers were measured; the rest follows
/// the Eraser.
fn several_layers_alert(app: &PhotocraftApp, tool: Tool) -> Option<String> {
    let name = match tool {
        // #33526: measured with two pixel layers only; the order and the mask target follow the Brush.
        Tool::Dodge => tl!("dodge tool"),
        Tool::Brush => tl!("brush tool"),
        // #33407: measured with two pixel layers; the order and the layer mask follow the Brush.
        Tool::Blur => tl!("blur tool"),
        Tool::Eraser => tl!("eraser"),
        Tool::BackgroundEraser => tl!("background eraser"),
        Tool::CloneStamp => tl!("clone stamp tool"),
        Tool::Burn => tl!("burn tool"),
        Tool::HistoryBrush => tl!("history brush"),
        Tool::Healing => tl!("healing brush"),
        _ => return None,
    };
    let target = crate::canvas::paint_target(app);
    let layer_targeted = pixels_target(&target) || mask_target(&target);
    let several = app.session.active().is_some_and(|st| st.selected_layers().len() > 1);
    (layer_targeted && several).then(|| crate::i18n::fmt(tl!(SEVERAL_LAYERS), &[("tool", name)]))
}

/// Whether the active layer is an adjustment layer whose content, not its mask, is the target:
/// nothing names the mask (the Layers panel's mask thumbnail, ⌘\, mask view), and no alpha
/// channel, Quick Mask or filter mask takes the paint instead.
pub(crate) fn adjustment_content_targeted(app: &PhotocraftApp) -> bool {
    use photocraft_engine::channel_cmds::ChannelTarget;
    let Some(st) = app.session.active() else { return false };
    if !crate::adjustment_layer_active(st) || app.ui.mask_target || app.vector_mask_targeted() || st.channel_view.target == ChannelTarget::LayerMask {
        return false;
    }
    if photocraft_engine::mask_view_cmds::current(st).is_some() {
        return false;
    }
    matches!(crate::canvas::paint_target(app).as_str(), Some("mask" | "pixels"))
}

/// The Red Eye tool's two refusals past the layer's own (#12574): the target is a layer mask or an
/// adjustment layer, or several layers are selected.
fn red_eye_target_refusal(app: &PhotocraftApp) -> Option<&'static str> {
    use photocraft_engine::redeye_cmds::{MANY_LAYERS_REFUSAL, NOT_PIXEL_REFUSAL};
    let st = app.session.active()?;
    let adjustment = st.active_layer.and_then(|id| st.doc.layer(id)).is_some_and(|l| matches!(l.content, photocraft_doc::LayerContent::Adjustment(_)));
    if adjustment || crate::canvas::paint_target(app) == json!("mask") {
        Some(NOT_PIXEL_REFUSAL)
    } else if st.selected_layers().len() > 1 {
        Some(MANY_LAYERS_REFUSAL)
    } else {
        None
    }
}

/// Whether the Eraser targets a pixel layer whose own eye is off: its pixels (#28506), or its mask with Erase to History
/// on (#28522). A layer hidden only by a group around it, and a plain erase on the mask, were not measured and keep the
/// status bar.
fn eraser_hidden_layer(app: &PhotocraftApp) -> bool {
    let target = crate::canvas::paint_target(app);
    (pixels_target(&target) || (app.ui.tool_options.erase_to_history && mask_target(&target)))
        && app
            .session
            .active()
            .and_then(|st| st.doc.layer(st.active_layer?))
            .is_some_and(|l| !l.visible && matches!(l.content, photocraft_doc::LayerContent::Raster(_)))
}

/// The Eraser's alerts on a hidden alpha channel, a group's mask and a smart filter mask.
fn eraser_channel_or_mask_alert(app: &PhotocraftApp) -> Option<String> {
    if photocraft_engine::hidden_target::hidden_alpha_target(&app.session) {
        return Some(tl!(photocraft_engine::hidden_target::ERASER_ALPHA_HIDDEN).to_owned());
    }
    eraser_group_or_filter_mask_refusal(app).map(|template| crate::i18n::fmt(tl!(template), &[("tool", tl!("eraser"))]))
}

/// The Eraser's refusal on a group's mask or a smart filter mask (#28516): the layer's own eye, its own Lock All, or
/// Lock All on a group around it. Not measured, so these keep the status bar: an artboard's mask, a layer both hidden
/// and locked, and a locked layer in a hidden group.
fn eraser_group_or_filter_mask_refusal(app: &PhotocraftApp) -> Option<&'static str> {
    let st = app.session.active()?;
    let layer = st.active_layer.and_then(|id| st.doc.layer(id))?;
    let target = crate::canvas::paint_target(app);
    if !(target.as_str() == Some("filterMask") || (mask_target(&target) && layer.is_group() && layer.artboard().is_none())) {
        return None;
    }
    let locked = st.doc.effective_locks(layer.id).all;
    if !layer.visible {
        return (!locked).then_some(HIDDEN);
    }
    if !locked || !st.doc.shown_at(&st.doc.path_of(layer.id)?) {
        return None;
    }
    Some(if layer.locks.all { LOCKED } else { GROUP_LOCKED })
}

/// [`GROUP`] or [`LOCKED`] when `tool` can't paint the layer, including the Brush, the Pencil (#32950), the Art History
/// Brush (#18337) and the History Brush (#28462) on a locked layer mask. A Brush press that paints a new layer above the
/// locked one is not refused (#31702).
fn layer_refusal(app: &PhotocraftApp, tool: Tool) -> Option<&'static str> {
    let st = app.session.active()?;
    let layer = st.active_layer.and_then(|id| st.doc.layer(id))?;
    let target = if tool == Tool::Remove { crate::retouch_ui::remove_paint_target(app) } else { crate::canvas::paint_target(app) };
    // The Eraser's Lock All alert on a pixel layer's pixels (#28506) reads the layer's own lock: a locked group around
    // it has its own reason, which stays on the status bar. Lock Image Pixels alone was not measured either.
    if tool == Tool::Eraser && pixels_target(&target) {
        return (layer.locks.all && matches!(layer.content, photocraft_doc::LayerContent::Raster(_))).then_some(LOCKED);
    }
    if target != json!("pixels") {
        // Lock All protects the mask; pixel, transparency and position locks do not.
        // The Eraser was measured only on a shown raster layer's mask (#17708).
        let measured_tool = matches!(tool, Tool::Brush | Tool::Pencil)
            || (tool == Tool::ArtHistoryBrush && art_history_mask_measured(app))
            || (tool == Tool::HistoryBrush && history_brush_mask_measured(app))
            || (tool == Tool::Eraser
                && matches!(layer.content, photocraft_doc::LayerContent::Raster(_))
                && st.doc.path_of(layer.id).is_some_and(|path| st.doc.shown_at(&path)));
        (mask_target(&target) && measured_tool && st.doc.effective_locks(layer.id).all).then_some(LOCKED)
    } else if layer.is_group() {
        Some(GROUP)
    } else if (locked(st.doc.effective_locks(layer.id), tool) || classic_gradient_pixel_lock(st, layer, tool))
        && !crate::dialogs::rasterize_prompt::press_paints_new_layer(app, tool)
    {
        Some(LOCKED)
    } else {
        None
    }
}

/// Whether Lock Image Pixels stops the Classic gradient on a pixel layer (#32954). Type, smart object, shape and fill
/// layers were not measured with it and keep their rasterize alerts. The live Gradient has no name in [`tool_name`].
fn classic_gradient_pixel_lock(st: &photocraft_engine::DocState, layer: &photocraft_doc::Layer, tool: Tool) -> bool {
    tool == Tool::Gradient && matches!(layer.content, photocraft_doc::LayerContent::Raster(_)) && st.doc.effective_locks(layer.id).pixels
}

/// Whether `locks` refuse `tool`: Lock All, and for the Blur, Sharpen, Sponge, Smudge, Dodge (#12685) and Burn tools, the
/// Art History Brush, the Magic Eraser, the Paint Bucket (#12537), the Color Replacement tool (#17787)
/// and the Brush (#32201) Lock Image Pixels as well.
fn locked(locks: photocraft_doc::Locks, tool: Tool) -> bool {
    locks.all
        || (matches!(
            tool,
            Tool::Brush
                | Tool::Blur
                | Tool::Sharpen
                | Tool::Sponge
                | Tool::Smudge
                | Tool::Dodge
                | Tool::Burn
                | Tool::RedEye
                | Tool::ArtHistoryBrush
                | Tool::HistoryBrush
                | Tool::MagicEraser
                | Tool::PaintBucket
                | Tool::ColorReplacement
        ) && locks.pixels)
}

/// A Spot Healing press on an empty pixel layer with Sample All Layers off (#12581): when that layer is hidden, the
/// press does nothing and says nothing, as in Photoshop; there is nothing to heal from.
pub(crate) fn spot_healing_quiet(app: &PhotocraftApp, tool: Tool) -> bool {
    if tool != Tool::SpotHealing || app.ui.tool_options.sample_all.spot_healing || crate::canvas::paint_target(app) != json!("pixels") {
        return false;
    }
    let Some(st) = app.session.active() else { return false };
    st.active_layer
        .and_then(|id| st.doc.layer(id))
        .is_some_and(|l| matches!(l.content, photocraft_doc::LayerContent::Raster(_)) && l.surface().is_some_and(|s| s.content_bounds().is_empty()))
}

#[cfg(test)]
#[path = "../magic_eraser_refusal_alerts_tests.rs"]
mod magic_eraser_refusal_alerts_tests;

#[cfg(test)]
#[path = "../brush_refusal_alert_tests.rs"]
pub(super) mod brush_refusal_alert_tests;

#[cfg(test)]
#[path = "../brush_locked_mask_alert_tests.rs"]
mod brush_locked_mask_alert_tests;

#[cfg(test)]
#[path = "../eraser_history_hidden_layer_mask_alert_tests.rs"]
mod eraser_history_hidden_layer_mask_alert_tests;

#[cfg(test)]
#[path = "../mixer_brush_refusal_alert_tests.rs"]
mod mixer_brush_refusal_alert_tests;

#[cfg(test)]
#[path = "../brush_adjustment_content_tests.rs"]
mod brush_adjustment_content_tests;

#[cfg(test)]
#[path = "brush_several_layers_alert_tests.rs"]
mod brush_several_layers_alert_tests;

#[cfg(test)]
#[path = "../eraser_several_layers_alert_tests.rs"]
mod eraser_several_layers_alert_tests;

#[cfg(test)]
#[path = "../brush_hidden_alpha_alert_tests.rs"]
mod brush_hidden_alpha_alert_tests;

#[cfg(test)]
mod eraser_hidden_alpha_alert_tests {
    use photocraft_engine::hidden_target::ERASER_ALPHA_HIDDEN;
    use serde_json::json;

    use super::Tool;
    use super::brush_refusal_alert_tests::{alerts, app, steps, stroke};

    #[test]
    fn eraser_alerts_once_per_hidden_channel_attempt_and_still_erases_a_visible_channel() {
        let mut app = app(Tool::Eraser);
        app.run("channel.new", json!({"name": "Alpha 1", "fill": "black"})).unwrap();
        app.run("channel.target", json!({"channel": "Alpha 1"})).unwrap();
        // A targeted alpha channel uses the mask swatch pair, so seed that pair.
        app.run("tools.setColors", json!({"background": "#00c800"})).unwrap();
        app.run("channel.setVisible", json!({"channel": "Alpha 1", "visible": false})).unwrap();
        app.run("channel.setVisible", json!({"channel": "composite", "visible": true})).unwrap();
        app.sync_views();

        let state = app.session.active().unwrap();
        let doc = state.doc.clone();
        let history = steps(&app);
        for command in ["paint.stroke", "paint.pencil"] {
            let error = app.session.execute(command, json!({"points": [[20, 32, 1]], "erase": true})).unwrap_err();
            assert_eq!(error.to_string(), ERASER_ALPHA_HIDDEN);
        }
        assert!(std::sync::Arc::ptr_eq(&app.session.active().unwrap().doc, &doc));
        assert_eq!(steps(&app), history);

        let ctx = app.ctx().clone();
        for mode in ["brush", "pencil", "block"] {
            app.ui.tool_options.eraser_mode = mode.into();
            stroke(&mut app);
            assert_eq!(alerts(&app), [ERASER_ALPHA_HIDDEN], "{mode}: one alert for the attempt");
            let inspected = crate::control::inspect(&app, &ctx);
            let listed = inspected["dialogs"].as_array().unwrap();
            assert_eq!(listed.len(), 1);
            assert_eq!(listed[0]["fields"]["message"], ERASER_ALPHA_HIDDEN);
            assert!(std::sync::Arc::ptr_eq(&app.session.active().unwrap().doc, &doc));
            assert_eq!(steps(&app), history);
            let id = app.framework.dialogs.open_dialogs()[0].id;
            crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
            assert!(alerts(&app).is_empty(), "OK closes the alert");
        }

        app.ui.tool_options.eraser_mode = "brush".into();
        app.run("channel.setVisible", json!({"channel": "Alpha 1", "visible": true})).unwrap();
        app.sync_views();
        let history = steps(&app);
        stroke(&mut app);
        assert!(alerts(&app).is_empty());
        let after = &app.session.active().unwrap().doc;
        assert_ne!(after.channels[0].surface.read_region(after.bounds()), doc.channels[0].surface.read_region(doc.bounds()));
        assert_eq!(steps(&app), history + 1);
    }
}

#[cfg(test)]
#[path = "../mixer_brush_adjustment_content_alert_tests.rs"]
mod mixer_brush_adjustment_content_alert_tests;

#[cfg(test)]
#[path = "../pencil_adjustment_content_alert_tests.rs"]
mod pencil_adjustment_content_alert_tests;

#[cfg(test)]
#[path = "../spot_healing_refusal_alert_tests.rs"]
mod spot_healing_refusal_alert_tests;

#[cfg(test)]
#[path = "../retouch_mode_refusal_alert_tests.rs"]
mod retouch_mode_refusal_alert_tests;

#[cfg(test)]
#[path = "../blur_refusal_alert_tests.rs"]
mod blur_refusal_alert_tests;

#[cfg(test)]
#[path = "../dodge_refusal_alert_tests.rs"]
mod dodge_refusal_alert_tests;

#[cfg(test)]
#[path = "../smudge_refusal_alert_tests.rs"]
mod smudge_refusal_alert_tests;

#[cfg(test)]
#[path = "../color_replacement_refusal_alert_tests.rs"]
mod color_replacement_refusal_alert_tests;

#[cfg(test)]
#[path = "../color_replacement_lock_pixels_alert_tests.rs"]
mod color_replacement_lock_pixels_alert_tests;

#[cfg(test)]
#[path = "color_replacement_target_alerts_tests.rs"]
mod color_replacement_target_alerts_tests;

#[cfg(test)]
#[path = "remove_hidden_layer_tests.rs"]
mod remove_hidden_layer_tests;

#[cfg(test)]
#[path = "art_history_refusal_alert_tests.rs"]
mod art_history_refusal_alert_tests;

#[cfg(test)]
#[path = "../history_brush_refusal_alert_tests.rs"]
mod history_brush_refusal_alert_tests;

#[cfg(test)]
#[path = "../burn_refusal_alert_tests.rs"]
mod burn_refusal_alert_tests;

#[cfg(test)]
#[path = "../healing_refusal_alert_tests.rs"]
mod healing_refusal_alert_tests;

#[cfg(test)]
#[path = "../clone_stamp_refusal_alert_tests.rs"]
mod clone_stamp_refusal_alert_tests;

#[cfg(test)]
#[path = "../paint_bucket_refusal_alerts_tests.rs"]
mod paint_bucket_refusal_alerts_tests;

#[cfg(test)]
#[path = "../eraser_locked_mask_alert_tests.rs"]
mod eraser_locked_mask_alert_tests;

#[cfg(test)]
#[path = "../eraser_group_filter_mask_alert_tests.rs"]
mod eraser_group_filter_mask_alert_tests;

#[cfg(test)]
#[path = "eraser_layer_alert_tests.rs"]
mod eraser_layer_alert_tests;

#[cfg(test)]
#[path = "history_brush_mask_locked_hidden_tests.rs"]
mod history_brush_mask_locked_hidden_tests;

#[cfg(test)]
#[path = "history_brush_format_alert_tests.rs"]
mod history_brush_format_alert_tests;

#[cfg(test)]
#[path = "../eraser_adjustment_content_tests.rs"]
mod eraser_adjustment_content_tests;

#[cfg(test)]
mod background_eraser_target_alert_tests {
    use serde_json::json;

    use super::brush_refusal_alert_tests::{active, alerts, app, refused, steps, stroke};
    use super::*;

    const MASK: &str = "Could not use the background eraser because the target channels do not cover the composite.";
    const ALPHA: &str = "Could not use the background eraser because it does not work with alpha channels.";

    fn masked() -> Box<PhotocraftApp> {
        let mut app = app(Tool::BackgroundEraser);
        app.run("layer.layerMask.revealAll", json!({})).unwrap();
        app.ui.mask_target = true;
        app.sync_views();
        app
    }

    #[test]
    fn a_layer_mask_drag_opens_one_composite_alert() {
        let mut app = masked();
        refused(&mut app, MASK);
        assert!(!app.ui.status_error, "no status-bar error as well: {:?}", app.ui.status);

        let id = active(&app);
        app.run("layer.layerMask.enabled", json!({"layer": id, "enabled": false})).unwrap();
        app.ui.mask_target = true;
        refused(&mut app, MASK);
    }

    #[test]
    fn an_alpha_channel_and_the_quick_mask_open_one_alpha_alert() {
        let mut alpha = app(Tool::BackgroundEraser);
        alpha.run("channel.new", json!({"name": "Alpha", "fill": "white"})).unwrap();
        alpha.run("channel.target", json!({"channel": {"alpha": 0}})).unwrap();
        refused(&mut alpha, ALPHA);

        let mut quick = app(Tool::BackgroundEraser);
        quick.run("select.editInQuickMaskMode", json!({})).unwrap();
        quick.sync_views();
        refused(&mut quick, ALPHA);
    }

    #[test]
    fn a_vector_mask_only_layer_still_erases() {
        let mut app = app(Tool::BackgroundEraser);
        app.run("layer.vectorMask.revealAll", json!({})).unwrap();
        app.sync_views();
        let before = steps(&app);
        stroke(&mut app);
        assert!(alerts(&app).is_empty(), "no alert: {:?}", alerts(&app));
        assert_eq!(steps(&app), before + 1, "the stroke was applied");
    }
}

#[cfg(test)]
#[path = "background_eraser_refusal_alerts_tests.rs"]
mod background_eraser_refusal_alerts_tests;

#[cfg(test)]
mod gradient_classic_indexed_alert_tests {
    use photocraft_color::{Color, ColorMode, SampleType};
    use photocraft_doc::{ColorTable, Document, Size};

    use super::brush_refusal_alert_tests::{alerts, refused, steps};
    use super::*;

    const ALERT: &str = "Could not use the gradient tool because it does not work with Indexed Color images (convert image to RGB Color mode to edit).";

    #[test]
    fn classic_gradient_press_in_indexed_opens_indexed_alert_and_changes_nothing() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let mut doc = Document::with_background("idx", Size::new(64, 64), ColorMode::Indexed, SampleType::U8, Color::WHITE);
        doc.color_table = Some(ColorTable { colors: vec![[0, 0, 0], [255, 255, 255]], transparent: None });
        app.session.add_document(doc, None);
        app.ui.tool = Tool::Gradient;
        app.ui.tool_options.gradient_classic = true;
        app.sync_views();
        // Press (before any move, also a plain click) opens the Indexed alert and draws nothing.
        refused(&mut app, ALERT);
        assert!(alerts(&app).is_empty());
        assert_eq!(steps(&app), 0, "no History state added");
    }

    #[test]
    fn classic_gradient_on_a_targeted_mask_in_indexed_gets_no_alert() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let mut doc = Document::with_background("idx", Size::new(64, 64), ColorMode::Indexed, SampleType::U8, Color::WHITE);
        doc.color_table = Some(ColorTable { colors: vec![[0, 0, 0], [255, 255, 255]], transparent: None });
        // New Layer is refused in this mode, so the document carries a masked layer, as a file can.
        let mut layer = photocraft_doc::Layer::new("masked", photocraft_doc::LayerContent::Raster(photocraft_doc::Surface::new(doc.pixel_format())));
        layer.mask = Some(photocraft_doc::LayerMask::reveal_all());
        doc.layers.push(layer);
        app.session.add_document(doc, None);
        app.ui.tool = Tool::Gradient;
        app.ui.tool_options.gradient_classic = true;
        app.sync_views();
        assert_eq!(alert(&app, Tool::Gradient, false).as_deref(), Some(ALERT), "pixels are refused");
        app.session.active_mut().unwrap().channel_view.target = photocraft_engine::channel_cmds::ChannelTarget::LayerMask;
        assert_eq!(alert(&app, Tool::Gradient, false), None, "a mask target keeps today's behaviour");
    }
}

#[cfg(test)]
mod gradient_classic_lock_pixels_alert_tests {
    use serde_json::json;

    use super::brush_refusal_alert_tests::{alerts, app, refused, steps, stroke};
    use super::*;

    /// #32954: the drag painted nothing and said nothing.
    #[test]
    fn classic_gradient_alerts_on_locked_pixels_and_paints_with_locked_transparency() {
        let mut app = app(Tool::Gradient);
        app.ui.tool_options.gradient_classic = true;
        app.run("layer.lockLayers", json!({"pixels": true})).unwrap();
        refused(&mut app, "Could not use the gradient tool because the layer is locked.");

        app.run("layer.lockLayers", json!({"pixels": false, "transparency": true})).unwrap();
        let before = steps(&app);
        let pixels = |app: &PhotocraftApp| {
            let st = app.session.active().unwrap();
            let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
            match &layer.content {
                photocraft_doc::LayerContent::Raster(surface) => surface.read_region(st.doc.bounds()),
                _ => panic!("a pixel layer"),
            }
        };
        let before_pixels = pixels(&app);
        stroke(&mut app);
        assert!(alerts(&app).is_empty(), "no alert: {:?}", alerts(&app));
        assert_eq!(steps(&app), before + 1, "the gradient was painted");
        assert_ne!(pixels(&app), before_pixels, "the gradient changed the layer's pixels");
    }
}

#[cfg(test)]
mod gradient_classic_bitmap_alert_tests {
    use serde_json::json;

    use super::brush_refusal_alert_tests::{alerts, refused, steps};
    use super::*;

    const ALERT: &str = "Could not use the gradient tool because it does not work with Bitmap images (convert image to Grayscale mode to edit).";

    #[test]
    fn classic_gradient_drag_in_bitmap_opens_bitmap_alert() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 64, "mode": "bitmap", "background": "white"})).unwrap();
        app.ui.tool = Tool::Gradient;
        app.ui.tool_options.gradient_classic = true;
        app.sync_views();
        refused(&mut app, ALERT);
        assert!(alerts(&app).is_empty());
        assert_eq!(steps(&app), 0, "no History state added");
    }

    #[test]
    fn classic_gradient_on_a_targeted_mask_in_bitmap_gets_no_alert() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let mut doc = photocraft_doc::Document::with_background(
            "bmp",
            photocraft_geom::Size::new(64, 64),
            photocraft_color::ColorMode::Bitmap,
            photocraft_color::SampleType::U8,
            photocraft_color::Color::WHITE,
        );
        // New Layer is refused in this mode, so the document carries a masked layer, as a file can.
        let mut layer = photocraft_doc::Layer::new("masked", photocraft_doc::LayerContent::Raster(photocraft_doc::Surface::new(doc.pixel_format())));
        layer.mask = Some(photocraft_doc::LayerMask::reveal_all());
        doc.layers.push(layer);
        app.session.add_document(doc, None);
        app.ui.tool = Tool::Gradient;
        app.ui.tool_options.gradient_classic = true;
        app.sync_views();
        assert_eq!(alert(&app, Tool::Gradient, false).as_deref(), Some(ALERT), "pixels are refused");
        app.session.active_mut().unwrap().channel_view.target = photocraft_engine::channel_cmds::ChannelTarget::LayerMask;
        assert_eq!(alert(&app, Tool::Gradient, false), None, "a mask target keeps today's behaviour");
    }
}

#[cfg(test)]
#[path = "../red_eye_refusal_alerts_tests.rs"]
mod red_eye_refusal_alerts_tests;

#[cfg(test)]
#[path = "../color_replacement_mode_alert_tests.rs"]
mod color_replacement_mode_alert_tests;
